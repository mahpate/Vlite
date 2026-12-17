"""Offline tests for local-topology.py's strict and planned cutover modes.

Run (WSL/Linux or Windows, stdlib only): python3 -B local-topology.test.py
No vlite-server, Docker, Azurite or pwsh is started. The evaluator is fed
synthetic reads, the sampler a fake fetch, and the cycle wrapper reads through
an in-process fake gateway on loopback.
"""

import argparse
import contextlib
import http.server
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock


sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("local_topology", HERE / "local-topology.py")
fixture = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fixture)

TOKEN = "fixture-token-never-in-evidence-" + "7" * 32
LINEAGE = "00c0ffee12345678"
BODY = json.dumps({"id": "1", "vector": [1.0, 0.0]}).encode()
BAD_GATEWAY = json.dumps({"error": {"code": "backend_unavailable", "message": "writer down"}}).encode()
EXIT, LAUNCH = 2.0, 6.5
# initial writer, old writer exit, one refused restart while frozen, successor launch
MARKS = [("launch", -100.0), ("exit", EXIT), ("launch", 4.0), ("exit", 4.5), ("launch", LAUNCH)]
WALL_ORIGIN = 1_700_000_000.0


def headers(epoch, sequence, lineage=LINEAGE):
    return {"X-Vlite-Applied-Sequence": str(sequence), "X-Vlite-Epoch": str(epoch), "X-Vlite-Lineage": lineage,
            "X-Vlite-Applied-Age-Ms": "12"}


def read(t, status=200, hdrs=None, body=BODY, dt=0.05, transport=None):
    sample = fixture.cutover_read(status, body, {} if hdrs is None else hdrs, LINEAGE)
    sample.update(t0=t, t1=t + dt, wall_start=WALL_ORIGIN + t, transport=transport)
    return sample


def timeline(override=None):
    """Reads every 0.2 s for 12 s: predecessor (1, 20) until 8 s, then successor (2, 30)."""
    samples = []
    for i in range(61):
        t = round(i * 0.2, 3)
        if override and t in override:
            if override[t] is not None:
                samples.append(override[t](t))
            continue
        samples.append(read(t, hdrs=headers(1, 20) if t < 8 else headers(2, 30)))
    return samples


def evaluate(samples=None, **change):
    kwargs = dict(origin=0.0, cycle_start=0.1, observed_end=12.1, wall_end=WALL_ORIGIN + 12.1,
                  floor=(1, 18), predecessor=1, successor=2, candidate=30, writer_marks=MARKS,
                  fallbacks=(3, 3), thread_error=None, thread_alive=True, thread_stopped=True)
    kwargs.update(change)
    return fixture.evaluate_cutover(timeline() if samples is None else samples, **kwargs)


def failures(evidence):
    return " | ".join(evidence["failures"])


