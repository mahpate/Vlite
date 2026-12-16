"""Focused offline tests for ACA restart observation bounds."""

import unittest

from restart_observations import evaluate_restart


def utc(seconds):
    return f"2026-12-16T12:00:{seconds}Z"


def observation(seconds, *, ready=True, restarts=4, state="Running"):
    return {
        "at": utc(seconds),
        "revision": "writer-revision",
        "replica": "writer-replica",
        "ready": ready,
        "restarts": restarts,
        "state": state,
    }


def waiting(seconds="10", restarts=4):
    return observation(seconds, ready=False, restarts=restarts, state="Waiting")


class EvaluateRestartTests(unittest.TestCase):
    def evaluate(self, observations, *, start_utc=utc("10"), end_utc=utc("20")):
        return evaluate_restart(
            observations, revision="writer-revision", replica="writer-replica",
            start_utc=start_utc, end_utc=end_utc,
        )

    def test_bounds_with_baseline_just_before_window_and_recovery_after(self):
        baseline = observation("09.9999999")
        baseline["extra"] = "must not appear in results"
        result = self.evaluate([
            baseline, waiting(), waiting("20", restarts=5),
            observation("21", ready=False, restarts=5),
            observation("22", restarts=5), observation("23", restarts=5),
        ])
        self.assertEqual({
            "observation_count": 6,
            "restart_count_before": 4,
            "restart_count_after": 5,
            "pre_window_ready_observed_at_utc": utc("09.9999999"),
            "waiting_observation_bounds_utc": (utc("09.9999999"), utc("10")),
            "restart_count_change_bounds_utc": (utc("10"), utc("20")),
            "ready_recovery_bounds_utc": (utc("21"), utc("22")),
        }, result)

    def test_waiting_at_end_and_increment_first_seen_with_later_recovery(self):
        result = self.evaluate([observation("09"), waiting("20"), observation("21", restarts=5)])
        self.assertEqual((utc("20"), utc("21")), result["restart_count_change_bounds_utc"])
        self.assertEqual((utc("20"), utc("21")), result["ready_recovery_bounds_utc"])

    def test_distinct_sub_microsecond_samples_and_zero_offset(self):
        waiting_row = waiting("10.0000002", restarts=5)
        waiting_row["at"] = "2026-12-16T12:00:10.0000002+00:00"
        result = self.evaluate([
            observation("09"), observation("10.0000001", ready=False),
            waiting_row, observation("10.0000003", restarts=5),
        ])
        self.assertEqual((utc("10.0000001"), waiting_row["at"]),
                         result["waiting_observation_bounds_utc"])

    def test_incomplete_or_inconsistent_sequences_fail_closed(self):
        baseline, interrupted = observation("09"), waiting()
        recovered = observation("22", restarts=5)
        cases = {
            "empty": [],
            "no pre-window baseline": [observation("10"), waiting("11"), recovered],
            "waiting too early": [baseline, waiting("09.5"), interrupted, recovered],
            "waiting too late": [baseline, waiting("21"), recovered],
            "no waiting": [baseline, observation("11", ready=False), recovered],
            "no recovery": [baseline, interrupted, waiting("12", restarts=5)],
            "no increment": [baseline, interrupted, observation("22")],
            "early increment": [baseline, observation("09.5", restarts=5), interrupted, recovered],
            "jump": [baseline, interrupted, observation("22", restarts=6)],
            "reset": [baseline, interrupted, waiting("12", restarts=3), recovered],
            "second increment": [baseline, interrupted, recovered, observation("23", restarts=6)],
            "early ready": [baseline, interrupted, observation("12"), recovered],
            "waiting reversal": [baseline, interrupted, observation("12", ready=False),
                                 waiting("13", restarts=5), recovered],
            "post-recovery regression": [baseline, interrupted, recovered, waiting("23", restarts=5)],
            "different replica": [baseline, interrupted, dict(recovered, replica="other")],
            "different revision": [baseline, dict(interrupted, revision="other"), recovered],
            "duplicate instant": [baseline, interrupted,
                                  dict(recovered, at="2026-12-16T12:00:10.0+00:00")],
            "out of order": [baseline, interrupted, waiting("09.5"), recovered],
        }
        for case, rows in cases.items():
            with self.subTest(case=case), self.assertRaises(ValueError):
                self.evaluate(rows)

    def test_malformed_observations_fail_even_after_recovery(self):
        good = [observation("09"), waiting(), observation("22", restarts=5)]
        tail = observation("23", restarts=5)
        invalid_rows = [None]
        invalid_rows.extend({key: value for key, value in tail.items() if key != field}
                            for field in tail)
        invalid_rows.extend(dict(tail, **change) for change in (
            {"ready": 1}, {"restarts": True}, {"restarts": "5"}, {"restarts": -1},
            {"state": "Unknown"}, {"state": "Waiting"}, {"state": 1},
            {"at": "2026-12-16T12:00:23"}, {"at": "2026-12-16T13:00:23+01:00"},
            {"at": "2026-02-30T12:00:23Z"}, {"at": "2026-12-16x12:00:23Z"},
        ))
        for row in invalid_rows:
            with self.subTest(row=row), self.assertRaises(ValueError):
                self.evaluate([*good, row])

    def test_invalid_window_fails_closed(self):
        rows = [observation("09"), waiting(), observation("22", restarts=5)]
        for end in (utc("10"), utc("09"), "2026-12-16T12:00:20"):
            with self.subTest(end=end), self.assertRaises(ValueError):
                self.evaluate(rows, end_utc=end)


if __name__ == "__main__":
    unittest.main()
