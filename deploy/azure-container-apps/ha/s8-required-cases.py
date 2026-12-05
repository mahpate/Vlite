#!/usr/bin/env python3
"""Run or record the D9 required cases that W1b names, by exact path (DD-009 decision 41 W2/W3, B-CI).

W1b (src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json) names each prerequisite kind's job and its
required cases, {target, case}, and S7's (the ha-azurite job's). W2 checks libtest's `test <case> ... ok` lines in
the job's raw log, inside the target's section: `::group::lib (<n> named tests)` for lib, `::group::<target>`
otherwise, closed by `::endgroup::`. Three modes:

- `--kind <prerequisite kind> --summary <file>` runs the kind's cases with libtest, never Nextest: one cargo
  invocation per target (`--lib` for lib, `--test <target>` otherwise, each with `--color never`, the kind's
  features and `-- --exact`) inside its section. The features are `server`, and `server,ha-fault-barriers` for s2-c,
  whose start tests S2 runs in fault-barrier builds.
  A target passes only if cargo exits 0, its `test result:` line counts exactly the required cases as passed with
  none failed or ignored, its `test ... ok` lines are exactly the required cases, and one executable ran. A path
  that matches nothing runs nothing, so a renamed or moved case fails here rather than passing unseen.
- `--tested-executable <target> --log <file>` prints `tested-executable <target> sha256=<hex>` for the one test
  executable that the cargo output in the file ran: cargo's stderr, where it names the executable. The ha-azurite
  job calls it inside each target's section.
- `--kind s7 --logs <dir> --summary <file>` reads the ha-azurite job's per-target logs instead of running cargo:
  libtest's stdout (`<target>.log`) and cargo's stderr (`<target>.stderr`). Each S7 target must have run every
  required case ok, and nothing failed or ignored; other cases may run too, as W2 allows. It prints no section,
  since a second one would make W2 refuse the log.

Libtest's stdout and the tests' stderr never share a pipe. With `--test-threads=1` libtest prints `test <case> ... `
before it runs the case, and a test that writes to stderr meanwhile lands inside that line: batch 55's ha-azurite
log has 5 of S7's 117 required cases corrupted so. So stdout is echoed as it arrives, inside the section, and
stderr follows the section in a group of its own with workflow commands stopped, so it can neither split a line
nor open, close or forge a section.

Cargo's stderr must be uncoloured: the executable is read from cargo's plain `Running` line alone. The toolchain
action exports CARGO_TERM_COLOR=always when it is unset, and batch 57's run (47454456182) found no executable in
`<ESC>[1m<ESC>[92m     Running<ESC>[0m unittests src/lib.rs (...)`. So this runner passes `--color never` to cargo,
as ci.yml's ha-azurite cargo runs do; a coloured line still names no executable, and the target fails.

The run and S7 modes print each target's tested executable SHA-256 and write a machine-readable summary, which the
workflow retains on success. Standard library only.
"""

import argparse
import hashlib
import json
import os
import re
import secrets
import subprocess
import sys
import threading

POLICY = "src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json"
MAX_POLICY_BYTES = 65536
PLACEHOLDER = "synthetic_placeholder"
# Each prerequisite kind's cargo features, one set for all its targets.
FEATURES = {"s2-c": "server,ha-fault-barriers", "s3-b2": "server", "cr-s4-1": "server"}
KINDS = tuple(FEATURES)
S7 = "s7"
TARGET = re.compile(r"\A[a-z0-9_]+\Z")
CASE = re.compile(r"\A[a-z0-9_]+(?:::[a-z0-9_]+)*\Z")
OUTCOME = re.compile(r"\Atest (\S+) \.\.\. (ok|FAILED|ignored)\Z")
RESULT = re.compile(r"\Atest result: (ok|FAILED)\. ([0-9]+) passed; ([0-9]+) failed; ([0-9]+) ignored; ([0-9]+) measured; ([0-9]+) filtered out")
RUNNING = re.compile(r"\A\s+Running (?:unittests )?(\S+) \(([^()]+)\)\Z")


class Refused(Exception):
    pass


def _no_duplicates(pairs):
    seen = {}
    for key, value in pairs:
        if key in seen:
            raise Refused(f"the policy repeats the key {key!r}")
        seen[key] = value
    return seen


def _policy(policy_bytes):
    if len(policy_bytes) > MAX_POLICY_BYTES:
        raise Refused(f"the policy exceeds {MAX_POLICY_BYTES} bytes")
    try:
        policy = json.loads(policy_bytes.decode("utf-8", errors="strict"), object_pairs_hook=_no_duplicates)
    except (UnicodeDecodeError, ValueError) as error:
        raise Refused(f"the policy is not strict UTF-8 JSON: {error}") from None
    return policy if isinstance(policy, dict) else {}


