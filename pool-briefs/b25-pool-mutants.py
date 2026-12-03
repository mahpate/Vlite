"""Batch 25 spot-mutant replay for a pool worker.

Clones this checkout's committed HEAD into %TEMP%\\b25-mutrun-<group> and
never mutates the checkout itself. It then runs one mutant group, one mutant
at a time, with `--baseline` first. PowerShell-suite mutants are skipped
(MUT_SKIP_PWSH); the coordinator runs those.

Usage: python pool-briefs/b25-pool-mutants.py A|B
  A = b25p-b24x (S5 decision 28 + E3 closure, 12) + b25p-sp (seed-publish, 7)
  B = b25p-b22x (S3f, D7, F3, F3b; cargo only, 7) + b25p-b20x (S2d, 7)
"""
import os
import shutil
import stat
import subprocess
import sys
import tempfile

GROUPS = {
    "A": ["b25p-b24x.py", "b25p-sp.py"],
    "B": ["b25p-b22x.py", "b25p-b20x.py"],
}


def _writable(func, path, _info):
    os.chmod(path, stat.S_IWRITE)
    func(path)


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in GROUPS:
        print(__doc__)
        return 2
    group = sys.argv[1]
    here = os.path.dirname(os.path.abspath(__file__))
    repo = os.path.dirname(here)
    temp = tempfile.gettempdir()
    clone = os.path.join(temp, f"b25-mutrun-{group}")
    target = os.path.join(temp, f"b25-mutrun-{group}-target")
    if os.path.exists(clone):
        shutil.rmtree(clone, onerror=_writable)
    subprocess.run(["git", "clone", "-q", "--no-hardlinks", repo, clone], check=True)
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=clone,
                          capture_output=True, text=True).stdout.strip()
    print(f"clone {clone} at {head}; target {target}", flush=True)
    env = dict(os.environ, MUT_ROOT=clone, MUT_TARGET=target, MUT_SKIP_PWSH="1",
               MUT_LOG=os.path.join(temp, f"b25-mutrun-{group}.log"))
    for script in GROUPS[group]:
        print(f"=== {script}", flush=True)
        result = subprocess.run([sys.executable, os.path.join(here, script), "--baseline"], env=env)
        print(f"=== {script} exit={result.returncode}", flush=True)
    status = subprocess.run(["git", "status", "--porcelain"], cwd=clone,
                            capture_output=True, text=True).stdout.strip()
    print("temp clone clean after all groups:", not status, status, flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