class EvaluateCutover(unittest.TestCase):
    def test_clean_cutover_passes_with_bounded_evidence(self):
        evidence = evaluate()
        self.assertTrue(evidence["passed"], failures(evidence))
        self.assertEqual([], evidence["failures"])
        self.assertEqual(61, evidence["samples"])
        self.assertEqual(61, evidence["valid_samples"])
        self.assertEqual(22, evidence["gap_valid_samples"])
        self.assertEqual(1, evidence["interim_writer_launches"])
        self.assertEqual(EXIT, evidence["old_writer_exit_s"])
        self.assertEqual(LAUNCH, evidence["successor_launch_s"])
        self.assertEqual(0.2, evidence["max_wall_start_interval_s"])
        self.assertEqual(0, evidence["wall_clock_backwards_intervals"])
        self.assertEqual({"1", "2"}, set(evidence["positions"]))
        self.assertEqual(0, evidence["writer_served_200"])
        self.assertEqual(2, len(evidence["segments"]))
        json.dumps(evidence)

    def test_one_502_fails(self):
        evidence = evaluate(timeline({3.0: lambda t: read(t, 502, {}, BAD_GATEWAY)}))
        self.assertFalse(evidence["passed"])
        self.assertIn("502 backend_unavailable", failures(evidence))
        self.assertEqual({"200": 60, "502": 1}, evidence["status_counts"])

    def test_writer_served_200_fails(self):
        evidence = evaluate(timeline({3.0: lambda t: read(t, 200, {"X-Vlite-Epoch": "2"})}))
        self.assertFalse(evidence["passed"])
        self.assertIn("without reader headers", failures(evidence))
        self.assertEqual(1, evidence["writer_served_200"])

    def test_every_read_requires_a_bounded_confirmation_age(self):
        for age in (None, "", "-1", "1.5", "10001", "0", "10000"):
            with self.subTest(age=age):
                hdrs = headers(1, 20)
                if age is None:
                    del hdrs["X-Vlite-Applied-Age-Ms"]
                else:
                    hdrs["X-Vlite-Applied-Age-Ms"] = age
                evidence = evaluate(timeline({3.0: lambda t: read(t, hdrs=hdrs)}))
                if age in ("0", "10000"):
                    self.assertTrue(evidence["passed"], failures(evidence))
                    self.assertEqual(max(12, int(age)), evidence["max_applied_age_ms"])
                else:
                    self.assertFalse(evidence["passed"])
                    self.assertIn("confirmation age", failures(evidence))
                    self.assertEqual(60, evidence["valid_samples"])
                    self.assertEqual(21, evidence["gap_valid_samples"])

    def test_transport_error_fails(self):
        evidence = evaluate(timeline({3.0: lambda t: read(t, None, {}, b"", transport="TimeoutError")}))
        self.assertFalse(evidence["passed"])
        self.assertIn("transport TimeoutError", failures(evidence))

    def test_sequence_regression_fails(self):
        evidence = evaluate(timeline({5.0: lambda t: read(t, hdrs=headers(1, 19))}))
        self.assertFalse(evidence["passed"])
        self.assertIn("regress", failures(evidence))

    def test_epoch_regression_after_rollover_fails(self):
        evidence = evaluate(timeline({9.0: lambda t: read(t, hdrs=headers(1, 30))}))
        self.assertFalse(evidence["passed"])
        self.assertIn("regress", failures(evidence))

    def test_position_below_prior_reader_high_water_fails(self):
        for floor in ((1, 21), (2, 18)):
            evidence = evaluate(floor=floor)
            self.assertFalse(evidence["passed"], floor)
            self.assertIn("below prior reader round high-water", failures(evidence))

    def test_epoch_outside_predecessor_and_successor_fails(self):
        evidence = evaluate(timeline({11.0: lambda t: read(t, hdrs=headers(3, 30))}))
        self.assertFalse(evidence["passed"])
        self.assertIn("epoch outside", failures(evidence))

    def test_wrong_lineage_vector_or_sequence_fails(self):
        cases = {"lineage": read(3.0, hdrs=headers(1, 20, lineage="ffffffffffffffff")),
                 "vector": read(3.0, hdrs=headers(1, 20), body=json.dumps({"vector": [0.0, 1.0]}).encode()),
                 "non-positive": read(3.0, hdrs=headers(1, 0))}
        for word, sample in cases.items():
            evidence = evaluate(timeline({3.0: lambda t, s=sample: s}))
            self.assertFalse(evidence["passed"], word)
            self.assertIn(word, failures(evidence))

    def test_successor_must_converge_to_journal_candidate(self):
        evidence = evaluate(candidate=31)
        self.assertFalse(evidence["passed"])
        self.assertIn("converge", failures(evidence))
        evidence = evaluate(timeline({t: None for t in (8.0, 8.2, 8.4) + tuple(round(8.6 + i * 0.2, 3) for i in range(18))}))
        self.assertFalse(evidence["passed"])
        self.assertIn("converge", failures(evidence))

    def test_first_successor_completion_cannot_be_after_stop(self):
        samples = [read(i / 5, hdrs=headers(1, 20)) for i in range(60)]
        samples.append(read(12, dt=0.2, hdrs=headers(2, 30)))
        self.assertIn("converge", failures(evaluate(samples)))
        self.assertTrue(evaluate(samples, observed_end=12.2, wall_end=WALL_ORIGIN + 12.2)["passed"])

    def test_a_complete_read_must_precede_freeze(self):
        evidence = evaluate(cycle_start=0.05)
        self.assertFalse(evidence["passed"])
        self.assertIn("before freeze", failures(evidence))
        self.assertIn("before freeze", failures(evaluate(cycle_start=None)))

    def test_gap_read_must_be_strictly_between_writer_exit_and_successor_launch(self):
        # Short gap 2.0..2.4 with regular 0.2 s starts: the read starting at the
        # exit mark and the read ending at the launch mark are both outside it.
        marks = [("launch", -100.0), ("exit", 2.0), ("launch", 2.4)]
        touching = timeline({2.2: lambda t: read(t, hdrs=headers(1, 20), dt=0.2)})
        evidence = evaluate(touching, writer_marks=marks)
        self.assertFalse(evidence["passed"])
        self.assertEqual(1, evidence["failure_count"], failures(evidence))
        self.assertIn("between old writer exit and successor launch", failures(evidence))
        self.assertEqual(0, evidence["gap_samples"])
        evidence = evaluate(touching, writer_marks=[("launch", -100.0), ("exit", 1.999), ("launch", 2.4)])
        self.assertTrue(evidence["passed"], failures(evidence))  # the 2.0 read now starts after the exit
        self.assertEqual(1, evidence["gap_valid_samples"])
        evidence = evaluate(timeline({2.2: lambda t: read(t, hdrs=headers(1, 20), dt=0.19)}), writer_marks=marks)
        self.assertTrue(evidence["passed"], failures(evidence))  # ends before the launch
        self.assertEqual(1, evidence["gap_valid_samples"])

    def test_blocked_read_fails_even_when_the_next_read_starts_at_once(self):
        # One read blocks 4 s; the next starts the moment it returns (end-to-start 0).
        blocked = {3.0: lambda t: read(t, hdrs=headers(1, 20), dt=4.0)}
        blocked.update({round(3.2 + i * 0.2, 3): None for i in range(19)})
        evidence = evaluate(timeline(blocked))
        self.assertFalse(evidence["passed"])
        self.assertEqual(2, evidence["failure_count"], failures(evidence))
        self.assertIn("read start interval", failures(evidence))
        self.assertEqual(4.0, evidence["max_start_interval_s"])
        self.assertEqual(4.0, evidence["max_wall_start_interval_s"])

    def test_final_interval_runs_to_observation_end(self):
        evidence = evaluate(observed_end=13.5)  # last start 12.0: a 1.5 s unobserved tail
        self.assertFalse(evidence["passed"])
        self.assertEqual(1, evidence["failure_count"], failures(evidence))
        self.assertIn("read start interval", failures(evidence))
        self.assertEqual(1.5, evidence["max_start_interval_s"])
        self.assertEqual(13.5, evidence["observed_end_s"])
        self.assertIn("observation end", failures(evaluate(observed_end=None)))
        self.assertTrue(evaluate(observed_end=12.9)["passed"])

    def test_wall_gap_fails_with_regular_monotonic_starts(self):
        samples = timeline()
        for sample in samples[20:]:
            sample["wall_start"] += 300
        evidence = evaluate(samples, wall_end=WALL_ORIGIN + 312.1)
        self.assertFalse(evidence["passed"])
        self.assertEqual(1, evidence["failure_count"], failures(evidence))
        self.assertIn("wall-clock read start interval", failures(evidence))
        self.assertEqual(0.2, evidence["max_start_interval_s"])
        self.assertEqual(300.2, evidence["max_wall_start_interval_s"])

    def test_wall_gap_at_observation_end_fails(self):
        evidence = evaluate(wall_end=WALL_ORIGIN + 312.1)
        self.assertFalse(evidence["passed"])
        self.assertIn("wall-clock read start interval", failures(evidence))
        self.assertEqual(0.2, evidence["max_start_interval_s"])
        self.assertEqual(300.1, evidence["max_wall_start_interval_s"])

    def test_backwards_wall_clock_fails_between_starts_and_at_end(self):
        samples = timeline()
        samples[20]["wall_start"] -= 0.5
        for evidence in (evaluate(samples), evaluate(wall_end=WALL_ORIGIN + 11.9)):
            self.assertFalse(evidence["passed"])
            self.assertEqual(1, evidence["failure_count"], failures(evidence))
            self.assertIn("wall clock moved backwards", failures(evidence))
            self.assertEqual(1, evidence["wall_clock_backwards_intervals"])

    def test_missing_wall_clock_stamp_fails(self):
        samples = timeline()
        del samples[20]["wall_start"]
        for evidence in (evaluate(samples), evaluate(wall_end=None)):
            self.assertFalse(evidence["passed"])
            self.assertIn("wall-clock coverage timestamps missing", failures(evidence))

    def test_sampler_must_be_alive_when_stop_is_requested(self):
        evidence = evaluate(thread_alive=False)
        self.assertFalse(evidence["passed"])
        self.assertIn("exited before stop was requested", failures(evidence))
        self.assertIs(False, evidence["sampler"]["alive_at_stop"])

    def test_early_successor_read_below_candidate_fails_even_if_it_later_converges(self):
        evidence = evaluate(timeline({8.0: lambda t: read(t, hdrs=headers(2, 25))}))
        self.assertFalse(evidence["passed"])
        self.assertEqual(1, evidence["failure_count"], failures(evidence))
        self.assertIn("below journal candidate", failures(evidence))
        self.assertEqual(1, evidence["below_candidate"])

    def test_writer_marks_must_show_exit_then_running_successor(self):
        self.assertIn("successor writer launch", failures(evaluate(writer_marks=MARKS + [("exit", 9.0)])))
        self.assertIn("old writer exit", failures(evaluate(writer_marks=[("launch", -100.0)])))

    def test_gateway_fallback_delta_fails(self):
        evidence = evaluate(fallbacks=(3, 4))
        self.assertFalse(evidence["passed"])
        self.assertIn("fallback", failures(evidence))

    def test_overlapping_previous_epoch_response_cannot_hide_a_regression(self):
        samples = timeline({7.8: lambda t: read(t, hdrs=headers(1, 20), dt=0.5)})
        evidence = evaluate(samples)
        self.assertFalse(evidence["passed"])
        self.assertIn("completion order", failures(evidence))
        self.assertEqual(1, evidence["completion_regressions"])
        slow = evaluate(timeline({7.0: lambda t: read(t, hdrs=headers(1, 20), dt=1.02)}))
        self.assertTrue(slow["passed"], failures(slow))
        self.assertEqual(1.02, slow["longest_read_s"])
        self.assertEqual(8.02, slow["segments"][0]["to_s"])

    def test_missing_or_invalid_fallback_counts_are_not_zero_delta(self):
        for counts in (None, (0,), (0, 0, 0), (None, None), (0, None), (-1, -1), (False, 0), ("0", "0")):
            with self.subTest(counts=counts):
                evidence = evaluate(fallbacks=counts)
                self.assertFalse(evidence["passed"])
                self.assertIn("fallback counters", failures(evidence))
                self.assertIn(None, evidence["gateway_reader_fallbacks"].values())

    def test_thread_failure_or_incomplete_sampling_fails(self):
        self.assertIn("sampler thread", failures(evaluate(thread_error="RuntimeError: boom")))
        self.assertIn("sampler thread", failures(evaluate(thread_stopped=False)))
        self.assertIn("no samples", failures(evaluate([])))
        self.assertFalse(evaluate([])["passed"])
        paused = evaluate(timeline({round(9.0 + i * 0.2, 3): None for i in range(8)}))
        self.assertIn("read start interval", failures(paused))

    def test_unknown_cycle_outcome_or_floor_fails(self):
        self.assertIn("successor", failures(evaluate(successor=None, candidate=None)))
        self.assertIn("high-water", failures(evaluate(floor=None)))

    def test_evidence_stays_bounded(self):
        samples = [read(i * 0.2, *((502, {}, BAD_GATEWAY) if i % 2 else (200, headers(1, 20)))) for i in range(600)]
        evidence = evaluate(samples)
        self.assertFalse(evidence["passed"])
        self.assertLessEqual(len(evidence["segments"]), fixture.CUTOVER_SEGMENTS + 1)
        self.assertLessEqual(len(evidence["failures"]), 20)
        self.assertLess(len(json.dumps(evidence)), 20000)


