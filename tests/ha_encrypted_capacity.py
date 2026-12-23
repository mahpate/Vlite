"""Local encrypted-writer disk-pressure and rollover diagnostics, not ACA qualification."""

import hashlib
import json
from pathlib import Path
import re
import runpy
import subprocess

ROOT = Path(__file__).resolve().parents[1]
UBUNTU = runpy.run_path(str(ROOT / "tests/ha_tenant_installer.py"))["UBUNTU"]
PREFIX = "server::writer_authority::disposable::tests::flow::pressure::"
CASES = (
    "encrypted_restore_on_bounded_tmpfs",
    "encrypted_writer_serves_at_the_download_threshold",
    "encrypted_writer_with_repeated_rollover",
    "encrypted_writer_rebuilds_search_after_checkpoint_recovery",
)

# The write-pressure mount is separate from the store fixture and all host files.
RUN = r"""
test "$(id -u)" = 10001
test "$(cat /sys/fs/cgroup/memory.max)" = 1073741824
test "$(cat /sys/fs/cgroup/memory.swap.max)" = 0
test "$(cat /sys/fs/cgroup/cpu.max)" = '50000 100000'
test "$(stat -fc '%T %S %b %a' /pressure)" = 'tmpfs 4096 49152 49152'
test "$(stat -fc '%T %S %b %a' /replacement)" = 'tmpfs 4096 49152 49152'
test "$(stat -fc '%T %S %b %a' /tmp)" = 'tmpfs 4096 65536 65536'
test "$(sha256sum /vlite-test | cut -d' ' -f1)" = "$2"
timeout -k 5s 180s /vlite-test --ignored --exact "$1" --test-threads=1 --nocapture
printf 'peak %s\n' "$(cat /sys/fs/cgroup/memory.peak)"
printf 'limit %s\n' "$(cat /sys/fs/cgroup/memory.max)"
cat /sys/fs/cgroup/memory.events
"""


def exercise(binary, digest, case):
    result = subprocess.run([
        "docker", "run", "--rm", "--network=none", "--read-only", "--user", "10001:10001",
        "--cap-drop=ALL", "--security-opt=no-new-privileges", "--log-driver=none",
        "--memory=1g", "--memory-swap=1g", "--cpus=0.5",
        "--tmpfs", "/tmp:rw,size=256m,noexec,nosuid,nodev,mode=1777",
        "--tmpfs", "/pressure:rw,size=192m,noexec,nosuid,nodev,mode=0700,uid=10001,gid=10001",
        "--tmpfs", "/replacement:rw,size=192m,noexec,nosuid,nodev,mode=0700,uid=10001,gid=10001",
        "--mount", f"type=bind,src={binary},dst=/vlite-test,readonly",
        "-e", "CONTAINER_APP_REPLICA_NAME=writer-local", "-e", "VLITE_PRESSURE_TEST=isolated-tmpfs",
        UBUNTU, "sh", "-ec", RUN, "sh", PREFIX + case, digest,
    ], capture_output=True, text=True)
    # Never relay raw service logs or failed fixture assertions.
    if result.returncode or "test result: ok. 1 passed; 0 failed; 0 ignored;" not in result.stdout:
        panic = re.search(r"panicked at ([\w/]+\.rs:\d+:\d+)", result.stderr)
        where = panic[1] if panic else "check Docker, cgroup v2 and private tmpfs limits"
        if result.returncode == 124:
            where = "exceeded the 180-second case timeout"
        raise RuntimeError(f"{case} failed ({result.returncode}): {where}")
    line, = re.findall(r"VLITE_CAPACITY (\{[^\n]+\})", result.stdout)
    readings = json.loads(line)
    counters = {}
    pattern = r"^(peak|limit|oom|oom_kill|oom_group_kill)\b *(.*)$"
    for key, value in re.findall(pattern, result.stdout, re.MULTILINE):
        if key in counters or not re.fullmatch(r"[0-9]+", value):
            raise RuntimeError(f"{case}: invalid cgroup counter {key}")
        counters[key] = int(value)
    if (counters.get("limit") != 1 << 30 or not counters.get("peak")
            or counters.get("oom") != 0 or counters.get("oom_kill") != 0
            or counters.get("oom_group_kill") not in (None, 0)):
        raise RuntimeError(f"{case}: missing peak/OOM evidence or cgroup OOM")
    if not readings["samples"]:
        raise RuntimeError(f"{case}: missing phase samples")
    for row in readings["samples"]:
        peak = row["cgroup_peak_bytes"]
        if (row["cgroup_limit_bytes"] != counters["limit"]
                or type(peak) is not int or not 0 < peak <= counters["peak"]):
            raise RuntimeError(f"{case}: phase memory limit or peak disagrees with the container")
        for name in ("oom", "oom_kill", "oom_group_kill"):
            value = row[name]
            if (value is not None and type(value) is not int) or value != counters.get(name):
                raise RuntimeError(f"{case}: inconsistent phase counter {name}")
    return {"case": case, "cgroup": counters, **readings}


def main():
    # Build both 32k HNSW indexes within the same half-core deadline as the smaller cases.
    build = subprocess.check_output([
        "cargo", "test", "--release", "--locked", "--features", "server", "--lib", "--no-run",
        "--message-format=json-render-diagnostics",
    ], cwd=ROOT, text=True)
    binary, = (Path(item["executable"]) for item in map(json.loads, build.splitlines())
               if item.get("executable") and item["target"]["name"] == "vlite" and item["profile"]["test"])
    with binary.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    print(json.dumps({
        "schema": "vlite.encrypted-writer-local-exercise/1", "qualified": False,
        "image": UBUNTU, "test_binary_sha256": digest, "archive": "memory",
        "memory_limit_bytes": 1 << 30, "cpu_millicores": 500,
        "sampling": "phase boundaries only; transient disk peaks unknown; memory includes test harness and tmpfs",
        "runs": [exercise(binary, digest, case) for case in CASES],
    }, separators=(",", ":")))


if __name__ == "__main__":
    main()
