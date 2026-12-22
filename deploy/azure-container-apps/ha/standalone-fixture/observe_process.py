"""Synthetic Linux cutovers only. Parent-side process bounds, not fleet qualification."""

from collections import Counter
import hashlib
import io
import json
import os
from pathlib import Path
import re
import secrets
import select
import signal
import subprocess
import sys
import time

MAX_LAUNCHES = 4096
MAX_CHALLENGES = 100_000
# Opt-in synthetic hold of the outgoing writer's parent after its native child
# exits: 5 s below the earliest kill that three 30 s liveness failures allow.
# Not a timing guarantee: the platform may still stop or restart earlier.
HOLD_SECONDS = 55
STRICT_GATEWAY = ["gateway", "--config", "/run/vlite/gateway.json", "--require-reader-only-qualification"]
# ITEM-010: the native gateway's own pin flag, only directly after the strict one.
GATEWAY_CONFIG_PIN = "--require-gateway-config-pin"


def binding(args, env):
    app = env["CONTAINER_APP_NAME"]
    revision = env["CONTAINER_APP_REVISION"]
    replica = env["CONTAINER_APP_REPLICA_NAME"]
    deployment = env["VLITE_HA_PROJECTION_DEPLOYMENT_ID"]
    role = env["VLITE_HA_PROJECTION_ROLE"]
    generation = env["VLITE_HA_PROJECTION_GENERATION"]
    gateway = args in (STRICT_GATEWAY, [*STRICT_GATEWAY, GATEWAY_CONFIG_PIN])
    writer = args[:3] == ["/data/vectors.vlite", "--serve-mode", "writer"]
    if not ((role == "gateway" and gateway) or (role == "writer" and writer)):
        raise ValueError("unexpected fixture command")
    if (app != env["VLITE_HA_PROJECTION_APP_NAME"]
            or not re.fullmatch(r"[1-9][0-9]{0,9}", generation) or int(generation) > 2147483647
            or not re.fullmatch(r"ha-(?:sa|si)-[a-z0-9-]{1,26}", app)
            or not re.fullmatch(r"ha-(?:sa|si)-[a-z0-9-]{1,57}", deployment)
            or not re.fullmatch(re.escape(app) + r"--[a-z0-9-]{1,60}", revision)
            or not re.fullmatch(re.escape(revision) + r"-[a-z0-9-]{1,120}", replica)):
        raise ValueError("unexpected fixture identity")
    return dict(deployment=deployment, role=role, app=app, revision=revision, replica=replica,
                generation=int(generation))


def stamp():
    return dict(wall_ns=time.time_ns(), monotonic_ns=time.monotonic_ns(),
                boottime_ns=time.clock_gettime_ns(time.CLOCK_BOOTTIME))


def record(stream, kind, **fields):
    line = json.dumps(dict(kind=kind, **fields), separators=(",", ":")) + "\n"
    stream.write(line)
    stream.flush()
    os.fsync(stream.fileno())
    return line.encode("ascii")


def sync_directory(directory):
    fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("ambiguous record")
    return obj


class ChildPipe(io.RawIOBase):
    """Give a pending Python stop handler a turn even while stderr is quiet."""

    def __init__(self, pipe):
        self.pipe = pipe
        self.poller = select.poll()
        self.poller.register(pipe, select.POLLIN)

    def readable(self):
        return True

    def readinto(self, buffer):
        # A signal just before a blocking read need not interrupt it. Poll
        # before every raw read, including those inside a partial readline.
        while not self.poller.poll(100):
            pass
        return self.pipe.readinto(buffer)


