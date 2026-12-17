"""Synthetic collector control protocol. No Azure, Docker or credentials required."""

import base64
import gzip
import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import collect


RUN = "a" * 32
OP = "b" * 32
REV = "c" * 32
DOMAIN = "blue-f8c2.westus2.azurecontainerapps.io"


def plan():
    pins = {}
    for role, app in (("writer", "ha-si-w-test"), ("gateway", "ha-sa-gw-si-test")):
        pins[role] = dict(deployment="ha-si-test", app=app, revision=app + "--g1",
                          generation=1, role=role, server_sha256="f" * 64)
    return dict(run=RUN, pins=pins, lineage="a" * 16, domain=DOMAIN)


class CollectorControl(unittest.TestCase):
    def setUp(self):
        if os.name == "nt":
            self.enterContext(patch.object(collect.observer, "sync_directory"))
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.output = root / "private"
        self.output.mkdir()
        self.local = root / "control"
        self.channel = collect.Channel(self.local, self.output, RUN)
        self.channel.claim()

    def test_no_arbitrary_authority_or_role_redirection(self):
        self.assertEqual(collect.gateway_url(plan()), "https://ha-sa-gw-si-test." + DOMAIN)
        for domain in (DOMAIN + "/other", DOMAIN + ":443", "other.com", "a@b." + DOMAIN,
                       "127.0.0.1", DOMAIN + "\n", "." + DOMAIN):
            with self.subTest(domain=domain), self.assertRaises(ValueError):
                collect.gateway_url(dict(plan(), domain=domain))
        for key, value in (("role", "writer"), ("generation", True), ("app", "other"),
                           ("deployment", "ha-si-other"), ("revision", "unrelated--g1"),
                           ("server_sha256", "1" * 64)):
            doc = plan()
            doc["pins"]["gateway"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                collect.gateway_url(doc)

    def test_restart_never_reuses_the_export(self):
        with self.assertRaises((OSError, ValueError)):
            collect.Channel(self.local.parent / "replacement", self.output, RUN).claim()
        self.assertFalse((self.output / "closed.json.gz").exists())

    def test_read_only_controller_and_exact_projected_plan_are_required(self):
        config = self.local / "projection"
        config.mkdir()
        self.enterContext(patch.object(collect, "CONFIG", config))
        flags = self.enterContext(patch.object(os, "statvfs", create=True))
        flags.return_value.f_flag = 1
        self.enterContext(patch.object(os, "ST_RDONLY", 1, create=True))
        source = Path(collect.__file__).read_bytes()
        raw = json.dumps(plan()).encode()
        (config / "plan.json").write_bytes(raw)
        pins = {"VLITE_COLLECTOR_SHA256": hashlib.sha256(source).hexdigest(),
                "VLITE_COLLECTOR_PLAN_SHA256": hashlib.sha256(raw).hexdigest(),
                "CONTAINER_APP_NAME": "ha-si-test-collector"}
        with patch.dict(os.environ, pins):
            self.assertEqual(collect.load_plan(), plan())
            for key in pins:
                with patch.dict(os.environ, {key: "different"}), self.assertRaises(ValueError):
                    collect.load_plan()
            flags.return_value.f_flag = 0
            with self.assertRaises(ValueError):
                collect.load_plan()
            flags.return_value.f_flag = 1
            (config / "plan.json").write_bytes(raw + b"\n")
            with self.assertRaises(ValueError):
                collect.load_plan()

    def collector(self):
        if not hasattr(collect.time, "CLOCK_BOOTTIME"):
            self.enterContext(patch.object(collect.observer, "stamp", return_value={
                "wall_ns": 100, "monotonic_ns": 100, "boottime_ns": 100}))
        for key in ("RECEIPTS", "PERMITS"):
            path = self.local.parent / key
            path.mkdir()
            self.enterContext(patch.object(collect, key, path))
        token = "vlk_" + "a" * 12 + "_" + "A" * 43
        return collect.Collector(self.channel, plan(), token)

    def test_fresh_roles_on_distinct_stores_and_first_grant_tick(self):
        collector = self.collector()
        collector.tick()
        self.assertEqual(len(collector.witness.published), 1)
        self.assertTrue((collect.RECEIPTS / "writer-challenge").is_file())
        self.assertTrue((collect.PERMITS / "gateway").is_dir())
        self.assertEqual(collector.url, "https://ha-sa-gw-si-test." + DOMAIN + collect.api.CUTOVER_PATH)
        with self.assertRaises(FileExistsError):
            collect.Collector(self.channel, plan(), collector.token)

    def test_manual_sampling_waits_for_successor_before_stopping_all_lanes(self):
        collector = self.collector()
        requests = []

        class Get:
            closed = 0

            def __call__(self, url, token):
                requests.append((url, token))
                return 200, b'{"vector":[1,0]}', {
                    "x-vlite-epoch": str(min(len(requests), 2)), "x-vlite-applied-sequence": "18",
                    "x-vlite-lineage": plan()["lineage"], "x-vlite-applied-age-ms": "2"}, None

            def close(self):
                Get.closed += 1

        def end(name):
            self.assertEqual(self.channel.operator(["status"]), "sampling-manual")
            self.assertEqual(name, "end-manual")
            return ["18", OP, REV]

        with patch.object(collect.api, "PersistentCutoverGet", Get), patch.object(self.channel, "receive", end):
            cycle = collector.cycle("manual", 1, ["18", OP, REV])
        self.assertEqual(Get.closed, 4)
        self.assertTrue(cycle["thread_stopped"])
        self.assertEqual(cycle["samples"][0]["epoch"], 1)
        self.assertEqual(cycle["samples"][-1]["epoch"], 2)
        self.assertLess(cycle["samples"][0]["t1"], cycle["cycle_start"])
        self.assertEqual(requests, [(collector.url, collector.token)] * len(cycle["samples"]))
        self.assertNotIn(collector.token, json.dumps(cycle))

    def test_expired_predecessor_does_not_signal_sampling_or_retry(self):
        collector = self.collector()
        with patch.object(collect.api, "PersistentCutoverGet") as lane, self.assertRaises(ValueError):
            lane.return_value.return_value = 503, b"", {}, None
            collector.cycle("manual", 1, ["18", OP, REV])
        self.assertFalse((self.local / "state").exists())
        self.assertEqual(lane.return_value.close.call_count, 4)

    def test_inflight_join_continues_observation_after_sampling_stops(self):
        collector = self.collector()
        with patch.object(collector, "tick") as tick, patch.object(collect.api, "CutoverSampler") as sampler:
            sampler.return_value.stop.side_effect = [False, False, True]
            self.assertTrue(collector.join(sampler.return_value))
            self.assertEqual(tick.call_count, 2)
            for call in sampler.return_value.stop.call_args_list:
                self.assertLessEqual(call.kwargs["timeout"], .1)

    def test_wrong_run_out_of_order_and_duplicate_commands_never_advance(self):
        self.channel.status("ready")
        begin = ["begin-manual", "18", OP, REV]
        for command in (["close"], ["end-manual", "18", OP, REV], ["begin-scheduled", "18"],
                        ["begin-manual", "0", OP, REV], ["begin-manual", "18", OP, "bad"],
                        ["begin-manual", "18", OP, REV, "extra"], ["begin-manual", str(2**64), OP, REV]):
            with self.subTest(command=command), self.assertRaises(ValueError):
                self.channel.operator(command)
        other = collect.Channel(self.local, self.output, "d" * 32)
        with self.assertRaises(ValueError):
            other.operator(begin)
        self.assertIsNone(self.channel.receive("begin-manual"))
        self.assertEqual(self.channel.operator(begin), "submitted")
        with self.assertRaises((ValueError, OSError)):
            self.channel.operator(begin)
        self.assertEqual(self.channel.receive("begin-manual"), begin[1:])
        self.assertEqual(self.channel.operator(["status"]), "ready")

    def test_phase_matching_requires_independent_operation_and_position(self):
        self.assertEqual(collect.match_end(["18", OP, REV], ["18", OP, REV]), (18, OP, REV))
        self.assertEqual(collect.match_end(["19"], ["32", OP, REV]), (32, OP, REV))
        for end in (["17", OP, REV], ["18", "d" * 32, REV], ["18", OP, "e" * 32]):
            with self.subTest(end=end), self.assertRaises(ValueError):
                collect.match_end(["18", OP, REV], end)

    def test_closed_export_only_and_exact_chunk_reassembly(self):
        self.channel.status("complete-scheduled")
        with self.assertRaises(ValueError):
            self.channel.operator(["chunk", "0"])
        doc = {"qualified": False, "published": {hashlib.sha256(str(i).encode()).hexdigest(): i
                                                for i in range(2000)}}
        self.channel.close(doc)
        state, length, digest = self.channel.operator(["status"]).split()
        self.assertEqual(state, "closed")
        pieces = []
        for i in range(0, int(length), collect.CHUNK):
            chunk = self.channel.operator(["chunk", str(i)])
            self.assertLess(len(chunk), 65536)
            pieces.append(base64.b64decode(chunk, validate=True))
        self.assertGreater(len(pieces), 1)
        raw = b"".join(pieces)
        self.assertEqual(int(length), len(raw))
        self.assertEqual(hashlib.sha256(raw).hexdigest(), digest)
        self.assertEqual(json.loads(gzip.decompress(raw)), doc)
        for args in (["chunk", "-1"], ["chunk", "1"], ["chunk", str(len(pieces) * collect.CHUNK)],
                     ["chunk", "../other"], ["close"]):
            with self.subTest(args=args), self.assertRaises(ValueError):
                self.channel.operator(args)
        with self.assertRaises((ValueError, OSError)):
            self.channel.close({"qualified": False})

    def test_failed_publication_does_not_report_closed(self):
        self.channel.status("complete-scheduled")
        with patch.object(collect.observer, "sync_directory", side_effect=OSError("I/O failed")):
            with self.assertRaises(OSError):
                self.channel.close({"qualified": False})
        self.assertNotIn("closed", self.channel.operator(["status"]))
        with self.assertRaises(ValueError):
            self.channel.operator(["chunk", "0"])


if __name__ == "__main__":
    unittest.main()
