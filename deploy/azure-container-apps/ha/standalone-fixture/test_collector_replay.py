import contextlib
import copy
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import collector_replay
import observe_process as observer


class CollectorReplayTest(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        if os.name == "nt":
            self.enterContext(patch.object(observer, "sync_directory"))
        self.receipts = root / "receipts"
        self.permits = root / "permits"
        self.expected = {}
        self.snapshots = {}
        witness = observer.WriterWitness(self.receipts)
        rosters, grants, reports = {}, {}, {}
        for role, count in (("writer", 2), ("gateway", 1)):
            app = f"ha-si-{role}-test"
            pin = self.expected[role] = dict(
                deployment="ha-si-test", app=app, role=role, revision=app + "--g1",
                generation=1, server_sha256="a" * 64)
            replica = pin["revision"] + "-a"
            self.snapshots[role] = [{replica: i} for i in range(1, count + 1)]
            receipts, permits = self.receipts / role, self.permits / role
            receipts.mkdir(parents=True)
            permits.mkdir(parents=True)
            causal = role == "writer"
            ledger = observer.LaunchLedger(permits, pin, causal=causal)
            for n in range(1, count + 1):
                launch = f"{n + (0 if causal else 2):032x}"
                with (receipts / (launch + ".jsonl")).open("x", encoding="ascii", newline="\n") as stream:
                    registration = {}
                    if causal:
                        witness.publish()
                        registration["challenge"] = observer.challenge(receipts)
                    observer.record(stream, "registered", schema="vlite.cutover-process/1",
                                    launch=launch, replica=replica, ledger=True, at=self.clock(1),
                                    **pin, **registration)
                    ledger.collect(receipts)
                    observer.record(stream, "launched", pid=42, before=self.clock(2), after=self.clock(3))
                    if causal:
                        witness.collect()
                        witness.publish()
                    event = b"server_start" if causal else b"gateway_started"
                    counts = observer.drain(io.BytesIO(b'{"event":"' + event + b'"}\n'
                                                       b'{"event":"server_shutdown"}\n'), not causal)
                    if causal:
                        counts["challenge"] = observer.challenge(receipts)
                    observer.record(stream, "exited", after=self.clock(4), returncode=0, **counts)
                if causal:
                    witness.collect()
            rosters[role] = ledger.close()
            grants[role] = {name: data.decode("ascii") for name, data in ledger.starts.items()}
            reports[role] = observer.reconcile(
                receipts, pin, rosters[role], ledger=ledger, witness=witness if causal else None,
                snapshots=self.snapshots[role])
        self.evidence = json.loads(json.dumps(dict(
            pins=self.expected, rosters=rosters, published=witness.published,
            observed=witness.observed, grants=grants, reports=reports,
            ignored={"qualified": True})), object_pairs_hook=observer.unique)

    @staticmethod
    def clock(value):
        return dict(wall_ns=value, monotonic_ns=value, boottime_ns=value)

    def replay(self, **overrides):
        arguments = dict(receipt_root=self.receipts, permit_root=self.permits, expected=self.expected,
                         snapshots=self.snapshots, evidence=self.evidence)
        return collector_replay.replay_collector(**(arguments | overrides))

    def assert_rejected(self, **overrides):
        with self.assertRaisesRegex(ValueError, r"^invalid collector replay evidence$") as caught:
            self.replay(**overrides)
        self.assertIsNone(caught.exception.__context__)

    def test_reconstructs_both_unqualified_reports(self):
        reports = self.replay()
        self.assertEqual(self.evidence["reports"], reports)
        self.assertIsNot(self.evidence["reports"]["writer"], reports["writer"])
        self.assertIs(reports["writer"]["qualified"], False)
        self.assertIs(reports["gateway"]["qualified"], False)
        self.assertIn("launch_lower_ns", reports["writer"]["processes"][0])
        self.assertNotIn("launch_lower_ns", reports["gateway"]["processes"][0])

    def export(self):
        plan = dict(run="e" * 32, pins=self.expected, domain="abc.westus2.azurecontainerapps.io",
                    lineage="f" * 16)
        doc = dict(self.evidence, **plan, qualified=False, cycles={}, max_clock_intervals_ns=[100] * 3,
                   elapsed_boottime_ns=300_000_000_000,
                   clock_divergence_ns=[12, 0, 0], monotonic_start_ns=1, monotonic_end_ns=300_000_000_000)
        for name, root in (("receipts", self.receipts), ("permits", self.permits)):
            doc[name] = {r: {p.name: p.read_bytes().decode() for p in (root / r).iterdir()} for r in self.expected}
        offset = next(iter(doc["published"].values()))
        doc["monotonic_start_ns"] += offset - 1
        doc["monotonic_end_ns"] += offset
        records = {}
        for epoch, phase in enumerate(("manual", "scheduled"), 1):
            operation = str(epoch) * 32
            revision = ("c" if epoch == 1 else "d") * 32
            position = [epoch, epoch * 10]
            start = offset / 10**9 + epoch * 60
            records[phase] = dict(operation_id=operation, high_water=position,
                                  journal=dict(cut_revision=revision, candidate={"sequence": epoch * 10}))
            doc["cycles"][phase] = dict(operation_id=operation, high_water=position, cut_revision=revision,
                                        origin=start, observed_end=start + 40, candidate_sequence=epoch * 10,
                                        samples=[{"t1": start + 40, "sequence": epoch * 10}])
        records["manual"]["expected_revision"] = "c" * 32
        return plan, doc, records

    def test_export_binds_both_cycles_to_separate_operator_records(self):
        plan, doc, records = self.export()
        offset = next(iter(doc["published"].values()))

        def replay(data, digest=None):
            raw = gzip.compress(json.dumps(data).encode())
            return collector_replay.replay_export(archive=raw, sha256=digest or hashlib.sha256(raw).hexdigest(),
                                                   plan=plan, snapshots=self.snapshots, records=records)

        # The separate causal_window suite exercises real journal, clock and sample evaluation.
        with patch("causal_window.evaluate_causal_window", side_effect=lambda **kw: {
                "passed": True, "qualified": False, "operation_id": kw["operation_id"]}) as evaluate:
            verdicts = replay(doc)
            self.assertEqual(["1" * 32, "2" * 32], [v["operation_id"] for v in verdicts.values()])
            self.assertEqual(evaluate.call_count, 2)
            self.assertEqual(evaluate.call_args.kwargs["journal"], records["scheduled"]["journal"])
            self.assertEqual(evaluate.call_args.kwargs["writer_report"], doc["reports"]["writer"])
            with self.assertRaises(ValueError):
                replay(doc, "f" * 64)
            for field, bad in (("max_clock_intervals_ns", [0, 1_000_000_001, 0]),
                               ("max_clock_intervals_ns", [0, 50_000_000, 0]),
                               ("elapsed_boottime_ns", 3_600_000_000_000), ("elapsed_boottime_ns", True),
                               ("clock_divergence_ns", [100_000_000, 0, 0]), ("qualified", 0),
                               ("monotonic_end_ns", offset + 130_000_000_000), ("run", "a" * 32),
                               ("receipts", doc["permits"]), ("permits", doc["receipts"])):
                with self.subTest(field=field), self.assertRaises(ValueError):
                    replay(doc | {field: bad})
            for field, bad in (("operation_id", "0" * 32), ("cut_revision", "e" * 32),
                               ("candidate_sequence", True), ("high_water", [True, 10]),
                               ("observed_end", offset / 10**9 + 125)):
                changed = copy.deepcopy(doc)
                changed["cycles"]["manual"][field] = bad
                with self.subTest(field=field), self.assertRaises(ValueError):
                    replay(changed)
            changed = copy.deepcopy(doc)
            changed["cycles"]["manual"]["samples"][0]["sequence"] = 21
            with self.assertRaises(ValueError):
                replay(changed)
            changed = copy.deepcopy(doc)
            changed["cycles"]["scheduled"]["cut_revision"] = "c" * 32
            with patch.dict(records["scheduled"]["journal"], cut_revision="c" * 32), self.assertRaises(ValueError):
                replay(changed)
            records["manual"]["expected_revision"] = "a" * 32
            with self.assertRaises(ValueError):
                replay(doc)

    def operator_files(self):
        """Write a closed export and its operator inputs; return the directory, inputs and operator digest."""
        plan, doc, records = self.export()
        archive = gzip.compress(json.dumps(doc).encode())
        projected = json.dumps(plan) + "\r\n"
        operator = dict(sha256=hashlib.sha256(archive).hexdigest(), planJson=projected, snapshots=self.snapshots,
                        records=records, target=dict(run=plan["run"], qualified=False, note="private-marker",
                                                    app="ha-si-test-collector",
                                                    planSha256=hashlib.sha256(projected.encode()).hexdigest()))
        directory = Path(self.enterContext(tempfile.TemporaryDirectory())) / "export"
        directory.mkdir()
        (directory / "closed.json.gz").write_bytes(archive)
        return directory, operator, self.write_operator(directory, json.dumps(operator).encode())

    @staticmethod
    def write_operator(directory, raw):
        (directory / "operator.json").write_bytes(raw)
        return hashlib.sha256(raw).hexdigest()

    @staticmethod
    def verdict(**kw):
        epoch = kw["high_water"][0]
        return dict(qualified=False, passed=True, hold_ns=20_000_000_000 + epoch, past_bound_valid_samples=3 * epoch,
                    operation_id=kw["operation_id"], failures=["private-marker"], failure_count=0)

    def cli(self, *args, verdict=None):
        # The separate causal_window suite exercises real verdicts; here only their bounded projection matters.
        out, err = io.StringIO(), io.StringIO()
        with (patch("causal_window.evaluate_causal_window", side_effect=verdict or self.verdict) as evaluate,
              contextlib.redirect_stdout(out), contextlib.redirect_stderr(err)):
            code = collector_replay.main([str(arg) for arg in args])
        return code, out.getvalue(), err.getvalue(), evaluate

    def assert_cli_refused(self, *args, **kwargs):
        code, out, err, _ = self.cli(*args, **kwargs)
        self.assertEqual((1, "", "collector replay refused\n"), (code, out, err))

    def test_cli_prints_only_bounded_fields_of_both_passed_verdicts(self):
        directory, operator, digest = self.operator_files()
        code, out, err, evaluate = self.cli(directory, digest)
        self.assertEqual((0, ""), (code, err))
        self.assertEqual(out, '{"manual":{"passed":true,"qualified":false,"hold_ns":20000000001,'
                              '"past_bound_valid_samples":3},"scheduled":{"passed":true,"qualified":false,'
                              '"hold_ns":20000000002,"past_bound_valid_samples":6}}\n')
        self.assertEqual(evaluate.call_count, 2)
        self.assertEqual(evaluate.call_args.kwargs["journal"], operator["records"]["scheduled"]["journal"])
        self.assertEqual(evaluate.call_args.kwargs["writer_report"], self.evidence["reports"]["writer"])

    def test_cli_requires_exact_externally_bound_operator_inputs(self):
        directory, operator, digest = self.operator_files()
        for args in ((), (directory,), (directory, digest, "extra"), (directory, digest.upper()),
                     (directory, digest[:-1]), (directory, "f" * 64), (directory.parent, digest)):
            with self.subTest(args=args):
                self.assert_cli_refused(*args)
        run, text = json.loads(operator["planJson"])["run"], json.dumps(operator)
        target = operator["target"]
        for raw in (('{"target":' + json.dumps(target) + "," + text[1:]).encode(), text.encode("utf-16"),
                    b"\xef\xbb\xbf" + text.encode(), text.encode().replace(b"private-", b"private-\xff"),
                    b"[" + text.encode() + b"]",
                    json.dumps(operator | {"target": target | {"note": float("nan")}}).encode()):
            with self.subTest(raw=raw[:24]):
                self.assert_cli_refused(directory, self.write_operator(directory, raw))
        # None removes a key.
        for changes in ({"extra": 0}, *({key: None} for key in operator), {"target": []},
                        {"target": target | {"run": "a" * 32}}, {"target": dict(qualified=False)},
                        {"target": target | {"qualified": True}}, {"target": target | {"qualified": 0}},
                        {"target": dict(run=run)}, {"sha256": "0" * 64},
                        {"planJson": operator["planJson"].strip()}, {"target": target | {"app": "other-collector"}},
                        {"target": target | {"planSha256": "0" * 64}}):
            with self.subTest(changes=list(changes)):
                changed = {k: v for k, v in (operator | changes).items() if changes.get(k, 0) is not None}
                self.assert_cli_refused(directory, self.write_operator(directory, json.dumps(changed).encode()))
        self.assertEqual(self.cli(directory, self.write_operator(directory, text.encode()))[0], 0)

    def test_cli_reads_only_bounded_regular_unaliased_files(self):
        from collect import MAX_BYTES

        directory, _, digest = self.operator_files()
        raw = (directory / "operator.json").read_bytes()
        self.assert_cli_refused(directory, self.write_operator(directory, raw.ljust(MAX_BYTES + 1)))
        self.write_operator(directory, raw)
        for name in ("closed.json.gz", "operator.json"):
            path, moved = directory / name, directory.parent / name
            with self.subTest(name=name, alias="missing"):
                path.rename(moved)
                try:
                    self.assert_cli_refused(directory, digest)
                    path.mkdir()
                    self.assert_cli_refused(directory, digest)
                    path.rmdir()
                    os.link(moved, path)
                    self.assert_cli_refused(directory, digest)
                    path.unlink()
                finally:
                    moved.rename(path)
            with self.subTest(name=name, alias="symlink"):
                path.rename(moved)
                try:
                    try:
                        path.symlink_to(moved)
                    except (OSError, NotImplementedError):
                        self.skipTest("file symlinks unavailable")
                    self.assert_cli_refused(directory, digest)
                finally:
                    if path.is_symlink():
                        path.unlink()
                    moved.rename(path)
            if hasattr(os, "mkfifo"):
                with self.subTest(name=name, alias="fifo"):
                    path.rename(moved)
                    try:
                        os.mkfifo(path)
                        opened = []

                        def guarded_open(target, *args, real=os.open):
                            opened.append(Path(target))
                            if Path(target) == path:
                                raise OSError  # The real open could block without a writer.
                            return real(target, *args)

                        with patch("os.open", side_effect=guarded_open):
                            self.assert_cli_refused(directory, digest)
                        self.assertNotIn(path, opened)
                    finally:
                        path.unlink(missing_ok=True)
                        moved.rename(path)
        self.assertEqual(self.cli(directory, digest)[0], 0)
        # Refuse a file swapped between the link check and the open.
        swaps, other = {}, directory.parent / "other"
        other.write_bytes(b"")

        def lstat(path, *args, real=os.lstat, **kwargs):
            return real(swaps.get(Path(path).name, path), *args, **kwargs)

        with patch("os.lstat", side_effect=lstat):
            self.assertEqual(self.cli(directory, digest)[0], 0)
            for name in ("closed.json.gz", "operator.json"):
                with self.subTest(name=name, alias="swapped"):
                    swaps.clear()
                    swaps[name] = other
                    self.assert_cli_refused(directory, digest)

    def test_cli_requires_both_verdicts_passed_and_unqualified(self):
        directory, _, digest = self.operator_files()
        for epoch, field, value in ((1, "passed", False), (2, "passed", False), (2, "passed", 1),
                                    (1, "qualified", True), (2, "qualified", None), (1, "hold_ns", None)):
            def verdict(**kw):
                result = self.verdict(**kw)
                if kw["high_water"][0] == epoch:
                    result[field] = value
                    if value is None:
                        del result[field]
                return result

            with self.subTest(epoch=epoch, field=field, value=value):
                self.assert_cli_refused(directory, digest, verdict=verdict)

    def test_cli_refuses_malformed_nested_objects_without_traceback(self):
        directory, operator, _ = self.operator_files()
        plan = json.loads(operator["planJson"])
        plan["pins"]["gateway"] = list(plan["pins"]["gateway"])
        projected = json.dumps(plan)
        bad = operator | {"planJson": projected, "target": operator["target"] | {
            "planSha256": hashlib.sha256(projected.encode()).hexdigest()}}
        self.assert_cli_refused(directory, self.write_operator(directory, json.dumps(bad).encode()))
        path = directory / "closed.json.gz"
        data = json.loads(gzip.decompress(path.read_bytes()))
        data["cycles"]["manual"] = None
        raw = gzip.compress(json.dumps(data).encode())
        path.write_bytes(raw)
        operator["sha256"] = hashlib.sha256(raw).hexdigest()
        self.assert_cli_refused(directory, self.write_operator(directory, json.dumps(operator).encode()))

    def test_export_refuses_non_object_nested_records(self):
        plan, doc, records = self.export()

        def replay(plan=plan, doc=doc, records=records):
            raw = gzip.compress(json.dumps(doc).encode())
            return collector_replay.replay_export(archive=raw, sha256=hashlib.sha256(raw).hexdigest(), plan=plan,
                                                   snapshots=self.snapshots, records=records)

        pins, cycles = plan["pins"], doc["cycles"]
        cases = {"pins": dict(plan=plan | {"pins": list(pins)}),
                 "writer pin": dict(plan=plan | {"pins": pins | {"writer": list(pins["writer"])}}),
                 "cycles": dict(doc=doc | {"cycles": list(cycles)}), "records": dict(records=list(records))}
        for phase in ("manual", "scheduled"):
            for bad in (None, phase, 0, []):
                cases[f"{phase} cycle {bad!r}"] = dict(doc=doc | {"cycles": cycles | {phase: bad}})
                cases[f"{phase} record {bad!r}"] = dict(records=records | {phase: bad})
                cases[f"{phase} journal {bad!r}"] = dict(records=records | {phase: records[phase] | {"journal": bad}})
        with patch("causal_window.evaluate_causal_window", return_value={"passed": True, "qualified": False}):
            self.assertEqual(["manual", "scheduled"], list(replay()))
            for name, changes in cases.items():
                with self.subTest(name):
                    with self.assertRaisesRegex(ValueError, r"^invalid collector export$") as caught:
                        replay(**changes)
                    self.assertIsNone(caught.exception.__context__)

    def test_cli_script_refuses_without_disclosure(self):
        directory, _, digest = self.operator_files()
        script = Path(collector_replay.__file__).resolve()
        # Without the patch, the real causal evaluation rejects the synthetic samples.
        for args in ((directory, digest), (directory, "0" * 64)):
            with self.subTest(digest=args[1][:8]):
                result = subprocess.run([sys.executable, "-B", str(script), *map(str, args)], capture_output=True,
                                        text=True, timeout=300)
                self.assertEqual((1, ""), (result.returncode, result.stdout))
                # Ignore interpreter start-up noise from the local Python installation.
                self.assertEqual(result.stderr.splitlines()[-1:], ["collector replay refused"])
                self.assertNotIn("private-marker", result.stderr)
                self.assertNotIn(digest, result.stderr)

    def test_requires_complete_exact_role_maps(self):
        self.assert_rejected(evidence=[])
        for field in ("pins", "rosters", "published", "observed", "grants", "reports"):
            with self.subTest(field=field):
                self.assert_rejected(evidence={k: v for k, v in self.evidence.items() if k != field})
                if field in ("pins", "rosters", "grants", "reports"):
                    role_map = self.evidence[field]
                    self.assert_rejected(evidence=self.evidence | {field: {"writer": role_map["writer"]}})
                    self.assert_rejected(evidence=self.evidence | {field: dict(role_map, other={})})
        self.assert_rejected(expected={"gateway": self.expected["gateway"]})
        self.assert_rejected(snapshots=dict(self.snapshots, other=[]))

    def test_rejects_identity_conflicts_even_with_matching_evidence_pins(self):
        for field, value in (("role", "writer"), ("deployment", "ha-si-other"),
                             ("app", self.expected["writer"]["app"])):
            with self.subTest(field=field):
                expected = dict(self.expected, gateway=dict(self.expected["gateway"], **{field: value}))
                self.assert_rejected(expected=expected, evidence=dict(self.evidence, pins=expected))

    def test_requires_chronological_snapshots_covered_by_replayed_roster(self):
        replica = next(iter(self.snapshots["writer"][0]))
        for history in (None, [], list(reversed(self.snapshots["writer"])), [{replica: 3}],
                        [{replica: True}], [{replica + "-missing": 1}]):
            with self.subTest(history=history):
                self.assert_rejected(snapshots=dict(self.snapshots, writer=history))
        gateway_replica = next(iter(self.snapshots["gateway"][0]))
        self.assert_rejected(snapshots=dict(self.snapshots, gateway=[{gateway_replica: 2}]))

    def test_rejects_strict_evidence_mismatches(self):
        replica = next(iter(self.evidence["rosters"]["gateway"]))
        for field, path, value in (
                ("pins", ("gateway", "generation"), True),
                ("pins", ("writer", "revision"), "different"),
                ("rosters", ("gateway", replica), 1.0),
                ("rosters", ("gateway", replica), 2),
                ("reports", ("writer", "qualified"), 0),
                ("reports", ("gateway", "fallbacks"), False),
                ("reports", ("gateway", "processes", 0, "before_launch", "wall_ns"), 2.0),
                ("reports", ("gateway", "processes", 0, "exit", "started"), 0)):
            with self.subTest(field=field, path=path, value=value):
                evidence = copy.deepcopy(self.evidence)
                parent = evidence[field]
                for key in path[:-1]:
                    parent = parent[key]
                parent[path[-1]] = value
                self.assert_rejected(evidence=evidence)

    def test_rejects_missing_replay_counterparts(self):
        for root, role in ((self.receipts, "writer"), (self.permits, "gateway")):
            with self.subTest(role=role):
                path = next((root / role).glob("*.jsonl"))
                data = path.read_bytes()
                path.unlink()
                try:
                    self.assert_rejected()
                finally:
                    path.write_bytes(data)
        self.assert_rejected(evidence=dict(self.evidence, observed={}))
        self.assert_rejected(evidence=dict(self.evidence, grants=dict(self.evidence["grants"], writer={})))

    def test_rejects_symlink_role_directories(self):
        for root, role in ((self.receipts, "writer"), (self.permits, "gateway")):
            with self.subTest(role=role):
                path = root / role
                actual = path.rename(root / "actual")
                try:
                    path.symlink_to(actual, target_is_directory=True)
                except (OSError, NotImplementedError):
                    self.skipTest("directory symlinks unavailable")
                try:
                    self.assert_rejected()
                finally:
                    path.unlink()
                    actual.rename(path)

    def test_sanitizes_parser_and_filesystem_errors(self):
        path = next((self.receipts / "gateway").glob("*.jsonl"))
        prefix = path.read_bytes().splitlines(keepends=True)[0]
        path.write_bytes(prefix + b"private sample\n{}\n")
        self.assert_rejected()
        self.assert_rejected(receipt_root=self.receipts / "private path")


if __name__ == "__main__":
    unittest.main()