def drain(stream, gateway):
    # Consume the entire pipe, not the last N ACA log messages. No native
    # output, configuration or arguments are copied into the receipts.
    started = shutdown = fallbacks = unparsed = drain_timeouts = 0
    for line in iter(lambda: stream.readline(65537), b""):
        if len(line) > 65536 or not line.endswith(b"\n"):
            unparsed += 1
            continue
        try:
            entry = json.loads(line, object_pairs_hook=unique)
        except (ValueError, RecursionError):
            entry = None
        event = entry.get("event") if isinstance(entry, dict) else None
        if (not isinstance(event, str) or (event == "server_shutdown" and not started)
                or (event == "gateway_reader_fallback" and (not started or shutdown))):
            unparsed += 1
        started += event == ("gateway_started" if gateway else "server_start")
        shutdown += event == "server_shutdown"
        drain_timeouts += event == "drain_timeout"
        if event == "gateway_reader_fallback":
            fallbacks += 1
            print('{"event":"gateway_reader_fallback"}', file=sys.stderr, flush=True)
    counts = dict(started=started, shutdown=shutdown, unparsed=unparsed)
    if gateway:
        counts["drain_timeouts"] = drain_timeouts
        counts["fallbacks"] = fallbacks if not (unparsed or drain_timeouts) and started == shutdown == 1 else None
    return counts


def challenge(directory):
    path = directory.parent / "writer-challenge"
    if path.is_symlink() or path.stat().st_size != 32 or not path.is_file():
        raise ValueError("invalid writer challenge")
    with path.open("rb") as stream:
        token = stream.read(33)
    if not re.fullmatch(rb"[0-9a-f]{32}", token):
        raise ValueError("invalid writer challenge")
    return token.decode("ascii")


def permit_directory(root, role):
    directory = root / role
    if (root.is_symlink() or not root.is_mount() or directory.is_symlink() or not directory.is_dir()
            or not os.statvfs(directory).f_flag & os.ST_RDONLY):
        raise ValueError("expected a separate read-only launch ledger")
    return directory


def hold_after_exit(stopped):
    stops = {signal.SIGINT, signal.SIGTERM}
    # Blocking runs any stop handler already due, so stopped() sees it; later
    # stops stay pending for the wait below, which takes them and ends the hold.
    previous = signal.pthread_sigmask(signal.SIG_BLOCK, stops)
    try:
        deadline = time.clock_gettime(time.CLOCK_BOOTTIME) + HOLD_SECONDS
        while not stopped():
            remaining = deadline - time.clock_gettime(time.CLOCK_BOOTTIME)
            # sigtimedwait times out on a clock that omits suspend: re-read BOOTTIME each second.
            if remaining <= 0 or signal.sigtimedwait(stops, min(remaining, 1.0)) is not None:
                return
    finally:
        signal.pthread_sigmask(signal.SIG_SETMASK, previous)


def observe(directory, identity, command, *, causal=False, permits=None, hold=False):
    if causal and identity["role"] != "writer":
        raise ValueError("only the writer uses sampler challenges")
    if hold and (not causal or permits is None):
        raise ValueError("only the gated causal writer may hold after exit")
    registration = {"challenge": challenge(directory)} if causal else {}
    if permits is not None:
        registration["ledger"] = True
    launch = secrets.token_hex(16)
    child = None
    pending = None
    stopped = False

    def forward(signum, _frame):
        nonlocal pending, stopped
        stopped = True
        if child is None:
            pending = signum
        else:
            child.send_signal(signum)

    previous = {sig: signal.signal(sig, forward) for sig in (signal.SIGINT, signal.SIGTERM)}
    try:
        with (directory / (launch + ".jsonl")).open("x", encoding="ascii") as stream:
            line = record(stream, "registered", schema="vlite.cutover-process/1", launch=launch,
                          **identity, **registration, at=stamp())
            # A lost directory entry would hide a short-lived replica.
            sync_directory(directory)
            # Do not credit time spent waiting for permission to the writer hold.
            before = stamp()
            if permits is not None:
                permit = permits / (launch + ".jsonl")
                deadline = time.clock_gettime(time.CLOCK_BOOTTIME) + 60
                # Avoid an NFS negative lookup before the collector publishes the name.
                while permit.name not in os.listdir(permits):
                    if pending is not None:
                        return 128 + pending
                    if time.clock_gettime(time.CLOCK_BOOTTIME) >= deadline:
                        raise ValueError("missing launch permit")
                    time.sleep(.05)
                if receipt_bytes(permit) != line or time.clock_gettime(time.CLOCK_BOOTTIME) >= deadline:
                    raise ValueError("inconsistent launch permit")
            if pending is not None:
                return 128 + pending
            child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, bufsize=0,
                                     start_new_session=True)
            after = stamp()
            if pending is not None:
                child.send_signal(pending)
            with child.stderr, io.BufferedReader(ChildPipe(child.stderr)) as stream_err:
                record(stream, "launched", before=before, after=after, pid=child.pid)
                counts = drain(stream_err, identity["role"] == "gateway")
            code = child.wait()
            if causal:
                counts["challenge"] = challenge(directory)
            record(stream, "exited", after=stamp(), returncode=code, **counts)
        # Only after the drained, reaped and synchronized exit receipt, and never
        # after an operator stop. Exit code 1 alone does not prove a planned cut.
        if (hold and not stopped and code == 1 and counts["started"] == counts["shutdown"] == 1
                and not counts["unparsed"]):
            hold_after_exit(lambda: stopped)
        return code if code >= 0 else 128 - code
    finally:
        if child is not None and child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def receipt_bytes(path):
    if path.is_symlink() or not path.is_file() or not re.fullmatch(r"[0-9a-f]{32}\.jsonl", path.name):
        raise ValueError("unexpected receipt entry")
    with path.open("rb") as stream:
        data = stream.read(8193)
    if len(data) > 8192:
        raise ValueError("oversized process receipt")
    return data


