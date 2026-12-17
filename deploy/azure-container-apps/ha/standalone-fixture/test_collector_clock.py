"""Focused synthetic tests for the single ITEM-010 collector clock."""

import json
import time
import unittest
from unittest.mock import patch

import observe_process
from collector_clock import CollectorClock

SECOND = 1_000_000_000
MS = 1_000_000
KEYS = ("wall_ns", "monotonic_ns", "boottime_ns")
START = (1_765_000_000_000_000_000, 7 * SECOND, 9 * SECOND)
REFUSED = "collector clock refused"
INVALID = "invalid collector clock sample"
INTERVAL = "collector clock interval out of bounds"
DIVERGENCE = "collector clock divergence out of bounds"
ELAPSED = "collector clock elapsed BOOTTIME out of bounds"
UNAVAILABLE = "collector clock has no positive monotonic interval"


def sample(values):
    return dict(zip(KEYS, values))


def samples(*steps):
    """The first tick at START, then one tick per (wall, monotonic, boottime) step."""
    now = START
    rows = [sample(now)]
    for step in steps:
        now = tuple(a + b for a, b in zip(now, step))
        rows.append(sample(now))
    return rows


def step(value, index=None, other=None):
    """A step of `other` (default `value`) in every component except `index`."""
    result = [value if other is None else other] * 3
    if index is not None:
        result[index] = value
    return tuple(result)