class PlannedEvidence(unittest.TestCase):
    def proof(self, marks, samples=None):
        if samples is None:
            samples = [read(i / 5, hdrs=headers(1 if i < 120 else 2, 30)) for i in range(131)]
        return evaluate(samples, planned_cut=True, writer_marks=marks, observed_end=26.1, wall_end=WALL_ORIGIN + 26.1)

    def test_qualifies_only_complete_reader_samples_past_unchanged_bound(self):
        marks = [("exit", 2.0), ("launch", 22.0)]
        proof = self.proof(marks)
        self.assertTrue(proof["passed"], failures(proof))
        self.assertEqual(20.0, proof["writer_hold_s"])
        self.assertEqual(20.0, proof["successor_launch_gap_s"])
        self.assertEqual(49, proof["past_bound_valid_samples"])
        self.assertNotIn("writer_hold_s", evaluate())

    def test_a_short_refused_restart_cannot_count_toward_hold(self):
        proof = self.proof([("exit", 2.0), ("launch", 5.0), ("exit", 5.1), ("launch", 23.0)])
        self.assertFalse(proof["passed"])
        self.assertEqual(21.0, proof["successor_launch_gap_s"])
        self.assertIn("hold must be at least 20s", failures(proof))
        self.assertIn("past the 10000ms reader bound", failures(proof))

    def test_straddling_bound_or_launch_is_not_coverage(self):
        samples = [read(t, hdrs=headers(1, 20), dt=dt) for t, dt in ((11.9, 0.2), (12, 0.2), (21.9, 0.1))]
        proof = self.proof([("exit", 2.0), ("launch", 22.0)], samples)
        self.assertEqual(0, proof["past_bound_valid_samples"])
        self.assertIn("past the 10000ms reader bound", failures(proof))


class Sampler(unittest.TestCase):
    def test_another_lane_samples_while_one_get_is_still_in_flight(self):
        release, second = threading.Event(), threading.Event()
        calls = []
        lock = threading.Lock()

        def fetch(lane):
            with lock:
                calls.append(lane)
                first = len(calls) == 1
            if first:
                release.wait(5)
                return 502, BAD_GATEWAY, {}, None
            second.set()
            return 200, BODY, headers(1, 20), None

        sampler = fixture.CutoverSampler(lambda: fetch(0), LINEAGE, interval=0.05,
                                         extra_fetches=(lambda: fetch(1),))
        sampler.start()
        try:
            self.assertTrue(second.wait(3))
            end, _, alive = sampler.end_observation()
            self.assertTrue(alive)
            self.assertFalse(sampler.stop(timeout=0.01))
        finally:
            release.set()
            self.assertTrue(sampler.stop())
        self.assertIsNone(sampler.error)
        self.assertNotEqual(calls[0], calls[1])
        self.assertEqual(len(calls), len(sampler.samples))
        first, second = sampler.samples[:2]
        self.assertLess(first["t0"], second["t0"])
        self.assertLess(second["t1"], first["t1"])
        self.assertLessEqual(second["t0"], end)
        self.assertEqual(502, first["status"])
        self.assertEqual(200, second["status"])

    def test_saturated_lanes_fail_without_queueing_extra_gets(self):
        release, both = threading.Event(), threading.Barrier(3)

        def fetch():
            both.wait(timeout=3)
            release.wait(5)
            return 200, BODY, headers(1, 20), None

        sampler = fixture.CutoverSampler(fetch, LINEAGE, interval=0.02, extra_fetches=(fetch,))
        sampler.start()
        try:
            both.wait(timeout=3)
            time.sleep(0.06)
            sampler.end_observation()
        finally:
            release.set()
            self.assertTrue(sampler.stop())
        self.assertEqual(2, len(sampler.samples))
        self.assertIn("saturated", sampler.error)

    def test_one_sample_per_fetch_without_retry(self):
        answers = [(502, BAD_GATEWAY, {}, None)] + [(200, BODY, headers(1, 20), None)] * 100
        calls = []

        def fetch():
            calls.append(time.monotonic())
            return answers[min(len(calls) - 1, len(answers) - 1)]

        sampler = fixture.CutoverSampler(fetch, LINEAGE, interval=0.02)
        self.assertIs(time.monotonic, sampler.clock)
        sampler.start()
        time.sleep(0.25)
        self.assertTrue(sampler.stop())
        self.assertEqual(len(calls), len(sampler.samples))
        self.assertGreaterEqual(len(calls), 3)
        self.assertEqual(502, sampler.samples[0]["status"])
        self.assertEqual(200, sampler.samples[1]["status"])
        for before, after in zip(calls, calls[1:]):
            self.assertGreaterEqual(after - before, 0.015)  # a 502 is not retried early
        for sample in sampler.samples:
            self.assertLessEqual(sample["t0"], sample["t1"])

    def test_exception_is_recorded_without_token(self):
        def fetch():
            raise RuntimeError(f"Authorization: Bearer {TOKEN}")

        sampler = fixture.CutoverSampler(fetch, LINEAGE, secrets=(TOKEN,), interval=0.02)
        sampler.start()
        time.sleep(0.1)
        self.assertTrue(sampler.stop())
        self.assertTrue(sampler.error.startswith("RuntimeError"))
        self.assertNotIn(TOKEN, sampler.error)
        evidence = evaluate(thread_error=sampler.error)
        self.assertFalse(evidence["passed"])
        self.assertNotIn(TOKEN, json.dumps(evidence))

    def test_stop_reports_a_stuck_thread(self):
        release = threading.Event()

        def fetch():
            release.wait(5)
            return 200, BODY, headers(1, 20), None

        sampler = fixture.CutoverSampler(fetch, LINEAGE, interval=0.02)
        sampler.start()
        time.sleep(0.05)
        self.assertFalse(sampler.stop(timeout=0.1))
        release.set()
        self.assertTrue(sampler.stop(timeout=5))
        self.assertTrue(fixture.CutoverSampler(fetch, LINEAGE).stop(timeout=0.1))  # never started


