"""Linux-only, local subprocess tests for the synthetic maintenance observer."""

import io
import json
from pathlib import Path
import select
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

import observe_process as observer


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
        witness = observer.WriterWitness(self.root)
        witness.publish()
        identity = dict(deployment="ha-si-test", app="ha-si-w-test", role="writer", generation=1,
                        revision="ha-si-w-test--g1", server_sha256="d" * 64)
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
                  f"[sys.executable, '-c', {child!r}], causal=True))")
        with subprocess.Popen([sys.executable, "-B", "-c", parent], cwd=Path(__file__).parent,
                              stdout=subprocess.PIPE) as proc:
            try:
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
        with self.assertRaises(ValueError):
            observer.reconcile(writer, identity, {replica: 1}, witness=witness)
        witness.collect()
        result = observer.reconcile(writer, identity, {replica: 1}, witness=witness)["processes"][0]
        self.assertLess(result["launch_upper_ns"], result["post_wait_lower_ns"])
        self.assertLessEqual(result["launch_lower_ns"], result["before_launch"]["monotonic_ns"])
        self.assertLessEqual(result["exit"]["after"]["monotonic_ns"], result["exit_upper_ns"])
        receipt = writer / (result["launch"] + ".jsonl")
        receipt.write_bytes(receipt.read_bytes()[:-1])
        with self.assertRaises(ValueError):
            witness.collect()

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


if __name__ == "__main__":
    unittest.main()