def check_expected(expected):
    if (set(expected) != {"deployment", "app", "role", "revision", "generation", "server_sha256"}
            or any(not isinstance(v, str) or not v for k, v in expected.items() if k != "generation")
            or expected["role"] not in ("gateway", "writer")
            or type(expected["generation"]) is not int or not 0 < expected["generation"] <= 2147483647
            or not re.fullmatch(r"[0-9a-f]{64}", expected["server_sha256"])):
        raise ValueError("invalid expected process identity")


def check_clock(t):
    if (not isinstance(t, dict) or set(t) != {"wall_ns", "monotonic_ns", "boottime_ns"}
            or any(type(v) is not int or v <= 0 for v in t.values())):
        raise ValueError("invalid process clock samples")


def check_registration(row, name, expected):
    replica = row.get("replica")
    if (not isinstance(replica, str)
            or not re.fullmatch(re.escape(expected["revision"]) + r"-[a-z0-9-]{1,120}", replica)
            or type(row.get("generation")) is not int
            or row != dict(kind="registered", schema="vlite.cutover-process/1", launch=name,
                           replica=replica, at=row.get("at"), **expected)):
        raise ValueError("inconsistent process registration")
    return replica


class LaunchLedger:
    """One independent collector per role, with exclusive write access to permits."""

    def __init__(self, permits, expected, *, causal=False, grants=None):
        """Live over a fresh permit directory, or offline: recheck retained grants and close."""
        check_expected(expected)
        if (permits.is_symlink() or not permits.is_dir()
                or (any(permits.iterdir()) if grants is None else not isinstance(grants, dict))
                or (causal and expected["role"] != "writer")):
            raise ValueError("expected a fresh launch ledger")
        self.permits = permits
        self.expected = dict(expected)
        self.causal = causal
        self.starts = {}
        self.roster = Counter()
        self.active = True
        self.closed = False
        if grants is not None:
            for name, grant in grants.items():
                # Bound retained input as receipt_bytes bounds live reads, before parsing.
                if not isinstance(grant, str) or len(grant) > 8192 or not re.fullmatch(r"[0-9a-f]{32}\.jsonl", name):
                    raise ValueError("invalid retained launch grant")
                self._grant(Path(name), grant.encode("ascii"))
            self.close()

    def collect(self, directory):
        if not self.active:
            raise ValueError("launch ledger stopped")
        # A failed scan or publication invalidates the entire run.
        self.active = False
        with os.scandir(directory) as entries:
            for index, entry in enumerate(entries):
                if index >= MAX_LAUNCHES:
                    raise ValueError("too many launch requests")
                path = Path(entry.path)
                if path.name in self.starts:
                    continue
                data = receipt_bytes(path)
                if b"\n" not in data:
                    continue
                self._grant(path, data)
                temporary = self.permits / (path.name + ".tmp")
                with temporary.open("xb") as stream:
                    stream.write(data)
                    stream.flush()
                    os.fsync(stream.fileno())
                temporary.rename(self.permits / path.name)
                sync_directory(self.permits)
        self.active = True

    def _grant(self, path, data):
        if len(self.starts) >= MAX_LAUNCHES or data.index(b"\n") != len(data) - 1:
            raise ValueError("cannot grant a retrospective launch")
        row = json.loads(data, object_pairs_hook=unique)
        if not isinstance(row, dict) or row.pop("ledger", None) is not True:
            raise ValueError("missing launch request")
        if self.causal:
            nonce = row.pop("challenge", None)
            if not isinstance(nonce, str) or not re.fullmatch(r"[0-9a-f]{32}", nonce):
                raise ValueError("invalid writer challenge")
        replica = check_registration(row, path.stem, self.expected)
        check_clock(row["at"])
        self.starts[path.name] = data
        self.roster[replica] += 1

    @classmethod
    def replay(cls, permits, expected, grants, *, causal=False):
        """Offline: recheck JSON-loaded grants as collected, then close over the real permits."""
        if not isinstance(grants, dict):
            raise ValueError("invalid retained launch grants")
        return cls(permits, expected, causal=causal, grants=grants)

    def close(self):
        if not self.active or not self.starts:
            raise ValueError("invalid or empty launch ledger")
        self.active = False
        count = 0
        with os.scandir(self.permits) as entries:
            for entry in entries:
                if self.starts.get(entry.name) != receipt_bytes(Path(entry.path)):
                    raise ValueError("launch permit changed")
                count += 1
        if count != len(self.starts):
            raise ValueError("missing launch permits")
        self.closed = True
        return dict(self.roster)


