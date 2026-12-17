#!/usr/bin/env python3
"""Standalone ACA fixture: complete LOCAL topology qualification (TEST-ONLY).

Runs the fixture's own bootstrap.sh and assert.ps1 against real local processes
that mirror the rendered ACA apps and Jobs (same server flags, same trust,
gateway, reader and archive-policy documents), with Azurite as the Blob store and
a native Linux directory in place of the NFS share:

  writer   restart loop on one fixed loopback port (emulates ACA restarting the
           container after the frozen writer exits; restarts refuse while frozen)
  reader   one process for the whole run (rollover must not restart it)
  gateway  one process for the whole run

Flow: bootstrap init, writer claim (epoch 1), reader ready, bootstrap route
(read_routing readers, epoch 1), gateway; assert seed, churn, reader/1; then a
MANUAL cycle (freeze, writer exits, run --writer-stopped confirmed, the loop
restarts the writer, finalize) and a SCHEDULED cycle (maintenance scheduled with
production defaults, the writer restarted by the loop), each followed by assert
verify (gateway/writer continuity) and assert reader (reader-backed evidence).
Every cycle asserts a finalized journal with positive reclaimed bytes and the
epoch advance; the route stays at epoch 1 throughout.

Default deviations from the ACA render: loopback http instead of
ACA ingress TLS, Azurite emulator_shared_key instead of managed identity, a
native directory instead of the NFS share, archive interval 60 s instead of
300 s (so the reader tails within the assert timeout), and no ACA probes.

Usage (WSL, as root, docker available):
  python3 local-topology.py --bin /root/sturdy-target/debug/vlite-server \
      --work /root/sa-topo --result /mnt/q/Temp/<dir>/local-topology.json [--keep] [--check-cutover-reads] [--planned-cut]
--check-cutover-reads (opt-in, off by default) additionally samples one
single-attempt gateway read about every 200 ms across each manual and scheduled
cycle, from before the freeze until the reader serves the successor, and fails
unless every read was reader-served (see README "Strict cutover reads").
--planned-cut additionally qualifies encrypted planned maintenance and holds
writer restarts past the unchanged reader staleness bound.
--persistent-cutover-reads opts into strict sampling over a reusable connection.
--overlap-cutover-reads uses four independent persistent connections on one cadence.
--reader-only-qualification requires a strict gateway that cannot fall back on reads.
--measure-reader-visibility adds one synthetic write after both cycles, through that strict gateway.
Cleanup removes only what this run created: its Azurite container, its own
processes and its own --work/run-<id> directory. It stops and joins the writer
restart loop first. The run fails (status "failed", exit 1) unless every check
passed AND every cleanup flag is true.
"""
import argparse, base64, collections, datetime, email.utils, hashlib, hmac, json, os, re, secrets
import shutil, signal, socket, subprocess, sys, threading, time, urllib.request, urllib.error
from http.client import HTTPConnection, HTTPException, HTTPSConnection
from urllib.parse import urlsplit

HERE = os.path.dirname(os.path.abspath(__file__))
ACCOUNT = "devstoreaccount1"
KEY_TEXT = "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw=="
AZURITE = "mcr.microsoft.com/azure-storage/azurite:3.38.0"
AUDIENCE = "ha-sa-tenant"
SCOPE = "ha-sa-tenant"
OBJECT = "control.json"
WINDOW = "00:00-23:59"
MIN_RECLAIMED = 64 * 1024
ENCRYPTION_KEY_ENV = "VLITE_ENCRYPTION_KEY_HEX"
PLANNED_FLAGS = ("--planned-cut", "encrypted-v1")
READER_STALENESS_MS = 10000
PLANNED_MIN_GAP = 20            # seconds of enforced writer absence
PLANNED_RESTART_DELAY = PLANNED_MIN_GAP + 1
# --check-cutover-reads (opt-in): strict, single-attempt reads during each cycle.
CUTOVER_PATH = "/v1/collections/docs/vectors/1"
CUTOVER_VECTOR = [1.0, 0.0]
CUTOVER_INTERVAL = 0.2           # seconds between read starts
CUTOVER_TIMEOUT = 5              # per read; a timeout is a failed read
CUTOVER_JOIN_SECONDS = CUTOVER_TIMEOUT + 5
CUTOVER_MAX_START_INTERVAL = 1.0  # longest allowed time between read starts, and last start to observation end
CUTOVER_FIRST_SECONDS = 30       # first complete read, before freeze
CUTOVER_CONVERGE_SECONDS = 240   # successor convergence after the cycle (assert reader timeout)
CUTOVER_SEGMENTS = 40
CUTOVER_FAILURES = 20


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def write_json(path, value):
    with open(path, "w") as f:
        json.dump(value, f, sort_keys=True)


def http(method, url, timeout=10):
    request = urllib.request.Request(url, method=method)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as r:
            return r.status, r.read(), dict(r.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read(), dict(e.headers)
    except OSError:
        return None, b"", {}


def wait_for(what, check, seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.5)
    raise SystemExit(f"timed out waiting for {what}")


def container(endpoint, name):
    date = email.utils.formatdate(usegmt=True)
    version = "2021-08-06"
    to_sign = ("PUT\n\n\n\n\n\n\n\n\n\n\n\n"
               f"x-ms-date:{date}\nx-ms-version:{version}\n/{ACCOUNT}/{ACCOUNT}/{name}\nrestype:container")
    signature = base64.b64encode(hmac.new(base64.b64decode(KEY_TEXT), to_sign.encode(), hashlib.sha256).digest()).decode()
    request = urllib.request.Request(f"{endpoint}/{name}?restype=container", method="PUT", headers={
        "x-ms-date": date, "x-ms-version": version, "Authorization": f"SharedKey {ACCOUNT}:{signature}"})
    try:
        with urllib.request.urlopen(request, timeout=10) as r:
            return r.status
    except urllib.error.HTTPError as e:
        return e.code
    except OSError:
        return None


# ---------- strict cutover reads (--check-cutover-reads) ----------
def redact(text, secrets_):
    for secret in secrets_:
        if secret:
            text = text.replace(secret, "[REDACTED]")
    return text


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A 3xx is returned as an HTTPError (a failed read), never followed with a second request."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


CUTOVER_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect)


def cutover_get(url, token, timeout=None):
    """One authenticated GET, never retried or redirected: (status, body, headers, transport error type)."""
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    try:
        with CUTOVER_OPENER.open(request, timeout=timeout or CUTOVER_TIMEOUT) as r:
            return r.status, r.read(), r.headers, None
    except urllib.error.HTTPError as e:
        try:
            body = e.read()
        except (OSError, HTTPException):
            body = b""
        finally:
            e.close()
        return e.code, body, e.headers, None
    except (OSError, HTTPException) as e:
        return None, b"", {}, type(getattr(e, "reason", e)).__name__


