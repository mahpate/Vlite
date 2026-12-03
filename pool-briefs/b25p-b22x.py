"""Batch 21 spot-mutant replay (same protocol as b20-mutants.py): one
mutation at a time, CRLF-safe, exactly one match, restore with git checkout,
tree clean afterwards. Usage: python b21-mutants.py [--baseline] [names...]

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
LEG = ["server::backup_policy::legacy_tests"]
CTL = ["server::writer_authority::barrier::control_tests"]
BUILD = ["--pwsh=deploy/azure-container-apps/ha/qualify-disposable-writer.test.ps1"]
MUTANTS = [
    # S3 (f): mutants the worker reported as caught only by the legacy golden.
    ("S3f-Mf3-legacy-always-needs-snapshot", "src/server/writer_fence.rs",
     r"(!admission\.position_known\(\)\)\s*\.unwrap_or\()false(\))",
     r"\1true\2", LEG, "server"),
    ("S3f-Mf5-absent-budget-serialized", "src/server/backup_policy.rs",
     r'#\[serde\(default, skip_serializing_if = "Option::is_none"\)\](\s*pub disposable_writer:)',
     r"#[serde(default)]\1", LEG, "server"),
    ("S3f-Mf7-publish-reads-authority", "src/server/cloud_backup.rs",
     r"(-> Result<Publication, ApiError> \{)(\s*let id = &manifest\.set_id;\s*if !valid_set_id\(id\)\s*\|\| manifest\.objects\.len\(\) != uploads\.len\(\))",
     r"\1 let _ = self.read_authority();\2", LEG, "server"),
    # Ruling (b): build-environment clearing and the cargo config root allowlist.
    ("RB-1-rustc-bootstrap-kept", "deploy/azure-container-apps/ha/s8-build.ps1",
     re.escape("'RUSTC_BOOTSTRAP', 'RUSTDOC')"), "'RUSTDOC')", BUILD, ""),
    ("RB-2-any-config-root-admitted", "deploy/azure-container-apps/ha/s8-build.ps1",
     re.escape("$refused = @($roots | Where-Object { $script:VLiteS8CargoConfigAllowedRoots -cnotcontains $_ })"),
     "$refused = @()", BUILD, ""),
    # D7: the one-shot injection command (present once the F3b result is merged).
    ("D7-M1-not-one-shot", "src/server/writer_authority/barrier/control.rs",
     re.escape("state.injected = true;"), "let _ = &state;", CTL, "server ha-fault-barriers"),
    # F3 / F3b: every control failure path disarms the run's owned barriers.
    ("F3-M1-fail-run-keeps-barriers", "src/server/writer_authority/barrier/control.rs",
     r"for \(barrier, site\) in armed \{\s*disarm\(&self\.config\.run, barrier, &site\);\s*\}",
     "drop(armed);", CTL, "server ha-fault-barriers"),
    ("F3b-M1-transfer-timeout-direct", "src/server/writer_authority/barrier/control.rs",
     r'self\.fail_run\(\);(\s*Err\(Error::new\(\s*"transfer_unresolved")',
     r'self.state.lock().expect("control state poisoned").failed = true; self.changed.notify_all();\1',
     CTL, "server ha-fault-barriers"),
    ("F3b-M2-listener-direct", "src/server/writer_authority/barrier/control.rs",
     r"(json!\(error\.to_string\(\)\),\s*\);\s*)self\.fail_run\(\);",
     r'\1self.state.lock().expect("control state poisoned").failed = true; self.changed.notify_all();',
     CTL, "server ha-fault-barriers"),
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