class WriterWitness:
    """Single sampler thread; retain this ledger outside the shared mount."""

    def __init__(self, root):
        self.root = root
        self.published = {}
        self.observed = {}
        self.last_ns = 0
        self.valid = True

    @classmethod
    def replay(cls, published, observed):
        """Offline: check JSON-loaded sampler maps. Without a root, collect and publish are refused."""
        witness = cls(None)
        if (not isinstance(published, dict) or not 0 < len(published) <= MAX_CHALLENGES
                or not isinstance(observed, dict) or len(observed) > MAX_LAUNCHES):
            raise ValueError("invalid retained writer witness")
        for token, now in published.items():
            # Publication order is insertion order on one non-decreasing sampler clock.
            if not re.fullmatch(r"[0-9a-f]{32}", token) or type(now) is not int or now < max(witness.last_ns, 1):
                raise ValueError("invalid or out-of-order writer challenge")
            witness.published[token] = witness.last_ns = now
        for stem, seen in observed.items():
            if (not re.fullmatch(r"[0-9a-f]{32}", stem) or not isinstance(seen, dict)
                    or list(seen) not in ([], ["launch"], ["launch", "exit"])):
                raise ValueError("invalid writer observation")
            retained = witness.observed[stem] = {}
            for event, pair in seen.items():
                if (not isinstance(pair, list) or len(pair) != 2 or not isinstance(pair[0], str)
                        or not re.fullmatch(r"[0-9a-f]{64}", pair[0]) or type(pair[1]) is not int
                        or not 0 < retained.get("launch", (None, 1))[1] <= pair[1]):
                    raise ValueError("invalid or out-of-order writer observation")
                retained[event] = tuple(pair)
        return witness

    def _now(self):
        now = time.monotonic_ns()
        if now <= 0 or now < self.last_ns:
            raise ValueError("invalid sampler clock")
        self.last_ns = now
        return now

    def publish(self):
        # The writer reads the latest available nonce once, never waiting
        # for the sampler. A stale read can only widen the uncertainty.
        if self.root is None:
            raise ValueError("offline writer witness cannot publish")
        if not self.valid or len(self.published) >= MAX_CHALLENGES:
            self.valid = False
            raise ValueError("invalid or exhausted writer witness")
        self.valid = False
        token = secrets.token_hex(16)
        if token in self.published:
            raise ValueError("duplicate writer challenge")
        temporary = self.root / ("challenge-" + token)
        self.published[token] = self._now()
        with temporary.open("xb") as stream:
            stream.write(token.encode("ascii"))
        temporary.replace(self.root / "writer-challenge")
        self.valid = True

    def collect(self):
        if self.root is None:
            raise ValueError("offline writer witness cannot collect")
        if not self.valid:
            raise ValueError("invalid writer witness")
        self.valid = False
        with os.scandir(self.root / "writer") as entries:
            for entry in entries:
                path = Path(entry.path)
                if path.stem not in self.observed and len(self.observed) >= MAX_LAUNCHES:
                    raise ValueError("too many writer receipts")
                seen = self.observed.setdefault(path.stem, {})
                data = receipt_bytes(path)
                now = self._now()
                # An in-progress line is not an observation of that event.
                lines = data.split(b"\n")
                for n, event in ((2, "launch"), (3, "exit")):
                    if len(lines) <= n:
                        if event in seen:
                            raise ValueError("writer receipt truncated")
                        break
                    digest = hashlib.sha256(b"\n".join(lines[:n]) + b"\n").hexdigest()
                    if seen.setdefault(event, (digest, now))[0] != digest:
                        raise ValueError("writer receipt changed")
        self.valid = True

    def bounds(self, name, data, registration, exit_row):
        seen = self.observed.get(name, {})
        bounds = {}
        prefix = b"".join(data.splitlines(keepends=True)[:2])
        for event, row, content in (("launch", registration, prefix), ("exit", exit_row, data)):
            token = row.pop("challenge", None)
            if (not isinstance(token, str) or token not in self.published or event not in seen
                    or seen[event][0] != hashlib.sha256(content).hexdigest()
                    or self.published[token] > seen[event][1]):
                raise ValueError("missing or inconsistent writer observation")
            lower = "launch_lower_ns" if event == "launch" else "post_wait_lower_ns"
            bounds[lower] = self.published[token]
            bounds[event + "_upper_ns"] = seen[event][1]
        return bounds


