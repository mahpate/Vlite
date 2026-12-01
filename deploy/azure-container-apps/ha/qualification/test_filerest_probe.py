"""Local FileREST subset and fault-injection tests; never contacts Azure."""

from contextlib import redirect_stdout
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import http.client
import io
import json
import os
import socket
import ssl
import threading
import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, unquote, urlsplit
import uuid

import filerest_probe as probe


class DirectAddressConnectionTests(unittest.TestCase):
    def test_https_uses_private_address_and_account_hostname_for_tls(self):
        host = "testaccount.file.core.windows.net"
        raw_socket = object()
        tls_socket = object()
        connection = probe.DirectAddressHTTPSConnection(host, "10.245.1.4", timeout=30)
        self.assertTrue(connection._tls_context.check_hostname)
        self.assertEqual(connection._tls_context.verify_mode, ssl.CERT_REQUIRED)
        with patch.object(probe.socket, "create_connection", return_value=raw_socket) as connect, \
                patch.object(connection._tls_context, "wrap_socket",
                             return_value=tls_socket) as wrap:
            connection.connect()
        connect.assert_called_once_with(("10.245.1.4", 443), 30)
        wrap.assert_called_once_with(raw_socket, server_hostname=host)
        self.assertIs(connection.sock, tls_socket)


class FakeFileREST(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, body=b"", error=""):
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("x-ms-request-id", str(uuid.uuid4()))
        if error:
            self.send_header("x-ms-error-code", error)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.handle_request()

    def do_PUT(self):
        self.handle_request()

    def handle_request(self):
        server = self.server
        parsed = urlsplit(self.path)
        path, query = unquote(parsed.path), parse_qs(parsed.query)
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        headers = {key.lower(): value for key, value in self.headers.items()}
        with server.lock:
            server.calls.append((self.command, path, query, headers, len(body)))
            if (headers.get("authorization") != "Bearer local-test-token"
                    or headers.get("x-ms-file-request-intent") != "backup"
                    or headers.get("x-ms-version", "") < "2022-11-02"
                    or not headers.get("x-ms-date")
                    or not headers.get("x-ms-client-request-id")):
                self.reply(403, error="AuthenticationFailed")
                return
            if server.inject_status is not None:
                self.reply(server.inject_status, error="InjectedUnexpectedError")
                return
            if self.command == "GET":
                if server.leak_partial and path.endswith("/e.final"):
                    stage = path.removesuffix(".final") + ".stage"
                    if stage in server.files:
                        self.reply(200, bytes(server.files[stage]))
                        return
                if path not in server.files:
                    self.reply(404, error=server.missing_error)
                else:
                    data = bytes(server.files[path])
                    corrupt = server.corrupt_reads or (
                        server.corrupt_reconciliation and path.endswith("/f.final"))
                    self.reply(200, data + (b"corrupt" if corrupt else b""))
                return
            if query.get("restype") == ["directory"]:
                if path in server.directories:
                    self.reply(409, error="ResourceAlreadyExists")
                elif path.rsplit("/", 1)[0] not in server.directories:
                    self.reply(404, error="ParentNotFound")
                else:
                    server.directories.add(path)
                    self.reply(201)
                return
            if query.get("comp") == ["rename"]:
                if server.deny_rename:
                    self.reply(403, error="AuthorizationPermissionMismatch")
                    return
                source_url = urlsplit(headers.get("x-ms-file-rename-source", ""))
                source = unquote(source_url.path)
                if (source_url.scheme != "https"
                        or source_url.netloc != "testaccount.file.core.windows.net"
                        or headers.get("x-ms-file-rename-replace-if-exists") != "false"):
                    self.reply(400, error="InvalidHeaderValue")
                    return
                if source not in server.files:
                    self.reply(404, error="ResourceNotFound")
                    return
                if path in server.files and not server.allow_replace:
                    self.reply(409, error=server.conflict_error)
                    return
                drop = path.endswith("/f.final") and server.drop_ack
                if not (drop and server.drop_without_commit):
                    server.files[path] = server.files.pop(source)
                if drop:
                    self.close_connection = True
                    self.connection.shutdown(socket.SHUT_RDWR)
                    self.connection.close()
                    return
                self.reply(200)
                return
            if query.get("comp") == ["range"]:
                if path not in server.files:
                    self.reply(404, error="ResourceNotFound")
                    return
                prefix, interval = headers.get("x-ms-range", "").split("=")
                start, end = map(int, interval.split("-"))
                if (prefix != "bytes" or headers.get("x-ms-write") != "update"
                        or len(body) > probe.MAX_RANGE or len(body) != end - start + 1
                        or start < 0 or end >= len(server.files[path])):
                    self.reply(400, error="InvalidRange")
                    return
                server.files[path][start:end + 1] = body
                self.reply(201)
                return
            if (headers.get("x-ms-type") != "file"
                    or path.rsplit("/", 1)[0] not in server.directories):
                self.reply(400, error="InvalidCreate")
                return
            server.files[path] = bytearray(int(headers["x-ms-content-length"]))
            self.reply(201)


