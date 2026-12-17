"""Offline stdlib tests for causal_window.py (TEST-ONLY, never qualifies).

Run from this directory: python3 -B -m unittest -v test_causal_window
"""
import copy
import json
import math
import sys
import unittest

sys.dont_write_bytecode = True
import causal_window as window  # noqa: E402

topology = window.topology
NS = 10**9
OP = "e" * 32
EARLIER, PRED, REFUSED, SUCC = "9" * 32, "a" * 32, "b" * 32, "c" * 32
ORIGIN, CYCLE, END, SWITCH = 1000.0, 1001.0, 1030.0, 1025.0
EXIT_NS, LAUNCH_NS = 1_002_500_000_000, 1_023_000_000_000
BOUND = 1012.5  # causal exit upper + the unchanged 10 s reader staleness bound
WALL = 1_700_000_000.0
LINEAGE = "00c0ffee12345678"
BODY = json.dumps({"id": "1", "vector": [1.0, 0.0]}).encode()
SECRET = "fixture-token-never-in-evidence-" + "7" * 32
CLOCK = dict(wall_ns=1, monotonic_ns=1, boottime_ns=1)
HOLD = "writer hold below 20s from causal exit to first restart attempt"
PAST = "no complete fresh valid read strictly inside the hold past the reader staleness bound"
BASELINE = "no converged predecessor read completed before the cycle"
FALLBACKS = "gateway reader fallbacks observed"
SAMPLER = "sampler thread unhealthy"
STRICT = "strict cutover checks failed"


def writer_process(launch, lower, exit_upper, started=1):
    return dict(launch=launch, replica="ha-si-w--g1-a-b", before_launch=CLOCK, after_launch=CLOCK,
                exit=dict(kind="exited", after=CLOCK, started=started, shutdown=started, unparsed=0, returncode=1),
                launch_lower_ns=lower, launch_upper_ns=lower + 100_000_000,
                post_wait_lower_ns=exit_upper - 100_000_000, exit_upper_ns=exit_upper)


def writer_report(*between, launch_ns=LAUNCH_NS):
    processes = [writer_process(EARLIER, 100 * NS, 200 * NS), writer_process(PRED, 900 * NS, EXIT_NS),
                 *between, writer_process(SUCC, launch_ns, 1_040 * NS)]
    return dict(qualified=False, role="writer", processes=processes, fallbacks=None)


def refused(lower):
    return writer_process(REFUSED, lower, lower + 300_000_000, started=0)


def gateway_report(*fallbacks):
    fallbacks = fallbacks or (0,)
    processes = [dict(launch=f"{n:032x}", replica="ha-si-g--g1-a-b", before_launch=CLOCK, after_launch=CLOCK,
                      exit=dict(kind="exited", after=CLOCK, started=1, shutdown=1, unparsed=0, returncode=0,
                                fallbacks=count, drain_timeouts=0))
                 for n, count in enumerate(fallbacks, 1)]
    return dict(qualified=False, role="gateway", processes=processes, fallbacks=sum(fallbacks))


def journal(**change):
    doc = dict(schema="vlite.maintenance-journal/1", step="finalized", outcome="compacted", operation_id=OP,
               frozen_epoch=2, source=dict(sequence=100, bytes=300_000), candidate=dict(sequence=100, bytes=200_000),
               reclaimed_bytes=100_000, cut_revision="d" * 32)
    doc.update(change)
    return doc


def read(t0, dt=0.05, epoch=None, sequence=100, status=200, transport=None):
    epoch = (1 if t0 < SWITCH else 2) if epoch is None else epoch
    headers = {} if status != 200 else {"X-Vlite-Applied-Sequence": str(sequence), "X-Vlite-Epoch": str(epoch),
                                        "X-Vlite-Lineage": LINEAGE, "X-Vlite-Applied-Age-Ms": "12"}
    sample = topology.cutover_read(status, BODY if status == 200 else b"", headers, LINEAGE)
    sample.update(t0=t0, t1=t0 + dt, wall_start=WALL + t0 - ORIGIN, transport=transport)
    return sample


