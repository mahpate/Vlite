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

Deviations from the ACA render, all transport-only: loopback http instead of
ACA ingress TLS, Azurite emulator_shared_key instead of managed identity, a
native directory instead of the NFS share, archive interval 60 s instead of
300 s (so the reader tails within the assert timeout), and no ACA probes.

Usage (WSL, as root, docker available):
  python3 local-topology.py --bin /root/sturdy-target/debug/vlite-server \
      --work /root/sa-topo --result /mnt/q/Temp/<dir>/local-topology.json [--keep]
Cleanup removes only what this run created: its Azurite container, its own
processes and its own --work/run-<id> directory. It stops and joins the writer
restart loop first. The run fails (status "failed", exit 1) unless every check
passed AND every cleanup flag is true.
"""
import argparse, base64, datetime, email.utils, hashlib, hmac, json, os, re, secrets
import shutil, signal, socket, subprocess, sys, threading, time, urllib.request, urllib.error

HERE = os.path.dirname(os.path.abspath(__file__))
ACCOUNT = "devstoreaccount1"
KEY_TEXT = "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw=="
AZURITE = "mcr.microsoft.com/azure-storage/azurite:3.38.0"
AUDIENCE = "ha-sa-tenant"
SCOPE = "ha-sa-tenant"
OBJECT = "control.json"
WINDOW = "00:00-23:59"
MIN_RECLAIMED = 64 * 1024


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
        self.stop_writer = threading.Event()
        self.result = {"schema": "vlite.standalone-local-topology/1", "run": self.run, "steps": [], "checks": []}
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("VLITE_")}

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
            raise SystemExit(f"vlite-server {' '.join(argv[:2])} failed ({p.returncode}): {p.stderr.strip()[-2000:]}")
        return p.stdout

    def cli_json(self, *argv):
        out = self.cli(*argv).strip()
        return json.loads(out[out.index("{"):])

    def operator(self, *argv):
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
        open(self.key, "w").write(KEY_TEXT)
        base = {"account": ACCOUNT, "auth": "emulator_shared_key", "endpoint": endpoint,
                "container": "maintenance-data", "coordination_container": "maintenance-coordination"}
        self.archive_target = os.path.join(self.cfg, "archive-target.json")
        self.control_target = os.path.join(self.cfg, "control-target.json")
        write_json(self.archive_target, {**base, "prefix": f"ha/standalone/local-{self.run}/tenant/"})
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
                                 "retention_enabled": False, "target": json.load(open(self.archive_target))})
        self.follower = os.path.join(self.root, "reader-data")
        os.makedirs(self.follower)
        self.reader_apply = os.path.join(self.cfg, "reader.json")
        write_json(self.reader_apply, {"capacity_bytes": 1073741824, "follower_dir": self.follower, "poll_interval_ms": 100,
                                       "staleness_bound_ms": 10000, "target_file": self.archive_target,
                                       "shared_key_file": self.key})
        self.gateway_port = free_port()
        self.gateway_cfg = os.path.join(self.cfg, "gateway.json")
        write_json(self.gateway_cfg, {"active_kid": "ha-sa-k1", "allow_remote": False, "bind": f"127.0.0.1:{self.gateway_port}",
                                      "control_state": control_state, "drain_timeout_ms": 1000, "envelope_lifetime_ms": 1000,
                                      "max_buckets": 10000, "max_in_flight": 256, "max_replicas": 4,
                                      "max_request_bytes": 1048576, "poll_interval_ms": 100, "public_key_bundle_file": bundle,
                                      "readiness_propagation_ms": 1000, "s_ctl_ms": 5000, "signing_key_file": signing,
                                      "upstream_timeout_ms": 30000})
        self.token_file = os.path.join(self.cfg, "backend.token")
        open(self.token_file, "w").write(secrets.token_hex(32))
        self.writer_port, self.reader_port = free_port(), free_port()
        self.database = os.path.join(self.data, "vectors.vlite")

    def bootstrap(self, *argv):
        env = {**self.env, "VLITE_FIXTURE_BIN": self.args.bin, "VLITE_FIXTURE_DATA": self.data,
               "VLITE_FIXTURE_ARCHIVE": self.archive_target, "VLITE_FIXTURE_CONTROL": self.control_target,
               "VLITE_FIXTURE_SHARED_KEY_FILE": self.key, "VLITE_FIXTURE_CONTROL_OBJECT": OBJECT,
               "VLITE_FIXTURE_SCOPE": SCOPE, "VLITE_FIXTURE_PORT": str(free_port())}
        p = subprocess.run(["bash", os.path.join(HERE, "bootstrap.sh"), *argv], env=env, capture_output=True, text=True,
                           timeout=600)
        with open(os.path.join(self.logs, f"bootstrap-{argv[0]}.log"), "a") as f:
            f.write(p.stderr)
        if p.returncode != 0:
            raise SystemExit(f"bootstrap {argv[0]} failed: {p.stderr.strip()[-2000:]}")
        return p.stdout

    # ---------- processes ----------
    def writer_loop(self):
        argv = [self.args.bin, self.database, "--serve-mode", "writer", "--bind", f"127.0.0.1:{self.writer_port}",
                "--gateway-trust-file", self.trust, "--token-file", self.token_file, "--durability", "full",
                "--authority-target-file", self.archive_target, "--authority-shared-key-file", self.key,
                "--archive-policy-file", self.policy]
        env = {**self.env, "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE": self.key}
        while not self.stop_writer.is_set():
            proc = self.spawn("writer", argv, env)
            started = time.time()
            code = proc.wait()
            self.writer_runs.append({"pid": proc.pid, "started": started, "seconds": round(time.time() - started, 1),
                                     "exit": code})
            if not self.stop_writer.is_set():
                time.sleep(2)  # ACA restart backoff stand-in

    def start(self):
        out = self.bootstrap("init")
        line = next(l for l in out.splitlines() if l.startswith("VLITE_FIXTURE_TOKENS "))
        self.tokens_file = os.path.join(self.root, "tokens.txt")
        open(self.tokens_file, "w").write(line)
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
        self.reader = self.spawn("reader", reader_argv)
        reader = f"http://127.0.0.1:{self.reader_port}"
        wait_for("reader /ready", lambda: http("GET", reader + "/ready")[0] == 200, 180)
        self.step("reader ready", pid=self.reader.pid)
        out = self.bootstrap("route", writer, AUDIENCE, reader, "1")
        self.step("bootstrap route", routed=next(l for l in out.splitlines() if l.startswith("VLITE_FIXTURE_ROUTED")))
        self.gateway = self.spawn("gateway", [self.args.bin, "gateway", "--config", self.gateway_cfg])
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
        return open(os.path.join(self.logs, "gateway.log"), errors="replace").read().count("gateway_reader_fallback")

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

    def route_epoch(self):
        return json.load(open(os.path.join(self.data, "fixture", "routes.json")))[0]["epoch"]

    def journal_checks(self, label, report, epoch_before):
        text = json.dumps(report)
        journal = report.get("journal") or {}
        reclaimed = [int(m) for m in re.findall(r'"reclaimed_bytes": (\d+)', text)]
        self.check(f"{label}: journal step finalized", journal.get("step") == "finalized", f"step {journal.get('step')}")
        self.check(f"{label}: reclaimed bytes >= {MIN_RECLAIMED}", bool(reclaimed) and max(reclaimed) >= MIN_RECLAIMED,
                   f"reclaimed {reclaimed}")
        shown = self.operator("authority", "show")
        self.check(f"{label}: epoch advanced", shown["epoch"] > epoch_before and shown["head"]["epoch"] == shown["epoch"],
                   f"{epoch_before} -> {shown['epoch']} head {shown['head']['epoch']}")
        self.check(f"{label}: no handoff left", not shown.get("maintenance"), json.dumps(shown.get("maintenance")))
        self.check(f"{label}: route still at epoch 1 (G9 floor)", self.route_epoch() == 1)
        self.result[label] = {"journal": journal, "reclaimed_bytes": max(reclaimed), "epoch_before": epoch_before,
                              "epoch_after": shown["epoch"], "head_set": shown["head"].get("set_id")}
        return shown["epoch"]

    # ---------- cycles ----------
    def manual_cycle(self):
        before = self.operator("authority", "show")
        operation = secrets.token_hex(16)
        runs = len(self.writer_runs)
        frozen = self.operator("maintenance", "freeze", "--operation-id", operation, "--expected-epoch",
                               str(before["epoch"]), "--expected-revision", before["revision"])
        self.step("manual freeze", operation=operation, epoch=frozen["authority"]["epoch"])
        wait_for("frozen writer exit", lambda: len(self.writer_runs) > runs, 60)
        ready = self.operator("maintenance", "run", "--operation-id", operation, "--database", self.database,
                              "--writer-stopped", "confirmed", "--window", WINDOW)
        self.check("manual: run left the journal ready", ready["journal"]["step"] == "ready", ready["journal"]["step"])
        self.step("manual run", step=ready["journal"]["step"])
        target = frozen["authority"]["epoch"]
        wait_for(f"head epoch {target}", lambda: (s := self.operator("authority", "show")).get("head") and
                 s["head"].get("epoch") == target and not s.get("maintenance"), 240)
        report = self.operator("maintenance", "finalize", "--operation-id", operation, "--database", self.database)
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

    def run_all(self):
        self.setup()
        self.start()
        self.assert_phase("seed")
        self.assert_phase("churn")
        self.check_reader_round(1, 1)
        reader_pid, gateway_pid = self.reader.pid, self.gateway.pid
        epoch = self.manual_cycle()
        self.assert_phase("verify", 1)
        self.check_reader_round(2, epoch)
        self.assert_phase("churn", 2)  # fresh dead bytes for the scheduled compaction
        epoch = self.scheduled_cycle()
        self.assert_phase("verify", 2)
        self.check_reader_round(3, epoch)
        self.check("reader and gateway never restarted", self.reader.poll() is None and self.gateway.poll() is None and
                   self.reader.pid == reader_pid and self.gateway.pid == gateway_pid)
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
        if not self.args.keep:
            shutil.rmtree(self.root, ignore_errors=True)
            self.result["cleanup"]["run_dir_removed"] = not os.path.exists(self.root)
        return all(self.result["cleanup"].values())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--result", required=True)
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
    topology = Topology(args)
    topology.result["bin_sha256"] = hashlib.sha256(open(args.bin, "rb").read()).hexdigest()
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
        write_json(args.result, topology.result)
        print(f"result {topology.result['status']}: {args.result}")
    if topology.result["status"] != "passed":
        sys.exit(1)


if __name__ == "__main__":
    main()