class PersistentCutoverGet:
    """Single-sampler cutover_get transport. A failed GET is never reissued."""

    def __init__(self):
        self.origin = self.connection = None

    def close(self):
        if self.connection is not None:
            self.connection.close()
            self.connection = None

    def __call__(self, url, token, timeout=None):
        if re.search(r"[\x00-\x20\x7f\\#]", url):
            raise ValueError("invalid cutover URL")
        parts = urlsplit(url)
        if (not parts.hostname or parts.username is not None or parts.port == 0
                or parts.netloc.endswith(":") or parts.scheme not in ("https", "http")
                or (parts.scheme == "http" and parts.hostname not in ("127.0.0.1", "::1", "localhost"))):
            raise ValueError("cutover reads require HTTPS or loopback HTTP")
        origin = (parts.scheme, parts.hostname, parts.port)
        if self.origin is not None and self.origin != origin:
            raise ValueError("cutover origin changed")
        self.origin = origin
        limit = timeout or CUTOVER_TIMEOUT
        if self.connection is None or self.connection.timeout != limit:
            self.close()
            connection = HTTPSConnection if parts.scheme == "https" else HTTPConnection
            self.connection = connection(parts.hostname, parts.port, timeout=limit)
        path = (parts.path or "/") + ("?" + parts.query if parts.query else "")
        try:
            self.connection.request("GET", path, headers={"Authorization": f"Bearer {token}"})
            with self.connection.getresponse() as response:
                return response.status, response.read(), response.headers, None
        except (OSError, HTTPException) as error:
            self.close()
            return None, b"", {}, type(error).__name__


def cutover_read(status, body, headers, lineage):
    """Classify one read; keeps no body, header value or credential beyond these fields."""
    h = {}
    for key, value in (headers or {}).items():
        name = key.lower()
        # A second, fresher stamp must not hide the first.
        h[name] = "" if name in h else str(value)

    def number(name):
        value = h.get(name, "")
        return int(value) if re.fullmatch(r"[0-9]{1,19}", value) else None

    try:
        doc = json.loads(body)
    except (ValueError, TypeError):
        doc = None
    vector = doc.get("vector") if isinstance(doc, dict) else None
    error = doc.get("error") if isinstance(doc, dict) else None
    code = error.get("code") if isinstance(error, dict) else None
    return {"status": status, "reader": "x-vlite-applied-sequence" in h,
            "sequence": number("x-vlite-applied-sequence"), "epoch": number("x-vlite-epoch"),
            "applied_age_ms": number("x-vlite-applied-age-ms"),
            "lineage_ok": h.get("x-vlite-lineage") == lineage,
            "vector_ok": status == 200 and isinstance(vector, list) and len(vector) == len(CUTOVER_VECTOR) and all(
                isinstance(x, (int, float)) and not isinstance(x, bool) for x in vector) and vector == CUTOVER_VECTOR,
            "code": code if isinstance(code, str) and re.fullmatch(r"[a-z][a-z0-9_]{0,63}", code) else None}


class CutoverSampler:
    """Background reader: one GET about every interval, no retry, dual-clock coverage."""

    def __init__(self, fetch, lineage, secrets=(), interval=None, clock=time.monotonic, *, extra_fetches=()):
        self.lineage, self.secrets, self.clock = lineage, tuple(secrets), clock
        self.interval = CUTOVER_INTERVAL if interval is None else interval
        self.samples, self.error, self.origin = [], None, None
        self.stopping = threading.Event()
        self.start_lock = threading.Lock()
        self.threads = [threading.Thread(target=self._run, args=(fn,), name="cutover-sampler", daemon=True)
                        for fn in (fetch, *extra_fetches)]
        self.thread = self.threads[0]
        self.first = self.due = None
        self.started = self.active = 0

    def start(self):
        self.origin = self.clock()
        for thread in self.threads:
            thread.start()

    def _run(self, fetch):
        try:
            delay = 0
            while not self.stopping.wait(delay):
                with self.start_lock:
                    if self.stopping.is_set():
                        break
                    # A shared start slot, not one timer per lane. Never queue
                    # a missed GET or send a catch-up burst.
                    if self.due is not None:
                        delay = self.due - self.clock()
                        if delay > 0:
                            continue
                    wall_start, t0 = time.time(), self.clock()
                    order = self.started
                    self.started += 1
                    self.active += 1
                    self.due = t0 + self.interval
                status, body, headers, transport = fetch()
                t1, wall_finish = self.clock(), time.time()
                sample = cutover_read(status, body, headers, self.lineage)
                sample.update(t0=t0, t1=t1, wall_start=wall_start, transport=transport)
                with self.start_lock:
                    if len(self.threads) > 1:
                        sample.update(start_order=order, wall_finish=wall_finish)
                        if not self.stopping.is_set():
                            self._check_capacity(t1)
                    self.active -= 1
                    self.samples.append(sample)
                    if order == 0:
                        self.first = sample
                    delay = max(0.0, self.due - self.clock())
        except BaseException as error:  # recorded, never raised: the evaluation fails instead
            with self.start_lock:
                self.error = redact(f"{type(error).__name__}: {error}", self.secrets)[:200]
                self.stopping.set()

    def _check_capacity(self, now):
        if len(self.threads) > 1 and self.active == len(self.threads) and now >= self.due:
            self.error = "cutover lanes saturated at the next scheduled read"

    def end_observation(self):
        # Order the end against read starts, including any read still in flight.
        with self.start_lock:
            end = self.clock(), time.time(), all(t.is_alive() for t in self.threads)
            self._check_capacity(end[0])
            self.stopping.set()
            return end

    def stop(self, timeout=None):
        self.stopping.set()
        deadline = time.monotonic() + (CUTOVER_JOIN_SECONDS if timeout is None else timeout)
        for thread in self.threads:
            if thread.ident is not None:
                thread.join(max(0.0, deadline - time.monotonic()))
        if any(t.is_alive() for t in self.threads):
            return False
        if len(self.threads) > 1:
            for index, sample in enumerate(sorted(self.samples, key=lambda s: s["t1"])):
                sample["completion_order"] = index
            self.samples.sort(key=lambda s: s["start_order"])
        return True


def fresh_read(sample):
    age = sample.get("applied_age_ms")
    return type(age) is int and 0 <= age <= READER_STALENESS_MS


def cutover_valid(sample, epochs):
    return (sample.get("status") == 200 and sample.get("reader") is True and isinstance(sample.get("sequence"), int)
            and sample["sequence"] > 0 and fresh_read(sample)
            and sample.get("lineage_ok") is True and sample.get("vector_ok") is True
            and sample.get("epoch") in epochs)


def cutover_converged(sample, successor, candidate):
    return (sample is not None and isinstance(successor, int) and isinstance(candidate, int)
            and cutover_valid(sample, {successor}) and sample["sequence"] >= candidate)


def planned_revision(journal):
    revision = journal.get("cut_revision")
    return isinstance(revision, str) and re.fullmatch(r"[0-9a-f]{32}", revision) is not None


def cutover_kind(sample, epochs):
    if cutover_valid(sample, epochs):
        return f"reader epoch {sample['epoch']}"
    if sample.get("status") is None:
        return f"transport {sample.get('transport') or 'error'}"
    if not sample.get("reader"):
        if sample.get("status") == 200:
            return "200 without reader headers"
        return f"{sample['status']} {sample.get('code') or ''}".strip()
    return f"invalid reader {sample['status']} epoch {sample.get('epoch')}"