def check_launch_snapshots(roster, snapshots, width):
    """Chronological ARM maps of 1 + restartCount per running replica: lower bounds, never a roster."""
    if not isinstance(snapshots, (list, tuple)) or not snapshots:
        raise ValueError("missing launch snapshots")
    highest = {}
    for snapshot in snapshots:
        if not isinstance(snapshot, dict) or not snapshot or len(snapshot) > width:
            raise ValueError("invalid launch snapshot")
        for replica, count in snapshot.items():
            # Keep each replica's highest count, even across snapshots that omit it.
            if type(count) is not int or not highest.get(replica, 1) <= count <= roster.get(replica, 0):
                raise ValueError("inconsistent launch coverage")
            highest[replica] = count


def reconcile(directory, expected, roster, *, witness=None, snapshots=None, ledger=None):
    """Check one closed role directory against independently supplied starts per replica.

    Optional snapshots: gateway maps of any running replicas, or writer maps
    of the one active ready writer, which then needs both a ledger and witness.
    """
    check_expected(expected)
    gateway = expected.get("role") == "gateway"
    if ((witness is not None and (gateway or not witness.valid))
            or not roster or len(roster) > MAX_LAUNCHES or any(type(n) is not int or n < 1 for n in roster.values())
            or sum(roster.values()) > MAX_LAUNCHES):
        raise ValueError("invalid expected process inventory")
    if ledger is not None and (not ledger.closed or ledger.expected != expected
                               or ledger.roster != roster or ledger.causal != (witness is not None)):
        raise ValueError("launch ledger mismatch")
    if snapshots is not None:
        if not gateway and (ledger is None or witness is None):
            raise ValueError("writer snapshots require a causal launch ledger and witness")
        check_launch_snapshots(roster, snapshots, len(roster) if gateway else 1)
    expected_count = sum(roster.values())
    counts = Counter()
    processes = []
    fallbacks = 0
    # Path.iterdir can materialize the whole directory on older Python.
    with os.scandir(directory) as entries:
        paths = []
        for entry in entries:
            if len(paths) >= expected_count:
                raise ValueError("process inventory mismatch")
            paths.append(Path(entry.path))
    if witness is not None and set(witness.observed) != {path.stem for path in paths}:
        raise ValueError("writer witness inventory mismatch")
    for path in sorted(paths):
        data = receipt_bytes(path)
        if not data.endswith(b"\n") or data.count(b"\n") != 3:
            raise ValueError("incomplete process receipt")
        registration, launch, exit_row = [json.loads(line, object_pairs_hook=unique) for line in data.splitlines()]
        if not all(isinstance(row, dict) for row in (registration, launch, exit_row)):
            raise ValueError("invalid process record")
        if ledger is not None and (registration.pop("ledger", None) is not True
                                   or ledger.starts.get(path.name) != data[:data.index(b"\n") + 1]):
            raise ValueError("launch does not match its independent permit")
        bounds = {} if witness is None else witness.bounds(path.stem, data, registration, exit_row)
        replica = check_registration(registration, path.stem, expected)
        counts[replica] += 1
        if (set(launch) != {"kind", "pid", "before", "after"} or launch["kind"] != "launched"
                or type(launch["pid"]) is not int or launch["pid"] <= 0):
            raise ValueError("invalid child launch")
        fields = {"kind", "after", "started", "shutdown", "unparsed", "returncode"}
        if gateway:
            fields.update(("fallbacks", "drain_timeouts"))
        if (set(exit_row) != fields or exit_row["kind"] != "exited"
                or any(type(exit_row[k]) is not int for k in fields - {"kind", "after"})
                or not 0 <= exit_row["shutdown"] <= exit_row["started"] <= 1 or exit_row["unparsed"] < 0):
            raise ValueError("incomplete child exit")
        if gateway:
            if (exit_row["returncode"] or exit_row["unparsed"] or exit_row["drain_timeouts"] or not exit_row["shutdown"]
                    or exit_row["fallbacks"] < 0):
                raise ValueError("incomplete gateway lifetime")
            fallbacks += exit_row["fallbacks"]
        times = [registration["at"], launch["before"], launch["after"], exit_row["after"]]
        for t in times:
            check_clock(t)
        if any(a[k] > b[k] for a, b in zip(times, times[1:]) for k in a):
            raise ValueError("invalid process clock samples")
        processes.append(dict(launch=path.stem, replica=replica, before_launch=launch["before"],
                              after_launch=launch["after"], exit=exit_row, **bounds))
    if counts != roster:
        raise ValueError("process inventory mismatch")
    return dict(qualified=False, role=expected["role"], processes=processes,
                fallbacks=fallbacks if gateway else None)