class FakeGateway:
    def __init__(self):
        self.mode = "pred"
        self.auth = []
        self.clients = []
        gateway = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):
                gateway.clients.append(self.client_address)
                gateway.auth.append(self.headers.get("Authorization") == f"Bearer {TOKEN}")
                if self.path != fixture.CUTOVER_PATH or not gateway.auth[-1]:
                    return self.reply(401, b"{}", {})
                if gateway.mode == "drop":
                    gateway.mode = "pred"
                    self.close_connection = True
                    return
                if gateway.mode == "down":
                    return self.reply(502, BAD_GATEWAY, {})
                if gateway.mode == "duplicate_age":
                    self.send_response(200)
                    self.send_header("X-Vlite-Applied-Age-Ms", "10001")
                    return self.send_body(BODY, headers(1, 20))
                if gateway.mode == "redirect":  # once: a followed redirect would then get a 200
                    gateway.mode = "pred"
                    return self.reply(302, b"", {"Location": fixture.CUTOVER_PATH})
                self.reply(200, BODY, headers(*((1, 20) if gateway.mode == "pred" else (2, 30))))

            def reply(self, status, body, extra):
                self.send_response(status)
                self.send_body(body, extra)

            def send_body(self, body, extra):
                for key, value in extra.items():
                    self.send_header(key, value)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def close(self):
        self.server.shutdown()
        self.server.server_close()


class CutoverGet(unittest.TestCase):
    def test_persistent_samples_never_redirect_or_retry_a_failed_request(self):
        gateway = FakeGateway()
        self.addCleanup(gateway.close)
        get = fixture.PersistentCutoverGet()
        self.addCleanup(get.close)
        url = gateway.url + fixture.CUTOVER_PATH
        self.assertEqual((200, BODY), get(url, TOKEN)[:2])
        gateway.mode = "redirect"
        self.assertEqual(302, get(url, TOKEN)[0])
        self.assertEqual([True, True], gateway.auth)
        gateway.mode = "drop"
        status, body, _, error = get(url, TOKEN)
        self.assertEqual((None, b"", "RemoteDisconnected"), (status, body, error))
        self.assertEqual([True] * 3, gateway.auth)
        self.assertEqual(1, len(set(gateway.clients)))
        self.assertEqual((200, BODY), get(url, TOKEN)[:2])
        self.assertEqual(2, len(set(gateway.clients)))
        get.close()
        self.assertEqual(200, get(url, TOKEN)[0])
        self.assertEqual(3, len(set(gateway.clients)))

    def test_persistent_transport_stays_on_one_origin(self):
        gateway = FakeGateway()
        self.addCleanup(gateway.close)
        get = fixture.PersistentCutoverGet()
        self.addCleanup(get.close)
        for bad in ["http://example.invalid", "https://user:pass@example.invalid",
                    "https://host:0", "https://host:abc", "https:///path", "https://host/#fragment",
                    "https://bad host", "https://host\n", "ftp://localhost"]:
            with self.assertRaises(ValueError):
                get(bad, TOKEN)
        self.assertEqual(200, get(gateway.url + fixture.CUTOVER_PATH, TOKEN)[0])
        get.close()
        with self.assertRaises(ValueError):
            get("https://example.invalid/", TOKEN)
        self.assertEqual([True], gateway.auth)

    def test_duplicate_age_cannot_hide_a_stale_response(self):
        gateway = FakeGateway()
        self.addCleanup(gateway.close)
        gateway.mode = "duplicate_age"
        persistent = fixture.PersistentCutoverGet()
        self.addCleanup(persistent.close)
        for get in (fixture.cutover_get, persistent):
            with self.subTest(get=get):
                status, body, hdrs, _ = get(gateway.url + fixture.CUTOVER_PATH, TOKEN)
                self.assertEqual(200, status)
                sample = fixture.cutover_read(status, body, hdrs, LINEAGE)
                self.assertFalse(fixture.cutover_converged(sample, 1, 20))

    def test_single_authenticated_get(self):
        gateway = FakeGateway()
        self.addCleanup(gateway.close)
        gateway.mode = "down"
        status, body, hdrs, transport = fixture.cutover_get(gateway.url + fixture.CUTOVER_PATH, TOKEN)
        self.assertEqual((502, None), (status, transport))
        self.assertEqual([True], gateway.auth)  # exactly one request, bearer token sent
        sample = fixture.cutover_read(status, body, hdrs, LINEAGE)
        self.assertEqual(("backend_unavailable", False), (sample["code"], sample["reader"]))
        gateway.mode = "pred"
        status, body, hdrs, _ = fixture.cutover_get(gateway.url + fixture.CUTOVER_PATH, TOKEN)
        sample = fixture.cutover_read(status, body, hdrs, LINEAGE)
        self.assertEqual((200, True, 20, 1, True, True), (sample["status"], sample["reader"], sample["sequence"],
                                                          sample["epoch"], sample["lineage_ok"], sample["vector_ok"]))
        self.assertNotIn(TOKEN, json.dumps(sample))

    def test_redirect_is_returned_not_followed(self):
        gateway = FakeGateway()
        self.addCleanup(gateway.close)
        gateway.mode = "redirect"
        status, body, hdrs, transport = fixture.cutover_get(gateway.url + fixture.CUTOVER_PATH, TOKEN)
        self.assertEqual((302, None), (status, transport))
        self.assertEqual([True], gateway.auth)  # exactly one request
        sample = fixture.cutover_read(status, body, hdrs, LINEAGE)
        self.assertEqual((302, False, False), (sample["status"], sample["reader"], sample["vector_ok"]))
        evidence = evaluate(timeline({3.0: lambda t: dict(sample, t0=t, t1=t + 0.05, wall_start=WALL_ORIGIN + t,
                                                          transport=None)}))
        self.assertFalse(evidence["passed"])
        self.assertIn("302", failures(evidence))

    def test_http_error_response_is_closed(self):
        body = io.BytesIO(BAD_GATEWAY)
        raised = []  # keeps the error alive: closing must be explicit, not left to garbage collection

        class Opener:
            def open(self, request, timeout=None):
                raised.append(fixture.urllib.error.HTTPError(request.full_url, 502, "Bad Gateway", {}, body))
                raise raised[-1]

        with mock.patch.object(fixture, "CUTOVER_OPENER", Opener()):
            status, raw, _, transport = fixture.cutover_get("http://127.0.0.1:9" + fixture.CUTOVER_PATH, TOKEN)
        self.assertEqual((502, BAD_GATEWAY, None), (status, raw, transport))
        self.assertEqual(1, len(raised))
        self.assertTrue(body.closed)

    def test_transport_failure_is_typed(self):
        status, _, _, transport = fixture.cutover_get(f"http://127.0.0.1:{fixture.free_port()}/x", TOKEN, timeout=2)
        self.assertIsNone(status)
        self.assertIsInstance(transport, str)
        self.assertNotIn(TOKEN, transport)


def topology(work, opt_in=None, **kwargs):
    args = argparse.Namespace(bin="vlite-server", work=work, keep=False, **kwargs)
    if opt_in is not None:
        args.check_cutover_reads = opt_in
    return fixture.Topology(args)