class CollectorClockTest(unittest.TestCase):
    def setUp(self):
        self.stamp = self.enterContext(patch.object(observe_process, "stamp"))

    def feed(self, clock, rows):
        self.stamp.side_effect = rows
        for _ in rows:
            self.assertIsNone(clock.tick())

    def refused(self, call, message):
        with self.assertRaises(ValueError) as caught:
            call()
        self.assertEqual(message, str(caught.exception))
        self.assertIsNone(caught.exception.__cause__)
        self.assertTrue(caught.exception.__suppress_context__ or caught.exception.__context__ is None)

    def assert_sticky(self, clock):
        self.stamp.reset_mock()
        self.stamp.side_effect = None
        self.stamp.return_value = sample(START)
        self.refused(clock.tick, REFUSED)
        self.refused(clock.summary, REFUSED)
        self.stamp.assert_not_called()

    def test_summary_is_ordered_integer_json(self):
        clock = CollectorClock()
        self.feed(clock, samples((999_999_990, 999_999_999, SECOND),
                                 (403 * MS, 400 * MS, 398 * MS), (0, 5 * MS, 5 * MS)))
        summary = clock.summary()
        self.assertEqual(["max_clock_intervals_ns", "clock_divergence_ns",
                          "monotonic_start_ns", "monotonic_end_ns", "elapsed_boottime_ns"], list(summary))
        self.assertEqual(
            '{"max_clock_intervals_ns":[999999990,999999999,1000000000],'
            '"clock_divergence_ns":[5000000,0,2000000],'
            '"monotonic_start_ns":7000000000,"monotonic_end_ns":8404999999,"elapsed_boottime_ns":1403000000}',
            json.dumps(summary, separators=(",", ":")))
        for value in (*summary["max_clock_intervals_ns"], *summary["clock_divergence_ns"],
                      summary["monotonic_start_ns"], summary["monotonic_end_ns"]):
            self.assertIs(int, type(value))
        self.assertEqual(summary, json.loads(json.dumps(summary)))

    def test_summary_is_an_independent_snapshot(self):
        clock = CollectorClock()
        rows = samples(step(SECOND), step(5))
        self.feed(clock, rows[:2])
        first = clock.summary()
        expected = {"max_clock_intervals_ns": [SECOND] * 3, "clock_divergence_ns": [0, 0, 0],
                    "monotonic_start_ns": 7 * SECOND, "monotonic_end_ns": 8 * SECOND, "elapsed_boottime_ns": SECOND}
        self.assertEqual(expected, first)
        first["max_clock_intervals_ns"].append(1)
        first["clock_divergence_ns"][0] = -1
        first["monotonic_end_ns"] = 0
        rows[0]["monotonic_ns"] = rows[1]["monotonic_ns"] = 1
        second = clock.summary()
        self.assertEqual(expected, second)
        self.assertIsNot(second["clock_divergence_ns"], clock.summary()["clock_divergence_ns"])
        self.feed(clock, rows[2:])
        self.assertEqual(dict(expected, monotonic_end_ns=8 * SECOND + 5, elapsed_boottime_ns=SECOND + 5), clock.summary())
        self.assertEqual(expected, second)

    def test_every_interval_is_nonregressing_and_at_most_one_second(self):
        clock = CollectorClock()
        self.feed(clock, samples(step(1), step(0)))
        self.assertEqual([1, 1, 1], clock.summary()["max_clock_intervals_ns"])
        for index in range(3):
            with self.subTest(index=index, step="exactly one second"):
                clock = CollectorClock()
                self.feed(clock, samples(step(SECOND, index, SECOND - 1)))
                self.assertEqual(list(step(SECOND, index, SECOND - 1)),
                                 clock.summary()["max_clock_intervals_ns"])
            for value, other in ((SECOND + 1, SECOND), (-1, 0)):
                with self.subTest(index=index, step=value):
                    clock = CollectorClock()
                    rows = samples(step(value, index, other))
                    self.feed(clock, rows[:1])
                    self.stamp.side_effect = rows[1:]
                    self.refused(clock.tick, INTERVAL)
                    self.assert_sticky(clock)

    def test_offsets_from_monotonic_diverge_by_less_than_100_ms(self):
        for index in (0, 2):
            for sign in (1, -1):
                with self.subTest(index=index, sign=sign):
                    clock = CollectorClock()
                    self.feed(clock, samples(step(900 * MS + sign * (100 * MS - 1), index, 900 * MS)))
                    expected = [0, 0, 0]
                    expected[index] = 100 * MS - 1
                    self.assertEqual(expected, clock.summary()["clock_divergence_ns"])
                    clock = CollectorClock()
                    rows = samples(step(900 * MS + sign * 100 * MS, index, 900 * MS))
                    self.feed(clock, rows[:1])
                    self.stamp.side_effect = rows[1:]
                    self.refused(clock.tick, DIVERGENCE)
                    self.assert_sticky(clock)

    def test_total_drift_is_bounded_across_the_run(self):
        for index in (0, 2):
            with self.subTest(index=index):
                clock = CollectorClock()
                rows = samples(*[step(SECOND, index, SECOND - MS)] * 100)
                self.feed(clock, rows[:100])
                expected = [0, 0, 0]
                expected[index] = 99 * MS
                self.assertEqual(expected, clock.summary()["clock_divergence_ns"])
                self.stamp.side_effect = rows[100:]
                self.refused(clock.tick, DIVERGENCE)
                self.assert_sticky(clock)
        # Each change and the net offset stay below 100 ms; the run-wide range does not.
        clock = CollectorClock()
        rows = samples((960 * MS, 900 * MS, 900 * MS), (840 * MS, 900 * MS, 900 * MS),
                       (855 * MS, 900 * MS, 900 * MS))
        self.feed(clock, rows[:3])
        self.assertEqual([60 * MS, 0, 0], clock.summary()["clock_divergence_ns"])
        self.stamp.side_effect = rows[3:]
        self.refused(clock.tick, DIVERGENCE)
        self.assert_sticky(clock)

    def test_total_elapsed_boottime_is_less_than_one_hour(self):
        clock = CollectorClock()
        rows = samples(step(SECOND - 1), *[step(SECOND)] * 3599, step(1))
        self.feed(clock, rows[:-1])
        self.assertEqual(3600 * SECOND - 1, rows[-2]["boottime_ns"] - rows[0]["boottime_ns"])
        self.stamp.side_effect = rows[-1:]
        self.refused(clock.tick, ELAPSED)
        self.assert_sticky(clock)

        # The bound is on BOOTTIME, not on the monotonic span.
        clock = CollectorClock()
        self.feed(clock, samples(step(SECOND - 99_999_999, 2, SECOND), *[step(SECOND)] * 3599))
        summary = clock.summary()
        self.assertEqual(3600 * SECOND, summary["monotonic_end_ns"] - summary["monotonic_start_ns"])
        self.assertEqual([0, 0, 99_999_999], summary["clock_divergence_ns"])
        clock = CollectorClock()
        rows = samples(step(SECOND - 99_999_999, 1, SECOND), *[step(SECOND)] * 3599)
        self.feed(clock, rows[:-1])
        self.stamp.side_effect = rows[-1:]
        self.refused(clock.tick, ELAPSED)
        self.assert_sticky(clock)

    def test_summary_needs_two_ticks_and_positive_monotonic_elapsed(self):
        clock = CollectorClock()
        rows = samples((1, 0, 1), (0, 1, 0))
        self.refused(clock.summary, UNAVAILABLE)
        self.feed(clock, rows[:1])
        self.refused(clock.summary, UNAVAILABLE)
        self.feed(clock, rows[1:2])
        self.refused(clock.summary, UNAVAILABLE)
        # Not a clock failure: sampling may continue.
        self.feed(clock, rows[2:])
        self.assertEqual({"max_clock_intervals_ns": [1, 1, 1], "clock_divergence_ns": [1, 0, 1],
                          "monotonic_start_ns": 7 * SECOND, "monotonic_end_ns": 7 * SECOND + 1,
                          "elapsed_boottime_ns": 1},
                         clock.summary())

    def test_malformed_samples_refuse_permanently(self):
        class Sample(dict):
            pass

        good, later = samples(step(1))
        malformed = [None, [], "sample", list(later.values()), Sample(later), dict(later, extra=1)]
        malformed.extend({k: v for k, v in later.items() if k != key} for key in KEYS)
        malformed.extend(dict(later, **{key: bad}) for key in KEYS
                         for bad in (0, -1, True, float(later[key]), str(later[key]), None))
        for prefix in ([], [good]):
            for row in malformed:
                with self.subTest(prefix=len(prefix), row=row):
                    clock = CollectorClock()
                    self.feed(clock, prefix)
                    self.stamp.side_effect = [row]
                    self.refused(clock.tick, INVALID)
                    self.assert_sticky(clock)

    def test_clock_failures_are_sanitized_and_sticky(self):
        clock = CollectorClock()
        self.feed(clock, samples(step(1)))
        clock.summary()
        self.stamp.side_effect = OSError("/run/secret/clock")
        self.refused(clock.tick, INVALID)
        self.assert_sticky(clock)

        with patch.object(observe_process, "check_clock", side_effect=RuntimeError("secret")):
            clock = CollectorClock()
            self.stamp.side_effect = samples()
            self.refused(clock.tick, INVALID)
            self.assert_sticky(clock)

        clock = CollectorClock()
        self.stamp.side_effect = KeyboardInterrupt
        with self.assertRaises(KeyboardInterrupt):
            clock.tick()
        self.assert_sticky(clock)

    def test_samples_are_checked_by_the_process_clock_check(self):
        rows = samples(step(1))
        with patch.object(observe_process, "check_clock", wraps=observe_process.check_clock) as check:
            clock = CollectorClock()
            self.feed(clock, rows)
        self.assertEqual([((row,), {}) for row in rows],
                         [(c.args, c.kwargs) for c in check.call_args_list])


@unittest.skipUnless(hasattr(time, "CLOCK_BOOTTIME"), "Linux BOOTTIME clock")
class LinuxCollectorClockTest(unittest.TestCase):
    def test_real_process_clocks(self):
        clock = CollectorClock()
        clock.tick()
        time.sleep(0.002)
        clock.tick()
        summary = clock.summary()
        self.assertLess(summary["monotonic_start_ns"], summary["monotonic_end_ns"])
        self.assertTrue(all(0 <= value < SECOND for value in summary["max_clock_intervals_ns"]))
        self.assertTrue(all(0 <= value < 100 * MS for value in summary["clock_divergence_ns"]))
        self.assertEqual(0, summary["clock_divergence_ns"][1])


if __name__ == "__main__":
    unittest.main()