def evaluate_cutover(samples, *, origin, cycle_start, observed_end, wall_end, floor, predecessor, successor,
                     candidate, writer_marks, fallbacks, thread_error, thread_alive, thread_stopped, planned_cut=False):
    """Strict verdict plus bounded, nonsecret evidence for one sampled maintenance cycle.

    observed_end and wall_end mark the stop request in each clock; thread_alive
    says whether the sampler was still running then (an early exit leaves the tail unsampled).
    """
    failures = []
    origin = origin if origin is not None else (samples[0]["t0"] if samples else 0.0)

    def rel(t):
        return None if t is None else round(t - origin, 3)

    epochs = {e for e in (predecessor, successor) if isinstance(e, int)}
    valid = [cutover_valid(s, epochs) for s in samples]
    if thread_error:
        failures.append(f"sampler thread failed: {thread_error}")
    if not thread_alive:
        failures.append("sampler thread exited before stop was requested")
    if not thread_stopped:
        failures.append("sampler thread did not stop")
    if not samples:
        failures.append("no samples recorded")
    if floor is None:
        failures.append("no prior reader round high-water recorded")
    if not isinstance(predecessor, int):
        failures.append("predecessor epoch unknown")
    if not isinstance(successor, int) or not isinstance(candidate, int):
        failures.append("cycle incomplete: successor epoch or journal candidate unknown")

    statuses = collections.Counter(str(s.get("status")).lower() for s in samples)
    bad = collections.Counter(cutover_kind(s, epochs) for s in samples if s.get("status") != 200)
    if bad:
        failures.append(f"{sum(bad.values())} non-200 reads: " + ", ".join(f"{k} x{n}" for k, n in sorted(bad.items())))
    writer = sum(1 for s in samples if s.get("status") == 200 and not s.get("reader"))
    if writer:
        failures.append(f"{writer} 200 reads without reader headers (writer-served)")
    served = [s for s in samples if s.get("status") == 200 and s.get("reader")]
    for count, what in ((sum(1 for s in served if not (isinstance(s.get("sequence"), int) and s["sequence"] > 0)),
                         "non-positive or missing applied sequence"),
                        (sum(not fresh_read(s) for s in served),
                         f"missing or invalid confirmation age (required 0..{READER_STALENESS_MS}ms)"),
                        (sum(1 for s in served if not s.get("lineage_ok")), "wrong lineage"),
                        (sum(1 for s in served if not s.get("vector_ok")), f"vector != {CUTOVER_VECTOR}"),
                        (sum(1 for s in served if s.get("epoch") not in epochs),
                         f"epoch outside predecessor/successor {sorted(epochs)}")):
        if count:
            failures.append(f"{count} reader reads with {what}")

    def count_regressions(positions):
        return sum(1 for a, b in zip(positions, positions[1:]) if b[0] < a[0] or b[1] < a[1])

    positioned = [s for s in samples
                  if s.get("reader") and isinstance(s.get("epoch"), int) and isinstance(s.get("sequence"), int)]
    positions = [(s["epoch"], s["sequence"]) for s in positioned]
    regressions = count_regressions(positions)
    if regressions:
        failures.append(f"{regressions} reader position regressions (epoch or applied sequence)")
    completed = sorted(positioned, key=lambda s: (s["t1"], s.get("completion_order", 0)))
    completion_regressions = count_regressions([(s["epoch"], s["sequence"]) for s in completed])
    if completion_regressions and completed != positioned:
        failures.append("reader position regression in completion order")
    below = sum(1 for e, q in positions if e < floor[0] or q < floor[1]) if floor else 0
    if below:
        failures.append(f"{below} reads below prior reader round high-water epoch {floor[0]} sequence {floor[1]}")
    early = (sum(1 for e, q in positions if e == successor and q < candidate)
             if isinstance(successor, int) and isinstance(candidate, int) else 0)
    if early:
        failures.append(f"{early} successor-epoch reads below journal candidate sequence {candidate}")
    if not samples or cycle_start is None or not samples[0]["t1"] < cycle_start:
        failures.append("no complete read before freeze")
    converged = min((s["t1"] for s in samples if cutover_converged(s, successor, candidate)), default=None)
    if (converged is None or observed_end is None or converged > observed_end
            or not cutover_converged(samples[-1], successor, candidate)):
        failures.append(f"reader did not converge to successor epoch {successor} at sequence >= {candidate} before stop")
    # Use observed starts, including the final interval to the stop request.
    starts = [s["t0"] for s in samples] + ([observed_end] if observed_end is not None else [])
    gaps = [max(0.0, b - a) for a, b in zip(starts, starts[1:])]
    longest = max(gaps, default=0.0)
    if observed_end is None:
        failures.append("observation end unknown")
    if longest > CUTOVER_MAX_START_INTERVAL:
        failures.append(f"read start interval {longest:.3f}s > {CUTOVER_MAX_START_INTERVAL}s")
    wall_starts = [s.get("wall_start") for s in samples] + [wall_end]
    wall_longest, wall_backwards = None, None
    if None in wall_starts:
        failures.append("wall-clock coverage timestamps missing")
    elif samples:
        wall_gaps = [b - a for a, b in zip(wall_starts, wall_starts[1:])]
        wall_longest = max(0.0, max(wall_gaps))
        wall_backwards = sum(gap < 0 for gap in wall_gaps)
        if wall_longest > CUTOVER_MAX_START_INTERVAL:
            failures.append(f"wall-clock read start interval {wall_longest:.3f}s > {CUTOVER_MAX_START_INTERVAL}s")
        if wall_backwards:
            failures.append(f"wall clock moved backwards in {wall_backwards} read start interval(s)")
    if not isinstance(fallbacks, (list, tuple)) or len(fallbacks) != 2:
        fallbacks = (None, None)
    before, after = (n if type(n) is int and n >= 0 else None for n in fallbacks)
    if before is None or after is None:
        failures.append("missing or invalid gateway reader fallback counters")
    elif before != after:
        failures.append(f"gateway reader fallbacks {before} -> {after}")

    # Old writer exit: first exit after the cycle began. Successor launch: the
    # last launch, with no exit after it (still serving). Refused restarts while
    # frozen fall between the two.
    marks = [(k, t) for k, t in writer_marks if cycle_start is not None and t > cycle_start]
    old_exit = next((t for k, t in marks if k == "exit"), None)
    later = [(k, t) for k, t in marks if old_exit is not None and t > old_exit]
    launch = later[-1][1] if later and later[-1][0] == "launch" else None
    gap = [ok for s, ok in zip(samples, valid)
           if launch is not None and s["t0"] > old_exit and s["t1"] < launch]
    if old_exit is None:
        failures.append("no old writer exit observed after the cycle began")
    elif launch is None:
        failures.append("no running successor writer launch after the old writer exit")
    elif not any(gap):
        failures.append("no complete valid read strictly between old writer exit and successor launch")

    segments = []
    for s in samples:
        kind = cutover_kind(s, epochs)
        if not segments or segments[-1]["kind"] != kind:
            segments.append({"kind": kind, "from_s": rel(s["t0"]), "to_s": rel(s["t1"]), "samples": 0})
        segment = segments[-1]
        segment["to_s"] = max(segment["to_s"], rel(s["t1"]))
        segment["samples"] += 1
        if isinstance(s.get("sequence"), int):
            segment["sequence_min"] = min(segment.get("sequence_min", s["sequence"]), s["sequence"])
            segment["sequence_max"] = max(segment.get("sequence_max", s["sequence"]), s["sequence"])
    if len(segments) > CUTOVER_SEGMENTS:
        half = CUTOVER_SEGMENTS // 2
        segments = segments[:half] + [{"kind": "omitted", "segments": len(segments) - 2 * half}] + segments[-half:]
    by_epoch = {}
    for e, q in positions:
        entry = by_epoch.setdefault(str(e), {"samples": 0, "sequence_min": q, "sequence_max": q})
        entry["samples"] += 1
        entry["sequence_min"], entry["sequence_max"] = min(entry["sequence_min"], q), max(entry["sequence_max"], q)
    planned_evidence = {}
    if planned_cut:
        # Use the first attempted restart, even if it was refused. Time spent
        # in refused restarts cannot make a short enforced hold qualify.
        first_launch = next((t for k, t in later if k == "launch"), None)
        hold = None if first_launch is None else first_launch - old_exit
        past_bound = 0
        if first_launch is not None and observed_end is not None and first_launch <= observed_end:
            bound = old_exit + READER_STALENESS_MS / 1000
            late = [s for s, ok in zip(samples, valid) if ok and s["t0"] > bound and s["t1"] < first_launch]
            past_bound = sum(s["epoch"] == predecessor and s["sequence"] == candidate for s in late)
            if past_bound != len(late):
                failures.append("reader did not serve the sealed position during the hold")
        if hold is None or hold < PLANNED_MIN_GAP:
            failures.append(f"planned writer hold must be at least {PLANNED_MIN_GAP}s")
        if not past_bound:
            failures.append(f"no complete valid read past the {READER_STALENESS_MS}ms reader bound during the hold")
        planned_evidence = {"first_writer_restart_s": rel(first_launch), "writer_hold_s": float(hold) if hold is not None else None,
                            "successor_launch_gap_s": None if launch is None else launch - old_exit,
                            "past_bound_valid_samples": past_bound}
    return {"passed": not failures, "failures": failures[:CUTOVER_FAILURES], "failure_count": len(failures),
            "path": CUTOVER_PATH, "interval_ms": round(CUTOVER_INTERVAL * 1000), "retries": 0,
            "samples": len(samples), "valid_samples": sum(valid), "status_counts": dict(statuses),
            "max_applied_age_ms": max((s["applied_age_ms"] for s in served
                                       if type(s.get("applied_age_ms")) is int), default=None),
            "writer_served_200": writer, "floor": {"epoch": floor[0], "sequence": floor[1]} if floor else None,
            "predecessor_epoch": predecessor, "successor_epoch": successor, "candidate_sequence": candidate,
            "positions": by_epoch, "position_regressions": regressions, "below_floor": below,
            "completion_regressions": completion_regressions,
            "longest_read_s": round(max((s["t1"] - s["t0"] for s in samples), default=0.0), 3),
            "below_candidate": early,
            "first_read_completed_s": rel(samples[0]["t1"]) if samples else None, "cycle_start_s": rel(cycle_start),
            "old_writer_exit_s": rel(old_exit), "successor_launch_s": rel(launch),
            "interim_writer_launches": max(0, sum(1 for k, _ in later if k == "launch") - (launch is not None)),
            "gap_samples": len(gap), "gap_valid_samples": sum(gap), "converged_s": rel(converged),
            "last_read_s": rel(max((s["t1"] for s in samples), default=None)), "observed_end_s": rel(observed_end),
            "max_start_interval_s": round(longest, 3),
            "max_wall_start_interval_s": None if wall_longest is None else round(wall_longest, 3),
            "wall_clock_backwards_intervals": wall_backwards,
            "gateway_reader_fallbacks": {"before": before, "after": after},
            "sampler": {"alive_at_stop": thread_alive, "stopped": thread_stopped, "error": thread_error},
            "segments": segments, **planned_evidence}


