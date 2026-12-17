import json
import traceback
import unittest

from reader_visibility import Response, VisibilityError, measure_reader_visibility


LINEAGE = "0000000000001234"
PATH = "/v1/collections/docs/vectors/901"
MISSING = {"error": {"code": "not_found", "message": "vector not found"}}
SENTINEL = {
    "id": "901", "vector": [1.0, -0.5], "payload_base64": "",
    "metadata": {}, "revision": "8",
}


def reader(status=404, *, sequence="7", epoch="5", age="20", lineage=LINEAGE,
           body=None, extra=()):
    return Response(status, (
        ("x-vlite-lineage", lineage), ("X-VLite-Epoch", epoch),
        ("x-vlite-applied-sequence", sequence), ("x-vlite-applied-age-ms", age),
        *extra,
    ), body if body is not None else json.dumps(
        SENTINEL if status == 200 else MISSING
    ).encode())


def ack(epoch="5", body=b""):
    return Response(204, (("x-vlite-epoch", epoch), ("etag", '"a"')), body)


class Fixture:
    def __init__(self, *steps):
        self.steps = iter(steps)
        self.now = 100
        self.calls = []
        self.sleeps = []

    def request(self, method, path, body, remaining_ns):
        self.calls.append((method, path, body, remaining_ns, self.now))
        duration, response = next(self.steps)
        self.now += duration
        if isinstance(response, Exception):
            raise response
        return response

    def sleep(self, ns):
        self.sleeps.append(ns)
        self.now += ns

    def measure(self, **overrides):
        return measure_reader_visibility(**({
            "request": self.request, "monotonic_ns": lambda: self.now,
            "sleep_ns": self.sleep, "collection": "docs", "sentinel_id": 901,
            "vector": (1.0, -0.5), "lineage": LINEAGE, "epoch": 5,
            "max_age_ms": 20, "timeout_ns": 200, "poll_interval_ns": 30,
        } | overrides))