class HarnessTests(unittest.TestCase):
    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), FakeFileREST)
        self.server.lock = threading.Lock()
        self.server.calls = []
        self.server.files = {"/testshare/outside": bytearray(b"untouched")}
        self.server.directories = {"/testshare/qualification"}
        self.server.inject_status = None
        self.server.corrupt_reads = False
        self.server.corrupt_reconciliation = False
        self.server.leak_partial = False
        self.server.allow_replace = False
        self.server.deny_rename = False
        self.server.drop_ack = False
        self.server.drop_without_commit = False
        self.server.missing_error = "ResourceNotFound"
        self.server.conflict_error = "ResourceAlreadyExists"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.addCleanup(self.stop_server)
        self.env = patch.dict(os.environ, {"VLITE_FILEREST_TOKEN": "local-test-token"})
        self.env.start()
        self.addCleanup(self.env.stop)
        self.target = probe.Target("testaccount", "testshare", "qualification")
        self.records = []
        self.client = probe.Client(self.target, self.connection)
        self.harness = probe.Harness(self.client, self.records.append)

    def stop_server(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)

    def connection(self, host, timeout):
        self.assertEqual(host, "testaccount.file.core.windows.net")
        return http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=timeout)

    def test_all_probes_and_evidence(self):
        self.harness.run()
        self.assertEqual([record["probe"] for record in self.records], list("abcdef"))
        self.assertTrue(all(record["outcome"] == "passed" for record in self.records))
        for record in self.records:
            self.assertTrue(record["requests"])
            for request in record["requests"]:
                self.assertIsNotNone(request["status"])
                self.assertIsNotNone(request["request_id"])
                uuid.UUID(request["client_request_id"])
        self.assertNotIn("local-test-token", json.dumps(self.records))
        self.assertEqual(self.server.files["/testshare/outside"], b"untouched")
        self.assertTrue(all(call[1].startswith("/testshare/qualification/")
                            for call in self.server.calls))
        self.assertTrue(all(call[0] != "DELETE" for call in self.server.calls))
        ranges = [call for call in self.server.calls if call[2].get("comp") == ["range"]]
        self.assertTrue(any(call[4] == probe.MAX_RANGE for call in ranges))
        self.assertTrue(any(call[3]["x-ms-range"].startswith("bytes=4194304-")
                            for call in ranges))
        self.assertTrue(all(0 < call[4] <= probe.MAX_RANGE for call in ranges))
        self.assertEqual(self.records[2]["observed"]["before_sha256"],
                         self.records[2]["observed"]["after_sha256"])
        race = [request["status"] for request in self.records[3]["requests"]
                if request["query"] == "comp=rename"]
        self.assertEqual(sorted(race), [200, 409])
        self.assertEqual(self.records[4]["observed"]["final_absent_at_checkpoints"], 4)
        self.assertEqual(self.records[5]["observed"]["fault"],
                         "simulated_lost_application_acknowledgement")

    def test_lost_rename_response_is_reconciled_without_retry(self):
        self.server.drop_ack = True
        self.harness.run()
        record = self.records[-1]
        self.assertEqual(record["observed"]["fault"], "transport_outcome_unknown")
        renames = [request for request in record["requests"]
                   if request["query"] == "comp=rename"]
        self.assertEqual(len(renames), 1)
        self.assertTrue(renames[0]["transport_error"])
        self.assertIsNone(renames[0]["status"])
        self.assertEqual(record["observed"]["reconciled"], "installed")

    def test_unknown_outcome_without_commit_fails_closed(self):
        self.server.drop_ack = True
        self.server.drop_without_commit = True
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
            self.harness.run()
        self.assertEqual(self.records[-1]["probe"], "f")
        self.assertEqual(self.records[-1]["outcome"], "failed")

    def test_reconciliation_requires_matching_hash(self):
        self.server.drop_ack = True
        self.server.corrupt_reconciliation = True
        with self.assertRaisesRegex(probe.ProbeFailure, "content_mismatch"):
            self.harness.run()
        self.assertEqual(self.records[-1]["probe"], "f")
        self.assertEqual(self.records[-1]["outcome"], "failed")

    def test_known_error_with_lost_body_is_not_reconciled_as_success(self):
        self.client.create_directory(self.harness.root)
        with patch.object(self.client, "rename", side_effect=probe.TransportFailure(500)):
            with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
                self.harness.probe_f()
        self.assertEqual([call[1] for call in self.server.calls if call[0] == "GET"],
                         ["/testshare/" + self.harness.path("f.stage")] * 2)

    def test_owner_denial_is_evidence_not_a_collision_or_a_retry(self):
        self.server.deny_rename = True
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
            self.harness.run()
        record = self.records[-1]
        self.assertEqual((record["probe"], record["outcome"]), ("b", "failed"))
        request, = record["requests"]
        self.assertEqual((request["query"], request["status"], request["service_error"],
                          request["api_version"]),
                         ("comp=rename", 403, "AuthorizationPermissionMismatch", probe.VERSION))

    def test_corrupt_contender_is_not_renamed_after_range_acks(self):
        self.client.create_directory(self.harness.root)
        self.server.corrupt_reads = True
        with self.assertRaisesRegex(probe.ProbeFailure, "content_mismatch"):
            self.harness.probe_d()
        self.assertFalse(any(call[2].get("comp") == ["rename"] for call in self.server.calls))

    def test_replace_capable_operations_never_target_final_names(self):
        final = self.harness.path("b.final")
        with self.assertRaisesRegex(probe.ProbeFailure, "stage_path_required"):
            self.client.create(final, 1)
        with self.assertRaisesRegex(probe.ProbeFailure, "stage_path_required"):
            self.client.upload_range(final, 0, b"x")
        self.assertEqual(self.server.calls, [])

    def test_create_preserves_an_occupied_staging_name(self):
        self.client.create_directory(self.harness.root)
        stage = self.harness.path("taken.stage")
        self.harness.stage(stage, b"existing bytes")
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
            self.client.create(stage, 1)
        self.assertEqual(self.client.get(stage), b"existing bytes")

    def test_unexpected_status_stops_without_retry(self):
        for status in (202, 302, 401, 403, 429, 500):
            with self.subTest(status=status):
                self.server.inject_status = status
                with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
                    self.harness.run()
                self.assertEqual(self.records[-1]["probe"], "a")
                self.assertEqual(self.records[-1]["outcome"], "failed")
        self.assertEqual(len(self.server.calls), 6)

    def test_corrupt_readback_fails_hash_verification(self):
        self.server.corrupt_reads = True
        with self.assertRaisesRegex(probe.ProbeFailure, "content_mismatch"):
            self.harness.run()
        self.assertEqual(len(self.records), 1)
        self.assertEqual(self.records[0]["outcome"], "failed")

    def test_broken_no_replace_semantics_fail(self):
        self.server.allow_replace = True
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
            self.harness.run()
        self.assertEqual(self.records[-1]["probe"], "c")
        self.assertEqual(self.records[-1]["outcome"], "failed")

    def test_race_with_two_winners_fails(self):
        self.client.create_directory(self.harness.root)
        self.server.allow_replace = True
        with self.assertRaisesRegex(probe.ProbeFailure, "race_requires_exactly_one_winner"):
            self.harness.probe_d()

    def test_visible_partial_final_fails(self):
        self.server.leak_partial = True
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_http_status"):
            self.harness.run()
        self.assertEqual(self.records[-1]["probe"], "e")
        self.assertEqual(self.records[-1]["outcome"], "failed")

    def test_live_cli_uses_local_client_and_returns_evidence(self):
        output = io.StringIO()
        args = ["--account", "testaccount", "--share", "testshare",
                "--prefix", "qualification", "--confirm-target", "testaccount/testshare",
                "--live"]
        with patch.object(probe, "Client", return_value=self.client), redirect_stdout(output):
            self.assertEqual(probe.main(args), 0)
        records = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual([record["probe"] for record in records], list("abcdef"))
        self.assertNotIn("local-test-token", output.getvalue())

    def test_live_cli_passes_private_endpoint_address_to_client(self):
        output = io.StringIO()
        args = ["--account", "testaccount", "--share", "testshare",
                "--prefix", "qualification", "--confirm-target", "testaccount/testshare",
                "--connect-ip", "10.245.1.4", "--live"]
        with patch.object(probe, "Client", return_value=self.client) as client, \
                redirect_stdout(output):
            self.assertEqual(probe.main(args), 0)
        client.assert_called_once_with(
            probe.Target("testaccount", "testshare", "qualification"),
            connect_ip="10.245.1.4",
        )

    def test_wrong_conflict_error_is_not_a_passing_refusal(self):
        self.server.conflict_error = "SharingViolation"
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_service_error"):
            self.harness.run()
        self.assertEqual(self.records[-1]["probe"], "c")

    def test_wrong_not_found_error_is_not_a_passing_absence(self):
        self.server.missing_error = "ParentNotFound"
        with self.assertRaisesRegex(probe.ProbeFailure, "unexpected_service_error"):
            self.harness.run()
        self.assertEqual(self.records[-1]["probe"], "a")

    def test_paths_and_rename_sources_cannot_escape_prefix(self):
        for path in ("outside", "qualification-other/file", "qualification",
                     "qualification/../outside", "qualification/%2e%2e/outside",
                     "qualification\\outside", "/qualification/file",
                     "qualification/file?comp=rename", "qualification/file."):
            with self.subTest(path=path):
                with self.assertRaises(probe.ProbeFailure):
                    self.client.get(path)
                with self.assertRaises(probe.ProbeFailure):
                    self.client.rename(path, "qualification/final")
                with self.assertRaises(probe.ProbeFailure):
                    self.client.rename("qualification/stage", path)
        self.assertEqual(self.server.calls, [])

    def test_range_limit_checked_before_io(self):
        for offset, body in ((0, b""), (-1, b"x"), (0, b"x" * (probe.MAX_RANGE + 1))):
            with self.assertRaisesRegex(probe.ProbeFailure, "invalid_range"):
                self.client.upload_range("qualification/stage", offset, body)
        self.assertEqual(self.server.calls, [])


