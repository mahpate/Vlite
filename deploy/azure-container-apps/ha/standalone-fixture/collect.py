"""Mounted controller for one ingress-disabled synthetic ACA collector replica."""

import base64
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

if __name__ == "__main__":
    sys.path.insert(0, "/usr/local/bin")

import causal_window
import observe_process as observer

api = causal_window.topology
CONFIG = Path("/run/vlite-collector")
RECEIPTS = Path("/measurement/cutover")
PERMITS = Path("/measurement/starts")
OUTPUT = Path("/independent")
CONTROL = Path("/tmp/vlite-collector")
CHUNK = 24576
MAX_BYTES = 32 * 1024 * 1024
ID = r"[0-9a-f]{32}"
NEXT = {"ready": "begin-manual", "sampling-manual": "end-manual",
        "complete-manual": "begin-scheduled", "sampling-scheduled": "end-scheduled",
        "complete-scheduled": "close"}


def require(condition):
    if not condition:
        raise ValueError("invalid collector state")


def load_plan():
    require(os.statvfs(CONFIG).f_flag & os.ST_RDONLY)
    raw = (CONFIG / "plan.json").read_bytes()
    require(hashlib.sha256(Path(__file__).read_bytes()).hexdigest() == os.environ["VLITE_COLLECTOR_SHA256"]
            and hashlib.sha256(raw).hexdigest() == os.environ["VLITE_COLLECTOR_PLAN_SHA256"])
    plan = json.loads(raw, object_pairs_hook=observer.unique)
    require(os.environ["CONTAINER_APP_NAME"] == plan["pins"]["writer"]["deployment"] + "-collector")
    return plan


def gateway_url(plan):
    require(set(plan) == {"run", "pins", "domain", "lineage"} and re.fullmatch(ID, plan["run"])
            and re.fullmatch(r"[0-9a-f]{16}", plan["lineage"])
            and re.fullmatch(r"[a-z0-9][a-z0-9-]{0,61}[a-z0-9]\.[a-z0-9]+\.azurecontainerapps\.io", plan["domain"]))
    pins = plan["pins"]
    require(set(pins) == {"writer", "gateway"})
    for role, pin in pins.items():
        observer.check_expected(pin)
        require(pin["role"] == role and re.fullmatch(r"ha-si-[a-z0-9-]{1,16}", pin["deployment"])
                and re.fullmatch(r"ha-(sa|si)-[a-z0-9-]{1,26}", pin["app"])
                and re.fullmatch(re.escape(pin["app"]) + r"--[a-z0-9-]{1,60}", pin["revision"]))
    writer, gateway = pins["writer"], pins["gateway"]
    require(writer["app"] != gateway["app"] and all(writer[k] == gateway[k]
            for k in ("deployment", "server_sha256", "generation")))
    return "https://" + gateway["app"] + "." + plan["domain"]


def validate_command(args):
    require(args and args[0] in NEXT.values())
    if args[0] == "close":
        require(len(args) == 1)
        return
    require(len(args) == (2 if args[0] == "begin-scheduled" else 4)
            and re.fullmatch(r"[1-9][0-9]{0,19}", args[1]) and int(args[1]) < 2**64
            and all(re.fullmatch(ID, value) for value in args[2:]))


def match_end(begin, end):
    require(int(end[0]) >= int(begin[0]) and (len(begin) == 1 or begin[1:] == end[1:]))
    return int(end[0]), end[1], end[2]


def sequence_floor(candidate, samples):
    return max([candidate] + [s["sequence"] for s in samples if type(s.get("sequence")) is int])


