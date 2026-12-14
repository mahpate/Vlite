"""Probe seed.rs Linux open-file placement, not production install authority."""
import argparse
import ctypes
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
from datetime import datetime, timezone


PAYLOAD = b"synthetic VLite seed placement probe\n" * 2048
EXISTING = b"preserve this synthetic collision target\n"
SESSION = "46b47623-8544-48a4-a35e-453a8af167f1"
MARKER = "VLITE_SEED_OPENFILE_REPORT="


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def filesystem_kind(path):
    candidates = []
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        mount, details = line.split(" - ", 1)
        point = Path(mount.split()[4].replace("\\040", " "))
        if path == point or point in path.parents:
            candidates.append((len(str(point)), details.split()[0]))
    require(bool(candidates), "No matching mountinfo record")
    return max(candidates)[1]


def child_probe(root, expected):
    report = {"checks": [], "result": "incomplete", "uid": os.getuid(),
              "gid": os.getgid(), "filesystem": filesystem_kind(root)}
    fd = None
    phase = "identity_and_mount"
    try:
        require(os.getuid() == 10001 and os.getgid() == 10001,
                "Probe must run permanently as UID/GID 10001")
        require(report["filesystem"] == expected, "Unexpected filesystem")
        require(stat.S_IMODE(root.stat().st_mode) == 0o700, "Nonprivate directory")
        report["checks"].append({"name": phase, "passed": True})

        phase = "open_unnamed_tmpfile"
        fd = os.open(root, os.O_RDWR | os.O_TMPFILE | os.O_CLOEXEC, 0o600)
        source = os.fstat(fd)
        require(stat.S_ISREG(source.st_mode) and source.st_nlink == 0,
                "Expected an unnamed regular file")
        require(source.st_uid == 10001 and stat.S_IMODE(source.st_mode) == 0o600,
                "Unexpected file ownership or mode")
        require(not list(root.iterdir()), "O_TMPFILE exposed a directory entry")
        report["checks"].append({"name": phase, "passed": True})

        phase = "write_and_sync_exact_bytes"
        with os.fdopen(fd, "r+b", closefd=False) as output:
            output.write(PAYLOAD)
            output.flush()
            os.fsync(fd)
            output.seek(0)
            require(output.read() == PAYLOAD, "Open file content differs")
        report["checks"].append({"name": phase, "passed": True})

        libc = ctypes.CDLL(None, use_errno=True)
        linkat = libc.linkat
        linkat.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int,
                           ctypes.c_char_p, ctypes.c_int]
        linkat.restype = ctypes.c_int

        def link_opened(destination):
            result = linkat(-100, f"/proc/self/fd/{fd}".encode(),
                            -100, os.fsencode(destination), 0x400)
            if result != 0:
                code = ctypes.get_errno()
                raise OSError(code, os.strerror(code))

        occupied = root / "existing"
        with occupied.open("xb") as output:
            output.write(EXISTING)
        phase = "existing_destination_refused"
        try:
            link_opened(occupied)
        except OSError as error:
            require(error.errno == errno.EEXIST, f"Unexpected collision errno {error.errno}")
        else:
            raise AssertionError("Existing destination was replaced")
        require(occupied.read_bytes() == EXISTING, "Collision target changed")
        require(os.fstat(fd).st_nlink == 0, "Collision named the source")
        report["checks"].append({"name": phase, "passed": True})

        phase = "name_opened_file"
        target = root / "final"
        link_opened(target)
        placed = target.stat()
        source = os.fstat(fd)
        require((source.st_dev, source.st_ino) == (placed.st_dev, placed.st_ino),
                "Final does not identify the open file")
        require(source.st_nlink == 1 and placed.st_uid == 10001
                and stat.S_IMODE(placed.st_mode) == 0o600, "Invalid final metadata")
        require(target.read_bytes() == PAYLOAD, "Final bytes differ")
        report["checks"].append({"name": phase, "passed": True})

        phase = "repeat_link_refused"
        try:
            link_opened(target)
        except OSError as error:
            require(error.errno == errno.EEXIST, f"Unexpected repeat errno {error.errno}")
        else:
            raise AssertionError("Repeated link succeeded")
        require(os.fstat(fd).st_nlink == 1, "Repeated link changed source")
        report["checks"].append({"name": phase, "passed": True})

        phase = "directory_sync_and_close"
        directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
        os.close(fd)
        fd = None
        require(target.read_bytes() == PAYLOAD and occupied.read_bytes() == EXISTING,
                "Closing changed a target")
        report["checks"].append({"name": phase, "passed": True})
        report["result"] = "passed"
    except (OSError, AssertionError) as error:
        report["checks"].append({"name": phase, "passed": False,
                                 "error": str(error), "errno": getattr(error, "errno", None)})
        report["result"] = "failed"
    finally:
        if fd is not None:
            os.close(fd)
    print(json.dumps(report, sort_keys=True))
    return 0 if report["result"] == "passed" else 1


def main(args):
    if args.child:
        return child_probe(args.target, args.expect_filesystem)
    require(os.geteuid() == 0, "Parent needs root only to set up/drop identity")
    require(re.fullmatch(r"[a-f0-9]{8}", args.run) is not None, "Invalid run identifier")
    target = args.target.resolve(strict=True)
    require(target == args.target and target.is_dir(), "Target must be canonical")
    require(filesystem_kind(target) == args.expect_filesystem, "Unexpected parent filesystem")
    root = target / f"vlite-46b476-seed-openfile-{args.run}"
    report = {
        "schema": "vlite.seed-openfile-probe/1", "session": SESSION, "run": args.run,
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "source_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        "root": str(root), "result": "incomplete",
        "scope": "single-client syscall observation; no installation, isolation, cross-client or crash proof",
        "cleanup": {"removed": False},
    }
    root.mkdir(mode=0o700)
    try:
        os.chown(root, 10001, 10001)
        child = subprocess.run(
            [sys.executable, __file__, "--child", "--target", str(root),
             "--expect-filesystem", args.expect_filesystem, "--run", args.run],
            user=10001, group=10001, extra_groups=[], capture_output=True, text=True,
            timeout=90, check=False,
        )
        report["child_exit"] = child.returncode
        report["child_stderr"] = child.stderr
        report["probe"] = json.loads(child.stdout)
        report["result"] = report["probe"]["result"]
        require(child.returncode == (0 if report["result"] == "passed" else 1),
                "Exit status disagrees with report")
    except (OSError, AssertionError, ValueError, subprocess.TimeoutExpired) as error:
        report["result"] = "error"
        report["error"] = str(error)
    finally:
        try:
            for name, contents in (("existing", EXISTING), ("final", PAYLOAD)):
                path = root / name
                if path.exists() or path.is_symlink():
                    info = path.lstat()
                    require(stat.S_ISREG(info.st_mode) and info.st_uid == 10001,
                            f"Refusing cleanup of unexpected {name}")
                    require(path.read_bytes() == contents, f"Unexpected bytes in {name}")
                    path.unlink()
            root.rmdir()
            report["cleanup"]["removed"] = not root.exists()
        except (OSError, AssertionError) as error:
            report["cleanup"]["error"] = str(error)
            report["result"] = "error"
        print(MARKER + json.dumps(report, sort_keys=True), flush=True)
    return 0 if report["result"] == "passed" else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--target", type=Path, required=True)
    parser.add_argument("--expect-filesystem", required=True)
    parser.add_argument("--run", required=True)
    parser.add_argument("--child", action="store_true")
    sys.exit(main(parser.parse_args()))
