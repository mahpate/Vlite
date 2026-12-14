#!/usr/bin/env python3
"""Probe for the unwired sealed seed placement (seed/sealed.rs) on a mount.

Run inside the writer image on the target mount, e.g.
  python3 verify-seed-sealed-place.py --root /mnt/vlite --uid 10001 --gid 10001

It drops permanently to --uid/--gid when started as root, creates one private
probe directory under --root, runs the stages below, prints one JSON line per
stage and a final summary, removes only its own probe directory and exits
0 only when every stage passed. It changes nothing else.

Stages (each the exact primitive sealed.rs relies on):
  create_sealed   O_CREAT|O_EXCL|O_NOFOLLOW|O_RDWR|O_CLOEXEC, mode 0000;
                  fstat shows a regular file, mode 0, one link, our owner
  write_sealed    write + fsync through that handle while mode 0000
  observer_denied a separate open of the name by the same UID is EACCES
  exclusive       a second exclusive create of the name is EEXIST
  unseal          fchmod(fd, 0600) + fsync through the handle
  dir_sync        fsync of the directory
  readback        a fresh O_NOFOLLOW open has the same (st_dev, st_ino), one
                  link, mode 0600 and exactly the written bytes
  sealed_kept     a second sealed (mode 0000) partial left in place is still
                  mode 0000 with its bytes after the handle is closed
"""
import argparse
import errno
import json
import os
import secrets
import stat
import sys


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True)
    parser.add_argument("--uid", type=int, default=10001)
    parser.add_argument("--gid", type=int, default=10001)
    args = parser.parse_args()
    if os.geteuid() == 0:
        os.setgroups([])
        os.setresgid(args.gid, args.gid, args.gid)
        os.setresuid(args.uid, args.uid, args.uid)
    if os.geteuid() == 0 or os.getegid() == 0:
        print(json.dumps({"stage": "drop", "ok": False}))
        return 1
    os.umask(0o077)
    probe = os.path.join(args.root, ".vlite-sealed-probe-" + secrets.token_hex(8))
    os.mkdir(probe, 0o700)
    results = []

    def stage(name, ok, **detail):
        results.append(ok)
        print(json.dumps({"stage": name, "ok": bool(ok), **detail}), flush=True)
        return ok

    target = os.path.join(probe, "vectors.vlite")
    left = os.path.join(probe, "left.vlite")
    payload = secrets.token_bytes(1 << 20)
    flags = os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_RDWR | os.O_CLOEXEC
    try:
        fd = os.open(target, flags, 0)
        st = os.fstat(fd)
        created = (st.st_dev, st.st_ino)
        if not stage("create_sealed", stat.S_ISREG(st.st_mode)
                     and stat.S_IMODE(st.st_mode) == 0 and st.st_nlink == 1
                     and st.st_uid == os.geteuid(), mode=oct(st.st_mode)):
            return 1
        view = memoryview(payload)
        while view:
            view = view[os.write(fd, view):]
        os.fsync(fd)
        stage("write_sealed", os.fstat(fd).st_size == len(payload))
        try:
            os.close(os.open(target, os.O_RDONLY | os.O_NOFOLLOW))
            stage("observer_denied", False)
        except OSError as e:
            stage("observer_denied", e.errno == errno.EACCES, errno=e.errno)
        try:
            os.close(os.open(target, flags, 0))
            stage("exclusive", False)
        except OSError as e:
            stage("exclusive", e.errno == errno.EEXIST, errno=e.errno)
        os.fchmod(fd, 0o600)
        os.fsync(fd)
        stage("unseal", stat.S_IMODE(os.fstat(fd).st_mode) == 0o600)
        os.close(fd)
        dfd = os.open(probe, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(dfd)
            stage("dir_sync", True)
        finally:
            os.close(dfd)
        rfd = os.open(target, os.O_RDONLY | os.O_NOFOLLOW)
        try:
            st = os.fstat(rfd)
            data = b""
            while len(data) <= len(payload):
                chunk = os.read(rfd, 1 << 16)
                if not chunk:
                    break
                data += chunk
            stage("readback", (st.st_dev, st.st_ino) == created and st.st_nlink == 1
                  and stat.S_IMODE(st.st_mode) == 0o600 and data == payload)
        finally:
            os.close(rfd)
        lfd = os.open(left, flags, 0)
        os.write(lfd, b"torn")
        os.fsync(lfd)
        os.close(lfd)
        st = os.lstat(left)
        stage("sealed_kept", stat.S_IMODE(st.st_mode) == 0 and st.st_size == 4)
    except OSError as e:
        stage("error", False, errno=e.errno, message=e.strerror)
    finally:
        for name in ("vectors.vlite", "left.vlite"):
            try:
                os.unlink(os.path.join(probe, name))
            except FileNotFoundError:
                pass
        os.rmdir(probe)
    ok = bool(results) and all(results) and len(results) == 8
    print(json.dumps({"summary": "pass" if ok else "fail", "stages": len(results)}))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
