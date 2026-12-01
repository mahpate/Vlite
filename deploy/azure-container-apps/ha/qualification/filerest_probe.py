#!/usr/bin/env python3
"""Opt-in FileREST staged-install probes; standard library only.

The share and prefix directory must already exist. All mutations are confined
to a fresh, unguessable run directory beneath prefix. Artifacts are retained
for inspection; nothing is deleted. "Private" means a separate staging name,
not an ACL boundary (Azure Files permissions are inherited).

Example (plan only):
  python filerest_probe.py --account ACCOUNT --share SHARE --prefix probes \
      --confirm-target ACCOUNT/SHARE

Add --live to execute, with VLITE_FILEREST_TOKEN set in the environment.
For a private endpoint without changing VNet DNS, pass --connect-ip; TLS still
validates the storage account hostname.
Probe f simulates losing an acknowledgement at the application boundary; it
also reconciles an actual transport failure, without retrying the rename.
These bounded observations do not prove absence of all possible interleavings.
Rename's documented owner restriction is unresolved for share-scoped OAuth.
Neither backup intent nor a passing REST observation qualifies an SMB handoff.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from email.utils import formatdate
import hashlib
import http.client
import ipaddress
import json
import os
import re
import socket
import ssl
import threading
from urllib.parse import quote
import uuid


VERSION = "2022-11-02"
MAX_RANGE = 4 * 1024 * 1024
PROBES = (
    ("a", "create private stage, upload <=4 MiB ranges, GET and verify SHA-256"),
    ("b", "rename stage to absent final with replace-if-exists=false"),
    ("c", "refuse existing destination and verify its bytes are unchanged"),
    ("d", "race two renames to one destination; require exactly one winner"),
    ("e", "observe final absent while stage is incomplete and abandoned"),
    ("f", "simulate lost acknowledgement; reconcile exact-path GET and SHA-256"),
)
PRIVATE_IPV4_NETWORKS = tuple(map(ipaddress.ip_network, (
    "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16",
)))


def private_ipv4(value):
    try:
        address = ipaddress.IPv4Address(value)
    except ipaddress.AddressValueError as error:
        raise argparse.ArgumentTypeError("must be a private IPv4 address") from error
    if not any(address in network for network in PRIVATE_IPV4_NETWORKS):
        raise argparse.ArgumentTypeError("must be a private IPv4 address")
    return str(address)


class ProbeFailure(Exception):
    pass


class TransportFailure(ProbeFailure):
    def __init__(self, status):
        super().__init__("transport_outcome_unknown")
        self.status = status


class DirectAddressHTTPSConnection(http.client.HTTPSConnection):
    def __init__(self, host, address, timeout):
        self.address = private_ipv4(address)
        self._tls_context = ssl.create_default_context()
        super().__init__(host, timeout=timeout, context=self._tls_context)

    def connect(self):
        self.sock = socket.create_connection((self.address, self.port), self.timeout)
        self.sock = self._tls_context.wrap_socket(self.sock, server_hostname=self.host)


def require(condition, code):
    if not condition:
        raise ProbeFailure(code)


@dataclass(frozen=True)
class Target:
    account: str
    share: str
    prefix: str

    def __post_init__(self):
        require(re.fullmatch(r"[a-z0-9]{3,24}", self.account), "invalid_account")
        require(
            re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{1,61})[a-z0-9]", self.share)
            and "--" not in self.share,
            "invalid_share",
        )
        self.validate_path(self.prefix)

    @staticmethod
    def validate_path(path):
        require(isinstance(path, str) and 0 < len(path) <= 1500, "invalid_path")
        for segment in path.split("/"):
            require(
                re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]{0,254}", segment)
                and not segment.endswith("."),
                "invalid_path",
            )

    def path(self, path):
        self.validate_path(path)
        require(path.startswith(self.prefix + "/"), "outside_prefix")
        return "/" + self.share + "/" + quote(path, safe="/")

    @property
    def host(self):
        return self.account + ".file.core.windows.net"


@dataclass(frozen=True)
class Response:
    status: int
    body: bytes
    error_code: str


class Client:
    def __init__(self, target, connection_factory=None, connect_ip=None):
        self.target = target
        token = os.environ.get("VLITE_FILEREST_TOKEN", "")
        require(
            token and all(33 <= ord(char) <= 126 for char in token),
            "missing_or_invalid_VLITE_FILEREST_TOKEN",
        )
        self._token = token
        if connection_factory is not None:
            self._connection_factory = connection_factory
        elif connect_ip is not None:
            address = private_ipv4(connect_ip)
            self._connection_factory = lambda host, timeout: DirectAddressHTTPSConnection(
                host, address, timeout
            )
        else:
            self._connection_factory = http.client.HTTPSConnection
        self.requests = []
        self._lock = threading.Lock()

    def request(self, method, path, *, query="", headers=None, body=b""):
        url_path = self.target.path(path)
        require(query in ("", "comp=range", "comp=rename", "restype=directory"),
                "invalid_query")
        client_id = str(uuid.uuid4())
        request_headers = dict(headers or {})
        request_headers.update({
            "Authorization": "Bearer " + self._token,
            "x-ms-file-request-intent": "backup",
            "x-ms-version": VERSION,
            "x-ms-date": formatdate(usegmt=True),
            "x-ms-client-request-id": client_id,
            "Content-Length": str(len(body)),
        })
        evidence = {
            "method": method, "path": path, "query": query,
            "client_request_id": client_id, "request_id": None, "status": None,
            "api_version": VERSION, "service_error": None,
        }
        connection = self._connection_factory(self.target.host, timeout=30)
        try:
            connection.request(method, url_path + ("?" + query if query else ""),
                               body=body, headers=request_headers)
            response = connection.getresponse()
            evidence["status"] = response.status
            server_id = response.getheader("x-ms-request-id", "")
            if re.fullmatch(r"[0-9a-fA-F-]{36}", server_id):
                evidence["request_id"] = server_id
            code = response.getheader("x-ms-error-code", "")
            if re.fullmatch(r"[A-Za-z][A-Za-z0-9]{0,127}", code):
                evidence["service_error"] = code
            return Response(response.status, response.read(), code)
        except (OSError, http.client.HTTPException):
            evidence["transport_error"] = True
            raise TransportFailure(evidence["status"]) from None
        finally:
            connection.close()
            with self._lock:
                self.requests.append(evidence)

    @staticmethod
    def expect(response, status, error_code=None):
        require(response.status == status, "unexpected_http_status")
        if error_code is not None:
            require(response.error_code == error_code, "unexpected_service_error")
        return response.body

    def create_directory(self, path):
        self.expect(self.request("PUT", path, query="restype=directory"), 201)

    def create(self, path, size):
        require(path.endswith(".stage"), "stage_path_required")
        # Refuse visible occupants; this GET is not an exclusive-create condition.
        self.absent(path)
        self.expect(self.request("PUT", path, headers={
            "x-ms-type": "file",
            "x-ms-content-length": str(size),
            "x-ms-file-permission": "inherit",
            "x-ms-file-attributes": "None",
            "x-ms-file-creation-time": "now",
            "x-ms-file-last-write-time": "now",
        }), 201)

    def upload_range(self, path, offset, data):
        require(0 < len(data) <= MAX_RANGE and offset >= 0, "invalid_range")
        require(path.endswith(".stage"), "stage_path_required")
        self.expect(self.request("PUT", path, query="comp=range", headers={
            "x-ms-write": "update",
            "x-ms-range": "bytes={}-{}".format(offset, offset + len(data) - 1),
        }, body=data), 201)

    def get(self, path):
        return self.expect(self.request("GET", path), 200)

    def absent(self, path):
        self.expect(self.request("GET", path), 404, "ResourceNotFound")

    def rename(self, source, destination):
        source_url = "https://" + self.target.host + self.target.path(source)
        return self.request("PUT", destination, query="comp=rename", headers={
            "x-ms-file-rename-source": source_url,
            "x-ms-file-rename-replace-if-exists": "false",
        })


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class Harness:
    def __init__(self, client, emit):
        self.client = client
        self.emit = emit
        self.root = client.target.prefix + "/vlite-probe-" + uuid.uuid4().hex
        pattern = b"vlite-filerest-staged-install\n"
        self.data = (pattern * (MAX_RANGE // len(pattern) + 1))[
            :MAX_RANGE] + b"nonzero-tail-for-second-range"

    def path(self, name):
        return self.root + "/" + name

    def verify(self, path, expected):
        observed = self.client.get(path)
        require(len(observed) == len(expected) and sha256(observed) == sha256(expected),
                "content_mismatch")
        return sha256(observed)

    def stage(self, path, data):
        self.client.create(path, len(data))
        for offset in range(0, len(data), MAX_RANGE):
            self.client.upload_range(path, offset, data[offset:offset + MAX_RANGE])
        return self.verify(path, data)

    def probe_a(self):
        self.client.create_directory(self.root)
        return {"sha256": self.stage(self.path("a.stage"), self.data),
                "bytes": len(self.data), "range_limit": MAX_RANGE}

    def probe_b(self):
        self.client.expect(self.client.rename(self.path("a.stage"), self.path("b.final")), 200)
        digest = self.verify(self.path("b.final"), self.data)
        self.client.absent(self.path("a.stage"))
        return {"installed": True, "sha256": digest, "source_absent": True}

    def probe_c(self):
        source = self.path("c.stage")
        self.stage(source, b"must-not-replace-destination")
        before = self.verify(self.path("b.final"), self.data)
        self.client.expect(self.client.rename(source, self.path("b.final")),
                           409, "ResourceAlreadyExists")
        after = self.verify(self.path("b.final"), self.data)
        self.verify(source, b"must-not-replace-destination")
        return {"refused": True, "before_sha256": before, "after_sha256": after,
                "source_preserved": True}

    def probe_d(self):
        sources = [self.path("d-one.stage"), self.path("d-two.stage")]
        contents = [b"first-contender", b"second-contender"]
        destination = self.path("d.final")
        for source, data in zip(sources, contents):
            self.stage(source, data)
        barrier = threading.Barrier(2)

        def contender(source):
            barrier.wait(timeout=30)
            return self.client.rename(source, destination)

        with ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(contender, sources))
        require(sorted(result.status for result in results) == [200, 409],
                "race_requires_exactly_one_winner")
        winner = next(i for i, result in enumerate(results) if result.status == 200)
        self.client.expect(results[1 - winner], 409, "ResourceAlreadyExists")
        digest = self.verify(destination, contents[winner])
        self.client.absent(sources[winner])
        self.verify(sources[1 - winner], contents[1 - winner])
        return {"winners": 1, "winner": winner, "sha256": digest,
                "loser_source_preserved": True}

    def probe_e(self):
        source, final = self.path("e.stage"), self.path("e.final")
        self.client.absent(final)
        self.client.create(source, len(self.data))
        self.client.absent(final)
        self.client.upload_range(source, 0, self.data[:MAX_RANGE])
        self.client.absent(final)
        partial = self.data[:MAX_RANGE] + b"\0" * (len(self.data) - MAX_RANGE)
        self.verify(source, partial)
        self.client.absent(final)
        return {"final_absent_at_checkpoints": 4, "incomplete_stage_retained": True,
                "partial_sha256": sha256(partial)}

    def probe_f(self):
        source, final = self.path("f.stage"), self.path("f.final")
        data = b"exact-path-unknown-outcome-reconciliation"
        self.stage(source, data)
        mode = "simulated_lost_application_acknowledgement"
        try:
            response = self.client.rename(source, final)
        except TransportFailure as error:
            require(error.status in (None, 200), "unexpected_http_status")
            mode = "transport_outcome_unknown"
        else:
            # Mask only a validated success, never an unexpected HTTP status.
            self.client.expect(response, 200)
        digest = self.verify(final, data)
        self.client.absent(source)
        return {"fault": mode, "reconciled": "installed", "exact_path": final,
                "sha256": digest, "rename_retried": False}

    def run(self):
        for name, description in PROBES:
            start = len(self.client.requests)
            record = {"probe": name, "description": description, "run_path": self.root}
            try:
                record["observed"] = getattr(self, "probe_" + name)()
                record["outcome"] = "passed"
            except ProbeFailure as error:
                record.update(outcome="failed", error=str(error))
                raise
            finally:
                record["requests"] = self.client.requests[start:]
                self.emit(record)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--account", required=True)
    parser.add_argument("--share", required=True)
    parser.add_argument("--prefix", required=True, help="existing directory inside the share")
    parser.add_argument("--confirm-target", required=True, help="must equal ACCOUNT/SHARE")
    parser.add_argument("--connect-ip", type=private_ipv4,
                        help="private endpoint IPv4; TLS still validates the account hostname")
    parser.add_argument("--live", action="store_true", help="execute instead of printing a plan")
    args = parser.parse_args(argv)

    def emit(record):
        print(json.dumps(record, sort_keys=True), flush=True)

    try:
        target = Target(args.account, args.share, args.prefix)
        require(args.confirm_target == target.account + "/" + target.share,
                "confirm_target_mismatch")
        if not args.live:
            emit({"mode": "dry-run", "target": args.confirm_target, "prefix": target.prefix,
                  "network_io": False, "artifacts": "retained under a fresh run directory",
                  "prerequisite": "share and prefix directory already exist",
                  "probes": [{"probe": name, "plan": plan} for name, plan in PROBES]})
            return 0
        Harness(Client(target, connect_ip=args.connect_ip), emit).run()
        return 0
    except ProbeFailure as error:
        emit({"outcome": "failed", "error": str(error)})
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