class ReaderVisibilityTests(unittest.TestCase):
    def test_bounds_use_read_starts_and_completions_not_confirmation_age(self):
        fixture = Fixture(
            (4, reader()), (11, ack()), (5, reader()),
            (7, reader(sequence="8")), (9, reader(200, sequence="10")),
        )
        result = fixture.measure()
        self.assertEqual(fixture.calls, [
            ("GET", PATH, None, 200, 100),
            ("PUT", PATH, {"vector": [1.0, -0.5]}, 196, 104),
            ("GET", PATH, None, 185, 115),
            ("GET", PATH, None, 155, 145),
            ("GET", PATH, None, 125, 175),
        ])
        self.assertEqual(fixture.sleeps, [25, 23])
        self.assertFalse(result["qualified"])
        self.assertEqual(result["commit_window_ns"], [4, 15])
        self.assertEqual(result["visibility_window_ns"], [45, 84])
        self.assertEqual(result["commit_to_visible_ns"], [30, 80])
        self.assertEqual(result["first_present"]["applied_age_ms"], 20)
        self.assertEqual(result["last_absent"]["applied_sequence"], 8)
        for raw in (LINEAGE, PATH, "vector", "payload", '"a"'):
            self.assertNotIn(raw, json.dumps(result))

    def test_immediate_visibility_may_precede_ack(self):
        fixture = Fixture((4, reader()), (11, ack()), (9, reader(200, sequence="8")))
        result = fixture.measure()
        self.assertEqual(result["visibility_window_ns"], [4, 24])
        self.assertEqual(result["commit_to_visible_ns"], [0, 20])
        self.assertEqual(fixture.sleeps, [])

    def test_preflight_must_prove_absence_before_mutating(self):
        for response in (
            reader(200), reader(age="21"),
            reader(body=b'{"error":{"code":"collection_not_found","message":"no"}}'),
            reader(body=b'{"error":{"code":"not_found","message":"route not found"}}'),
            reader(lineage="0000000000001235"), reader(epoch="6"),
            Response(404, (("x-vlite-epoch", "5"),), json.dumps(MISSING).encode()),
        ):
            with self.subTest(status=response.status):
                fixture = Fixture((1, response))
                with self.assertRaises(VisibilityError):
                    fixture.measure()
                self.assertEqual([call[0] for call in fixture.calls], ["GET"])

    def test_bad_or_ambiguous_write_ack_is_never_retried(self):
        for response in (ack("6"), ack(body=b"{}"), Response(200, (), b""),
                         ack("05"), RuntimeError("private transport diagnostic")):
            fixture = Fixture((1, reader()), (1, response))
            with self.assertRaises(VisibilityError) as failure:
                fixture.measure()
            self.assertNotIn("private transport diagnostic", "".join(
                traceback.format_exception(failure.exception)
            ))
            self.assertEqual([call[0] for call in fixture.calls], ["GET", "PUT"])

    def test_previous_reader_round_bounds_the_prewrite_baseline(self):
        fixture = Fixture((1, reader(sequence="6")))
        with self.assertRaisesRegex(VisibilityError, "position"):
            fixture.measure(min_sequence=7)
        self.assertEqual([call[0] for call in fixture.calls], ["GET"])

    def test_invalid_poll_fails_instead_of_waiting_for_a_good_poll(self):
        for response in (
            reader(sequence="6"), reader(epoch="4"), reader(age="21"),
            reader(503), reader(302), reader(sequence="18446744073709551616"),
            reader(age="\uff11"), reader(extra=(("X-VLite-Applied-Age-Ms", "20"),)),
            Response(200, (("x-vlite-epoch", "5"),), json.dumps(SENTINEL).encode()),
            reader(200),  # Same applied snapshot cannot change from absent to present.
            reader(200, sequence="8", body=b'{"vector":[1,-0.5]}'),
            reader(200, sequence="8", body=json.dumps(SENTINEL | {"id": 901}).encode()),
            reader(200, sequence="8", body=json.dumps(SENTINEL | {"id": "902"}).encode()),
            reader(200, sequence="8", body=json.dumps(SENTINEL | {"vector": [True, -0.5]}).encode()),
            reader(200, sequence="8", body=json.dumps(SENTINEL | {"vector": [1.0, 0.5]}).encode()),
            reader(200, sequence="8", body=b'{"id":"902",' + json.dumps(SENTINEL).encode()[1:]),
            reader(body=b"\xff"), reader(body=b'{"private":"not for the report"}'),
        ):
            with self.subTest(status=response.status):
                fixture = Fixture((1, reader()), (1, ack()), (1, response))
                with self.assertRaises(VisibilityError) as failure:
                    fixture.measure()
                self.assertNotIn("not for the report", str(failure.exception))
                self.assertEqual([call[0] for call in fixture.calls], ["GET", "PUT", "GET"])

    def test_deadline_covers_all_requests_and_cadence(self):
        for durations, responses, interval, expected in (
            ((10,), (reader(),), 3, ["GET"]),
            ((1, 9), (reader(), ack()), 3, ["GET", "PUT"]),
            ((1, 1, 8), (reader(), ack(), reader(200, sequence="8")), 3, ["GET", "PUT", "GET"]),
            ((1, 1, 1), (reader(), ack(), reader()), 9, ["GET", "PUT", "GET"]),
        ):
            fixture = Fixture(*zip(durations, responses))
            with self.assertRaisesRegex(VisibilityError, "deadline"):
                fixture.measure(timeout_ns=10, poll_interval_ns=interval)
            self.assertEqual([call[0] for call in fixture.calls], expected)

    def test_clock_regression_and_non_advancing_sleep_abort(self):
        fixture = Fixture((1, reader()), (-1, ack()))
        with self.assertRaisesRegex(VisibilityError, "clock"):
            fixture.measure()
        fixture = Fixture((0, reader()), (0, ack()), (0, reader()))
        with self.assertRaisesRegex(VisibilityError, "cadence"):
            fixture.measure(sleep_ns=lambda _: None)
        self.assertEqual(len(fixture.calls), 3)

    def test_invalid_inputs_do_not_call_transport(self):
        for override in (
            {"collection": "docs/../other"}, {"sentinel_id": True}, {"epoch": 0},
            {"vector": (1.0, float("inf"))}, {"vector": (0.1,)},
            {"timeout_ns": 0}, {"poll_interval_ns": 0}, {"max_age_ms": -1},
        ):
            fixture = Fixture()
            with self.assertRaises(VisibilityError):
                fixture.measure(**override)
            self.assertEqual(fixture.calls, [])


if __name__ == "__main__":
    unittest.main()
