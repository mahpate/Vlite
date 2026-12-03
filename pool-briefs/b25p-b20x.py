"""Batch 20 spot-mutant replay (same protocol as b12-mutants.py): one
mutation at a time, CRLF-safe, exactly one match, restore with git checkout,
tree clean afterwards. Usage: python b13-mutants.py [--baseline] [names...]"""
import os
import re
import subprocess
import sys

ROOT = os.environ["MUT_ROOT"]
ENV = dict(os.environ, CARGO_TARGET_DIR=os.environ["MUT_TARGET"])
LOG = os.environ["MUT_LOG"]
S3 = ["server::writer_fence", "server::backup_policy::s3_tests"]

# (name, file, regex, replacement, selectors, features)
# A selector "--test=NAME" runs that integration test target instead of --lib.
TP = ["server::tenant_provisioning"]
RI = "src/server/tenant_provisioning/reader_inputs.rs"
RD = "src/server/tenant_provisioning/worker/readers.rs"
MUTANTS = [
    # S2d spot mutants (request sites, seam, replay, open_attempt).
    ("S2d-R2-direct-site-before-verify", "src/server.rs",
     r"(fence\.verify_before_commit\(\)\?;)(\s*)(let result = \{\s*#\[cfg\(any\(test, feature = \"ha-fault-barriers\"\)\)\]\s*let _section = writer_authority::request_site::commit_section\(site\);)",
     r"\3\2\1", ["server::writer_authority::disposable"], "server ha-fault-barriers"),
    ("S2d-G2-group-site-before-verify", "src/server.rs",
     r"(move \|db\| \{\s*)(fence\.verify_before_commit\(\)\?;)(\s*)(#\[cfg\(any\(test, feature = \"ha-fault-barriers\"\)\)\]\s*let _section = writer_authority::request_site::commit_section\(site\);)",
     r"\1\4\3\2", ["server::writer_authority::disposable"], "server ha-fault-barriers"),
    ("S2d-J1-no-late-check", "src/server/cloud_backup/inject.rs",
     re.escape("if entry.closed {"), "if false && entry.closed {",
     ["server::cloud_backup::inject", "server::writer_authority::disposable"], "server ha-fault-barriers"),
    ("S2d-P1-no-replay-reach", "src/server/cloud_backup/archive.rs",
     r"super::super::writer_fence::barrier_site::reach\(\s*super::super::writer_authority::barrier::Barrier::DuringRestoreReplay,\s*\);",
     "let _ = super::super::writer_authority::barrier::Barrier::DuringRestoreReplay;",
     ["server::writer_authority::disposable"], "server ha-fault-barriers"),
    ("S2d-O1-legacy-open", "src/server/admin.rs",
     re.escape("super::backup_policy::Runtime::open_attempt(directory.clone(), attempt)?"),
     "{ let _ = attempt; super::backup_policy::Runtime::open(directory.clone())? }",
     ["server::writer_authority::disposable", "server::backup_policy", "server::admin"], "server ha-fault-barriers"),
    # K3 spot mutants (reader reference closure).
    ("K3-a-reresolve-skips-readback", "src/server/reader_apply/closure.rs",
     re.escape("check_readback(port, &receipt)?;"), "let _ = &receipt;",
     ["server::reader_apply::closure"], "server"),
    ("K3-b-finish-skips-drain-check", "src/server/reader_apply/closure.rs",
     re.escape("check_drain(&self.receipt.plan.inventory, &self.receipt.drain)?;"), "let _ = &self.receipt.drain;",
     ["server::reader_apply::closure"], "server"),
]

if os.environ.get('MUT_SKIP_PWSH'):
    MUTANTS = [m for m in MUTANTS if not any(str(s).startswith('--pwsh=') for s in m[4])]


def run(args):
    return subprocess.run(args, cwd=ROOT, env=ENV, capture_output=True, text=True,
                          encoding="utf-8", errors="replace")


def test(selectors, features):
    targets = [s.split("=", 1)[1] for s in selectors if s.startswith("--test=")]
    if targets:
        args = ["cargo", "test", "--locked", "--features", features, "--no-fail-fast"]
        for target in targets:
            args += ["--test", target]
        return run(args)
    return run(["cargo", "test", "--locked", "--features", features, "--lib",
                "--no-fail-fast", "--"] + list(selectors))


def summarize(result):
    combined = result.stdout + result.stderr
    totals = re.findall(r"test result: \w+\. (\d+) passed; (\d+) failed", combined)
    failed = [line for line in combined.splitlines()
              if line.startswith("test ") and line.endswith("FAILED")]
    compile_error = "error[E" in combined or "could not compile" in combined
    return totals, failed, compile_error


def main():
    args = sys.argv[1:]
    baseline = "--baseline" in args
    only = {a for a in args if not a.startswith("--")}
    out = open(LOG, "a", encoding="utf-8")
    if run(["git", "status", "--porcelain"]).stdout.strip():
        print("tree not clean")
        return 2
    if baseline:
        seen = set()
        for _, _, _, _, selectors, features in MUTANTS:
            key = (tuple(selectors), features)
            if key in seen:
                continue
            seen.add(key)
            totals, failed, compile_error = summarize(test(selectors, features))
            line = f"BASELINE {selectors} [{features}]: totals={totals} failed={failed[:6]} compile_error={compile_error}"
            print(line, flush=True)
            out.write(line + "\n")
    for name, path, pattern, repl, selectors, features in MUTANTS:
        if only and name not in only:
            continue
        full = os.path.join(ROOT, path)
        text = open(full, "rb").read().decode("utf-8")
        if len(re.findall(pattern, text)) != 1:
            print(f"{name}: expected exactly one match")
            return 3
        open(full, "wb").write(re.sub(pattern, repl, text, count=1).encode("utf-8"))
        try:
            result = test(selectors, features)
        finally:
            run(["git", "checkout", "--", path])
        totals, failed, compile_error = summarize(result)
        verdict = "KILLED" if failed else "COMPILE-ERROR" if compile_error else "SURVIVED"
        line = f"{name}: {verdict} totals={totals} failed={failed[:6]}"
        print(line, flush=True)
        out.write(line + "\n")
        out.flush()
    status = run(["git", "status", "--porcelain"]).stdout.strip()
    print("tree clean after restore:", not status, status)
    return 0


if __name__ == "__main__":
    sys.exit(main())
