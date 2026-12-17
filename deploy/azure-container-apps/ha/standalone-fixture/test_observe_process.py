"""Linux-only, local subprocess tests for the synthetic maintenance observer."""

import io
import json
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import ANY, Mock, call, patch

import observe_process as observer

WRITER_ARGS = ["/data/vectors.vlite", "--serve-mode", "writer"]
START = '{"event":"server_start"}\n'
STOP = '{"event":"server_shutdown"}\n'


def child(*lines, end="raise SystemExit(1)"):
    """A synthetic native writer: these exact stderr lines, then `end`."""
    return "\n".join(["import os, signal, sys", *(f"sys.stderr.write({line!r})" for line in lines),
                      "sys.stderr.flush()", end])


@unittest.skipUnless(sys.platform == "linux", "the observer runs in Linux containers")
class ObserveProcess(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.env = {"CONTAINER_APP_NAME": "ha-sa-gw-test", "CONTAINER_APP_REVISION": "ha-sa-gw-test--g1",
                    "CONTAINER_APP_REPLICA_NAME": "ha-sa-gw-test--g1-abc-123",
                    "VLITE_HA_PROJECTION_DEPLOYMENT_ID": "ha-sa-test", "VLITE_HA_PROJECTION_ROLE": "gateway",
                    "VLITE_HA_PROJECTION_GENERATION": "1",
                    "VLITE_HA_PROJECTION_APP_NAME": "ha-sa-gw-test"}
        self.args = ["gateway", "--config", "/run/vlite/gateway.json", "--require-reader-only-qualification"]

    def rows(self):
        paths = list(self.root.glob("*.jsonl"))
        self.assertEqual(1, len(paths))
        return [json.loads(line) for line in paths[0].read_bytes().splitlines()]

    def test_registration_precedes_spawn_and_final_count_covers_the_entire_pipe(self):
        def spawn(*args, **kwargs):
            self.assertEqual(["registered"], [row["kind"] for row in self.rows()])
            return real(*args, **kwargs)

        real = subprocess.Popen
        program = """
import sys
print('{"event":"gateway_started"}', file=sys.stderr)
print('{"event":"gateway_reader_fallback","code":"reader_ineligible"}', file=sys.stderr)
for _ in range(10000):
    print('{"event":"ignored","detail":"not-for-evidence"}', file=sys.stderr)
print('{"event":"gateway_reader_fallback"}', file=sys.stderr)
print('{"event":"server_shutdown"}', file=sys.stderr)
"""
        with patch.object(subprocess, "Popen", spawn):
            code = observer.observe(self.root, observer.binding(self.args, self.env), [sys.executable, "-c", program])
        self.assertEqual(0, code)
        rows = self.rows()
        self.assertEqual(["registered", "launched", "exited"], [r["kind"] for r in rows])
        self.assertEqual(2, rows[-1]["fallbacks"])
        self.assertEqual(1, rows[0]["generation"])
        self.assertTrue(rows[-1]["started"] and rows[-1]["shutdown"])
        self.assertNotIn("not-for-evidence", json.dumps(rows))
        self.assertLessEqual(rows[1]["before"]["wall_ns"], rows[1]["after"]["wall_ns"])
        self.assertLessEqual(rows[1]["after"]["monotonic_ns"], rows[-1]["after"]["monotonic_ns"])

    def test_refused_restart_is_not_a_serving_writer(self):
        self.env.update(CONTAINER_APP_NAME="ha-si-w-test", CONTAINER_APP_REVISION="ha-si-w-test--g1",
                        CONTAINER_APP_REPLICA_NAME="ha-si-w-test--g1-a-b", VLITE_HA_PROJECTION_ROLE="writer",
                        VLITE_HA_PROJECTION_APP_NAME="ha-si-w-test")
        writer = observer.binding(["/data/vectors.vlite", "--serve-mode", "writer"], self.env)
        self.assertEqual(1, observer.observe(self.root, writer, [sys.executable, "-c", "raise SystemExit(1)"]))
        end = self.rows()[-1]
        self.assertFalse(end["started"])
        self.assertEqual(1, end["returncode"])
        self.assertNotIn("fallbacks", end)

    def test_missing_registration_store_prevents_launch(self):
        with patch.object(subprocess, "Popen") as spawn, self.assertRaises(OSError):
            observer.observe(self.root / "absent", observer.binding(self.args, self.env), ["unused"])
        spawn.assert_not_called()

    def test_launch_ledger_covers_short_lived_gateways_and_same_replica_restarts(self):
        permits = self.root / "permits"
        receipts = self.root / "gateway"
        permits.mkdir()
        receipts.mkdir()
        identity = dict(observer.binding(self.args, self.env), server_sha256="c" * 64)
        replica = identity.pop("replica")
        ledger = observer.LaunchLedger(permits, identity)
        child = ('import sys; print(\'{"event":"gateway_started"}\',file=sys.stderr);'
                 'print(\'{"event":"server_shutdown"}\',file=sys.stderr)')
        for name in (replica, replica + "-brief", replica):
            program = ("import observe_process as o,sys; from pathlib import Path; "
                       f"sys.exit(o.observe(Path({str(receipts)!r}), {dict(identity, replica=name)!r}, "
                       f"[sys.executable, '-c', {child!r}], permits=Path({str(permits)!r})))")
            with subprocess.Popen([sys.executable, "-B", "-c", program], cwd=Path(__file__).parent) as parent:
                try:
                    deadline = time.monotonic() + 5
                    while parent.poll() is None:
                        self.assertLess(time.monotonic(), deadline)
                        ledger.collect(receipts)
                        time.sleep(.01)
                    self.assertEqual(0, parent.returncode)
                finally:
                    if parent.poll() is None:
                        parent.kill()
        roster = {replica: 2, replica + "-brief": 1}
        with self.assertRaises(ValueError):
            observer.reconcile(receipts, identity, roster, ledger=ledger)
        self.assertEqual(roster, ledger.close())
        with self.assertRaises(ValueError):
            ledger.collect(receipts)
        with self.assertRaises(ValueError):
            observer.reconcile(receipts, identity, roster)
        report = observer.reconcile(receipts, identity, roster, ledger=ledger, snapshots=[{replica: 1}, {replica: 2}])
        # Gateway snapshots may list every running replica at once.
        self.assertEqual(report, observer.reconcile(receipts, identity, roster, ledger=ledger,
                                                    snapshots=[{replica: 1, replica + "-brief": 1}, roster]))
        self.assertEqual(0, report["fallbacks"])
        self.assertFalse(report["qualified"])
        path = next(receipts.iterdir())
        saved = path.read_bytes()
        path.write_bytes(saved.replace(b'"wall_ns":', b'"wall_ns": ', 1))
        with self.assertRaises(ValueError):
            observer.reconcile(receipts, identity, roster, ledger=ledger)
        path.unlink()
        smaller = roster.copy()
        missing = json.loads(saved.splitlines()[0])["replica"]
        smaller[missing] -= 1
        if not smaller[missing]:
            del smaller[missing]
        with self.assertRaises(ValueError):
            observer.reconcile(receipts, identity, smaller, ledger=ledger)

    def test_ledger_refuses_stale_foreign_or_missing_permits_before_spawn(self):
        permits = self.root / "permits"
        permits.mkdir()
        identity = dict(observer.binding(self.args, self.env), server_sha256="c" * 64)
        with patch.object(Path, "is_mount", return_value=True), self.assertRaises(ValueError):
            observer.permit_directory(self.root, "permits")
        for stale in (False, True):
            folder = self.root / str(stale)
            folder.mkdir()
            launch = ("e" if stale else "d") * 32
            if stale:
                (permits / (launch + ".jsonl")).write_bytes(b"other\n")
            with self.subTest(stale=stale), patch.object(observer.secrets, "token_hex", return_value=launch), \
                    patch.object(observer.time, "clock_gettime", side_effect=[0, 100]), \
                    patch.object(subprocess, "Popen") as spawn, self.assertRaises(ValueError):
                observer.observe(folder, identity, ["unused"], permits=permits)
            spawn.assert_not_called()
        with self.assertRaises(ValueError):
            observer.LaunchLedger(permits, identity)

    def test_ledger_never_backfills_launches_or_approves_a_different_registration(self):
        receipts = self.root / "writer"
        receipts.mkdir()
        expected = dict(deployment="ha-si-test", app="ha-si-w-test", role="writer", generation=1,
                        revision="ha-si-w-test--g1", server_sha256="d" * 64)
        launch = "a" * 32
        path = receipts / (launch + ".jsonl")
        row = dict(expected, launch=launch, kind="registered", schema="vlite.cutover-process/1",
                   replica=expected["revision"] + "-abc", at=observer.stamp(), ledger=True, challenge="c" * 32)
        for index, (change, extra) in enumerate((({"generation": True}, b""), ({"app": "other"}, b""),
                                                 ({"ledger": 1}, b""), ({"challenge": None}, b""),
                                                 ({"unexpected": "field"}, b""), ({}, b"{"))):
            permits = self.root / str(index)
            permits.mkdir()
            ledger = observer.LaunchLedger(permits, expected, causal=True)
            line = json.dumps({**row, **change}).encode() + b"\n"
            path.write_bytes(line[:-1])
            ledger.collect(receipts)
            self.assertFalse(list(permits.iterdir()))
            path.write_bytes(line + extra)
            with self.subTest(change=change, extra=extra), self.assertRaises(ValueError):
                ledger.collect(receipts)
            self.assertFalse(list(permits.iterdir()))
            with self.assertRaises(ValueError):
                ledger.close()

    def test_ledger_needs_pinned_identity_and_intact_permits_at_close(self):
        permits, receipts = self.root / "grants", self.root / "gateway"
        permits.mkdir()
        receipts.mkdir()
        identity = dict(observer.binding(self.args, self.env), server_sha256="e" * 64)
        expected = identity.copy()
        del expected["replica"]
        for invalid in (identity, dict(expected, generation=True), dict(expected, server_sha256="unknown")):
            with self.assertRaises(ValueError):
                observer.LaunchLedger(permits, invalid)
        ledger = observer.LaunchLedger(permits, expected)
        launch = "a" * 32
        path = receipts / (launch + ".jsonl")
        with path.open("x") as stream:
            observer.record(stream, "registered", schema="vlite.cutover-process/1", launch=launch,
                            ledger=True, **identity, at=observer.stamp())
        ledger.collect(receipts)
        (permits / path.name).unlink()
        with self.assertRaises(ValueError):
            ledger.close()

    def test_ledger_never_qualifies_a_permitted_but_unlaunched_process(self):
        permits, receipts = self.root / "starts", self.root / "gateway"
        permits.mkdir()
        receipts.mkdir()
        expected = dict(observer.binding(self.args, self.env), server_sha256="b" * 64)
        replica = expected.pop("replica")
        ledger = observer.LaunchLedger(permits, expected)
        with patch.object(observer.time, "sleep", side_effect=lambda _: ledger.collect(receipts)), \
                patch.object(subprocess, "Popen", side_effect=OSError("spawn failed")), self.assertRaises(OSError):
            observer.observe(receipts, dict(expected, replica=replica), ["unused"], permits=permits)
        roster = ledger.close()
        self.assertEqual({replica: 1}, roster)
        with self.assertRaisesRegex(ValueError, "incomplete process receipt"):
            observer.reconcile(receipts, expected, roster, ledger=ledger)

    def test_permit_discovery_does_not_cache_a_negative_lookup_before_the_grant(self):
        permits, receipts = self.root / "starts", self.root / "gateway"
        permits.mkdir()
        receipts.mkdir()
        expected = dict(observer.binding(self.args, self.env), server_sha256="b" * 64)
        replica = expected.pop("replica")
        ledger = observer.LaunchLedger(permits, expected)
        original_stat = Path.stat
        negative = set()

        def cached_stat(path, *args, **kwargs):
            if path.parent == permits and path.suffix == ".jsonl":
                if path in negative or path.name not in observer.os.listdir(permits):
                    negative.add(path)
                    raise FileNotFoundError(2, "cached miss")
            return original_stat(path, *args, **kwargs)

        with patch.object(Path, "stat", cached_stat), \
                patch.object(observer.time, "sleep", side_effect=lambda _: ledger.collect(receipts)), \
                patch.object(observer.time, "clock_gettime", side_effect=[0, 1, 2, 60]):
            self.assertEqual(0, observer.observe(receipts, dict(expected, replica=replica),
                                                 [sys.executable, "-c", "pass"], permits=permits))
        self.assertEqual({replica: 1}, ledger.close())

    def test_ledger_refuses_permission_that_arrives_after_the_deadline(self):
        permits, receipts = self.root / "starts", self.root / "gateway"
        permits.mkdir()
        receipts.mkdir()
        expected = dict(observer.binding(self.args, self.env), server_sha256="b" * 64)
        replica = expected.pop("replica")
        ledger = observer.LaunchLedger(permits, expected)
        with patch.object(observer.time, "sleep", side_effect=lambda _: ledger.collect(receipts)), \
                patch.object(observer.time, "clock_gettime", side_effect=[0, 1, 60]), \
                patch.object(subprocess, "Popen") as spawn, self.assertRaisesRegex(ValueError, "launch permit"):
            observer.observe(receipts, dict(expected, replica=replica), ["unused"], permits=permits)
        spawn.assert_not_called()

    def test_incomplete_gateway_line_never_becomes_zero_fallbacks(self):
        identity = observer.binding(self.args, self.env)
        observer.observe(self.root, identity, [sys.executable, "-c", "import sys; sys.stderr.write('partial')"])
        self.assertIsNone(self.rows()[-1]["fallbacks"])

    def test_ambiguous_event_or_broken_lifecycle_cannot_report_zero(self):
        for lines in (b'{"event":"gateway_reader_fallback","event":"other"}\n',
                      b'{"event":"gateway_started"}\n', b'{"event":"server_shutdown"}\n',
                      b'{"event":"server_shutdown"}\n{"event":"gateway_started"}\n',
                      b'{"event":"gateway_started"}\n{"event":"server_shutdown"}\n{"event":"server_shutdown"}\n'):
            with self.subTest(lines=lines):
                self.assertIsNone(observer.drain(io.BytesIO(lines), True)["fallbacks"])

    def test_gateway_drain_timeout_and_out_of_lifetime_fallbacks_are_incomplete(self):
        start = b'{"event":"gateway_started"}\n'
        end = b'{"event":"server_shutdown"}\n'
        fallback = b'{"event":"gateway_reader_fallback"}\n'
        for lines in (start + b'{"event":"drain_timeout","settled":true}\n' + end,
                      fallback + start + end, start + end + fallback):
            with self.subTest(lines=lines):
                self.assertIsNone(observer.drain(io.BytesIO(lines), True)["fallbacks"])

    def test_termination_during_spawn_or_after_assignment_is_only_delivered_once(self):
        for during_spawn in (False, True):
            directory = self.root / str(during_spawn)
            directory.mkdir()
            child = Mock(pid=42, stderr=io.BytesIO())
            child.wait.return_value = child.poll.return_value = 0
            original = observer.stamp

            def terminate():
                signal.getsignal(signal.SIGTERM)(signal.SIGTERM, None)

            def spawn(*args, **kwargs):
                if during_spawn:
                    terminate()
                return child

            def stamp():
                if not during_spawn and clock.call_count == 3:
                    terminate()
                return original()

            with self.subTest(during_spawn=during_spawn), patch.object(subprocess, "Popen", spawn), \
                    patch.object(observer, "stamp", side_effect=stamp) as clock:
                observer.observe(directory, observer.binding(self.args, self.env), ["unused"])
                child.send_signal.assert_called_once_with(signal.SIGTERM)

    def test_reconciliation_checks_the_closed_roster_not_just_the_aimed_replica(self):
        identity = observer.binding(self.args, self.env)
        identity["server_sha256"] = "c" * 64
        program = """
import sys
print('{"event":"gateway_started"}', file=sys.stderr)
print('{"event":"server_shutdown"}', file=sys.stderr)
"""
        for _ in range(2):
            observer.observe(self.root, identity, [sys.executable, "-c", program])
        expected = {identity["replica"]: 2}

        def reconcile(roster=expected, **changes):
            return observer.reconcile(self.root, {**identity, **changes}, roster)

        del identity["replica"]
        report = reconcile()
        self.assertEqual(2, len(report["processes"]))
        self.assertEqual(0, report["fallbacks"])
        self.assertFalse(report["qualified"])
        baseline = dict.fromkeys(expected, 1)
        self.assertEqual(report, observer.reconcile(self.root, identity, expected, snapshots=[baseline, expected, expected]))
        for observations in ([], [{}], [expected, baseline], [dict.fromkeys(expected, True)],
                             [dict.fromkeys(expected, 3)], [{identity["revision"] + "-gone": 1}, expected]):
            with self.subTest(observations=observations), self.assertRaises(ValueError):
                observer.reconcile(self.root, identity, expected, snapshots=observations)
        for wrong in ({}, {**expected, "extra": 1}, dict.fromkeys(expected, 1),
                      dict.fromkeys(expected, 3), dict.fromkeys(expected, True)):
            with self.assertRaises(ValueError):
                reconcile(wrong)
        with patch.object(observer.os, "scandir", side_effect=AssertionError("oversized roster was scanned")):
            with self.assertRaises(ValueError):
                reconcile(dict.fromkeys(expected, 4097))
        for change in (dict(server_sha256="d" * 64), dict(generation=2), dict(deployment="other")):
            with self.assertRaises(ValueError):
                reconcile(**change)
        path = next(self.root.glob("*.jsonl"))
        rows = path.read_bytes().splitlines(keepends=True)
        for bad in [rows[:2], rows[::-1], rows + rows[2:], [*rows[:2], rows[2].rstrip()],
                    [*rows[:2], rows[2].replace(b'"fallbacks":0', b'"fallbacks":true')],
                    [*rows[:2], rows[2].replace(b'"fallbacks":0', b'"fallbacks":1,"fallbacks":0')]]:
            path.write_bytes(b"".join(bad))
            with self.assertRaises(ValueError):
                reconcile()

    def test_identity_and_strict_launch_required(self):
        for change in ({"CONTAINER_APP_REPLICA_NAME": ""}, {"CONTAINER_APP_REVISION": "other--g1"},
                       {"VLITE_HA_PROJECTION_APP_NAME": "other"}, {"VLITE_HA_PROJECTION_ROLE": "writer"}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                observer.binding(self.args, {**self.env, **change})
        with self.assertRaises(ValueError):
            observer.binding(self.args[:-1], self.env)
        for generation in ("0", "01", "2147483648", "1\n"):
            with self.subTest(generation=generation), self.assertRaises(ValueError):
                observer.binding(self.args, {**self.env, "VLITE_HA_PROJECTION_GENERATION": generation})

    def test_gateway_config_pin_only_as_the_ordered_trailing_gateway_flag(self):
        pin = "--require-gateway-config-pin"
        pinned = [*self.args, pin]
        self.assertEqual(observer.binding(self.args, self.env), observer.binding(pinned, self.env))
        with self.assertRaises(ValueError):
            observer.binding(pinned, {**self.env, "VLITE_HA_PROJECTION_ROLE": "writer"})
        for args in ([*self.args[:-1], pin], [*self.args[:-1], pin, self.args[-1]], [*pinned, pin],
                     [*self.args, self.args[-1], pin], [*self.args, pin + "=true"],
                     [*self.args, pin.upper()], [*self.args, " " + pin], [*self.args[:-1], pin, pin]):
            with self.subTest(args=args), self.assertRaises(ValueError):
                observer.binding(args, self.env)

    def test_writer_gap_uses_conservative_clock_bounds_and_first_attempt(self):
        def process(name, before, after, started=1):
            return dict(launch=name, before_launch=dict(monotonic_ns=before),
                        after_launch=dict(monotonic_ns=before + 1),
                        exit=dict(after=dict(monotonic_ns=after), started=started,
                                  shutdown=started, unparsed=0, returncode=1))

        old = process("a", 10, 30)
        refused = process("b", 15, 20, 0)
        successor = process("c", 80, 120)
        report = dict(role="writer", processes=[successor, old, refused])
        bounds = {"a": (-1, 2), "b": (40, 42), "c": (-2, 3)}
        op = "e" * 32

        def gap(offsets=bounds):
            return observer.writer_gap(report, op, 20, 100, offsets)

        self.assertEqual(dict(operation_id=op, predecessor="a", successor="c", exit_upper_ns=32,
                              restart_lower_ns=55, successor_lower_ns=78), gap())
        for invalid in ({"a": (0, 0)}, {**bounds, "c": (1, 0)}, {**bounds, "a": (0, 26)},
                        {**bounds, "c": (-2, 21)}, {**bounds, "b": (40, True)}):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                gap(invalid)
        for field, value in (("started", 0), ("shutdown", 0), ("unparsed", 1)):
            with self.subTest(field=field), patch.dict(successor["exit"], {field: value}), \
                    self.assertRaises(ValueError):
                gap()
        with patch.dict(refused["exit"], started=1, shutdown=1), self.assertRaises(ValueError):
            gap()

    def test_sampler_bounds_without_comparing_remote_clocks(self):
        writer = self.root / "writer"
        writer.mkdir()
        identity = dict(deployment="ha-si-test", app="ha-si-w-test", role="writer", generation=1,
                        revision="ha-si-w-test--g1", server_sha256="c" * 64)
        replica = identity["revision"] + "-a-b"
        program = ('import sys; print(\'{"event":"server_start"}\',file=sys.stderr);'
                   'print(\'{"event":"server_shutdown"}\',file=sys.stderr)')

        def run(source, launched=None, closing=None):
            drain = observer.drain

            def collect_then_drain(stream, gateway):
                with patch.object(observer.time, "monotonic_ns", return_value=launched):
                    witness.collect()
                with patch.object(observer.time, "monotonic_ns", return_value=closing):
                    witness.publish()
                return drain(stream, gateway)

            with patch.object(observer, "drain", collect_then_drain):
                return observer.observe(writer, dict(identity, replica=replica), [sys.executable, "-c", source],
                                        causal=True)

        with patch.object(subprocess, "Popen") as spawn, self.assertRaises(OSError):
            run(program)
        spawn.assert_not_called()
        witness = observer.WriterWitness(self.root)
        with patch.object(observer.time, "monotonic_ns", return_value=10):
            witness.publish()
        self.assertEqual(0, run(program, 15, 25))
        with patch.object(observer.time, "monotonic_ns", return_value=30):
            witness.collect()
        with patch.object(observer.time, "monotonic_ns", return_value=55):
            witness.publish()
        self.assertEqual(1, run("raise SystemExit(1)", 58, 60))
        with patch.object(observer.time, "monotonic_ns", return_value=70):
            witness.collect()
        with patch.object(observer.time, "monotonic_ns", return_value=80):
            witness.publish()
        self.assertEqual(0, run(program, 85, 110))
        with patch.object(observer.time, "monotonic_ns", return_value=120):
            witness.collect()
        roster = {replica: 3}
        report = observer.reconcile(writer, identity, roster, witness=witness)
        self.assertFalse(report["qualified"])
        launches = sorted(report["processes"], key=lambda p: p["launch_lower_ns"])
        op = "e" * 32
        gap = observer.causal_writer_gap(report, op, 20, 100)
        self.assertEqual(dict(operation_id=op, predecessor=launches[0]["launch"], successor=launches[2]["launch"],
                              exit_upper_ns=30, restart_lower_ns=55, successor_lower_ns=80), gap)
        with self.assertRaises(ValueError):
            observer.reconcile(writer, identity, roster)
        for field, value in (("launch_lower_ns", 30), ("exit_upper_ns", 81), ("launch_lower_ns", True)):
            with patch.dict(launches[1], {field: value}), self.assertRaises(ValueError):
                observer.causal_writer_gap(report, op, 20, 100)
        with patch.dict(launches[1]["exit"], started=1, shutdown=1), self.assertRaises(ValueError):
            observer.causal_writer_gap(report, op, 20, 100)
        with self.assertRaises(ValueError):
            observer.causal_writer_gap(report, op, 30, 100)
        for start, end in ((15, 100), (25, 100), (20, 85), (20, 110)):
            with self.subTest(start=start, end=end), self.assertRaises(ValueError):
                observer.causal_writer_gap(report, op, start, end)
        with self.assertRaises(ValueError):
            observer.reconcile(writer, identity, roster, witness=observer.WriterWitness(self.root))
        with patch.object(observer.time, "monotonic_ns", return_value=130):
            witness.collect()
        self.assertEqual(report, observer.reconcile(writer, identity, roster, witness=witness))
        first = writer / (launches[0]["launch"] + ".jsonl")
        first.write_bytes(first.read_bytes().replace(b'"returncode":0', b'"returncode":1'))
        with self.assertRaises(ValueError):
            observer.reconcile(writer, identity, roster, witness=witness)

    def test_witness_observes_live_child_and_retains_first_complete_records(self):
        writer = self.root / "writer"
        writer.mkdir()
        permits = self.root / "writer-permits"
        permits.mkdir()
        witness = observer.WriterWitness(self.root)
        witness.publish()
        identity = dict(deployment="ha-si-test", app="ha-si-w-test", role="writer", generation=1,
                        revision="ha-si-w-test--g1", server_sha256="d" * 64)
        ledger = observer.LaunchLedger(permits, identity, causal=True)
        replica = identity["revision"] + "-abc"
        child = """
import signal, sys
def stop(*_):
    print('{"event":"server_shutdown"}', file=sys.stderr)
    raise SystemExit(0)
signal.signal(signal.SIGTERM, stop)
signal.alarm(10)
print('{"event":"server_start"}', file=sys.stderr)
print("ready", flush=True)
signal.pause()
"""
        parent = ("import observe_process as o,sys; from pathlib import Path; "
                  f"sys.exit(o.observe(Path({str(writer)!r}), {dict(identity, replica=replica)!r}, "
                  f"[sys.executable, '-c', {child!r}], causal=True, permits=Path({str(permits)!r})))")
        with subprocess.Popen([sys.executable, "-B", "-c", parent], cwd=Path(__file__).parent,
                              stdout=subprocess.PIPE) as proc:
            try:
                deadline = time.monotonic() + 5
                while not ledger.starts:
                    self.assertLess(time.monotonic(), deadline)
                    ledger.collect(writer)
                    time.sleep(.01)
                self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                self.assertEqual(b"ready\n", proc.stdout.readline())
                deadline = time.monotonic() + 5
                while not any("launch" in row for row in witness.observed.values()):
                    self.assertLess(time.monotonic(), deadline)
                    witness.collect()
                    time.sleep(.01)
                witness.publish()
                proc.terminate()
                self.assertEqual(0, proc.wait(timeout=5))
            finally:
                if proc.poll() is None:
                    proc.kill()
        self.assertEqual({replica: 1}, ledger.close())
        with self.assertRaises(ValueError):
            observer.reconcile(writer, identity, {replica: 1}, witness=witness, ledger=ledger)
        witness.collect()
        result = observer.reconcile(writer, identity, {replica: 1}, witness=witness, ledger=ledger)["processes"][0]
        self.assertLess(result["launch_upper_ns"], result["post_wait_lower_ns"])
        self.assertLessEqual(result["launch_lower_ns"], result["before_launch"]["monotonic_ns"])
        self.assertLessEqual(result["exit"]["after"]["monotonic_ns"], result["exit_upper_ns"])
        receipt = writer / (result["launch"] + ".jsonl")
        saved = receipt.read_bytes()
        receipt.write_bytes(saved[:-1])
        with self.assertRaises(ValueError):
            witness.collect()
        receipt.write_bytes(saved)
        with self.assertRaises(ValueError):
            observer.reconcile(writer, identity, {replica: 1}, witness=witness, ledger=ledger)

    def test_witness_rejects_clock_recovery_and_overlong_history(self):
        witness = observer.WriterWitness(self.root)
        with patch.object(observer.time, "monotonic_ns", side_effect=[15, 10, 20]):
            witness.publish()
            with self.assertRaises(ValueError):
                witness.publish()
            with self.assertRaises(ValueError):
                witness.publish()
        with patch.object(observer, "MAX_CHALLENGES", 1):
            witness = observer.WriterWitness(self.root)
            witness.publish()
            with self.assertRaises(ValueError):
                witness.publish()

    def retained_run(self):
        """Three writer and one gateway launch behind live ledgers and a witness, retained as JSON."""
        pins = dict(writer=dict(deployment="ha-si-test", app="ha-si-w-test", role="writer", generation=1,
                                revision="ha-si-w-test--g1", server_sha256="d" * 64),
                    gateway=dict(observer.binding(self.args, self.env), server_sha256="c" * 64))
        gateway = pins["gateway"].pop("replica")
        writer = pins["writer"]["revision"] + "-a"
        rosters = dict(writer={writer: 2, writer + "-b": 1}, gateway={gateway: 1})
        witness = observer.WriterWitness(self.root)
        witness.publish()
        drain = observer.drain

        def observed_drain(stream, is_gateway):
            if not is_gateway:
                witness.collect()
                witness.publish()
            return drain(stream, is_gateway)

        ledgers, reports = {}, {}
        for role, event in (("writer", "server_start"), ("gateway", "gateway_started")):
            receipts, permits, causal = self.root / role, self.root / ("starts-" + role), role == "writer"
            receipts.mkdir()
            permits.mkdir()
            ledger = ledgers[role] = observer.LaunchLedger(permits, pins[role], causal=causal)
            program = ("import sys; print('{\"event\":\"%s\"}', file=sys.stderr); "
                       "print('{\"event\":\"server_shutdown\"}', file=sys.stderr)") % event
            for replica, count in rosters[role].items():
                for _ in range(count):
                    with patch.object(observer.time, "sleep", side_effect=lambda _: ledger.collect(receipts)), \
                            patch.object(observer, "drain", observed_drain):
                        code = observer.observe(receipts, dict(pins[role], replica=replica),
                                                [sys.executable, "-c", program], causal=causal, permits=permits)
                    self.assertEqual(0, code)
                    if causal:
                        witness.collect()
                        witness.publish()
            self.assertEqual(rosters[role], ledger.close())
            reports[role] = observer.reconcile(receipts, pins[role], rosters[role], ledger=ledger,
                                               witness=witness if causal else None,
                                               snapshots=None if causal else [rosters[role]])
        proof = json.loads(json.dumps(dict(
            grants={role: {name: line.decode("ascii") for name, line in ledger.starts.items()}
                    for role, ledger in ledgers.items()},
            published=witness.published, observed=witness.observed)), object_pairs_hook=observer.unique)
        return pins, rosters, proof, reports, witness

    def replay(self, role, pins, rosters, proof):
        causal = role == "writer"
        ledger = observer.LaunchLedger.replay(self.root / ("starts-" + role), pins[role], proof["grants"][role],
                                              causal=causal)
        witness = observer.WriterWitness.replay(proof["published"], proof["observed"]) if causal else None
        return observer.reconcile(self.root / role, pins[role], rosters[role], ledger=ledger, witness=witness,
                                  snapshots=None if causal else [rosters[role]])

    def test_replay_reconciles_json_retained_grants_and_witness_with_the_real_files(self):
        pins, rosters, proof, reports, witness = self.retained_run()
        for role in ("writer", "gateway"):
            with self.subTest(role=role):
                self.assertEqual(reports[role], self.replay(role, pins, rosters, proof))
                self.assertFalse(reports[role]["qualified"])
        replayed = observer.WriterWitness.replay(proof["published"], proof["observed"])
        self.assertEqual((witness.published, witness.observed), (replayed.published, replayed.observed))
        for method in ("collect", "publish"):
            offline = observer.WriterWitness.replay(proof["published"], proof["observed"])
            with self.subTest(method=method), self.assertRaisesRegex(ValueError, "offline writer witness"):
                getattr(offline, method)()
            self.assertEqual((witness.published, witness.observed), (offline.published, offline.observed))
            self.assertEqual(reports["writer"], observer.reconcile(
                self.root / "writer", pins["writer"], rosters["writer"], witness=offline,
                ledger=observer.LaunchLedger.replay(self.root / "starts-writer", pins["writer"],
                                                    proof["grants"]["writer"], causal=True)))
        ledger = observer.LaunchLedger.replay(self.root / "starts-writer", pins["writer"], proof["grants"]["writer"],
                                              causal=True)
        self.assertTrue(ledger.closed)
        self.assertEqual(rosters["writer"], ledger.roster)
        with self.assertRaises(ValueError):
            ledger.collect(self.root / "writer")
        with self.assertRaises(ValueError):
            ledger.close()

    def test_replay_rejects_invalid_tampered_or_contradictory_grants_permits_and_receipts(self):
        pins, rosters, proof, _, _ = self.retained_run()
        grants, permits, writer = proof["grants"]["writer"], self.root / "starts-writer", pins["writer"]
        name, line = next(iter(grants.items()))
        replica = json.loads(line)["replica"]
        other = "f" * 32 + ".jsonl"

        def replay(changed=grants, expected=writer, causal=True, folder=permits):
            return observer.LaunchLedger.replay(folder, expected, changed, causal=causal)

        def renamed(new):
            return {new if key == name else key: value for key, value in grants.items()}

        for index, changed in enumerate((
                [], {}, dict(list(grants.items())[1:]), {**grants, other: line}, renamed(other),
                renamed(name.upper()), renamed(name[:-6]), {**grants, name: line.encode()}, {**grants, name: line[:-1]},
                {**grants, name: line + line},
                {**grants, name: line.replace("ha-si-test", "ha-si-t\u00e9st")},
                {**grants, name: line.replace('"ledger":true', '"ledger":false')},
                {**grants, name: re.sub(r'"challenge":"[0-9a-f]{32}",', "", line)},
                {**grants, name: line.replace('{"kind":', '{"kind":"registered","kind":', 1)},
                {**grants, name: line.replace(f'"replica":"{replica}"', f'"replica":"{replica}-c"')},
                {**grants, name: line.replace('"wall_ns":', '"wall_ns":1', 1)})):
            with self.subTest(index=index), self.assertRaises(ValueError):
                replay(changed)
        # The receipt_bytes cap applies before parsing; at the cap, close still compares bytes.
        padded = line[:-1] + " " * (8192 - len(line)) + "\n"
        with self.assertRaisesRegex(ValueError, "launch permit changed"):
            replay({**grants, name: padded})
        with patch.object(observer.json, "loads", side_effect=AssertionError("parsed")), \
                self.assertRaisesRegex(ValueError, "invalid retained launch grant"):
            replay({name: padded[:-1] + " \n"})
        for expected, causal in ((dict(writer, server_sha256="e" * 64), True), (dict(writer, generation=2), True),
                                 (writer, False), (dict(writer, revision="ha-si-w-test--g2"), True)):
            with self.subTest(expected=expected, causal=causal), self.assertRaises(ValueError):
                replay(expected=expected, causal=causal)
        with self.assertRaises(ValueError):
            replay(proof["grants"]["gateway"], pins["gateway"], True, self.root / "starts-gateway")
        # Replay never yields a live ledger, even over an empty permit directory.
        empty = self.root / "starts-empty"
        empty.mkdir()
        for retained in (None, {}):
            with self.subTest(retained=retained), self.assertRaises(ValueError):
                replay(retained, folder=empty)
        self.assertEqual([], list(empty.iterdir()))

        def refused(folder=permits):
            with self.assertRaises(ValueError):
                replay(folder=folder)

        saved = (permits / name).read_bytes()
        (permits / other).write_bytes(saved)
        refused()
        (permits / other).unlink()
        (permits / (name + ".tmp")).write_bytes(saved)
        refused()
        (permits / (name + ".tmp")).unlink()
        (permits / name).write_bytes(saved.replace(b'"wall_ns":', b'"wall_ns":1', 1))
        refused()
        (permits / name).unlink()
        refused()
        (permits / name).write_bytes(saved)
        link = self.root / "linked-starts"
        link.symlink_to(permits, target_is_directory=True)
        refused(link)
        self.assertEqual(rosters["writer"], replay().roster)

        gateway = next(iter(rosters["gateway"]))
        for roster in ({gateway: 2}, {gateway: 1, gateway + "-x": 1}):
            with self.subTest(roster=roster), self.assertRaises(ValueError):
                self.replay("gateway", pins, dict(rosters, gateway=roster), proof)
        receipt = next((self.root / "gateway").iterdir())
        saved = receipt.read_bytes()
        receipt.write_bytes(saved.replace(b'"wall_ns":', b'"wall_ns":1', 1))
        with self.assertRaisesRegex(ValueError, "independent permit"):
            self.replay("gateway", pins, rosters, proof)
        receipt.unlink()
        with self.assertRaises(ValueError):
            self.replay("gateway", pins, rosters, proof)
        receipt.write_bytes(saved)
        self.assertFalse(self.replay("gateway", pins, rosters, proof)["qualified"])

    def test_replay_rejects_invalid_out_of_order_or_mismatched_witness_evidence(self):
        pins, rosters, proof, _, _ = self.retained_run()
        published, observed = proof["published"], proof["observed"]
        token, stem = next(iter(published)), next(iter(observed))
        launch, end = observed[stem]["launch"], observed[stem]["exit"]
        rows = list(published.items())

        def renamed(mapping, old, new):
            return {new if key == old else key: value for key, value in mapping.items()}

        def seen(value):
            return {**observed, stem: value}

        for index, (changed_published, changed_observed) in enumerate((
                ([], observed), ({}, observed), (dict(rows[1:] + rows[:1]), observed),
                *(({**published, token: value}, observed) for value in (True, 0, -1, 1.0, str(published[token]))),
                (renamed(published, token, token.upper()), observed), (renamed(published, token, token[1:]), observed),
                (published, []), (published, renamed(observed, stem, stem.upper())),
                *((published, seen(value)) for value in (
                    [], {"exit": end}, {"exit": end, "launch": launch}, {"launch": launch, "other": end},
                    {"launch": launch[:1]}, {"launch": [*launch, 1]}, {"launch": str(launch)},
                    {"launch": [launch[0].upper(), launch[1]]}, {"launch": [launch[0][1:], launch[1]]},
                    {"launch": [launch[0], True]}, {"launch": [launch[0], 0]},
                    {"launch": launch, "exit": [end[0], launch[1] - 1]})))):
            with self.subTest(index=index), self.assertRaises(ValueError):
                observer.WriterWitness.replay(changed_published, changed_observed)
        with patch.object(observer, "MAX_CHALLENGES", len(published) - 1), self.assertRaises(ValueError):
            observer.WriterWitness.replay(published, observed)
        with patch.object(observer, "MAX_LAUNCHES", len(observed) - 1), self.assertRaises(ValueError):
            observer.WriterWitness.replay(published, observed)
        tampered = json.dumps(published)[:-1] + ', "%s": %d}' % (token, published[token] + 1)
        with self.assertRaises(ValueError):
            json.loads(tampered, object_pairs_hook=observer.unique)

        def reconcile(changed_published=published, changed_observed=observed):
            return self.replay("writer", pins, rosters,
                               dict(proof, published=changed_published, observed=changed_observed))

        # Well-formed maps that contradict the receipts or the sampler's causal order.
        for index, (changed_published, changed_observed) in enumerate((
                (dict(rows[1:]), observed), (published, {k: v for k, v in observed.items() if k != stem}),
                (published, {**observed, "0" * 32: {}}), (published, seen({"launch": launch})),
                (published, seen({"launch": launch, "exit": ["0" * 64, end[1]]})),
                (published, seen({"launch": [launch[0], 1], "exit": end})))):
            observer.WriterWitness.replay(changed_published, changed_observed)
            with self.subTest(index=index), self.assertRaises(ValueError):
                reconcile(changed_published, changed_observed)
        receipt = self.root / "writer" / (stem + ".jsonl")
        saved = receipt.read_bytes()
        receipt.write_bytes(saved.replace(b'"returncode":0', b'"returncode":1'))
        with self.assertRaises(ValueError):
            reconcile()
        receipt.write_bytes(saved)
        self.assertFalse(reconcile()["qualified"])

    def test_writer_snapshots_only_bound_a_causal_ledger_gated_writer_from_below(self):
        pins, rosters, proof, reports, live = self.retained_run()
        expected, roster, receipts = pins["writer"], rosters["writer"], self.root / "writer"
        main, replacement = roster
        # Two starts on one replica (initial and restart), then one replacement start.
        self.assertEqual({main: 2, replacement: 1}, roster)
        ledger = observer.LaunchLedger.replay(self.root / "starts-writer", expected, proof["grants"]["writer"],
                                              causal=True)
        witness = observer.WriterWitness.replay(proof["published"], proof["observed"])

        def reconcile(snapshots, roster=roster, **evidence):
            return observer.reconcile(receipts, expected, roster, snapshots=snapshots,
                                      **{"ledger": ledger, "witness": witness, **evidence})

        # Chronological ARM maps of the one active ready writer: 1 + restartCount each.
        # Partial coverage is accepted: snapshots bound the closed roster, they are not one.
        for snapshots in ([{main: 1}, {main: 2}, {replacement: 1}], ({main: 1}, {main: 1}, {main: 2}),
                          [{main: 2}], [{replacement: 1}], [{main: 1}]):
            with self.subTest(snapshots=snapshots):
                self.assertEqual(reports["writer"], reconcile(snapshots))
        self.assertEqual(reports["writer"], reconcile([{main: 1}, {main: 2}, {replacement: 1}], witness=live))
        self.assertEqual(reports["writer"], reconcile(None))
        self.assertFalse(reconcile([{main: 2}, {replacement: 1}])["qualified"])
        with patch.object(observer.os, "scandir", side_effect=AssertionError("refused snapshots were scanned")):
            for snapshots in ([], (), {}, {main: 1}, "x", [{}], [None], [[(main, 1)]], [{main: 1}, {}],
                              [{main: 1, replacement: 1}], [{main: 1}, {main: 2, replacement: 1}],
                              [{main: 2}, {main: 1}], [{main: 2}, {replacement: 1}, {main: 1}],
                              [{main: 3}], [{replacement: 2}], [{main: 0}], [{main + "-c": 1}],
                              [{"ha-si-w-test--g2-a": 1}], [{replacement: 1}, {main + "-c": 1}],
                              [{main: True}], [{main: 1}, {main: True}], [{main: 1.0}], [{main: "1"}],
                              [{main: None}]):
                with self.subTest(snapshots=snapshots), self.assertRaises(ValueError):
                    reconcile(snapshots)
            for evidence in (dict(ledger=None), dict(witness=None), dict(ledger=None, witness=None)):
                with self.subTest(evidence=evidence), self.assertRaises(ValueError):
                    reconcile([{main: 1}, {main: 2}], **evidence)
            # The highest snapshot counts never substitute for the independent roster.
            with self.assertRaises(ValueError):
                reconcile([{main: 1}, {main: 2}], roster={main: 2})

    def test_termination_is_forwarded_and_parent_waits_for_child(self):
        child = """
import signal, sys
def stop(*_):
    print('{"event":"server_shutdown"}', file=sys.stderr)
    raise SystemExit(7)
signal.signal(signal.SIGTERM, stop)
print('{"event":"gateway_started"}', file=sys.stderr)
print("ready", flush=True)
signal.pause()
"""
        parent = ("import observe_process as o,sys; from pathlib import Path; "
                  f"sys.exit(o.observe(Path({str(self.root)!r}), o.binding({self.args!r}, {self.env!r}), "
                  f"[sys.executable, '-c', {child!r}]))")
        with subprocess.Popen([sys.executable, "-B", "-c", parent], cwd=Path(__file__).parent,
                              stdout=subprocess.PIPE) as proc:
            try:
                self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                self.assertEqual(b"ready\n", proc.stdout.readline())
                proc.send_signal(signal.SIGTERM)
                self.assertEqual(7, proc.wait(timeout=5))
            finally:
                if proc.poll() is None:
                    proc.kill()
        self.assertTrue(self.rows()[-1]["shutdown"])

    # Opt-in synthetic hold of the outgoing writer's parent (ITEM-010 slice).
    def writer_env(self):
        return dict(self.env, CONTAINER_APP_NAME="ha-si-w-test", CONTAINER_APP_REVISION="ha-si-w-test--g1",
                    CONTAINER_APP_REPLICA_NAME="ha-si-w-test--g1-a-b", VLITE_HA_PROJECTION_ROLE="writer",
                    VLITE_HA_PROJECTION_APP_NAME="ha-si-w-test")

    def gated_writer(self, base):
        receipts, permits = base / "writer", base / "permits"
        receipts.mkdir(parents=True)
        permits.mkdir()
        (base / "writer-challenge").write_bytes(b"c" * 32)
        identity = dict(observer.binding(WRITER_ARGS, self.writer_env()), server_sha256="d" * 64)
        expected = {k: v for k, v in identity.items() if k != "replica"}
        return receipts, permits, identity, observer.LaunchLedger(permits, expected, causal=True)

    def writer_rows(self, receipts):
        paths = list(receipts.glob("*.jsonl"))
        self.assertEqual(1, len(paths))
        return [json.loads(line) for line in paths[0].read_bytes().splitlines()]

    def run_writer(self, program, base, **kwargs):
        receipts, permits, identity, ledger = self.gated_writer(base)
        with patch.object(observer.time, "sleep", side_effect=lambda _: ledger.collect(receipts)):
            code = observer.observe(receipts, identity, [sys.executable, "-c", program], causal=True,
                                    permits=permits, **kwargs)
        return code, self.writer_rows(receipts)

    def writer_parent(self, receipts, permits, identity, program, **kwargs):
        source = ("import observe_process as o,sys; from pathlib import Path; "
                  f"sys.exit(o.observe(Path({str(receipts)!r}), {identity!r}, [sys.executable, '-c', {program!r}], "
                  f"causal=True, permits=Path({str(permits)!r}), hold=True))")
        return subprocess.Popen([sys.executable, "-B", "-c", source], cwd=Path(__file__).parent, **kwargs)

    def test_writer_hold_starts_only_after_the_reaped_synchronized_exit_receipt(self):
        events, children, calls, during = [], [], [], []
        real_record, real_fsync, real_popen = observer.record, os.fsync, subprocess.Popen
        original = signal.getsignal(signal.SIGTERM)
        receipts = self.root / "w" / "writer"

        def record(stream, kind, **fields):
            events.append(kind)
            return real_record(stream, kind, **fields)

        def fsync(fd):
            events.append("fsync")
            return real_fsync(fd)

        def spawn(*args, **kwargs):
            children.append(real_popen(*args, **kwargs))
            return children[-1]

        def hold(stopped):
            calls.append(stopped())
            self.assertEqual(["exited", "fsync"], events[-2:])
            self.assertEqual(1, children[0].returncode)
            self.assertTrue(children[0].stderr.closed)
            self.assertIsNot(original, signal.getsignal(signal.SIGTERM))
            during.extend(self.writer_rows(receipts))

        with patch.object(observer, "record", record), patch.object(observer.os, "fsync", fsync), \
                patch.object(subprocess, "Popen", spawn), patch.object(observer, "hold_after_exit", hold):
            code, rows = self.run_writer(child(START, STOP), self.root / "w", hold=True)
        self.assertEqual((1, [False]), (code, calls))
        self.assertEqual(rows, during)
        self.assertEqual(["registered", "launched", "exited"], [row["kind"] for row in rows])
        self.assertEqual(dict(returncode=1, started=1, shutdown=1, unparsed=0, challenge="c" * 32),
                         {k: rows[-1][k] for k in ("returncode", "started", "shutdown", "unparsed", "challenge")})
        self.assertEqual(7, len(rows[-1]))
        self.assertIs(original, signal.getsignal(signal.SIGTERM))

    def test_writer_hold_is_skipped_unless_one_clean_lifecycle_ends_with_code_one(self):
        stop_during_run = """
import os, signal, sys
def stop(*_):
    print('{"event":"server_shutdown"}', file=sys.stderr, flush=True)
    raise SystemExit(1)
signal.signal(signal.SIGTERM, stop)
signal.alarm(10)
print('{"event":"server_start"}', file=sys.stderr, flush=True)
os.kill(os.getppid(), signal.SIGTERM)
signal.pause()
"""
        hold = dict(hold=True)
        cases = (("exit 0", child(START, STOP, end="raise SystemExit(0)"), hold, 0),
                 ("exit 2", child(START, STOP, end="raise SystemExit(2)"), hold, 2),
                 ("killed", child(START, STOP, end="os.kill(os.getpid(), signal.SIGKILL)"), hold, 128 + 9),
                 ("failed start", child(), hold, 1),
                 ("shutdown only", child(STOP), hold, 1),
                 ("start only", child(START), hold, 1),
                 ("two starts", child(START, START, STOP), hold, 1),
                 ("two shutdowns", child(START, STOP, STOP), hold, 1),
                 ("unparsed line", child(START, "unparsed\n", STOP), hold, 1),
                 ("unterminated final line", child(START, STOP, "{}"), hold, 1),
                 ("default mode", child(START, STOP), {}, 1),
                 ("operator stop during the run", stop_during_run, hold, 1))
        for index, (label, program, kwargs, expected) in enumerate(cases):
            with self.subTest(label), patch.object(observer, "hold_after_exit") as held:
                code, rows = self.run_writer(program, self.root / f"case-{index}", **kwargs)
                self.assertEqual(expected, code)
                self.assertEqual(["registered", "launched", "exited"], [row["kind"] for row in rows])
                held.assert_not_called()
                if label == "operator stop during the run":
                    # Otherwise a qualifying lifecycle: only the operator stop skips the hold.
                    self.assertEqual((1, 1, 1, 0), tuple(rows[-1][k] for k in ("returncode", "started", "shutdown",
                                                                               "unparsed")))
        # A stop after the reap but before the hold is also honoured.
        real_record = observer.record

        def record(stream, kind, **fields):
            line = real_record(stream, kind, **fields)
            if kind == "exited":
                os.kill(os.getpid(), signal.SIGTERM)
            return line

        with patch.object(observer, "record", record), patch.object(observer, "hold_after_exit") as held:
            code, rows = self.run_writer(child(START, STOP), self.root / "late", hold=True)
        self.assertEqual((1, 1, 1, 0), tuple(rows[-1][k] for k in ("returncode", "started", "shutdown", "unparsed")))
        self.assertEqual(1, code)
        held.assert_not_called()

    def test_only_the_gated_causal_writer_may_request_a_hold(self):
        receipts, permits, identity, _ = self.gated_writer(self.root)
        gateway = dict(observer.binding(self.args, self.env), server_sha256="c" * 64)
        with patch.object(subprocess, "Popen") as spawn:
            for who, kwargs in ((identity, dict(hold=True)), (identity, dict(hold=True, causal=True)),
                                (identity, dict(hold=True, permits=permits)),
                                (gateway, dict(hold=True, permits=permits)),
                                (gateway, dict(hold=True, causal=True, permits=permits))):
                with self.subTest(role=who["role"], kwargs=sorted(kwargs)), self.assertRaises(ValueError):
                    observer.observe(receipts, who, ["unused"], **kwargs)
        spawn.assert_not_called()
        self.assertEqual([], list(receipts.iterdir()) + list(permits.iterdir()))

    def test_hold_waits_in_bounded_boottime_slices_with_both_stop_signals_blocked(self):
        self.assertEqual(55, observer.HOLD_SECONDS)
        stops = {signal.SIGINT, signal.SIGTERM}
        before = signal.pthread_sigmask(signal.SIG_BLOCK, [])
        self.assertFalse(stops & before)
        waits, masks = [], []

        def wait(sigset, timeout):
            waits.append((set(sigset), timeout))
            masks.append(stops <= signal.pthread_sigmask(signal.SIG_BLOCK, []))

        with patch.object(observer.time, "clock_gettime", side_effect=[100.0, 100.0, 154.6, 155.0]) as clock, \
                patch.object(observer.signal, "sigtimedwait", side_effect=wait):
            self.assertIsNone(observer.hold_after_exit(lambda: False))
        self.assertEqual([call(time.CLOCK_BOOTTIME)] * 4, clock.call_args_list)
        self.assertEqual([(stops, 1.0), (stops, ANY)], waits)
        self.assertAlmostEqual(.4, waits[1][1])
        self.assertEqual([True, True], masks)
        self.assertEqual(before, signal.pthread_sigmask(signal.SIG_BLOCK, []))

        # A stop already seen, or a stop signal taken by the wait, ends the hold.
        with patch.object(observer.time, "clock_gettime", return_value=100.0), \
                patch.object(observer.signal, "sigtimedwait", side_effect=AssertionError("waited after a stop")):
            observer.hold_after_exit(lambda: True)
        with patch.object(observer.time, "clock_gettime", return_value=100.0), \
                patch.object(observer.signal, "sigtimedwait", return_value=Mock(si_signo=signal.SIGTERM)) as taken:
            observer.hold_after_exit(lambda: False)
        self.assertEqual(1, taken.call_count)
        with patch.object(observer.time, "clock_gettime", return_value=100.0), \
                patch.object(observer.signal, "sigtimedwait", side_effect=OSError), self.assertRaises(OSError):
            observer.hold_after_exit(lambda: False)
        self.assertEqual(before, signal.pthread_sigmask(signal.SIG_BLOCK, []))

    def test_stop_signal_arriving_as_the_hold_blocks_signals_skips_the_wait(self):
        stops = []
        previous = signal.signal(signal.SIGTERM, lambda *_: stops.append(1))
        self.addCleanup(signal.signal, signal.SIGTERM, previous)
        real = signal.pthread_sigmask
        before = real(signal.SIG_BLOCK, [])

        def mask(how, sigset):
            if how == signal.SIG_BLOCK and not stops:
                os.kill(os.getpid(), signal.SIGTERM)
            return real(how, sigset)

        with patch.object(observer.signal, "pthread_sigmask", side_effect=mask), \
                patch.object(observer.signal, "sigtimedwait", side_effect=AssertionError("waited after a stop")):
            observer.hold_after_exit(lambda: bool(stops))
        self.assertEqual([1], stops)
        self.assertEqual(before, real(signal.SIG_BLOCK, []))

    def test_qualifying_writer_exit_holds_for_the_bounded_delay_and_preserves_status(self):
        originals = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)}
        before = signal.pthread_sigmask(signal.SIG_BLOCK, [])
        with patch.object(observer, "HOLD_SECONDS", .2):
            code, rows = self.run_writer(child(START, STOP), self.root / "w", hold=True)
            returned = time.monotonic_ns()
        self.assertEqual(1, code)
        self.assertGreaterEqual(returned - rows[-1]["after"]["monotonic_ns"], 200_000_000)
        self.assertEqual(["registered", "launched", "exited"], [row["kind"] for row in rows])
        self.assertEqual(originals, {s: signal.getsignal(s) for s in originals})
        self.assertEqual(before, signal.pthread_sigmask(signal.SIG_BLOCK, []))

    def test_stop_signal_ends_the_real_hold_without_deferring_the_incoming_launch(self):
        receipts, permits, identity, ledger = self.gated_writer(self.root)
        replica = identity["replica"]

        def collect_until(done):
            deadline = time.monotonic() + 5
            while not done():
                self.assertLess(time.monotonic(), deadline)
                ledger.collect(receipts)
                time.sleep(.01)

        with self.writer_parent(receipts, permits, identity, child(START, STOP)) as outgoing:
            try:
                collect_until(lambda: any(p.read_bytes().count(b"\n") == 3 for p in receipts.iterdir()))
                time.sleep(.5)
                self.assertIsNone(outgoing.poll())
                incoming = self.writer_parent(receipts, permits, dict(identity, replica=replica + "-next"),
                                              child(START, STOP, end="raise SystemExit(0)"))
                with incoming:
                    try:
                        collect_until(lambda: incoming.poll() is not None)
                        self.assertEqual(0, incoming.returncode)
                    finally:
                        if incoming.poll() is None:
                            incoming.kill()
                self.assertIsNone(outgoing.poll())
                outgoing.send_signal(signal.SIGTERM)
                self.assertEqual(1, outgoing.wait(timeout=5))
            finally:
                if outgoing.poll() is None:
                    outgoing.kill()
        self.assertEqual({replica: 1, replica + "-next": 1}, ledger.close())

    def test_operator_stop_before_the_writer_exits_never_holds(self):
        receipts, permits, identity, ledger = self.gated_writer(self.root)
        program = """
import signal, sys
def stop(*_):
    print('{"event":"server_shutdown"}', file=sys.stderr, flush=True)
    raise SystemExit(1)
signal.signal(signal.SIGTERM, stop)
signal.signal(signal.SIGINT, stop)
signal.alarm(10)
print('{"event":"server_start"}', file=sys.stderr, flush=True)
print("ready", flush=True)
signal.pause()
"""
        with self.writer_parent(receipts, permits, identity, program, stdout=subprocess.PIPE) as proc:
            try:
                deadline = time.monotonic() + 5
                while not ledger.starts:
                    self.assertLess(time.monotonic(), deadline)
                    ledger.collect(receipts)
                    time.sleep(.01)
                self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                self.assertEqual(b"ready\n", proc.stdout.readline())
                proc.send_signal(signal.SIGINT)
                self.assertEqual(1, proc.wait(timeout=5))
            finally:
                if proc.poll() is None:
                    proc.kill()
        rows = self.writer_rows(receipts)
        self.assertEqual((1, 1, 1, 0), tuple(rows[-1][k] for k in ("returncode", "started", "shutdown", "unparsed")))

    def test_main_accepts_the_hold_flag_only_after_the_gated_causal_writer_flags(self):
        cutover = self.root / "measurement" / "cutover"
        (cutover / "writer").mkdir(parents=True)
        binary = self.root / "usr" / "local" / "bin" / "vlite-server"
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"synthetic")
        gated, hold = ["--require-launch-ledger", "--causal-writer"], "--hold-after-writer-exit"

        def run(argv):
            err = io.StringIO()
            with patch.object(observer, "Path", lambda p: self.root / p.lstrip("/")), \
                    patch.object(Path, "is_mount", return_value=True), \
                    patch.object(observer.os, "geteuid", return_value=10001), \
                    patch.dict(observer.os.environ, self.writer_env()), \
                    patch.object(observer, "permit_directory", return_value="permits"), \
                    patch.object(observer, "observe", return_value=0) as observe, \
                    patch.object(sys, "argv", ["observe_process.py", *argv]), patch.object(sys, "stderr", err):
                return observer.main(), observe, err.getvalue()

        for argv, held in (([*gated, hold, *WRITER_ARGS], True), ([*gated, *WRITER_ARGS], False)):
            code, observe, err = run(argv)
            self.assertEqual((0, ""), (code, err))
            observe.assert_called_once_with(cutover / "writer", ANY, [str(binary), *WRITER_ARGS],
                                            causal=True, permits="permits", hold=held)
            self.assertEqual("writer", observe.call_args.args[1]["role"])
        for argv in ([hold, *WRITER_ARGS], [hold, *gated, *WRITER_ARGS], ["--require-launch-ledger", hold, *WRITER_ARGS],
                     ["--require-launch-ledger", hold, "--causal-writer", *WRITER_ARGS], ["--causal-writer", hold, *WRITER_ARGS],
                     [*gated, hold, hold, *WRITER_ARGS], [*gated, *WRITER_ARGS, hold]):
            with self.subTest(argv=argv):
                code, observe, err = run(argv)
                self.assertEqual((1, "cutover_process_observation_failed\n"), (code, err))
                observe.assert_not_called()

    def test_main_forwards_the_gateway_config_pin_only_in_the_exact_ledger_gated_strict_command(self):
        cutover = self.root / "measurement" / "cutover"
        for role in ("gateway", "writer"):
            (cutover / role).mkdir(parents=True)
        binary = self.root / "usr" / "local" / "bin" / "vlite-server"
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"synthetic")
        ledger, pin = "--require-launch-ledger", "--require-gateway-config-pin"
        pinned = [*self.args, pin]

        def run(argv, env):
            err = io.StringIO()
            with patch.object(observer, "Path", lambda p: self.root / p.lstrip("/")), \
                    patch.object(Path, "is_mount", return_value=True), \
                    patch.object(observer.os, "geteuid", return_value=10001), \
                    patch.dict(observer.os.environ, env), \
                    patch.object(observer, "permit_directory", return_value="permits") as permits, \
                    patch.object(observer, "observe", return_value=0) as observe, \
                    patch.object(sys, "argv", ["observe_process.py", *argv]), patch.object(sys, "stderr", err):
                return observer.main(), observe, permits, err.getvalue()

        # The pinned form is forwarded unchanged behind the launch ledger; the
        # legacy unpinned strict gateway keeps its gated and ungated forms.
        for argv, command, gated in (([ledger, *pinned], pinned, True), ([ledger, *self.args], self.args, True),
                                     (self.args, self.args, False)):
            with self.subTest(argv=argv):
                code, observe, _, err = run(argv, self.env)
                self.assertEqual((0, ""), (code, err))
                observe.assert_called_once_with(cutover / "gateway", ANY, [str(binary), *command], causal=False,
                                                permits="permits" if gated else None, hold=False)
                self.assertEqual("gateway", observe.call_args.args[1]["role"])
        # Refused before any permit lookup or observation: without the ledger,
        # with writer-only wrapper flags, out of order, repeated, or on a writer.
        for argv, env in (
                (pinned, self.env), (["--causal-writer", *pinned], self.env),
                ([ledger, "--causal-writer", *pinned], self.env),
                ([ledger, "--causal-writer", "--hold-after-writer-exit", *pinned], self.env),
                ([pin, ledger, *self.args], self.env), ([ledger, pin, *self.args], self.env),
                ([ledger, ledger, *pinned], self.env), ([ledger, *pinned, pin], self.env),
                ([ledger, *self.args[:-1], pin], self.env), ([ledger, *pinned, ledger], self.env),
                ([ledger, "--causal-writer", *WRITER_ARGS, pin], self.writer_env()),
                ([ledger, *pinned], self.writer_env())):
            with self.subTest(argv=argv, role=env["VLITE_HA_PROJECTION_ROLE"]):
                code, observe, permits, err = run(argv, env)
                self.assertEqual((1, "cutover_process_observation_failed\n"), (code, err))
                permits.assert_not_called()
                observe.assert_not_called()


if __name__ == "__main__":
    unittest.main()