class Topology:
    def __init__(self, args):
        self.args = args
        self.run = secrets.token_hex(4)
        self.root = os.path.join(args.work, f"run-{self.run}")
        self.data = os.path.join(self.root, "data")
        self.cfg = os.path.join(self.root, "run-vlite")
        self.logs = os.path.join(self.root, "logs")
        self.state = os.path.join(self.root, "assert")
        self.azurite = f"sa-topo-azurite-{self.run}"
        self.procs = {}
        self.writer_runs = []
        self.writer_marks = []  # ("launch"|"exit", monotonic): launch before spawn, exit after wait
        self.cutover_samplers = []
        self.stop_writer = threading.Event()
        self.result = {"schema": "vlite.standalone-local-topology/1", "run": self.run, "steps": [], "checks": []}
        self.reader_only = bool(getattr(args, "reader_only_qualification", False))
        if self.reader_only:
            self.result["gateway_read_policy"] = "reader_only_qualification"
        self.planned_cut = bool(getattr(args, "planned_cut", False))
        self.encryption_key = secrets.token_hex(32) if self.planned_cut else None
        if self.planned_cut:
            self.result["planned_cut"] = PLANNED_FLAGS[1]
        if self.cutover_opt_in():
            self.result["cutover_reads"] = {}
        self.env = {k: v for k, v in os.environ.items() if not k.upper().startswith("VLITE_")}

    def cutover_opt_in(self):
        # Subclasses (the container adapter) build args without this attribute: default off.
        return self.planned_cut or self.reader_only or any(getattr(self.args, name, False) for name in
            ("check_cutover_reads", "persistent_cutover_reads", "overlap_cutover_reads"))

    def database_env(self, env):
        if self.encryption_key is None:
            return env
        return {**env, ENCRYPTION_KEY_ENV: self.encryption_key}

    def preflight_planned_cut(self):
        if not self.planned_cut:
            return
        for verb in ("freeze", "scheduled"):
            # Deliberately omit the required target. The real parser validates
            # flags first, so this distinguishes support without opening a store.
            probe = subprocess.run([self.args.bin, "maintenance", verb, *PLANNED_FLAGS], env=self.env,
                                   capture_output=True, text=True, timeout=30)
            if probe.returncode != 1 or "invalid_arguments: --target-file is required" not in probe.stderr:
                raise SystemExit(f"--planned-cut requires a vlite-server that supports maintenance {verb} "
                                 f"{' '.join(PLANNED_FLAGS)}; no topology was started")

    # ---------- plumbing ----------
    def step(self, name, **detail):
        entry = {"at": datetime.datetime.now(datetime.timezone.utc).isoformat(), "step": name, **detail}
        self.result["steps"].append(entry)
        print(f"[{entry['at']}] {name} {json.dumps(detail, sort_keys=True) if detail else ''}", flush=True)

    def check(self, name, ok, detail=""):
        self.result["checks"].append({"name": name, "ok": bool(ok), "detail": detail})
        print(f"  check {'PASS' if ok else 'FAIL'}: {name} {detail}", flush=True)
        if not ok:
            raise SystemExit(f"check failed: {name} ({detail})")

    def cli(self, *argv, env=None):
        p = subprocess.run([self.args.bin, *argv], env=env or self.env, capture_output=True, text=True, timeout=1800)
        if p.returncode != 0:
            detail = redact(p.stderr, (self.encryption_key,)).strip()[-2000:]
            raise SystemExit(f"vlite-server {' '.join(argv[:2])} failed ({p.returncode}): {detail}")
        return redact(p.stdout, (self.encryption_key,))

    def cli_json(self, *argv, env=None):
        out = (self.cli(*argv) if env is None else self.cli(*argv, env=env)).strip()
        return json.loads(out[out.index("{"):])

    def operator(self, *argv):
        if self.planned_cut and argv[0] == "maintenance":
            verb = argv[1]
            env = self.database_env(self.env) if verb in ("run", "abort", "scheduled") else self.env
            if verb in ("freeze", "scheduled"):
                argv += PLANNED_FLAGS
            return self.cli_json(*argv, "--target-file", self.archive_target, "--shared-key-file", self.key, env=env)
        return self.cli_json(*argv, "--target-file", self.archive_target, "--shared-key-file", self.key)

    def spawn(self, name, argv, env=None):
        log = open(os.path.join(self.logs, f"{name}.log"), "ab")
        proc = subprocess.Popen(argv, env=env or self.env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        self.procs[name] = proc
        return proc

    # ---------- setup ----------
    def setup(self):
        for d in (self.data, self.cfg, self.logs, self.state):
            os.makedirs(d)
        self.blob_port = free_port()
        subprocess.run(["docker", "run", "-d", "--name", self.azurite, "-p", f"127.0.0.1:{self.blob_port}:10000", AZURITE,
                        "azurite-blob", "--blobHost", "0.0.0.0", "--skipApiVersionCheck"], check=True, capture_output=True)
        self.result["azurite_container"] = self.azurite
        endpoint = f"http://127.0.0.1:{self.blob_port}/{ACCOUNT}"
        wait_for("azurite", lambda: container(endpoint, "maintenance-data") == 201, 60)
        self.check("coordination container created", container(endpoint, "maintenance-coordination") == 201)
        self.key = os.path.join(self.cfg, "emulator.key")
        with open(self.key, "w") as key:
            key.write(KEY_TEXT)
        base = {"account": ACCOUNT, "auth": "emulator_shared_key", "endpoint": endpoint,
                "container": "maintenance-data", "coordination_container": "maintenance-coordination"}
        self.archive_target = os.path.join(self.cfg, "archive-target.json")
        self.control_target = os.path.join(self.cfg, "control-target.json")
        archive = {**base, "prefix": f"ha/standalone/local-{self.run}/tenant/"}
        write_json(self.archive_target, archive)
        write_json(self.control_target, {**base, "prefix": f"ha/standalone/local-{self.run}/control/"})
        control_state = {"object": OBJECT, "target_file": self.control_target, "shared_key_file": self.key}
        signing, bundle = os.path.join(self.cfg, "signing-key"), os.path.join(self.cfg, "public-keys.json")
        self.cli("gateway-keygen", "--kid", "ha-sa-k1", "--generation", "1", "--signing-key-out", signing,
                 "--public-bundle-out", bundle)
        self.trust = os.path.join(self.cfg, "trust.json")
        write_json(self.trust, {"audience": AUDIENCE, "control_state": control_state, "max_lifetime_ms": 1000,
                                "poll_interval_ms": 100, "public_key_bundle_file": bundle,
                                "readiness_propagation_ms": 1000, "s_ctl_ms": 5000, "skew_ms": 100})
        self.policy = os.path.join(self.cfg, "archive-policy.json")
        write_json(self.policy, {"archive": {"enabled": True, "interval_secs": 60}, "drill_every": 24, "enabled": True,
                                 "interval_secs": 3600, "keep_days": 30, "keep_sets": 3, "orphan_grace_hours": 24,
                                 "retention_enabled": False, "target": archive})
        self.follower = os.path.join(self.root, "reader-data")
        os.makedirs(self.follower)
        self.reader_apply = os.path.join(self.cfg, "reader.json")
        write_json(self.reader_apply, {"capacity_bytes": 1073741824, "follower_dir": self.follower, "poll_interval_ms": 100,
                                       "staleness_bound_ms": READER_STALENESS_MS, "target_file": self.archive_target,
                                       "shared_key_file": self.key})
        self.gateway_port = free_port()
        self.gateway_cfg = os.path.join(self.cfg, "gateway.json")
        gateway = {"active_kid": "ha-sa-k1", "allow_remote": False, "bind": f"127.0.0.1:{self.gateway_port}",
                   "control_state": control_state, "drain_timeout_ms": 1000, "envelope_lifetime_ms": 1000,
                   "max_buckets": 10000, "max_in_flight": 256, "max_replicas": 4,
                   "max_request_bytes": 1048576, "poll_interval_ms": 100, "public_key_bundle_file": bundle,
                   "readiness_propagation_ms": 1000, "s_ctl_ms": 5000, "signing_key_file": signing,
                   "upstream_timeout_ms": 30000}
        if self.reader_only:
            gateway["read_policy"] = self.result["gateway_read_policy"]
        write_json(self.gateway_cfg, gateway)
        self.token_file = os.path.join(self.cfg, "backend.token")
        with open(self.token_file, "w") as token_file:
            token_file.write(secrets.token_hex(32))
        self.writer_port, self.reader_port = free_port(), free_port()
        self.database = os.path.join(self.data, "vectors.vlite")

    def bootstrap(self, *argv):
        env = {**self.env, "VLITE_FIXTURE_BIN": self.args.bin, "VLITE_FIXTURE_DATA": self.data,
               "VLITE_FIXTURE_ARCHIVE": self.archive_target, "VLITE_FIXTURE_CONTROL": self.control_target,
               "VLITE_FIXTURE_SHARED_KEY_FILE": self.key, "VLITE_FIXTURE_CONTROL_OBJECT": OBJECT,
               "VLITE_FIXTURE_SCOPE": SCOPE, "VLITE_FIXTURE_PORT": str(free_port())}
        if argv[0] == "init":
            env = self.database_env(env)
        p = subprocess.run(["bash", os.path.join(HERE, "bootstrap.sh"), *argv], env=env, capture_output=True, text=True,
                           timeout=600)
        stderr = redact(p.stderr, (self.encryption_key,))
        with open(os.path.join(self.logs, f"bootstrap-{argv[0]}.log"), "a") as f:
            f.write(stderr)
        if p.returncode != 0:
            raise SystemExit(f"bootstrap {argv[0]} failed: {stderr.strip()[-2000:]}")
        return redact(p.stdout, (self.encryption_key,))

    # ---------- processes ----------
    def writer_loop(self):
        argv = [self.args.bin, self.database, "--serve-mode", "writer", "--bind", f"127.0.0.1:{self.writer_port}",
                "--gateway-trust-file", self.trust, "--token-file", self.token_file, "--durability", "full",
                "--authority-target-file", self.archive_target, "--authority-shared-key-file", self.key,
                "--archive-policy-file", self.policy]
        env = self.database_env({**self.env, "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE": self.key})
        while not self.stop_writer.is_set():
            self.writer_marks.append(("launch", time.monotonic()))
            proc = self.spawn("writer", argv, env)
            started = time.time()
            code = proc.wait()
            self.writer_marks.append(("exit", time.monotonic()))
            self.writer_runs.append({"pid": proc.pid, "started": started, "seconds": round(time.time() - started, 1),
                                     "exit": code})
            if self.planned_cut:
                self.stop_writer.wait(PLANNED_RESTART_DELAY)
            elif not self.stop_writer.is_set():
                time.sleep(2)  # ACA restart backoff stand-in

    def start(self):
        out = self.bootstrap("init")
        line = next(l for l in out.splitlines() if l.startswith("VLITE_FIXTURE_TOKENS "))
        self.tokens_file = os.path.join(self.root, "tokens.txt")
        with open(self.tokens_file, "w") as f:
            f.write(line)
        tokens = json.loads(line[len("VLITE_FIXTURE_TOKENS "):])
        self.lineage = tokens["lineage"]
        self.step("bootstrap init", tenant=tokens["tenant"], lineage=self.lineage)
        self.writer_thread = threading.Thread(target=self.writer_loop, daemon=True)
        self.writer_thread.start()
        writer = f"http://127.0.0.1:{self.writer_port}"
        wait_for("writer /ready", lambda: http("GET", writer + "/ready")[0] == 200, 120)
        shown = wait_for("head epoch 1", lambda: (s := self.operator("authority", "show")).get("head") and
                         s["head"].get("epoch") == 1 and s, 120)
        self.step("writer claimed", epoch=shown["epoch"], head_epoch=shown["head"]["epoch"])
        reader_argv = [self.args.bin, os.path.join(self.follower, "reader-a", "database.vlite"), "--serve-mode", "reader",
                       "--bind", f"127.0.0.1:{self.reader_port}", "--gateway-trust-file", self.trust,
                       "--token-file", self.token_file, "--reader-apply-file", self.reader_apply]
        if self.planned_cut:
            self.reader = self.spawn("reader", reader_argv, self.database_env(self.env))
        else:
            self.reader = self.spawn("reader", reader_argv)
        reader = f"http://127.0.0.1:{self.reader_port}"
        wait_for("reader /ready", lambda: http("GET", reader + "/ready")[0] == 200, 180)
        self.step("reader ready", pid=self.reader.pid)
        out = self.bootstrap("route", writer, AUDIENCE, reader, "1")
        self.step("bootstrap route", routed=next(l for l in out.splitlines() if l.startswith("VLITE_FIXTURE_ROUTED")))
        gateway_argv = [self.args.bin, "gateway", "--config", self.gateway_cfg]
        if self.reader_only:
            gateway_argv.append("--require-reader-only-qualification")
        self.gateway = self.spawn("gateway", gateway_argv)
        self.gateway_url = f"http://127.0.0.1:{self.gateway_port}"
        wait_for("gateway /ready", lambda: http("GET", self.gateway_url + "/ready")[0] == 200, 120)
        self.step("gateway ready", pid=self.gateway.pid)

    # ---------- assertions ----------
    def assert_phase(self, phase, round_=1, min_epoch=1):
        argv = ["pwsh", "-NoProfile", "-File", os.path.join(HERE, "assert.ps1"), "-GatewayUrl", self.gateway_url,
                "-TokensFile", self.tokens_file, "-Phase", phase, "-StateDir", self.state, "-Round", str(round_),
                "-MinReaderEpoch", str(min_epoch), "-ReaderTimeoutSeconds", "240", "-LocalQualification"]
        p = subprocess.run(argv, env=self.env, capture_output=True, text=True, timeout=900)
        path = os.path.join(self.state, f"{phase}-{round_}.json")
        record = json.load(open(path)) if os.path.exists(path) else {"checks": [], "reader_served_responses": 0}
        summary = {"phase": phase, "round": round_, "checks": len(record["checks"]),
                   "reader_served_responses": record["reader_served_responses"]}
        if record.get("reader_evidence"):
            ev = record["reader_evidence"]
            summary["reader_epochs"] = ev["epochs"]
            summary["reader_sequences"] = ev["sequences"]
        self.result.setdefault("asserts", []).append(summary)
        self.check(f"assert {phase}/{round_}", p.returncode == 0, (p.stdout + p.stderr).strip()[-1500:])
        return record

    def fallbacks(self):
        with open(os.path.join(self.logs, "gateway.log"), errors="replace") as log:
            return log.read().count("gateway_reader_fallback")

    def check_reader_round(self, round_, min_epoch):
        before = self.fallbacks()
        record = self.assert_phase("reader", round_, min_epoch)
        self.check(f"reader/{round_}: no gateway reader fallback during reader-backed reads",
                   self.fallbacks() == before, f"{before} -> {self.fallbacks()}")
        self.check(f"reader/{round_}: same reader process", self.reader.poll() is None, f"pid {self.reader.pid}")
        epochs = record["reader_evidence"]["epochs"]
        self.check(f"reader/{round_}: every reader answer at epoch >= {min_epoch} with tenant lineage",
                   min(epochs) >= min_epoch and all(r["reader"]["lineage"] == self.lineage
                                                    for r in record["reader_evidence"]["reads"]), f"epochs {epochs}")
        if self.cutover_opt_in():  # floor for the next strictly sampled cycle
            reads = record["reader_evidence"]["reads"]
            self.reader_high_water = (max(int(r["reader"]["epoch"]) for r in reads),
                                      max(int(r["reader"]["sequence"]) for r in reads))

    def route_epoch(self):
        return json.load(open(os.path.join(self.data, "fixture", "routes.json")))[0]["epoch"]

    def journal_checks(self, label, report, epoch_before):
        journal = report.get("journal")
        self.check(f"{label}: journal step finalized", isinstance(journal, dict) and journal.get("step") == "finalized")
        shown = self.operator("authority", "show")
        self.check(f"{label}: epoch advanced", shown["epoch"] > epoch_before and shown["head"]["epoch"] == shown["epoch"],
                   f"{epoch_before} -> {shown['epoch']} head {shown['head']['epoch']}")
        # Only the maintenance report explicitly distinguishes a consumed handoff from omitted evidence.
        authority = report["authority"]
        self.check(f"{label}: no handoff left", "maintenance" in authority and authority["maintenance"] is None)
        if self.planned_cut:
            self.check(f"{label}: no planned cut left", "planned" not in authority and "planned" not in shown)
            self.check(f"{label}: planned cut revision", planned_revision(journal))
        operation = report.get("operation_id")
        self.check(f"{label}: compacted journal matches operation and successor",
                   journal.get("schema") == "vlite.maintenance-journal/1" and journal.get("outcome") == "compacted"
                   and isinstance(operation, str) and re.fullmatch(r"[0-9a-f]{32}", operation)
                   and journal.get("operation_id") == operation
                   and all(type(epoch) is int and epoch == epoch_before + 1 for epoch in
                           (journal.get("frozen_epoch"), authority.get("epoch"), shown["epoch"])))
        source, candidate = journal.get("source"), journal.get("candidate")
        reclaimed = journal.get("reclaimed_bytes")
        self.check(f"{label}: compaction preserved sequence and reclaimed >= {MIN_RECLAIMED} bytes",
                   all(isinstance(facts, dict) and all(type(facts.get(k)) is int and 0 < facts[k] < 2**64
                                                      for k in ("sequence", "bytes")) for facts in (source, candidate))
                   and source["sequence"] == candidate["sequence"] and type(reclaimed) is int
                   and source["bytes"] - candidate["bytes"] == reclaimed >= MIN_RECLAIMED)
        self.check(f"{label}: route still at epoch 1 (G9 floor)", self.route_epoch() == 1)
        self.result[label] = {"journal": journal, "reclaimed_bytes": reclaimed, "epoch_before": epoch_before,
                              "epoch_after": shown["epoch"], "head_set": shown["head"].get("set_id")}
        return shown["epoch"]

    # ---------- cycles ----------
    def manual_cycle(self):
        before = self.operator("authority", "show")
        operation = secrets.token_hex(16)
        runs = len(self.writer_runs)
        if self.planned_cut:
            self.result["manual_expected_revision"] = before["revision"]
        frozen = self.operator("maintenance", "freeze", "--operation-id", operation, "--expected-epoch",
                               str(before["epoch"]), "--expected-revision", before["revision"])
        target = before["epoch"] + 1
        if self.planned_cut:
            authority = frozen["authority"]
            seal = authority.get("planned") or {}
            handoff = authority.get("maintenance") or {}
            self.check("manual: encrypted seal and frozen handoff match the operation",
                       authority["epoch"] == target and handoff.get("state") == "frozen"
                       and handoff.get("operation_id") == operation and seal.get("state") == "sealed"
                       and (seal.get("cut") or {}).get("operation_id") == operation)
        self.step("manual freeze", operation=operation, epoch=frozen["authority"]["epoch"])
        wait_for("frozen writer exit", lambda: len(self.writer_runs) > runs, 60)
        ready = self.operator("maintenance", "run", "--operation-id", operation, "--database", self.database,
                              "--writer-stopped", "confirmed", "--window", WINDOW)
        self.check("manual: run left the journal ready", ready["journal"]["step"] == "ready", ready["journal"]["step"])
        self.step("manual run", step=ready["journal"]["step"])
        def successor_ready():
            status = self.operator("maintenance", "status", "--operation-id", operation)["authority"]
            return ((status.get("head") or {}).get("epoch") == target and "maintenance" in status
                    and status["maintenance"] is None and "planned" not in status)

        wait_for(f"head epoch {target}", successor_ready, 240)
        report = self.operator("maintenance", "finalize", "--operation-id", operation, "--database", self.database)
        self.check("manual: finalized the requested operation", report.get("operation_id") == operation)
        if self.planned_cut:
            self.check("manual: finalized the requested revision",
                       (report.get("journal") or {}).get("cut_revision") == before["revision"])
        self.step("manual finalize", step=(report.get("journal") or {}).get("step"))
        self.result["manual_report"] = report
        return self.journal_checks("manual", report, before["epoch"])

    def scheduled_cycle(self):
        before = self.operator("authority", "show")
        report = self.operator("maintenance", "scheduled", "--database", self.database, "--window", WINDOW)
        self.step("scheduled", scheduled=report.get("scheduled"), stage=report.get("stage"))
        self.result["scheduled_report"] = report
        self.check("scheduled: started and finalized in one execution",
                   report.get("scheduled") == "started" and report.get("stage") == "finalized",
                   f"{report.get('scheduled')}/{report.get('stage')}")
        epoch = self.journal_checks("scheduled", report, before["epoch"])
        again = self.operator("maintenance", "scheduled", "--database", self.database, "--window", WINDOW)
        self.check("scheduled: an immediate rerun is skipped (min interval)",
                   again.get("scheduled") == "skipped" and again.get("reason") == "recently_maintained", json.dumps(again))
        return epoch

    # ---------- strict cutover reads (--check-cutover-reads) ----------
    def cutover_token(self):
        with open(self.tokens_file) as f:
            raw = f.read().strip()
        if raw.startswith("VLITE_FIXTURE_TOKENS "):
            raw = raw[len("VLITE_FIXTURE_TOKENS "):]
        return json.loads(raw)["token"]

    def cutover_target(self, label):
        """(successor epoch, journal candidate sequence) once the cycle recorded them, else Nones."""
        info = self.result.get(label) if isinstance(self.result.get(label), dict) else {}
        candidate = ((info.get("journal") or {}).get("candidate") or {}).get("sequence")
        successor = info.get("epoch_after")
        return (successor if isinstance(successor, int) else None,
                candidate if isinstance(candidate, int) and not isinstance(candidate, bool) else None)

    def cutover_cycle(self, label, cycle):
        """Run one maintenance cycle; with --check-cutover-reads, sample strict reads across it.

        One single-attempt gateway read about every CUTOVER_INTERVAL, from before
        the freeze until the reader serves the successor at the journal
        candidate. Separate from (and stricter than) the retrying assert phases.
        """
        if not self.cutover_opt_in():
            return cycle()
        reads = self.result["cutover_reads"]
        reads[label] = {"passed": False, "failures": ["strict cutover sampling did not complete"], "failure_count": 1}
        token = self.cutover_token()  # kept only in the sampler closure and redaction list, never in the result
        url = self.gateway_url + CUTOVER_PATH
        floor = getattr(self, "reader_high_water", None)
        before = self.fallbacks()
        overlap = getattr(self.args, "overlap_cutover_reads", False)
        persistent = overlap or getattr(self.args, "persistent_cutover_reads", False)
        gets = [PersistentCutoverGet() for _ in range(4 if overlap else 1)] if persistent else [cutover_get]
        fetches = [lambda get=get: get(url, token) for get in gets]
        sampler = CutoverSampler(fetches[0], self.lineage, secrets=(token, self.encryption_key),
                                 extra_fetches=fetches[1:])
        self.cutover_samplers.append(sampler)
        cycle_start = None
        try:
            sampler.start()
            deadline = time.monotonic() + CUTOVER_FIRST_SECONDS
            while sampler.first is None and sampler.thread.is_alive() and time.monotonic() < deadline:
                time.sleep(0.02)
            if self.planned_cut or overlap or self.reader_only:
                self.check(f"{label}: reader probe valid before freeze",
                           floor is not None and cutover_converged(sampler.first, *floor))
            cycle_start = time.monotonic()
            epoch = cycle()
            successor, candidate = self.cutover_target(label)
            deadline = time.monotonic() + CUTOVER_CONVERGE_SECONDS
            while (successor is not None and candidate is not None and sampler.thread.is_alive()
                   and time.monotonic() < deadline
                   and not (sampler.samples and cutover_converged(sampler.samples[-1], successor, candidate))):
                time.sleep(CUTOVER_INTERVAL)
        finally:
            observed_end, wall_end, alive = sampler.end_observation()
            stopped = sampler.stop()
            if persistent:
                for get in gets:
                    get.close()
            try:
                successor, candidate = self.cutover_target(label)
                info = self.result.get(label) if isinstance(self.result.get(label), dict) else {}
                evidence = evaluate_cutover(
                    list(sampler.samples), origin=sampler.origin, cycle_start=cycle_start, observed_end=observed_end,
                    wall_end=wall_end, floor=floor, predecessor=info.get("epoch_before", floor[0] if floor else None),
                    successor=successor, candidate=candidate, writer_marks=list(self.writer_marks),
                    fallbacks=(before, self.fallbacks()), thread_error=sampler.error, thread_alive=alive,
                    thread_stopped=stopped, planned_cut=self.planned_cut)
            except Exception as error:
                evidence = {"passed": False, "failures": [f"evaluation error: {type(error).__name__}"],
                            "failure_count": 1,
                            "sampler": {"alive_at_stop": alive, "stopped": stopped, "error": sampler.error}}
            if persistent:
                evidence["transport_mode"] = "persistent; no retries or redirects"
            if overlap:
                evidence["sampler"]["lanes"] = len(gets)
                evidence["sampler"]["window"] = {
                    "origin": sampler.origin, "cycle_start": cycle_start,
                    "observed_end": observed_end, "wall_end": wall_end,
                }
            reads[label] = evidence
        self.step(f"{label} strict cutover reads", samples=evidence.get("samples"),
                  valid=evidence.get("valid_samples"), statuses=evidence.get("status_counts"),
                  gap_valid=evidence.get("gap_valid_samples"), converged_s=evidence.get("converged_s"))
        self.check(f"{label}: strict cutover reads reader-only, single attempt, freeze through rollover",
                   evidence["passed"], "; ".join(evidence["failures"][:6]))
        return epoch

    def cutover_passed(self):
        reads = self.result.get("cutover_reads") or {}
        return all((reads.get(label) or {}).get("passed") is True for label in ("manual", "scheduled"))

    def measure_visibility(self, epoch):
        from reader_visibility import Response, measure_reader_visibility

        if not self.reader_only or epoch != self.reader_high_water[0]:
            raise ValueError("visibility needs a strict reader round at the current epoch")
        token = self.cutover_token()
        writer = self.procs["writer"]

        def require_writer():
            # The restart thread can reap a child before Popen.poll() sees its
            # return code. Check the kernel without consuming the wait status.
            if sys.platform.startswith("linux"):
                try:
                    status = os.waitid(os.P_PID, writer.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
                except ChildProcessError:
                    raise ValueError("visibility requires the same live writer") from None
                if status is not None:
                    raise ValueError("visibility requires the same live writer")
            if writer.poll() is not None or self.procs["writer"] is not writer:
                raise ValueError("visibility requires the same live writer")

        def request(method, path, body, remaining_ns):
            require_writer()
            connection = HTTPConnection("127.0.0.1", self.gateway_port,
                                        timeout=min(CUTOVER_TIMEOUT, remaining_ns / 1e9))
            try:
                headers = {"Authorization": f"Bearer {token}", "Cache-Control": "no-store"}
                if body is not None:
                    headers["Content-Type"] = "application/json"
                connection.request(method, path, body=None if body is None else json.dumps(body), headers=headers)
                with connection.getresponse() as response:
                    return Response(response.status, response.getheaders(), response.read())
            finally:
                connection.close()

        # Each topology owns a fresh collection. Reserve 901 outside seed and verification writes.
        observation = measure_reader_visibility(
            request=request, monotonic_ns=time.monotonic_ns, sleep_ns=lambda ns: time.sleep(ns / 1e9),
            collection="docs", sentinel_id=901, vector=[0.25, -0.5], lineage=self.lineage, epoch=epoch,
            max_age_ms=READER_STALENESS_MS, timeout_ns=CUTOVER_CONVERGE_SECONDS * 1_000_000_000,
            poll_interval_ns=int(CUTOVER_INTERVAL * 1e9), min_sequence=self.reader_high_water[1])
        require_writer()
        self.result["reader_visibility"] = observation

    def run_all(self):
        self.setup()
        self.start()
        self.assert_phase("seed")
        self.assert_phase("churn")
        self.check_reader_round(1, 1)
        reader_pid, gateway_pid = self.reader.pid, self.gateway.pid
        epoch = self.cutover_cycle("manual", self.manual_cycle)
        self.assert_phase("verify", 1)
        self.check_reader_round(2, epoch)
        self.assert_phase("churn", 2)  # fresh dead bytes for the scheduled compaction
        epoch = self.cutover_cycle("scheduled", self.scheduled_cycle)
        self.assert_phase("verify", 2)
        self.check_reader_round(3, epoch)
        if getattr(self.args, "measure_reader_visibility", False):
            before = self.fallbacks()
            self.measure_visibility(epoch)
            self.check("visibility: no gateway reader fallback", self.fallbacks() == before)
        self.check("reader and gateway never restarted", self.reader.poll() is None and self.gateway.poll() is None and
                   self.reader.pid == reader_pid and self.gateway.pid == gateway_pid)
        if self.cutover_opt_in():
            self.check("strict cutover reads passed for the manual and scheduled cycles", self.cutover_passed())
        self.result["writer_runs"] = self.writer_runs
        self.result["gateway_reader_fallbacks_total"] = self.fallbacks()
        self.result["status"] = "passed"

    def stop_processes(self):
        for proc in list(self.procs.values()):
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
        for proc in list(self.procs.values()):
            try:
                proc.wait(timeout=20)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=20)

    def cleanup(self):
        # Strict cutover samplers first: a sampler that cannot be joined fails cleanup.
        samplers_stopped = all([sampler.stop() for sampler in getattr(self, "cutover_samplers", [])])
        self.stop_writer.set()
        self.stop_processes()
        # The restart loop may have spawned a writer while the first pass ran:
        # join it, then stop anything it started, before reporting success.
        thread = getattr(self, "writer_thread", None)
        if thread is not None:
            thread.join(timeout=60)
        self.stop_processes()
        removed = subprocess.run(["docker", "rm", "-f", self.azurite], capture_output=True).returncode == 0
        self.result["cleanup"] = {"writer_loop_stopped": thread is None or not thread.is_alive(),
                                  "processes_stopped": all(p.poll() is not None for p in self.procs.values()),
                                  "azurite_removed": removed}
        if self.cutover_opt_in():
            self.result["cleanup"]["cutover_samplers_stopped"] = samplers_stopped
        if not self.args.keep:
            shutil.rmtree(self.root, ignore_errors=True)
            self.result["cleanup"]["run_dir_removed"] = not os.path.exists(self.root)
        return all(self.result["cleanup"].values())


def parse_args(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--result", required=True)
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--check-cutover-reads", action="store_true",
                        help="opt-in: strict single-attempt reader reads across each maintenance cycle")
    parser.add_argument("--persistent-cutover-reads", action="store_true",
                        help="enable strict reads and reuse one connection per cycle without retrying failures")
    parser.add_argument("--overlap-cutover-reads", action="store_true",
                        help="strict reads on one cadence with up to four independent persistent GETs in flight")
    parser.add_argument("--reader-only-qualification", action="store_true",
                        help="enable strict reads and require the gateway to refuse writer fallback")
    parser.add_argument("--planned-cut", action="store_true",
                        help="opt-in: encrypted planned maintenance with strict cutover reads and a writer hold")
    parser.add_argument("--measure-reader-visibility", action="store_true",
                        help="bound one post-maintenance sentinel write through the strict gateway")
    args = parser.parse_args(argv)
    if args.measure_reader_visibility and not args.reader_only_qualification:
        parser.error("--measure-reader-visibility requires --reader-only-qualification")
    return args


def main():
    args = parse_args()
    topology = Topology(args)
    topology.preflight_planned_cut()
    with open(args.bin, "rb") as binary:
        topology.result["bin_sha256"] = hashlib.sha256(binary.read()).hexdigest()
    try:
        topology.run_all()
    except BaseException as error:
        topology.result["status"] = "failed"
        topology.result["error"] = str(error)
        topology.result["writer_runs"] = topology.writer_runs
        raise
    finally:
        try:
            clean = topology.cleanup()
        except Exception as error:
            clean = False
            topology.result.setdefault("cleanup", {})["error"] = str(error)
        if not clean and topology.result.get("status") == "passed":
            topology.result["status"] = "failed"
            topology.result["error"] = "cleanup incomplete"
        if topology.cutover_opt_in() and topology.result.get("status") == "passed" and not topology.cutover_passed():
            topology.result["status"] = "failed"
            topology.result["error"] = "strict cutover reads incomplete"
        write_json(args.result, topology.result)
        print(f"result {topology.result['status']}: {args.result}")
    if topology.result["status"] != "passed":
        sys.exit(1)


if __name__ == "__main__":
    main()
