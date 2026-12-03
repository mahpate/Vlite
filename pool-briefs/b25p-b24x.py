"""Batch 24 spot-mutant replay (same protocol as b20-mutants.py): one
mutation at a time, CRLF-safe, exactly one match, restore with git checkout,
tree clean afterwards. Usage: python b24-mutants.py [--baseline] [names...]

A selector "--pwsh=SUITE" runs that HA PowerShell suite under pwsh (with
CI's two CARGO_PROFILE variables set) and counts a nonzero exit as killed."""
import os
import re
import subprocess
import sys

ROOT = os.environ["MUT_ROOT"]
ENV = dict(os.environ, CARGO_TARGET_DIR=os.environ["MUT_TARGET"])
PWSH_ENV = dict(ENV, CARGO_PROFILE_DEV_DEBUG="line-tables-only",
                CARGO_PROFILE_TEST_DEBUG="line-tables-only")
LOG = os.environ["MUT_LOG"]

BP = "src/server/backup_policy.rs"
S3E = ["server::backup_policy", "server::writer_fence", "server::archive_admission"]
QUAL = ["--pwsh=deploy/azure-container-apps/ha/qualify-disposable-writer.test.ps1"]

# (name, file, regex, replacement, selectors, features)
CS = "src/server/control_state.rs"
TR = "src/server/tenant_provisioning/transfer.rs"
S5 = ["server::control_state", "server::tenant_provisioning", "server::failover"]
RA = ["server::reader_apply"]
CL = "src/server/reader_apply/closure.rs"
RP = "src/server/reader_apply/closure/replay.rs"
JN = "src/server/reader_apply/closure/journal.rs"
MUTANTS = [
    # S5 decision 28(d): the Transferred release gate in control_state::release_lifecycle.
    ("S5-D28-M3-cancelled-slot-released", CS,
     r"(\*kind == OperationKind::Transfer\s*)&& !\*cancellation_requested(\s*&& receipt\.is_none\(\)\s*&& self\.record_for)",
     r"\1\2", S5, "server"),
    ("S5-D28-M1-routed-tenant-released", CS,
     r"(OperationKind::Transfer\s*&& !\*cancellation_requested\s*&& receipt\.is_none\(\)\s*)&& self\.record_for\(sealed\.tenant_id\(\)\)\.is_none\(\)(\s*&& landed\.is_some_and)",
     r"\1\2", S5, "server"),
    ("S5-D28-M5-no-digest-equality", CS,
     r"\s*&& landed\.receipt\(\) == transfer_receipt", "", S5, "server"),
    # S5 transfer::finishable: journal and the D5 cancel flag.
    ("S5-F1-finishable-skips-journal", TR,
     re.escape("Ok(journaled(intent, &journal, landed.receipt())?.then_some(landed))"),
     "let _ = journal; Ok(Some(landed))", S5, "server"),
    ("S5-F4r-finishable-admits-cancelled", TR,
     r"(kind: Kind::Transfer,\s*)cancellation_requested: false,(\s*receipt: None,\s*\.\.\s*\}\)\s*\);\s*if !held)",
     r"\1cancellation_requested: _,\2", S5, "server"),
    # Pool E3 (decision 30 D6): independent replay, since the pool is unreachable.
    ("E3-R1-closed-decoder-admits-prepared", CL, re.escape("if receipt.phase != Phase::Closed {"),
     "if receipt.phase == Phase::Drained {", RA, "server"),
    ("E3-R2-nonterminal-decoder-admits-closed", CL, re.escape("if receipt.phase == Phase::Closed {"),
     "if false {", RA, "server"),
    ("E3-R3-absent-hold-without-intent", RP, re.escape("None if history.intents.contains(&held.id) => {}"),
     "None => {}", RA, "server"),
    ("E3-R4-replacement-released", RP, re.escape("receipt.phase = Phase::Closed;"),
     "for r in &receipt.replacement_holds { let _ = port.release(r, expected, owner); } receipt.phase = Phase::Closed;",
     RA, "server"),
    ("E3-R5-protocol-fence-ignored", JN, re.escape("|| index.owner(binding)? != *owner"),
     "|| index.owner(binding)?.owner_digest != owner.owner_digest", RA, "server"),
    ("E3-R6-append-readback-skipped", JN, re.escape("if index.entries(binding)? != expected {"),
     "if false {", RA, "server"),
    ("E3-R7-closed-without-settled-history", JN,
     re.escape("if expected != receipt || history.settled.len() != prior.old_holds.len() {"),
     "if expected != receipt {", RA, "server"),
]

if os.environ.get('MUT_SKIP_PWSH'):
    MUTANTS = [m for m in MUTANTS if not any(str(s).startswith('--pwsh=') for s in m[4])]


def run(args, env=ENV):
    return subprocess.run(args, cwd=ROOT, env=env, capture_output=True, text=True,
                          encoding="utf-8", errors="replace")


def test(selectors, features):
    suites = [s.split("=", 1)[1] for s in selectors if s.startswith("--pwsh=")]
    if suites:
        return [run(["pwsh", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                     "-File", suite], env=PWSH_ENV) for suite in suites]
    targets = [s.split("=", 1)[1] for s in selectors if s.startswith("--test=")]
    if targets:
        args = ["cargo", "test", "--locked", "--features", features, "--no-fail-fast"]
        for target in targets:
            args += ["--test", target]
        return run(args)
    return run(["cargo", "test", "--locked", "--features", features, "--lib",
                "--no-fail-fast", "--"] + list(selectors))


def summarize(result):
    if isinstance(result, list):
        failed = [f"pwsh exit {r.returncode}: {(r.stdout + r.stderr).strip().splitlines()[-1:]}"
                  for r in result if r.returncode != 0]
        passed = [(r.stdout + r.stderr).strip().splitlines()[-1:] for r in result if r.returncode == 0]
        return passed, failed, False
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
            out.flush()
    for name, path, pattern, repl, selectors, features in MUTANTS:
        if only and name not in only:
            continue
        full = os.path.join(ROOT, path)
        text = open(full, "rb").read().decode("utf-8")
        if len(re.findall(pattern, text)) != 1:
            line = f"{name}: expected exactly one match, found {len(re.findall(pattern, text))}"
            print(line, flush=True)
            out.write(line + "\n")
            out.flush()
            continue
        expand = re.search(r"\\[1-9]", repl) is not None
        open(full, "wb").write(re.sub(pattern, (lambda m: m.expand(repl)) if expand else (lambda _m: repl),
                                      text, count=1).encode("utf-8"))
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
