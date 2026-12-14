"""Explore NFS open-FD linking; not a production installer or cleanup protocol."""
import argparse
import ctypes
from datetime import datetime, timezone
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys


PAYLOAD = b"synthetic VLite named-FD seed candidate\n" * 2048
REPLACEMENT = b"preserve synthetic replacement of the original staging name\n"
EXISTING = b"preserve synthetic occupied destination\n"
SESSION = "46b47623-8544-48a4-a35e-453a8af167f1"
MARKER = "VLITE_SEED_NAMED_FD_REPORT="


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


def create_file(path, contents):
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
                 | os.O_RDWR | os.O_CLOEXEC, 0o600)
    try:
        with os.fdopen(fd, "r+b", closefd=False) as output:
            output.write(contents)
            output.flush()
            os.fsync(fd)
            output.seek(0)
            require(output.read() == contents, "Open file content differs")
    except BaseException:
        os.close(fd)
        raise
    return fd


def child_probe(args):
    root = args.target
    source_path, held, target, occupied = [
        root / name for name in ("stage", "held", "final", "existing")
    ]
    report = {"checks": [], "result": "incomplete", "uid": os.getuid(),
              "gid": os.getgid(), "groups": os.getgroups(),
              "filesystem": filesystem_kind(root), "link_source": args.link_source}
    fd = None
    phase = "identity_and_mount"
    try:
        require(os.getuid() == 10001 and os.getgid() == 10001 and not os.getgroups(),
                "Probe must run permanently as UID/GID 10001 without extra groups")
        require(report["filesystem"] == args.expect_filesystem, "Unexpected filesystem")
        require(root.stat().st_uid == 10001
                and stat.S_IMODE(root.stat().st_mode) == 0o700, "Nonprivate directory")
        require(not list(root.iterdir()), "Probe directory was not empty")
        report["checks"].append({"name": phase, "passed": True})

        phase = "create_exclusive_private_staging_and_sync"
        fd = create_file(source_path, PAYLOAD)
        source = os.fstat(fd)
        require(stat.S_ISREG(source.st_mode) and source.st_nlink == 1
                and source.st_uid == 10001 and stat.S_IMODE(source.st_mode) == 0o600,
                "Unexpected staging ownership, type, mode or link count")
        try:
            duplicate = create_file(source_path, REPLACEMENT)
        except OSError as error:
            require(error.errno == errno.EEXIST, "Exclusive create returned wrong errno")
        else:
            os.close(duplicate)
            raise AssertionError("Exclusive create replaced the staged source")
        require(source_path.read_bytes() == PAYLOAD, "Exclusive create changed source")
        report["checks"].append({"name": phase, "passed": True})

        libc = ctypes.CDLL(None, use_errno=True)
        linkat = libc.linkat
        linkat.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int,
                           ctypes.c_char_p, ctypes.c_int]
        linkat.restype = ctypes.c_int

        def link_opened(destination):
            source_name = (f"/proc/self/fd/{fd}" if args.link_source == "fd"
                           else str(source_path))
            if linkat(-100, os.fsencode(source_name), -100,
                      os.fsencode(destination), 0x400) != 0:
                code = ctypes.get_errno()
                raise OSError(code, os.strerror(code))

        phase = "existing_destination_refused"
        os.close(create_file(occupied, EXISTING))
        try:
            link_opened(occupied)
        except OSError as error:
            require(error.errno == errno.EEXIST, f"Unexpected collision errno {error.errno}")
        else:
            raise AssertionError("Existing destination was replaced")
        require(occupied.read_bytes() == EXISTING and os.fstat(fd).st_nlink == 1,
                "Collision changed the destination or source")
        report["checks"].append({"name": phase, "passed": True})

        phase = "replace_original_staging_path"
        source_path.rename(held)
        os.close(create_file(source_path, REPLACEMENT))
        require(source_path.stat().st_ino != os.fstat(fd).st_ino,
                "Replacement did not have a different inode")
        require(held.read_bytes() == PAYLOAD and source_path.read_bytes() == REPLACEMENT,
                "Fixture replacement did not preserve both files")
        report["checks"].append({"name": phase, "passed": True})

        phase = "link_open_descriptor_not_replacement"
        link_opened(target)
        placed = target.stat()
        source = os.fstat(fd)
        require((source.st_dev, source.st_ino) == (placed.st_dev, placed.st_ino),
                "Final does not identify the original open file")
        require(source.st_nlink == 2 and placed.st_uid == 10001
                and stat.S_IMODE(placed.st_mode) == 0o600, "Invalid final metadata")
        require(target.read_bytes() == PAYLOAD and source_path.read_bytes() == REPLACEMENT,
                "Final bytes differ or staging replacement changed")
        report["checks"].append({"name": phase, "passed": True})

        phase = "repeat_link_refused"
        try:
            link_opened(target)
        except OSError as error:
            require(error.errno == errno.EEXIST, f"Unexpected repeat errno {error.errno}")
        else:
            raise AssertionError("Repeated link succeeded")
        require(os.fstat(fd).st_nlink == 2, "Repeated link changed source")
        report["checks"].append({"name": phase, "passed": True})

        phase = "quiescent_fixture_unlink_and_close"
        # This controlled fixture unlink is deliberately NOT a race-safe cleanup claim.
        require((held.stat().st_dev, held.stat().st_ino) == (source.st_dev, source.st_ino),
                "Held staging path changed")
        held.unlink()
        require(os.fstat(fd).st_nlink == 1, "Final still has an alias")
        os.close(fd)
        fd = None
        require(target.read_bytes() == PAYLOAD and source_path.read_bytes() == REPLACEMENT
                and occupied.read_bytes() == EXISTING, "Closing changed a known file")
        report["checks"].append({"name": phase, "passed": True})

        phase = "directory_sync"
        directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
        require(target.stat().st_nlink == 1, "Final link count changed")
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
        return child_probe(args)
    require(os.geteuid() == 0, "Parent needs root only to set up/drop identity")
    require(re.fullmatch(r"[a-f0-9]{8}", args.run) is not None, "Invalid run identifier")
    target = args.target.resolve(strict=True)
    require(target == args.target and target.is_dir(), "Target must be canonical")
    require(filesystem_kind(target) == args.expect_filesystem, "Unexpected parent filesystem")
    root = target / f"vlite-46b476-seed-named-fd-{args.run}"
    report = {
        "schema": "vlite.seed-named-fd-probe/1", "session": SESSION, "run": args.run,
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "source_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        "root": str(root), "result": "incomplete",
        "scope": "single-client syscall observation; no production installer, race-safe "
                 "staging cleanup, isolation, cross-client or crash proof",
        "cleanup": {"removed": False},
    }
    root.mkdir(mode=0o700)
    try:
        os.chown(root, 10001, 10001)
        child = subprocess.run(
            [sys.executable, __file__, "--child", "--target", str(root),
             "--expect-filesystem", args.expect_filesystem, "--run", args.run,
             "--link-source", args.link_source],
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
            known = {"stage": (PAYLOAD, REPLACEMENT), "held": (PAYLOAD,),
                     "existing": (EXISTING,),
                     "final": (PAYLOAD,) if args.link_source == "fd" else (REPLACEMENT,)}
            for name, contents in known.items():
                path = root / name
                if path.exists() or path.is_symlink():
                    info = path.lstat()
                    require(stat.S_ISREG(info.st_mode) and info.st_uid == 10001,
                            f"Refusing cleanup of unexpected {name}")
                    require(path.read_bytes() in contents, f"Unexpected bytes in {name}")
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
    parser.add_argument("--link-source", choices=("fd", "path"), default="fd")
    parser.add_argument("--child", action="store_true")
    sys.exit(main(parser.parse_args()))