class Channel:
    """Only the operator on this replica submits commands. No app share is a mailbox."""

    def __init__(self, local, output, run):
        require(re.fullmatch(ID, run))
        self.local, self.output, self.run = local, output, run
        self.archive = output / "closed.json.gz"

    def claim(self):
        require(not any(self.output.iterdir()))
        with (self.output / "started").open("x") as stream:
            stream.write(self.run)
            stream.flush()
            os.fsync(stream.fileno())
        observer.sync_directory(self.output)
        self.local.mkdir(mode=0o700)

    def status(self, state):
        pending = self.local / "next"
        pending.write_text(self.run + " " + state, encoding="ascii")
        pending.replace(self.local / "state")

    def operator(self, args):
        run, state = (self.local / "state").read_text(encoding="ascii").split(" ", 1)
        require(self.run == run)
        if args == ["status"]:
            return state
        if len(args) == 2 and args[0] == "chunk":
            require(state.startswith("closed ") and re.fullmatch(r"0|[1-9][0-9]{0,7}", args[1]))
            offset = int(args[1])
            size = int(state.split()[1])
            require(offset % CHUNK == 0 and offset < size <= MAX_BYTES)
            with self.archive.open("rb") as stream:
                stream.seek(offset)
                data = stream.read(CHUNK)
            require(len(data) == min(size - offset, CHUNK))
            return base64.b64encode(data).decode("ascii")
        validate_command(args)
        require(NEXT.get(state) == args[0])
        # Local hard link publishes all bytes at once without replacing an earlier signal.
        with tempfile.NamedTemporaryFile(dir=self.local) as tmp:
            tmp.write(" ".join(args).encode("ascii"))
            tmp.flush()
            os.link(tmp.name, self.local / args[0])
        return "submitted"

    def receive(self, name):
        require(name in NEXT.values())
        try:
            data = (self.local / name).read_text(encoding="ascii")
        except FileNotFoundError:
            return None
        args = data.split(" ")
        validate_command(args)
        require(args[0] == name)
        return args[1:]

    def close(self, doc):
        require(doc["qualified"] is False)
        raw = json.dumps(doc, separators=(",", ":"), allow_nan=False).encode("ascii")
        require(len(raw) <= MAX_BYTES)
        data = gzip.compress(raw, compresslevel=1, mtime=0)
        require(len(data) <= MAX_BYTES)
        with self.archive.open("xb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        observer.sync_directory(self.output)
        require(self.archive.read_bytes() == data)
        self.status(f"closed {len(data)} {hashlib.sha256(data).hexdigest()}")


class Collector:
    def __init__(self, channel, plan, token):
        from collector_clock import CollectorClock

        self.channel, self.plan = channel, plan
        self.url = gateway_url(plan) + api.CUTOVER_PATH
        require(plan["run"] == channel.run and re.fullmatch(r"vlk_[a-z2-7]{12}_[a-zA-Z0-9_-]{43}", token))
        self.token = token
        self.clock = CollectorClock()
        self.clock.tick()
        self.witness = observer.WriterWitness(RECEIPTS)
        self.ledgers = {}
        for role, pin in plan["pins"].items():
            for root in (RECEIPTS, PERMITS):
                (root / role).mkdir(mode=0o700)
            self.ledgers[role] = observer.LaunchLedger(PERMITS / role, pin, causal=role == "writer")

    def tick(self):
        self.clock.tick()
        self.witness.collect()
        self.witness.publish()
        for role, ledger in self.ledgers.items():
            ledger.collect(RECEIPTS / role)

    def wait(self, state, sampler=None):
        self.tick()
        self.channel.status(state)
        while True:
            self.tick()
            if sampler is not None:
                require(sampler.error is None and all(t.is_alive() for t in sampler.threads))
            command = self.channel.receive(NEXT[state])
            if command is not None:
                return command
            time.sleep(.05)

    def converge(self, sampler, position, seconds, *, initial=False):
        deadline = time.monotonic() + seconds
        while True:
            self.tick()
            require(time.monotonic() < deadline and sampler.error is None
                    and all(t.is_alive() for t in sampler.threads))
            with sampler.start_lock:
                if sampler.first is not None:
                    current = sampler.first if initial else sampler.samples[-1]
                    if api.cutover_converged(current, *position):
                        return
                    require(not initial)
            time.sleep(.05)

    def join(self, sampler):
        # The observation window is closed, but outstanding reads can still take up to five seconds.
        deadline = time.monotonic() + api.CUTOVER_JOIN_SECONDS
        while (remaining := deadline - time.monotonic()) > 0:
            if sampler.stop(timeout=min(.05, remaining)):
                return True
            self.tick()
        return False

    def cycle(self, phase, epoch, begin):
        floor = [epoch, int(begin[0])]
        lanes = [api.PersistentCutoverGet() for _ in range(4)]
        fetch = [lambda get=get: get(self.url, self.token) for get in lanes]
        sampler = api.CutoverSampler(fetch[0], self.plan["lineage"], secrets=(self.token,), extra_fetches=fetch[1:])
        sampler.start()
        try:
            self.converge(sampler, floor, api.CUTOVER_FIRST_SECONDS, initial=True)
            start = time.monotonic()
            end = self.wait("sampling-" + phase, sampler)
            sequence, operation, revision = match_end(begin, end)
            self.converge(sampler, [epoch + 1, sequence], api.CUTOVER_CONVERGE_SECONDS)
        finally:
            stop, wall, alive = sampler.end_observation()
            try:
                stopped = self.join(sampler)
            finally:
                for lane in lanes:
                    lane.close()
        require(alive and stopped and sampler.error is None)
        return dict(origin=sampler.origin, cycle_start=start, observed_end=stop, wall_end=wall,
                    lanes=len(lanes), high_water=floor, samples=sampler.samples, thread_error=None,
                    thread_alive=alive, thread_stopped=stopped, operation_id=operation,
                    cut_revision=revision, candidate_sequence=sequence)

    def run(self):
        manual = self.cycle("manual", 1, self.wait("ready"))
        begin = self.wait("complete-manual")
        require(int(begin[0]) >= sequence_floor(manual["candidate_sequence"], manual["samples"]))
        scheduled = self.cycle("scheduled", 2, begin)
        require(manual["operation_id"] != scheduled["operation_id"]
                and manual["cut_revision"] != scheduled["cut_revision"])
        self.wait("complete-scheduled")
        self.tick()
        rosters, reports, grants, receipts, permits = {}, {}, {}, {}, {}
        for role, ledger in self.ledgers.items():
            rosters[role] = ledger.close()
            reports[role] = observer.reconcile(RECEIPTS / role, self.plan["pins"][role], rosters[role],
                                               ledger=ledger, witness=self.witness if role == "writer" else None)
            grants[role] = {k: v.decode("ascii") for k, v in ledger.starts.items()}
            for root, export in ((RECEIPTS, receipts), (PERMITS, permits)):
                export[role] = {name: observer.receipt_bytes(root / role / name).decode("ascii")
                                for name in grants[role]}
        self.clock.tick()
        self.channel.close(dict(**self.plan, qualified=False, reports=reports, rosters=rosters,
                                cycles=dict(manual=manual, scheduled=scheduled), published=self.witness.published,
                                observed=self.witness.observed, grants=grants, receipts=receipts, permits=permits,
                                **self.clock.summary()))


def main(args):
    require(os.geteuid() == 10001 and sys.flags.isolated)
    os.umask(0o077)
    plan = load_plan()
    if args:
        require(args[0] == plan["run"])
        channel = Channel(CONTROL, OUTPUT, args[0])
        print("vlite.collector/1", channel.run, channel.operator(args[1:]), flush=True)
        return
    mounts = (RECEIPTS, PERMITS, OUTPUT)
    require(all(p.is_mount() and not p.is_symlink() and not any(p.iterdir()) for p in mounts)
            and len({(p.stat().st_dev, p.stat().st_ino) for p in mounts}) == 3)
    channel = Channel(CONTROL, OUTPUT, plan["run"])
    channel.claim()
    try:
        Collector(channel, plan, (CONFIG / "reader.token").read_text(encoding="ascii")).run()
    except (ValueError, KeyError, IndexError, TypeError, OSError, RecursionError):
        channel.status("failed")
        time.sleep(60)
        raise
    # Keep this exact replica available for bounded export; never reopen a previous run.
    time.sleep(1800)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (ValueError, KeyError, IndexError, TypeError, OSError, RecursionError):
        sys.exit("collector refused")