def _writer_processes(report, operation_id, start_ns, end_ns):
    processes = report["processes"]
    if (report["role"] != "writer" or not re.fullmatch(r"[0-9a-f]{32}", operation_id)
            or type(start_ns) is not int or type(end_ns) is not int or not 0 < start_ns < end_ns
            or len({p["launch"] for p in processes}) != len(processes)):
        raise ValueError("invalid writer operation or clock coverage")
    return processes


def writer_gap(report, operation_id, start_ns, end_ns, offsets):
    """Bound one journaled operation in the sampler's monotonic domain.

    The caller supplies independently established [min, max] clock offsets
    into that domain, covering each launch's entire lifetime. No inference
    from host names, wall times or receipt order.
    """
    processes = _writer_processes(report, operation_id, start_ns, end_ns)
    if set(offsets) != {p["launch"] for p in processes}:
        raise ValueError("invalid writer operation or clock coverage")
    intervals = []
    for process in processes:
        launch = process["launch"]
        lo, hi = offsets[launch]
        if type(lo) is not int or type(hi) is not int or lo > hi:
            raise ValueError("invalid writer clock bounds")
        before = process["before_launch"]["monotonic_ns"] + lo
        after = process["after_launch"]["monotonic_ns"] + hi
        row = process["exit"]
        earliest_exit = row["after"]["monotonic_ns"] + lo
        latest_exit = row["after"]["monotonic_ns"] + hi
        intervals.append((before, after, earliest_exit, latest_exit, launch))
    return _writer_interval(processes, intervals, operation_id, start_ns, end_ns)