class TopologyCompatibility(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.work, True)

    def test_flag_is_opt_in(self):
        base = ["--bin", "b", "--work", "w", "--result", "r"]
        self.assertFalse(fixture.parse_args(base).check_cutover_reads)
        self.assertTrue(fixture.parse_args(base + ["--check-cutover-reads"]).check_cutover_reads)
        self.assertFalse(fixture.parse_args(base).planned_cut)
        self.assertFalse(fixture.parse_args(base).persistent_cutover_reads)
        self.assertFalse(fixture.parse_args(base).overlap_cutover_reads)
        self.assertFalse(fixture.parse_args(base).reader_only_qualification)
        self.assertTrue(fixture.Topology(fixture.parse_args(base + ["--overlap-cutover-reads"])).cutover_opt_in())
        self.assertTrue(fixture.Topology(fixture.parse_args(base + ["--persistent-cutover-reads"])).cutover_opt_in())
        args = fixture.parse_args(base + ["--planned-cut"])
        self.assertTrue(args.planned_cut)
        self.assertTrue(fixture.Topology(args).cutover_opt_in())

    def test_reader_only_qualification_sets_both_the_policy_and_launch_guard(self):
        for strict in (False, True):
            topo = topology(self.work, reader_only_qualification=strict)
            topo.writer_loop = mock.Mock()
            with mock.patch.object(fixture.subprocess, "run"), mock.patch.object(fixture, "container", return_value=201), \
                    mock.patch.object(topo, "cli"), mock.patch.object(topo, "spawn", return_value=mock.Mock(pid=7)) as spawn, \
                    mock.patch.object(topo, "bootstrap", side_effect=[
                        'VLITE_FIXTURE_TOKENS {"lineage":"a","tenant":"b"}', "VLITE_FIXTURE_ROUTED {}"]), \
                    mock.patch.object(fixture, "http", return_value=(200, b"", {})), \
                    mock.patch.object(topo, "operator", return_value={"head": {"epoch": 1}, "epoch": 1}), \
                    contextlib.redirect_stdout(io.StringIO()):
                topo.setup()
                topo.start()
                topo.writer_thread.join(timeout=5)
            policy = "reader_only_qualification" if strict else None
            self.assertEqual(policy, json.loads(Path(topo.gateway_cfg).read_text()).get("read_policy"))
            self.assertEqual(policy, topo.result.get("gateway_read_policy"))
            self.assertEqual(strict, "--require-reader-only-qualification" in spawn.call_args.args[1])
            self.assertEqual(strict, topo.cutover_opt_in())

    def test_visibility_requires_a_strict_gateway_before_setup(self):
        base = ["--bin", "b", "--work", "w", "--result", "r"]
        self.assertFalse(fixture.parse_args(base).measure_reader_visibility)
        with contextlib.redirect_stderr(io.StringIO()) as error, self.assertRaises(SystemExit):
            fixture.parse_args(base + ["--measure-reader-visibility"])
        self.assertIn("requires --reader-only-qualification", error.getvalue())
        args = fixture.parse_args(base + ["--reader-only-qualification", "--measure-reader-visibility"])
        self.assertTrue(args.measure_reader_visibility)

    def visibility_topology(self, client):
        topo = topology(self.work, reader_only_qualification=True)
        topo.procs["writer"] = mock.Mock(pid=42)
        topo.procs["writer"].poll.return_value = None
        waitid = mock.patch.object(fixture.os, "waitid", return_value=None, create=True)
        self.waitid = waitid.start()
        self.addCleanup(waitid.stop)
        topo.cutover_token = lambda: TOKEN
        topo.lineage = LINEAGE
        topo.gateway_port = 12345
        topo.reader_high_water = (3, 32)
        responses = [(404, {"error": {"code": "not_found", "message": "vector not found"}}, headers(3, 32)),
                     (204, None, {"x-vlite-epoch": "3"}),
                     (200, {"id": "901", "vector": [0.25, -0.5], "payload_base64": "", "metadata": {},
                            "revision": "1"}, headers(3, 33))]
        replies = []
        for status, doc, stamp in responses:
            reply = mock.MagicMock()
            reply.__enter__.return_value = reply
            reply.status = status
            reply.getheaders.return_value = list(stamp.items())
            reply.read.return_value = b"" if doc is None else json.dumps(doc).encode()
            replies.append(reply)
        client.getresponse.side_effect = replies
        return topo

    def test_visibility_write_is_unique_and_bounded_by_absent_and_present_reads(self):
        with mock.patch.object(fixture, "HTTPConnection") as connection:
            client = connection.return_value
            topo = self.visibility_topology(client)
            topo.measure_visibility(3)
        calls = client.request.call_args_list
        self.assertEqual(["GET", "PUT", "GET"], [c.args[0] for c in calls])
        for call in calls:
            self.assertEqual("/v1/collections/docs/vectors/901", call.args[1])
            self.assertEqual(f"Bearer {TOKEN}", call.kwargs["headers"]["Authorization"])
        self.assertEqual({"vector": [0.25, -0.5]}, json.loads(calls[1].kwargs["body"]))
        self.assertFalse(topo.result["reader_visibility"]["qualified"])
        self.assertNotIn(TOKEN, json.dumps(topo.result))

    def test_visibility_rejects_writer_replacement_even_in_the_same_epoch(self):
        from reader_visibility import VisibilityError

        with mock.patch.object(fixture, "HTTPConnection") as conn:
            client = conn.return_value
            topo = self.visibility_topology(client)
            client.close.side_effect = lambda: topo.procs.update(writer=mock.Mock(pid=topo.procs["writer"].pid))
            with self.assertRaisesRegex(VisibilityError, "PUT transport failed"):
                topo.measure_visibility(3)
            self.assertEqual(["GET"], [c.args[0] for c in client.request.call_args_list])
            self.assertNotIn("reader_visibility", topo.result)

        with mock.patch.object(fixture, "HTTPConnection") as conn:
            topo = self.visibility_topology(conn.return_value)
            topo.procs["writer"].poll.side_effect = [None, None, None, 0]
            with self.assertRaisesRegex(ValueError, "same live writer"):
                topo.measure_visibility(3)
            self.assertNotIn("reader_visibility", topo.result)

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux child status")
    def test_visibility_rejects_exit_before_waiter_publishes_returncode(self):
        for status in (ChildProcessError(), mock.Mock(si_pid=42)):
            with self.subTest(status=status), mock.patch.object(fixture, "HTTPConnection") as conn:
                topo = self.visibility_topology(conn.return_value)
                # poll() can still report None while the restart thread owns waitpid.
                self.waitid.side_effect = [None, None, None, status]
                with self.assertRaisesRegex(ValueError, "same live writer"):
                    topo.measure_visibility(3)
                self.assertNotIn("reader_visibility", topo.result)

    def test_adapter_namespace_without_opt_in_runs_plain_cycle(self):
        for opt_in in (None, False):
            topo = topology(self.work, opt_in)
            threads = threading.active_count()
            calls = []
            self.assertEqual(7, topo.cutover_cycle("manual", lambda: calls.append(1) or 7))
            self.assertEqual([1], calls)
            self.assertFalse(topo.cutover_opt_in())
            self.assertNotIn("cutover_reads", topo.result)
            self.assertEqual([], topo.result["checks"])
            self.assertEqual(threads, threading.active_count())

    def test_cleanup_keys_unchanged_by_default_and_stuck_sampler_fails_opt_in(self):
        done = subprocess.CompletedProcess([], 0)
        with mock.patch.object(fixture.subprocess, "run", return_value=done):
            topo = topology(self.work)
            self.assertTrue(topo.cleanup())
            self.assertEqual({"writer_loop_stopped", "processes_stopped", "azurite_removed", "run_dir_removed"},
                             set(topo.result["cleanup"]))
            topo = topology(self.work, True)
            release = threading.Event()
            sampler = fixture.CutoverSampler(lambda: release.wait(5) and (200, BODY, {}, None), LINEAGE)
            topo.cutover_samplers.append(sampler)
            sampler.start()
            with mock.patch.object(fixture, "CUTOVER_JOIN_SECONDS", 0.1):
                self.assertFalse(topo.cleanup())
            self.assertFalse(topo.result["cleanup"]["cutover_samplers_stopped"])
            release.set()
            self.assertTrue(sampler.stop(timeout=5))
            self.assertTrue(topo.cleanup())
            self.assertTrue(topo.result["cleanup"]["cutover_samplers_stopped"])

    def test_writer_loop_records_monotonic_marks_without_changing_runs(self):
        topo = topology(self.work)
        for name in ("database", "trust", "token_file", "archive_target", "key", "policy"):
            setattr(topo, name, name)
        topo.writer_port = 1

        class Proc:
            pid = 42

            def wait(self):
                topo.stop_writer.set()
                return 1

        with mock.patch.object(topo, "spawn", return_value=Proc()):
            topo.writer_loop()
        self.assertEqual(["launch", "exit"], [kind for kind, _ in topo.writer_marks])
        self.assertLessEqual(topo.writer_marks[0][1], topo.writer_marks[1][1])
        self.assertEqual([{"pid", "started", "seconds", "exit"}], [set(run) for run in topo.writer_runs])

    def test_reader_high_water_is_recorded_only_with_opt_in(self):
        record = {"reader_evidence": {"epochs": [2], "reads": [
            {"reader": {"sequence": "40", "epoch": "2", "lineage": LINEAGE}},
            {"reader": {"sequence": "38", "epoch": "2", "lineage": LINEAGE}}]}}
        for opt_in, expected in ((None, None), (True, (2, 40))):
            topo = topology(self.work, opt_in)
            topo.lineage = LINEAGE
            topo.reader = mock.Mock(pid=7)
            topo.reader.poll.return_value = None
            with mock.patch.object(topo, "assert_phase", return_value=record), \
                    mock.patch.object(topo, "fallbacks", return_value=0), contextlib.redirect_stdout(io.StringIO()):
                topo.check_reader_round(2, 2)
            self.assertEqual(expected, getattr(topo, "reader_high_water", None))

    def test_run_requires_both_cycles_evaluated(self):
        topo = topology(self.work, True)
        self.assertEqual({}, topo.result["cutover_reads"])
        self.assertFalse(topo.cutover_passed())
        topo.result["cutover_reads"]["manual"] = {"passed": True}
        self.assertFalse(topo.cutover_passed())
        topo.result["cutover_reads"]["scheduled"] = {"passed": True}
        self.assertTrue(topo.cutover_passed())