def raw(dt=0.05):
    """One read start every 0.2 s from 1000.0 to 1029.8; the reader serves epoch 2 from 1025.0."""
    return [read(ORIGIN + i / 5, dt) for i in range(150)]


def ordered(samples):
    """What an overlapping CutoverSampler.stop() leaves: start order, then completion order by t1."""
    for order, sample in enumerate(samples):
        sample.update(start_order=order, wall_finish=sample["wall_start"] + sample["t1"] - sample["t0"])
    for order, sample in enumerate(sorted(samples, key=lambda s: s["t1"])):
        sample["completion_order"] = order
    return samples


def timeline():
    return ordered(raw())


def evaluate(samples=..., **change):
    kwargs = dict(writer_report=writer_report(), gateway_report=gateway_report(), operation_id=OP,
                  origin=ORIGIN, lanes=4, cycle_start=CYCLE, observed_end=END, wall_end=WALL + END - ORIGIN,
                  high_water=(1, 100),
                  journal=journal(), samples=timeline() if samples is ... else samples,
                  thread_error=None, thread_alive=True, thread_stopped=True)
    kwargs.update(change)
    return window.evaluate_causal_window(**kwargs)


class CausalWindow(unittest.TestCase):
    def assert_fails(self, result, *expected):
        self.assertFalse(result["qualified"])
        self.assertFalse(result["passed"])
        for failure in expected:
            self.assertIn(failure, result["failures"])
        self.assertEqual(len(result["failures"]), result["failure_count"])

    def test_clean_overlapping_window_passes_but_never_qualifies(self):
        inputs = dict(writer_report=writer_report(), gateway_report=gateway_report(), journal=journal(),
                      samples=timeline())
        before = copy.deepcopy(inputs)
        result = evaluate(**inputs)
        self.assertEqual(before, inputs)
        self.assertEqual([], result["failures"])
        self.assertTrue(result["passed"])
        self.assertFalse(result["qualified"])
        self.assertEqual(dict(operation_id=OP, predecessor_launch=PRED, successor_launch=SUCC, predecessor_epoch=1,
                              successor_epoch=2, high_water_sequence=100, candidate_sequence=100,
                              reclaimed_bytes=100_000, hold_ns=20_500_000_000, refused_restart=False,
                              past_bound_valid_samples=52, gateway_processes=1, gateway_fallbacks=0),
                         {k: result[k] for k in ("operation_id", "predecessor_launch", "successor_launch",
                                                 "predecessor_epoch", "successor_epoch", "high_water_sequence",
                                                 "candidate_sequence", "reclaimed_bytes", "hold_ns",
                                                 "refused_restart", "past_bound_valid_samples",
                                                 "gateway_processes", "gateway_fallbacks")})
        self.assertEqual(dict(alive_at_stop=True, stopped=True, error=False), result["sampler"])
        self.assertTrue(result["strict"]["passed"])
        self.assertEqual(150, result["strict"]["samples"])
        self.assertEqual(0, result["strict"]["completion_regressions"])
        json.dumps(result, allow_nan=False)

        # Genuinely overlapping lanes: slow reads complete after later starts.
        samples = raw()
        for sample in samples[:100:3]:
            sample["t1"] = sample["t0"] + 0.35
        samples = ordered(samples)
        self.assertNotEqual([s["start_order"] for s in samples], [s["completion_order"] for s in samples])
        self.assertTrue(evaluate(samples)["passed"])

    def test_in_flight_read_may_finish_after_the_observation_end(self):
        samples = raw()
        samples[-1]["t1"] = END + 0.4
        self.assertTrue(evaluate(ordered(samples))["passed"])
        for sample in samples[:-1]:
            sample["epoch"] = 1
        self.assert_fails(evaluate(ordered(samples)), STRICT)

    def test_only_sealed_position_can_confirm_past_the_bound(self):
        for stale_until, expected_reads in ((63, 52), (64, 51), (125, 0)):
            samples = timeline()
            for sample in samples[:stale_until]:
                sample["sequence"] = 19
            result = evaluate(samples, high_water=(1, 19))
            with self.subTest(stale_until=stale_until):
                self.assertEqual(expected_reads, result["past_bound_valid_samples"])
                self.assertEqual(stale_until == 63, result["passed"])

    def test_requires_a_planned_cut_revision(self):
        for revision in (None, 0, "F" * 32, "e" * 31, "0" * 32 + "\n", []):
            with self.subTest(revision=revision), self.assertRaises(ValueError):
                evaluate(journal=journal(cut_revision=revision))
        legacy = journal()
        del legacy["cut_revision"]
        with self.assertRaises(ValueError):
            evaluate(journal=legacy)

    def test_refused_start_counts_from_the_first_restart_attempt(self):
        # The successor launches 20.5 s after the exit, but a refused start came first.
        result = evaluate(writer_report=writer_report(refused(1_010 * NS)))
        self.assert_fails(result, HOLD, PAST, STRICT)
        self.assertTrue(result["refused_restart"])
        self.assertEqual(7_500_000_000, result["hold_ns"])
        self.assertEqual(0, result["past_bound_valid_samples"])
        self.assertEqual(SUCC, result["successor_launch"])
        # No credit for reads after the first attempt, even past the bound.
        result = evaluate(writer_report=writer_report(refused(1_015 * NS)))
        self.assert_fails(result, HOLD)
        self.assertNotIn(PAST, result["failures"])
        self.assertEqual(12, result["past_bound_valid_samples"])
        # A refused start after the full hold still qualifies the window.
        result = evaluate(writer_report=writer_report(refused(1_022_600_000_000)))
        self.assertTrue(result["passed"], result["failures"])
        self.assertTrue(result["refused_restart"])
        self.assertEqual(20_100_000_000, result["hold_ns"])
        self.assertEqual(50, result["past_bound_valid_samples"])
        # A refused start must not have started a writer.
        started = writer_process(REFUSED, 1_022_600_000_000, 1_022_900_000_000)
        with self.assertRaises(ValueError):
            evaluate(writer_report=writer_report(started))

    def test_hold_is_exact_in_witness_nanoseconds(self):
        result = evaluate(writer_report=writer_report(launch_ns=EXIT_NS + 20 * NS))
        self.assertTrue(result["passed"], result["failures"])
        self.assertEqual(20 * NS, result["hold_ns"])
        result = evaluate(writer_report=writer_report(launch_ns=EXIT_NS + 20 * NS - 1))
        self.assert_fails(result, HOLD)
        self.assertEqual(20 * NS - 1, result["hold_ns"])
        report = writer_report(launch_ns=EXIT_NS + 1 + 20 * NS)
        report["processes"][1]["exit_upper_ns"] += 1
        result = evaluate(writer_report=report)
        self.assertTrue(result["passed"], result["failures"])
        self.assertEqual(20.0, result["strict"]["writer_hold_s"])
        json.dumps(result, allow_nan=False)

    def test_past_bound_reads_are_strictly_inside_with_conservative_rounding(self):
        def count(t0, t1):
            samples = raw()
            # Keep room for a start between two normal 200 ms slots.
            if t0 < 1013:
                samples[62:64] = [read(t0, t1 - t0)]
            else:
                samples[114]["t1"] = t1
            result = evaluate(ordered(samples))
            self.assertTrue(result["passed"], result["failures"])
            return result["past_bound_valid_samples"]

        self.assertEqual(51, count(BOUND, BOUND + 0.05))
        self.assertEqual(51, count(math.nextafter(BOUND, math.inf), BOUND + 0.05))
        self.assertEqual(52, count(BOUND + 1e-8, BOUND + 0.05))
        restart = LAUNCH_NS / NS
        self.assertEqual(51, count(1022.8, restart))
        self.assertEqual(51, count(1022.8, math.nextafter(restart, -math.inf)))
        self.assertEqual(52, count(1022.8, restart - 1e-8))
        samples = timeline()
        samples[100]["applied_age_ms"] = topology.READER_STALENESS_MS + 1
        result = evaluate(samples)
        self.assert_fails(result, STRICT)
        self.assertEqual(51, result["past_bound_valid_samples"])

    def test_claimed_healthy_lanes_cannot_hide_saturation(self):
        for start in (20, 146):
            samples = raw()
            for sample in samples[start:start + 4]:
                sample["t1"] = samples[start + 3]["t0"] + topology.CUTOVER_INTERVAL + 0.01
            with self.subTest(start=start), self.assertRaises(ValueError):
                evaluate(ordered(samples))
        self.assertTrue(evaluate(ordered(samples), observed_end=END - 0.05)["passed"])

    def test_any_gateway_fallback_fails(self):
        result = evaluate(gateway_report=gateway_report(0, 2))
        self.assert_fails(result, FALLBACKS, STRICT)
        self.assertEqual((2, 2), (result["gateway_processes"], result["gateway_fallbacks"]))

    def test_incomplete_gateway_report_is_rejected(self):
        def change(report, field, value, *, row=False):
            (report["processes"][0]["exit"] if row else report)[field] = value
            return report

        cases = [None, [], dict(gateway_report(), processes=[]), dict(gateway_report(), role="writer"),
                 dict(gateway_report(), qualified=True), change(gateway_report(), "fallbacks", None),
                 change(gateway_report(1), "fallbacks", 0), change(gateway_report(), "processes", None),
                 dict(gateway_report(), processes=[None]),
                 dict(gateway_report(), processes=gateway_report()["processes"] * 2)]
        for field, value in (("started", 0), ("shutdown", 0), ("returncode", 1), ("unparsed", 1),
                             ("drain_timeouts", 1), ("fallbacks", -1), ("fallbacks", True), ("fallbacks", 0.0),
                             ("started", True)):
            cases.append(change(gateway_report(), field, value, row=True))
        missing = gateway_report()
        del missing["processes"][0]["exit"]["drain_timeouts"]
        cases.append(missing)
        for report in cases:
            with self.subTest(report=report), self.assertRaises(ValueError):
                evaluate(gateway_report=report)

    def test_journal_must_finalize_a_compacted_successor_for_this_operation(self):
        self.assertTrue(evaluate(journal=journal(candidate=dict(sequence=100, bytes=234_464),
                                                 reclaimed_bytes=65_536))["passed"])
        self.assertTrue(evaluate(high_water=[1, 99])["passed"])
        for change in (dict(schema="vlite.maintenance-journal/2"), dict(step="frozen"), dict(outcome="skipped"),
                       dict(operation_id="f" * 32), dict(frozen_epoch=1), dict(frozen_epoch=3),
                       dict(frozen_epoch=True), dict(frozen_epoch=2.0), dict(source=None),
                       dict(source=dict(sequence=101, bytes=300_000)),
                       dict(candidate=dict(sequence=True, bytes=200_000)),
                       dict(candidate=dict(sequence=100, bytes=200_000.0)),
                       dict(source=dict(sequence=100, bytes=2**64)), dict(reclaimed_bytes=99_999),
                       dict(reclaimed_bytes=True),
                       dict(candidate=dict(sequence=100, bytes=234_465), reclaimed_bytes=65_535),
                       dict(source=dict(sequence=99, bytes=300_000), candidate=dict(sequence=99, bytes=200_000))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                evaluate(journal=journal(**change))
        for doc in (None, [], {}):
            with self.subTest(doc=doc), self.assertRaises(ValueError):
                evaluate(journal=doc)

    def test_invalid_operation_or_high_water_is_rejected(self):
        for operation in ("E" * 32, "e" * 31, None, "f" * 32):
            with self.subTest(operation=operation), self.assertRaises(ValueError):
                evaluate(operation_id=operation)
        for high_water in (None, (1,), (1, 100, 0), (True, 100), (1, 100.0), (0, 100), (1, 0), (1, 2**64),
                           (2, 100), (1, 101)):
            with self.subTest(high_water=high_water), self.assertRaises(ValueError):
                evaluate(high_water=high_water)

    def test_malformed_missing_or_regressing_sample_timing_is_rejected(self):
        nan, inf = float("nan"), float("inf")
        cases = []
        for index, field, value in ((5, "t0", nan), (5, "t1", inf), (5, "wall_start", -inf), (5, "wall_finish", nan),
                                    (5, "t0", True), (5, "t1", "1001.05"), (5, "t0", None), (0, "t0", 0.0),
                                    (0, "t0", -1.0), (5, "t1", 1000.9), (5, "t0", 1000.7),
                                    (5, "wall_finish", WALL), (5, "start_order", 6), (5, "start_order", None),
                                    (0, "start_order", False), (5, "completion_order", 6),
                                    (5, "completion_order", 150), (5, "completion_order", -1),
                                    (5, "completion_order", 5.0)):
            samples = timeline()
            samples[index][field] = value
            cases.append(samples)
        for field in ("t0", "t1", "wall_start", "wall_finish", "start_order", "completion_order"):
            samples = timeline()
            del samples[5][field]
            cases.append(samples)
        swapped = timeline()
        swapped[5]["completion_order"], swapped[6]["completion_order"] = 6, 5
        reordered = timeline()
        reordered[5], reordered[6] = reordered[6], reordered[5]
        late = raw()
        late[-1].update(t0=END + 0.01, t1=END + 0.06)
        cases += [swapped, reordered, ordered(late), [], None, timeline() + [None], tuple(timeline())]
        for case, samples in enumerate(cases):
            with self.subTest(case=case), self.assertRaises(ValueError):
                evaluate(samples)
        for change in (dict(cycle_start=nan), dict(cycle_start=True), dict(cycle_start=0), dict(cycle_start="1001"),
                       dict(observed_end=inf), dict(observed_end=CYCLE), dict(cycle_start=END),
                       dict(wall_end=None), dict(wall_end=nan), dict(wall_end=-1.0)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                evaluate(**change)

    def test_baseline_before_the_cycle_is_required(self):
        self.assert_fails(evaluate(cycle_start=ORIGIN + 0.04), BASELINE, STRICT)
        samples = raw()
        samples[0] = read(ORIGIN, sequence=99)
        self.assert_fails(evaluate(ordered(samples)), BASELINE, STRICT)
        samples = raw()
        samples[0] = read(ORIGIN, status=503)
        self.assert_fails(evaluate(ordered(samples)), BASELINE, STRICT)

    def test_cannot_infer_success_from_truthy_or_contradictory_sample_fields(self):
        for field, value in (("status", 200.0), ("epoch", True), ("sequence", 100.0), ("reader", 1),
                             ("vector_ok", "false"), ("lineage_ok", 1), ("code", "error"),
                             ("transport", "OSError")):
            with self.subTest(field=field), self.assertRaises(ValueError):
                samples = timeline()
                samples[15][field] = value
                evaluate(samples)

    def test_early_successor_cannot_cover_writer_absence(self):
        samples = timeline()
        for sample in samples[100:]:
            sample["epoch"] = 2
        self.assertFalse(evaluate(samples)["passed"])
        samples = timeline()
        for sample in samples[100:]:
            sample["sequence"] = 101
        self.assertFalse(evaluate(samples)["passed"])

    def test_partial_or_bursty_observation_is_not_a_strict_sampler_run(self):
        for change in (dict(lanes=3), dict(lanes=4.0), dict(origin=None), dict(origin=ORIGIN + 0.01),
                       dict(origin=ORIGIN - 1.1)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                evaluate(**change)
        samples = timeline()
        samples[25]["t0"] = samples[24]["t0"] + 0.001
        with self.assertRaises(ValueError):
            evaluate(samples)

    def test_strict_cadence_convergence_and_existing_checks_are_required(self):
        def strict_only(result):
            self.assert_fails(result, STRICT)
            self.assertEqual([STRICT], result["failures"])
            return result["strict"]

        samples = raw()
        del samples[50:55]
        self.assertGreater(strict_only(evaluate(ordered(samples)))["max_start_interval_s"], 1.0)
        self.assertGreater(strict_only(evaluate(observed_end=END + 1.0))["max_start_interval_s"], 1.0)
        samples = timeline()
        for sample in samples[60:]:
            sample["wall_start"] -= 2.0
            sample["wall_finish"] -= 2.0
        self.assertEqual(1, strict_only(evaluate(samples))["wall_clock_backwards_intervals"])
        samples = ordered([read(ORIGIN + i / 5, epoch=1) for i in range(150)])
        strict_only(evaluate(samples))
        samples = raw()
        samples[130] = read(samples[130]["t0"], sequence=99)
        self.assertEqual(1, strict_only(evaluate(ordered(samples)))["below_candidate"])
        samples = raw()
        samples[80] = read(samples[80]["t0"], status=200)
        samples[80]["reader"] = False
        self.assertEqual(1, strict_only(evaluate(ordered(samples)))["writer_served_200"])
        # A slow predecessor read completing after a successor read is a completion-order regression.
        samples = raw()
        samples[124]["t1"] = samples[125]["t1"] + 0.1
        self.assertEqual(1, strict_only(evaluate(ordered(samples)))["completion_regressions"])

    def test_sampler_health_is_required_and_summary_keeps_no_secret_or_transport_text(self):
        error = f"ConnectionResetError: Authorization: Bearer {SECRET}"
        samples = raw()
        samples[40] = read(samples[40]["t0"], status=None, transport="ConnectionResetError")
        samples[41] = read(samples[41]["t0"], status=502)
        result = evaluate(ordered(samples), thread_error=error, thread_alive=False, thread_stopped=False)
        self.assert_fails(result, SAMPLER, STRICT)
        self.assertEqual(dict(alive_at_stop=False, stopped=False, error=True), result["sampler"])
        text = json.dumps(result, allow_nan=False)
        for forbidden in (SECRET, "Bearer", "ConnectionResetError", "transport", "502", "vector", LINEAGE):
            self.assertNotIn(forbidden, text)
        for health in (dict(thread_alive=False), dict(thread_stopped=False), dict(thread_error="")):
            with self.subTest(health=health):
                self.assert_fails(evaluate(**health), SAMPLER)
        for health in (dict(thread_alive=1), dict(thread_stopped="yes"), dict(thread_error=5),
                       dict(thread_alive=None)):
            with self.subTest(health=health), self.assertRaises(ValueError) as caught:
                evaluate(**{"thread_error": error, **health})
            self.assertNotIn(SECRET, str(caught.exception))

    def test_ambiguous_or_malformed_writer_window_is_rejected(self):
        before_launch = writer_report()
        before_launch["processes"][1]["launch_upper_ns"] = 1_000_999_999_999  # within float rounding of the cycle
        tolerated = writer_report()
        tolerated["processes"][1]["launch_upper_ns"] = 1_000_999_999_990
        self.assertTrue(evaluate(writer_report=tolerated)["passed"])
        overlapping = writer_report(writer_process(REFUSED, 1_002_400_000_000, 1_003 * NS, started=0))
        incomplete = writer_report()
        incomplete["processes"][2]["exit"]["shutdown"] = 0
        missing_exit = writer_report()
        del missing_exit["processes"][1]["exit"]
        missing_launch = writer_report()
        del missing_launch["processes"][1]["launch"]
        cases = [dict(writer_report=before_launch), dict(writer_report=overlapping),
                 dict(writer_report=incomplete), dict(writer_report=missing_exit),
                 dict(writer_report=missing_launch), dict(writer_report=dict(writer_report(), role="gateway")),
                 dict(writer_report=dict(writer_report(), qualified=True)), dict(writer_report=None),
                 dict(writer_report=dict(writer_report(), processes=None)),
                 dict(writer_report=dict(writer_report(), processes=[1])),
                 dict(cycle_start=900.05), dict(cycle_start=1002.45), dict(observed_end=1040.0),
                 dict(writer_report=writer_report(writer_process(REFUSED, 1_010 * NS, 1_011 * NS)))]
        for case in cases:
            with self.subTest(case=case), self.assertRaises(ValueError):
                evaluate(**case)


if __name__ == "__main__":
    unittest.main()
