import copy
import io
import json
import os
from pathlib import Path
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
