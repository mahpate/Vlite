"""Independent replay of E3 spot mutants in a temporary clone (never mutates this checkout)."""
import json, os, re, shutil, subprocess, sys, tempfile

here = os.path.dirname(os.path.abspath(__file__))
repo = os.path.dirname(here)
muts = json.load(open(os.path.join(here, "e3-mutants.json"), encoding="utf-8"))
tmp = os.path.join(tempfile.gettempdir(), "e3-replay")
target = os.path.join(tempfile.gettempdir(), "e3-replay-target")
shutil.rmtree(tmp, ignore_errors=True)
subprocess.run(["git", "clone", "-q", "--no-hardlinks", repo, tmp], check=True)
env = dict(os.environ, CARGO_TARGET_DIR=target)
SEL = "server::reader_apply"


def test(selector=SEL):
    r = subprocess.run(["cargo", "test", "--locked", "--features", "server", "--lib", "--no-fail-fast", "--", selector],
                       cwd=tmp, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace")
    out = r.stdout + r.stderr
    totals = re.findall(r"test result: \w+\. (\d+) passed; (\d+) failed", out)
    failed = [l[5:-10] for l in out.splitlines() if l.startswith("test ") and l.endswith(" ... FAILED")]
    return r.returncode, totals, failed, ("error[E" in out or "could not compile" in out)


code, totals, failed, comp = test()
print(f"BASELINE reader_apply exit={code} totals={totals} failed={failed} compile_error={comp}")
print("| Mutant | Verdict | Failing tests | Expected killer |")
print("|---|---|---|---|")
for m in muts:
    path = os.path.join(tmp, m["file"])
    text = open(path, "rb").read().decode("utf-8")
    n = text.count(m["find"])
    if n != 1:
        print(f"| {m['name']} | NOT RUN ({n} matches) | | {m['expect']} |")
        continue
    open(path, "wb").write(text.replace(m["find"], m["replace"], 1).encode("utf-8"))
    try:
        code, totals, failed, comp = test()
    finally:
        open(path, "wb").write(text.encode("utf-8"))
    verdict = "KILLED" if failed else ("COMPILE-ERROR" if comp else "SURVIVED")
    print(f"| {m['name']} | {verdict} | {'; '.join(failed[:4])} | {m['expect']} |", flush=True)
clean = subprocess.run(["git", "status", "--porcelain"], cwd=tmp, capture_output=True, text=True).stdout.strip()
print("temp clone clean after restore:", not clean)
code, totals, failed, comp = test("")
print(f"FULL LIB exit={code} totals={totals} failed={failed[:10]} compile_error={comp}")