class PlannedTopology(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.args = argparse.Namespace(bin="vlite-server", work=work.name, keep=False, planned_cut=True)
        with mock.patch.dict(os.environ, {"VLITE_ENCRYPTION_KEY_HEX": "inherited-key", "VLITE_ENCRYPTION_KEY": "ignored"}):
            self.topo = fixture.Topology(self.args)
        for name in ("database", "trust", "token_file", "archive_target", "control_target", "key",
                     "policy", "follower", "reader_apply", "gateway_cfg"):
            setattr(self.topo, name, name)
        self.topo.writer_port, self.topo.reader_port, self.topo.gateway_port = 1, 2, 3

    def test_preflight_rejects_old_binary_without_target_key_or_setup(self):
        supported = subprocess.CompletedProcess([], 1, "", '{"error":"invalid_arguments: --target-file is required"}')
        unsupported = subprocess.CompletedProcess([], 1, "", '{"error":"invalid_arguments: argument 1 is not an option"}')
        with mock.patch.object(fixture.subprocess, "run", side_effect=[supported, unsupported]) as run:
            with self.assertRaisesRegex(SystemExit, "supports maintenance scheduled.*no topology was started"):
                self.topo.preflight_planned_cut()
        self.assertEqual([["vlite-server", "maintenance", verb, "--planned-cut", "encrypted-v1"]
                          for verb in ("freeze", "scheduled")], [call.args[0] for call in run.call_args_list])
        self.assertTrue(all(fixture.ENCRYPTION_KEY_ENV not in call.kwargs["env"] for call in run.call_args_list))
        self.assertFalse(Path(self.topo.root).exists())
        with mock.patch.object(fixture.subprocess, "run", return_value=supported) as run:
            self.topo.preflight_planned_cut()
        self.assertEqual(2, run.call_count)

    def test_operator_only_adds_key_and_flags_to_their_respective_verbs(self):
        key = self.topo.encryption_key
        self.assertRegex(key, r"^[0-9a-f]{64}$")
        self.assertNotEqual(key, fixture.Topology(self.args).encryption_key)
        done = subprocess.CompletedProcess([], 0, json.dumps({"output": key}), "")
        with mock.patch.object(fixture.subprocess, "run", return_value=done) as run:
            for group, verb in (("authority", "show"), *(("maintenance", v) for v in
                                  ("freeze", "run", "abort", "finalize", "scheduled", "status"))):
                with self.subTest(verb=verb):
                    self.assertEqual({"output": "[REDACTED]"}, self.topo.operator(group, verb))
                    argv = run.call_args.args[0]
                    env = run.call_args.kwargs["env"]
                    self.assertNotIn(key, " ".join(argv))
                    self.assertEqual(key if verb in ("run", "abort", "scheduled") else None,
                                     env.get(fixture.ENCRYPTION_KEY_ENV))
                    self.assertNotIn("VLITE_ENCRYPTION_KEY", env)
                    self.assertEqual(verb in ("freeze", "scheduled"), "--planned-cut" in argv)
                    if "--planned-cut" in argv:
                        self.assertEqual("encrypted-v1", argv[argv.index("--planned-cut") + 1])
        self.assertNotIn(key, json.dumps(self.topo.result))
        failure = subprocess.CompletedProcess([], 1, "", f"bad input {key}")
        with mock.patch.object(fixture.subprocess, "run", return_value=failure):
            with self.assertRaises(SystemExit) as error:
                self.topo.operator("maintenance", "run")
        self.assertIn("[REDACTED]", str(error.exception))
        self.assertNotIn(key, str(error.exception))

    def test_bootstrap_init_only_and_reader_not_gateway_get_key(self):
        topo = self.topo
        Path(topo.logs).mkdir(parents=True)
        key = topo.encryption_key
        init = subprocess.CompletedProcess([], 0, 'VLITE_FIXTURE_TOKENS {"lineage":"a","tenant":"b"}', key)
        route = subprocess.CompletedProcess([], 0, "VLITE_FIXTURE_ROUTED {}", "")
        topo.writer_loop = mock.Mock()
        with mock.patch.object(fixture.subprocess, "run", side_effect=[init, route]) as run, \
                mock.patch.object(topo, "spawn", return_value=mock.Mock(pid=7)) as spawn, \
                mock.patch.object(fixture, "http", return_value=(200, b"", {})), \
                mock.patch.object(topo, "operator", return_value={"head": {"epoch": 1}, "epoch": 1}), \
                contextlib.redirect_stdout(io.StringIO()):
            topo.start()
            topo.writer_thread.join(timeout=5)
        self.assertEqual([key, None], [c.kwargs["env"].get(fixture.ENCRYPTION_KEY_ENV) for c in run.call_args_list])
        self.assertTrue(all(key not in " ".join(c.args[0]) for c in run.call_args_list))
        self.assertEqual("[REDACTED]", (Path(topo.logs) / "bootstrap-init.log").read_text())
        reader, gateway = spawn.call_args_list
        self.assertEqual("reader", reader.args[0])
        self.assertEqual(key, reader.args[2][fixture.ENCRYPTION_KEY_ENV])
        self.assertNotIn(key, " ".join(reader.args[1]))
        self.assertEqual("gateway", gateway.args[0])
        self.assertEqual(2, len(gateway.args))

    def test_writer_delays_actual_spawn_after_exit_with_key(self):
        topo = self.topo
        now = 0
        launches = []

        def delay(seconds):
            nonlocal now
            now += seconds

        def spawn(name, argv, env):
            self.assertEqual("writer", name)
            self.assertNotIn(topo.encryption_key, " ".join(argv))
            self.assertEqual(topo.encryption_key, env[fixture.ENCRYPTION_KEY_ENV])
            launches.append(now)
            proc = mock.Mock(pid=len(launches))
            if len(launches) == 2:
                proc.wait.side_effect = lambda: topo.stop_writer.set() or 0
            else:
                proc.wait.side_effect = lambda: delay(3) or 0
            return proc

        with mock.patch.object(topo, "spawn", side_effect=spawn), \
                mock.patch.object(topo.stop_writer, "wait", side_effect=delay), \
                mock.patch.object(fixture.time, "monotonic", side_effect=lambda: now):
            topo.writer_loop()
        self.assertEqual(2, len(launches))
        self.assertGreater(launches[1] - topo.writer_marks[1][1], 20)

    def test_manual_waits_for_successor_without_either_handoff(self):
        topo = self.topo
        revision = "c" * 32
        pending = [
            {"head": {"epoch": 1}, "maintenance": None},
            {"head": {"epoch": 2}},
            {"head": {"epoch": 2}, "maintenance": {"state": "ready"}},
            {"head": {"epoch": 2}, "maintenance": None, "planned": {"state": "requested"}},
            {"head": {"epoch": 2}, "maintenance": None, "planned": {"state": "sealed"}},
            {"head": {"epoch": 2}, "maintenance": None},
        ]

        def operator(group, verb, *_args):
            if verb == "show":
                self.assertFalse(topo.writer_runs)
                return {"epoch": 1, "revision": revision}
            if verb == "status":
                self.assertEqual(("--operation-id", topo.writer_runs[0]["operation"]), _args)
                return {"authority": pending.pop(0)}
            if verb == "freeze":
                operation = _args[_args.index("--operation-id") + 1]
                topo.writer_runs.append({"exit": 0, "operation": operation})
                return {"authority": {"epoch": 2,
                                      "maintenance": {"state": "frozen", "operation_id": operation},
                                      "planned": {"state": "sealed", "cut": {"operation_id": operation}}}}
            if verb == "run":
                return {"journal": {"step": "ready"}}
            self.assertEqual("finalize", verb)
            self.assertEqual([], pending)
            return {"operation_id": topo.writer_runs[0]["operation"],
                    "journal": {"step": "finalized", "cut_revision": revision}}

        def wait(_what, check, _seconds):
            while True:
                result = check()
                if result:
                    return result

        with mock.patch.object(topo, "operator", side_effect=operator), \
                mock.patch.object(topo, "journal_checks", return_value=2), \
                mock.patch.object(fixture, "wait_for", side_effect=wait), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(2, topo.manual_cycle())
            self.assertEqual(revision, topo.result["manual_expected_revision"])

    def test_manual_finalization_must_match_the_requested_revision(self):
        operation = "c" * 32
        pending = {"epoch": 2, "maintenance": {"state": "frozen", "operation_id": operation},
                   "planned": {"state": "sealed", "cut": {"operation_id": operation}}}
        replies = [{"epoch": 1, "revision": "d" * 32}, {"authority": pending},
                   {"journal": {"step": "ready"}},
                   {"operation_id": operation, "journal": {"step": "finalized", "cut_revision": "e" * 32}}]
        with mock.patch.object(fixture.secrets, "token_hex", return_value=operation), \
                mock.patch.object(fixture, "wait_for"), mock.patch.object(self.topo, "operator", side_effect=replies), \
                mock.patch.object(self.topo, "journal_checks", return_value=2), contextlib.redirect_stdout(io.StringIO()), \
                self.assertRaisesRegex(SystemExit, "requested revision"):
            self.topo.manual_cycle()

    def test_manual_refuses_pending_request_instead_of_running_compaction(self):
        topo = self.topo
        before = {"epoch": 1, "revision": "original"}
        result = {"authority": {"epoch": 1, "planned": {"state": "requested"}}}
        with mock.patch.object(topo, "operator", side_effect=[before, result]) as operator, \
                contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(SystemExit, "encrypted seal"):
            topo.manual_cycle()
        self.assertEqual(2, operator.call_count)

    def test_only_the_matching_compacted_journal_proves_reclaimed_bytes(self):
        operation = "d" * 32
        journal = {"schema": "vlite.maintenance-journal/1", "operation_id": operation,
                   "step": "finalized", "outcome": "compacted", "frozen_epoch": 3, "cut_revision": "b" * 32,
                   "source": {"sequence": 18, "bytes": 120000},
                   "candidate": {"sequence": 18, "bytes": 20000}, "reclaimed_bytes": 100000}
        after = {"epoch": 3, "head": {"epoch": 3}, "maintenance": None}
        report = {"operation_id": operation, "authority": after, "journal": journal,
                  "previous": {"reclaimed_bytes": 800000}}
        with mock.patch.object(self.topo, "operator", return_value=after), \
                mock.patch.object(self.topo, "route_epoch", return_value=1), contextlib.redirect_stdout(io.StringIO()):
            for change in ({"reclaimed_bytes": 0}, {"reclaimed_bytes": 100000.5}, {"reclaimed_bytes": 99999},
                           {"outcome": "original"}, {"operation_id": "a" * 32}, {"frozen_epoch": 2},
                           {"candidate": {"sequence": 19, "bytes": 20000}}, {"source": None},
                           {"cut_revision": None}, {"cut_revision": "B" * 32}):
                with self.subTest(change=change), self.assertRaises(SystemExit):
                    self.topo.journal_checks("scheduled", dict(report, journal={**journal, **change}), 2)
            self.assertEqual(3, self.topo.journal_checks("scheduled", report, 2))
            self.assertEqual(100000, self.topo.result["scheduled"]["reclaimed_bytes"])

    def test_finalized_report_requires_explicit_handoff_retirement(self):
        after = {"epoch": 3, "head": {"epoch": 3}}
        for authority in ({}, {"maintenance": {}}, {"maintenance": {"state": "ready"}}):
            report = {"authority": authority, "journal": {"step": "finalized", "reclaimed_bytes": 100000}}
            with self.subTest(authority=authority), mock.patch.object(self.topo, "operator", return_value=after), \
                    contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(SystemExit, "no handoff left"):
                self.topo.journal_checks("scheduled", report, 2)

    def test_scheduled_rejects_finalized_report_with_planned_cut_still_present(self):
        topo = self.topo
        before = {"epoch": 2}
        report = {"scheduled": "started", "stage": "finalized", "authority": {"maintenance": None},
                  "journal": {"step": "finalized", "reclaimed_bytes": 100000}}
        after = {"epoch": 3, "head": {"epoch": 3}, "planned": {"state": "sealed"}}
        with mock.patch.object(topo, "operator", side_effect=[before, report, after]) as operator, \
                contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(SystemExit, "scheduled: no planned cut left"):
                topo.scheduled_cycle()
        self.assertEqual(3, operator.call_count)


class CutoverCycle(unittest.TestCase):
    def setUp(self):
        self.gateway = FakeGateway()
        self.addCleanup(self.gateway.close)
        work = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, work, True)
        self.topo = topo = topology(work, True)
        self.configure_topology(topo)
        patcher = mock.patch.object(fixture, "CUTOVER_INTERVAL", 0.05)
        patcher.start()
        self.addCleanup(patcher.stop)

    def configure_topology(self, topo):
        os.makedirs(topo.logs)
        self.gateway_log = Path(topo.logs, "gateway.log")
        self.gateway_log.write_text('{"event":"gateway_reader_fallback"}\n')
        topo.tokens_file = os.path.join(topo.root, "tokens.txt")
        Path(topo.tokens_file).write_text("VLITE_FIXTURE_TOKENS " + json.dumps(
            {"token": TOKEN, "lineage": LINEAGE, "tenant": "t"}))
        topo.lineage, topo.gateway_url, topo.reader_high_water = LINEAGE, self.gateway.url, (1, 18)

    def cycle(self, gap="pred", fallback=False, fail=False, tail=0.0):
        def run():
            time.sleep(0.3)
            self.topo.writer_marks.append(("exit", time.monotonic()))
            self.gateway.mode = gap
            if fallback:
                with open(self.gateway_log, "a") as log:
                    log.write('{"event":"gateway_reader_fallback"}\n')
            time.sleep(0.4)
            if fail:
                raise RuntimeError("cycle broke")
            self.gateway.mode = "pred"
            self.topo.writer_marks.append(("launch", time.monotonic()))
            self.topo.result["manual"] = {"journal": {"candidate": {"sequence": 30}}, "epoch_before": 1,
                                          "epoch_after": 2}
            self.gateway.mode = "succ"
            time.sleep(tail)  # the cycle is still running (e.g. rollover bookkeeping)
            return 2
        return run

    def run_cycle(self, **kind):
        out = io.StringIO()
        error = None
        with contextlib.redirect_stdout(out):
            try:
                value = self.topo.cutover_cycle("manual", self.cycle(**kind))
            except BaseException as caught:
                error, value = caught, None
        text = json.dumps(self.topo.result) + out.getvalue() + str(error)
        self.assertNotIn(TOKEN, text)
        self.assertTrue(all(self.gateway.auth))
        self.assertTrue(all(not s.thread.is_alive() for s in self.topo.cutover_samplers))
        return value, error, self.topo.result["cutover_reads"]["manual"]

    def test_clean_cycle_passes(self):
        value, error, evidence = self.run_cycle()
        self.assertIsNone(error)
        self.assertEqual(2, value)
        self.assertTrue(evidence["passed"], failures(evidence))
        self.assertGreaterEqual(evidence["gap_valid_samples"], 1)
        self.assertGreater(evidence["max_wall_start_interval_s"], 0)
        self.assertTrue(self.topo.result["checks"][-1]["ok"])

    def test_overlapping_cycle_joins_independent_persistent_lanes(self):
        self.topo.args.overlap_cutover_reads = True
        value, error, evidence = self.run_cycle()
        self.assertIsNone(error)
        self.assertEqual(2, value)
        self.assertTrue(evidence["passed"], failures(evidence))
        self.assertEqual(4, evidence["sampler"]["lanes"])
        self.assertEqual(evidence["samples"], len(self.gateway.auth))
        self.assertFalse(any(t.is_alive() for t in self.topo.cutover_samplers[0].threads))
        sampler = self.topo.cutover_samplers[0]
        window = evidence["sampler"]["window"]
        self.assertEqual(sampler.origin, window["origin"])
        self.assertLess(sampler.first["t1"], window["cycle_start"])
        self.assertLessEqual(sampler.samples[-1]["t0"], window["observed_end"])
        self.assertLessEqual(sampler.samples[-1]["wall_start"], window["wall_end"])

    def test_502_during_gap_fails(self):
        value, error, evidence = self.run_cycle(gap="down")
        self.assertIsInstance(error, SystemExit)
        self.assertFalse(evidence["passed"])
        self.assertIn("502", failures(evidence))
        self.assertIn("between old writer exit and successor launch", failures(evidence))
        self.assertFalse(self.topo.result["checks"][-1]["ok"])

    def test_fallback_delta_fails(self):
        _, error, evidence = self.run_cycle(fallback=True)
        self.assertIsInstance(error, SystemExit)
        self.assertIn("fallback", failures(evidence))

    def test_cycle_exception_propagates_with_evidence(self):
        _, error, evidence = self.run_cycle(fail=True)
        self.assertIsInstance(error, RuntimeError)
        self.assertFalse(evidence["passed"])
        self.assertIn("successor", failures(evidence))

    def test_persistent_transport_is_closed_on_cycle_failure(self):
        self.topo.args.persistent_cutover_reads = True
        transport = fixture.PersistentCutoverGet()
        with mock.patch.object(fixture, "PersistentCutoverGet", return_value=transport):
            _, error, evidence = self.run_cycle(fail=True)
        self.assertIsInstance(error, RuntimeError)
        self.assertFalse(evidence["passed"])
        self.assertIn("persistent", evidence["transport_mode"])
        self.assertIsNotNone(transport.origin)
        self.assertIsNone(transport.connection)

    def test_clean_cycle_with_tail_passes(self):
        value, error, evidence = self.run_cycle(tail=1.5)  # sampling continues through the tail
        self.assertIsNone(error)
        self.assertTrue(evidence["passed"], failures(evidence))
        self.assertIs(True, evidence["sampler"]["alive_at_stop"])
        self.assertLessEqual(evidence["max_start_interval_s"], fixture.CUTOVER_MAX_START_INTERVAL)

    def test_sampler_returning_early_before_cycle_completion_fails(self):
        class EarlySampler(fixture.CutoverSampler):
            """Exits cleanly right after its first successor read, while the cycle still runs."""

            def __init__(self, fetch, *args, **kwargs):
                def once():
                    status, body, hdrs, transport = fetch()
                    if {k.lower(): v for k, v in hdrs.items()}.get("x-vlite-epoch") == "2":
                        self.stopping.set()
                    return status, body, hdrs, transport
                super().__init__(once, *args, **kwargs)

        with mock.patch.object(fixture, "CutoverSampler", EarlySampler):
            _, error, evidence = self.run_cycle(tail=1.5)
        self.assertIsInstance(error, SystemExit)
        self.assertFalse(evidence["passed"])
        self.assertIn("exited before stop was requested", failures(evidence))
        self.assertIn("read start interval", failures(evidence))
        self.assertIs(False, evidence["sampler"]["alive_at_stop"])
        self.assertFalse(self.topo.result["checks"][-1]["ok"])

    def test_planned_mode_rejects_bad_first_probe_before_starting_maintenance(self):
        topo = topology(self.topo.args.work, planned_cut=True)
        self.configure_topology(topo)
        self.gateway.mode = "down"
        cycle = mock.Mock()
        with contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(SystemExit, "reader probe valid before freeze"):
                topo.cutover_cycle("manual", cycle)
        cycle.assert_not_called()
        self.assertFalse(topo.result["cutover_reads"]["manual"]["passed"])
        self.assertIn("502", failures(topo.result["cutover_reads"]["manual"]))
        self.assertFalse(topo.result["checks"][-1]["ok"])


if __name__ == "__main__":
    unittest.main()