def _grouped(kind, entry):
    """An entry's (job name, cases grouped by target in ordinal order), each case checked."""
    job, cases = entry.get("job_name"), entry.get("required_cases")
    if not isinstance(job, str) or not job or not isinstance(cases, list) or not cases:
        raise Refused(f"{kind} needs a job name and required cases")
    by_target = {}
    for case in cases:
        if not isinstance(case, dict) or set(case) != {"target", "case"}:
            raise Refused(f"{kind} has a required case that is not exactly {{target, case}}")
        target, name = case["target"], case["case"]
        if not isinstance(target, str) or not isinstance(name, str) or not TARGET.match(target) or not CASE.match(name):
            raise Refused(f"{kind} has a required case outside the grammar")
        if name == PLACEHOLDER:
            raise Refused(f"{kind} still has the draft placeholder case")
        if name in by_target.setdefault(target, []):
            raise Refused(f"{kind} repeats {target} {name}")
        by_target[target].append(name)
    return job, {target: sorted(names) for target, names in sorted(by_target.items())}


def required_cases(policy_bytes, kind):
    """A prerequisite kind's (job name, cases grouped by target in ordinal order) from W1b's bytes."""
    policy = _policy(policy_bytes)
    if kind not in KINDS:
        raise Refused(f"unknown kind {kind!r}")
    capabilities = policy.get("capabilities")
    entries = [entry for entry in capabilities or [] if isinstance(entry, dict) and entry.get("kind") == kind]
    if len(entries) != 1:
        raise Refused(f"the policy has no single {kind} capability")
    return _grouped(kind, entries[0])


def s7_cases(policy_bytes):
    """S7's (job name, cases grouped by target in ordinal order) from W1b's bytes."""
    entry = _policy(policy_bytes).get(S7)
    if not isinstance(entry, dict):
        raise Refused("the policy has no s7 entry")
    return _grouped(S7, entry)


def command(target, cases, features):
    selector = ["--lib"] if target == "lib" else ["--test", target]
    return ["cargo", "test", "--locked", "--color", "never", "--features", features, *selector, "--", "--exact", *cases]


def label(target, cases):
    return f"lib ({len(cases)} named tests)" if target == "lib" else target


def check(target, cases, code, lines, errors, exact=True):
    """The target's outcomes, counts and executables from its output; the problems list is empty only on a pass.

    `lines` is libtest's stdout, which alone has the outcomes and the result; `errors` is cargo's stderr, which alone
    names the executable. Exactly the required cases must run when `exact`; otherwise (S7) other cases may run too,
    and none may fail. `code` is cargo's exit code, or None when only its output is known.
    """
    outcomes, results, problems = {}, [], []
    for line in lines:
        line = line.rstrip("\r\n")
        found = OUTCOME.match(line)
        if found:
            if found.group(1) in outcomes:
                problems.append(f"{found.group(1)} ran twice")
            outcomes[found.group(1)] = found.group(2)
            continue
        found = RESULT.match(line)
        if found:
            results.append(found)
    executables = [found.group(2) for found in (RUNNING.match(line.rstrip("\r\n")) for line in errors) if found]
    if code is not None and code != 0:
        problems.append(f"cargo exited {code}")
    ran = len(cases) if exact else len(outcomes)
    if len(results) != 1:
        problems.append(f"{len(results)} test result lines, not one")
    else:
        passed, failed, ignored = (int(results[0].group(i)) for i in (2, 3, 4))
        if (passed, failed, ignored) != (ran, 0, 0) or results[0].group(1) != "ok":
            problems.append(f"{passed} passed, {failed} failed, {ignored} ignored; expected {ran} passed")
    if exact:
        wrong = sorted(outcomes) != sorted(cases)
    else:
        wrong = any(outcomes.get(case) != "ok" for case in cases)
    if wrong or any(outcome != "ok" for outcome in outcomes.values()):
        missing = [case for case in cases if outcomes.get(case) != "ok"]
        extra = [case for case in outcomes if case not in cases] if exact else []
        failing = [case for case in outcomes if case not in cases and outcomes[case] != "ok"]
        problems.append(f"not exactly the required cases ok: missing or not ok {missing}, unexpected {extra}"
                        + (f", other cases not ok {failing}" if failing else ""))
    if len(executables) != 1:
        problems.append(f"{len(executables)} test executables ran, not one")
    return outcomes, executables, problems


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def run_cargo(argv, cwd):
    """Runs cargo with stdout and stderr on pipes of their own, echoing stdout as it arrives, and returns
    (exit code, stdout lines, stderr lines)."""
    errors = []
    with subprocess.Popen(argv, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                          encoding="utf-8", errors="replace") as process:
        # Drained concurrently, so neither pipe can fill and stall the other.
        reader = threading.Thread(target=lambda: errors.extend(process.stderr), daemon=True)
        reader.start()
        lines = []
        for line in process.stdout:
            sys.stdout.write(line)
            lines.append(line)
        reader.join()
        code = process.wait()
    sys.stdout.flush()
    return code, lines, errors