class CLITests(unittest.TestCase):
    ARGS = ["--account", "testaccount", "--share", "testshare",
            "--prefix", "qualification/nested", "--confirm-target", "testaccount/testshare"]

    def invoke(self, args):
        output = io.StringIO()
        with redirect_stdout(output):
            result = probe.main(args)
        return result, [json.loads(line) for line in output.getvalue().splitlines()]

    def test_dry_run_does_not_read_token_or_construct_client(self):
        original_get = os.environ.get

        def guarded_get(key, *args):
            if key == "VLITE_FILEREST_TOKEN":
                raise AssertionError("token read forbidden")
            return original_get(key, *args)

        with patch.object(probe, "Client", side_effect=AssertionError("network forbidden")), \
                patch.object(probe.os.environ, "get", side_effect=guarded_get):
            result, records = self.invoke(self.ARGS)
        self.assertEqual(result, 0)
        self.assertEqual(records[0]["mode"], "dry-run")
        self.assertFalse(records[0]["network_io"])
        self.assertEqual(len(records[0]["probes"]), 6)

    def test_confirmation_is_required_in_both_modes(self):
        for suffix in ([], ["--live"]):
            with patch.object(probe, "Client", side_effect=AssertionError("network forbidden")):
                result, records = self.invoke(self.ARGS[:-1] + ["wrong/share"] + suffix)
            self.assertEqual(result, 1)
            self.assertEqual(records[-1]["error"], "confirm_target_mismatch")

    def test_live_requires_environment_token(self):
        with patch.dict(os.environ, {}, clear=True):
            result, records = self.invoke(self.ARGS + ["--live"])
        self.assertEqual(result, 1)
        self.assertEqual(records[-1]["error"], "missing_or_invalid_VLITE_FILEREST_TOKEN")

    def test_invalid_targets_are_rejected_without_network(self):
        for account, share, prefix in (
                ("evil.example", "testshare", "qualification"),
                ("testaccount", "share/other", "qualification"),
                ("testaccount", "testshare", ""),
                ("testaccount", "testshare", "../qualification"),
                ("testaccount", "testshare", "qualification/"),
                ("testaccount", "testshare", "qualification//nested")):
            with self.subTest(prefix=prefix):
                with self.assertRaises(probe.ProbeFailure):
                    probe.Target(account, share, prefix)

    def test_connect_ip_requires_private_ipv4(self):
        for address in ("not-an-ip", "8.8.8.8", "127.0.0.1", "fe80::1"):
            with self.subTest(address=address), \
                    redirect_stdout(io.StringIO()), patch("sys.stderr", new_callable=io.StringIO):
                with self.assertRaises(SystemExit) as error:
                    probe.main(self.ARGS + ["--connect-ip", address])
            self.assertEqual(error.exception.code, 2)

    def test_all_target_arguments_are_required(self):
        for flag in ("--account", "--share", "--prefix", "--confirm-target"):
            index = self.ARGS.index(flag)
            with redirect_stdout(io.StringIO()), patch("sys.stderr", new_callable=io.StringIO):
                with self.assertRaises(SystemExit) as error:
                    probe.main(self.ARGS[:index] + self.ARGS[index + 2:])
            self.assertEqual(error.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
