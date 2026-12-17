"""Synthetic Linux cutovers only. Parent-side process bounds, not fleet qualification."""

from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import signal
import subprocess
import sys
import time

MAX_LAUNCHES = 4096


def binding(args, env):
    app = env["CONTAINER_APP_NAME"]
    revision = env["CONTAINER_APP_REVISION"]
    replica = env["CONTAINER_APP_REPLICA_NAME"]
    deployment = env["VLITE_HA_PROJECTION_DEPLOYMENT_ID"]
    role = env["VLITE_HA_PROJECTION_ROLE"]
    generation = env["VLITE_HA_PROJECTION_GENERATION"]
    gateway = args == ["gateway", "--config", "/run/vlite/gateway.json", "--require-reader-only-qualification"]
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
    stream.write(json.dumps(dict(kind=kind, **fields), separators=(",", ":")) + "\n")
    stream.flush()
    os.fsync(stream.fileno())


def unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("ambiguous record")
    return obj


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


def observe(directory, identity, command):
    launch = secrets.token_hex(16)
    child = None
    pending = None

    def forward(signum, _frame):
        nonlocal pending
        if child is None:
            pending = signum
        else:
            child.send_signal(signum)

    previous = {sig: signal.signal(sig, forward) for sig in (signal.SIGINT, signal.SIGTERM)}
    try:
        with (directory / (launch + ".jsonl")).open("x", encoding="ascii") as stream:
            record(stream, "registered", schema="vlite.cutover-process/1", launch=launch,
                   **identity, at=stamp())
            # A lost directory entry would hide a short-lived replica.
            fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
            try:
                os.fsync(fd)
            finally:
                os.close(fd)
            if pending is not None:
                return 128 + pending
            before = stamp()
            child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                     start_new_session=True)
            after = stamp()
            if pending is not None:
                child.send_signal(pending)
            with child.stderr:
                record(stream, "launched", before=before, after=after, pid=child.pid)
                counts = drain(child.stderr, identity["role"] == "gateway")
            code = child.wait()
            record(stream, "exited", after=stamp(), returncode=code, **counts)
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


def reconcile(directory, expected, roster):
    """Check one closed role directory against independently supplied starts per replica."""
    gateway = expected.get("role") == "gateway"
    if (set(expected) != {"deployment", "app", "role", "revision", "generation", "server_sha256"}
            or expected["role"] not in ("gateway", "writer")
            or type(expected["generation"]) is not int or expected["generation"] <= 0
            or not re.fullmatch(r"[0-9a-f]{64}", expected["server_sha256"])
            or not roster or len(roster) > MAX_LAUNCHES or any(type(n) is not int or n < 1 for n in roster.values())
            or sum(roster.values()) > MAX_LAUNCHES):
        raise ValueError("invalid expected process inventory")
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
    for path in sorted(paths):
        if (path.is_symlink() or not path.is_file() or not re.fullmatch(r"[0-9a-f]{32}\.jsonl", path.name)):
            raise ValueError("unexpected receipt entry")
        with path.open("rb") as stream:
            data = stream.read(8193)
        if len(data) > 8192 or not data.endswith(b"\n") or data.count(b"\n") != 3:
            raise ValueError("incomplete process receipt")
        registration, launch, exit_row = [json.loads(line, object_pairs_hook=unique) for line in data.splitlines()]
        if not all(isinstance(row, dict) for row in (registration, launch, exit_row)):
            raise ValueError("invalid process record")
        replica = registration.get("replica")
        if (not isinstance(replica, str) or replica not in roster
                or not re.fullmatch(re.escape(expected["revision"]) + r"-[a-z0-9-]{1,120}", replica)
                or type(registration.get("generation")) is not int
                or registration != dict(kind="registered", schema="vlite.cutover-process/1", launch=path.stem,
                                        replica=replica, at=registration.get("at"), **expected)):
            raise ValueError("inconsistent process registration")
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
        clocks = {"wall_ns", "monotonic_ns", "boottime_ns"}
        if (any(not isinstance(t, dict) or set(t) != clocks or
                any(type(v) is not int or v <= 0 for v in t.values()) for t in times)
                or any(a[k] > b[k] for a, b in zip(times, times[1:]) for k in clocks)):
            raise ValueError("invalid process clock samples")
        processes.append(dict(launch=path.stem, replica=replica, before_launch=launch["before"],
                              after_launch=launch["after"], exit=exit_row))
    if counts != roster:
        raise ValueError("process inventory mismatch")
    return dict(qualified=False, role=expected["role"], processes=processes,
                fallbacks=fallbacks if gateway else None)


def writer_gap(report, operation_id, start_ns, end_ns, offsets):
    """Bound one journaled operation in the sampler's monotonic domain.

    The caller supplies independently established [min, max] clock offsets
    into that domain, covering each launch's entire lifetime. No inference
    from host names, wall times or receipt order.
    """
    processes = report["processes"]
    if (report["role"] != "writer" or not re.fullmatch(r"[0-9a-f]{32}", operation_id)
            or type(start_ns) is not int or type(end_ns) is not int or not 0 < start_ns < end_ns
            or set(offsets) != {p["launch"] for p in processes} or len(offsets) != len(processes)):
        raise ValueError("invalid writer operation or clock coverage")
    window = []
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
        if latest_exit < start_ns or before > end_ns:
            continue
        if row["unparsed"] or row["started"] != row["shutdown"]:
            raise ValueError("incomplete writer lifecycle")
        window.append((before, after, earliest_exit, latest_exit, launch))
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
        identity = binding(sys.argv[1:], os.environ)
        directory = directory / identity["role"]
        if directory.is_symlink() or not directory.is_dir():
            raise ValueError("missing role directory")
        with binary.open("rb") as stream:
            identity["server_sha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
        return observe(directory, identity, [str(binary), *sys.argv[1:]])
    except (KeyError, OSError, ValueError):
        print("cutover_process_observation_failed", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