def print_stderr(title, errors):
    """A target's stderr, after its section, in a group of its own with workflow commands stopped, so nothing in it
    can open, close or forge a section."""
    token = secrets.token_hex(16)
    print(f"::group::{title} (stderr)")
    print(f"::stop-commands::{token}")
    for line in errors:
        sys.stdout.write(line if line.endswith("\n") else line + "\n")
    print(f"::{token}::")
    print("::endgroup::", flush=True)


def read_log(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        return handle.readlines()


def tested_executable(target, log, root, hasher):
    """Prints the hash of the one executable that the cargo output in `log` ran: 0 if it did, 1 otherwise."""
    try:
        if not TARGET.match(target):
            raise Refused(f"{target!r} is not a target name")
        executables = [found.group(2) for found in (RUNNING.match(line.rstrip("\r\n")) for line in read_log(log))
                       if found]
        if len(executables) != 1:
            raise Refused(f"{len(executables)} test executables ran, not one")
        digest = hasher(os.path.join(root, executables[0]))
    except (OSError, Refused) as error:
        print(f"::error title=Tested executable unknown::{target}: {error}")
        return 1
    print(f"tested-executable {target} sha256={digest}")
    return 0


def main(argv=None, runner=run_cargo, hasher=sha256_file):
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--kind", help=f"a prerequisite kind ({', '.join(KINDS)}), or {S7} with --logs")
    parser.add_argument("--root", default=".")
    parser.add_argument("--summary")
    parser.add_argument("--logs", help=f"with --kind {S7}: the directory of the ha-azurite job's <target>.log "
                                       "and <target>.stderr files")
    parser.add_argument("--tested-executable", metavar="TARGET")
    parser.add_argument("--log", help="with --tested-executable: cargo's stderr for the target")
    args = parser.parse_args(argv)
    if args.tested_executable is not None:
        if args.log is None or args.kind is not None or args.summary is not None or args.logs is not None:
            parser.error("--tested-executable takes --log and --root only")
        return tested_executable(args.tested_executable, args.log, args.root, hasher)
    s7 = args.kind == S7
    if args.kind is None or args.summary is None or args.log is not None or (args.logs is not None) != s7:
        parser.error(f"--kind and --summary are required, and --logs goes with --kind {S7} only")
    try:
        with open(os.path.join(args.root, POLICY), "rb") as handle:
            policy_bytes = handle.read()
        job, groups = s7_cases(policy_bytes) if s7 else required_cases(policy_bytes, args.kind)
    except (OSError, Refused) as error:
        print(f"::error title=Required cases refused::{error}")
        return 2
    print(f"{args.kind}: job {job}, {sum(len(cases) for cases in groups.values())} required cases from {POLICY}")
    targets, failed = [], 0
    for target, cases in groups.items():
        if s7:
            # The run step already printed this target's section; a second one would make W2 refuse the log.
            code, problems, lines, errors = None, [], [], []
            for suffix, kept in ((".log", lines), (".stderr", errors)):
                try:
                    kept += read_log(os.path.join(args.logs, f"{target}{suffix}"))
                except OSError as error:
                    problems.append(f"its {suffix[1:]} can't be read: {error}")
        else:
            print(f"::group::{label(target, cases)}", flush=True)
            code, lines, errors = runner(command(target, cases, FEATURES[args.kind]), args.root)
            problems = []
        outcomes, executables, found = check(target, cases, code, lines, errors, exact=not s7)
        problems += found
        hashes = []
        for path in executables:
            try:
                # Cargo prints the path relative to its working directory; join keeps an absolute one as it is.
                hashes.append(hasher(os.path.join(args.root, path)))
            except OSError as error:
                problems.append(f"the test executable can't be hashed: {error}")
        # Inside the target's section, which is what W2 reads; in S7 mode the run step printed them there.
        if not s7:
            for digest in hashes:
                print(f"tested-executable {target} sha256={digest}")
            print("::endgroup::", flush=True)
            print_stderr(label(target, cases), errors)
        for problem in problems:
            print(f"::error title=Required cases failed::{label(target, cases)}: {problem}")
        failed += bool(problems)
        names = sorted(set(cases) | set(outcomes))
        targets.append({"target": target, "expected": len(cases), "passed": sum(o == "ok" for o in outcomes.values()),
                        "cases": [{"case": case, "outcome": outcomes.get(case, "missing")} for case in names],
                        "tested_executables": hashes, "result": "fail" if problems else "pass"})
    summary = {"schema": "vlite.s8-required-cases-run/1", "kind": args.kind, "job_name": job,
               "policy_sha256": hashlib.sha256(policy_bytes).hexdigest(), "targets": targets,
               "result": "fail" if failed else "pass"}
    with open(args.summary, "w", encoding="ascii", newline="\n") as handle:
        json.dump(summary, handle, sort_keys=True, separators=(",", ":"))
    if failed:
        print(f"::error::{failed} of {len(targets)} {args.kind} targets failed")
        return 1
    print(f"All {sum(t['expected'] for t in targets)} {args.kind} required cases passed in {len(targets)} targets.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