def causal_writer_gap(report, operation_id, start_ns, end_ns):
    """Use only sampler observations of the pre-spawn and post-wait records."""
    processes = _writer_processes(report, operation_id, start_ns, end_ns)
    intervals = []
    for process in processes:
        bounds = tuple(process.get(k) for k in ("launch_lower_ns", "launch_upper_ns", "post_wait_lower_ns", "exit_upper_ns"))
        if (any(type(t) is not int or t <= 0 for t in bounds)
                or not bounds[0] <= bounds[1] <= bounds[3] or not bounds[0] <= bounds[2] <= bounds[3]):
            raise ValueError("invalid causal bounds")
        intervals.append((*bounds, process["launch"]))
    return _writer_interval(processes, intervals, operation_id, start_ns, end_ns)


def _writer_interval(processes, intervals, operation_id, start_ns, end_ns):
    window = []
    for process, interval in zip(processes, intervals, strict=True):
        if interval[3] < start_ns or interval[0] > end_ns:
            continue
        row = process["exit"]
        if row["unparsed"] or row["started"] != row["shutdown"]:
            raise ValueError("incomplete writer lifecycle")
        window.append(interval)
    window.sort()
    if (len(window) < 2 or any(left[3] >= right[0] for left, right in zip(window, window[1:]))
            or not window[0][1] < start_ns < window[0][2]
            or not window[-1][1] < end_ns < window[-1][2]):
        raise ValueError("ambiguous writer interval")
    started = {p["launch"] for p in processes if p["exit"]["started"]}
    if [p[4] for p in window if p[4] in started] != [window[0][4], window[-1][4]]:
        raise ValueError("unexpected writer starts")
    return dict(operation_id=operation_id, predecessor=window[0][4], successor=window[-1][4],
                exit_upper_ns=window[0][3], restart_lower_ns=window[1][0], successor_lower_ns=window[-1][0])


def main():
    binary = Path("/usr/local/bin/vlite-server")
    directory = Path("/measurement/cutover")
    try:
        if os.geteuid() != 10001 or not directory.is_mount():
            raise ValueError("expected non-root fixture with a separate receipt mount")
        args = sys.argv[1:]
        # ITEM-010: a pinned gateway only as the exact ledger-gated strict
        # command, so no ungated or writer launch carries the pin flag.
        if GATEWAY_CONFIG_PIN in args and args != ["--require-launch-ledger", *STRICT_GATEWAY, GATEWAY_CONFIG_PIN]:
            raise ValueError("unexpected gateway configuration pin")
        gated = args[:1] == ["--require-launch-ledger"]
        if gated:
            args = args[1:]
        causal = args[:1] == ["--causal-writer"]
        if causal:
            args = args[1:]
        hold = gated and causal and args[:1] == ["--hold-after-writer-exit"]
        if hold:
            args = args[1:]
        if "--hold-after-writer-exit" in args:
            raise ValueError("unexpected hold request")
        identity = binding(args, os.environ)
        directory = directory / identity["role"]
        if directory.is_symlink() or not directory.is_dir():
            raise ValueError("missing role directory")
        with binary.open("rb") as stream:
            identity["server_sha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
        permits = permit_directory(Path("/measurement/starts"), identity["role"]) if gated else None
        return observe(directory, identity, [str(binary), *args], causal=causal, permits=permits, hold=hold)
    except (KeyError, OSError, ValueError):
        print("cutover_process_observation_failed", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
