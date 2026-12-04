#!/usr/bin/env python3
"""Run one D9 prerequisite kind's required cases, from W1b, by exact path (DD-009 decision 41 W3, B-CI).

W1b (src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json) names each prerequisite kind's job and its
required cases, {target, case}. This runs exactly those cases with libtest, never Nextest, because W2 checks libtest's
`test <case> ... ok` lines in the job's raw log:
- one cargo invocation per target: `--lib` for target lib, `--test <target>` otherwise, each with `-- --exact`;
- each inside the log section W2 reads: `::group::lib (<n> named tests)` for lib, `::group::<target>` otherwise,
  closed by `::endgroup::`;
- a target passes only if cargo exits 0, its `test result:` line counts exactly the required cases as passed with
  none failed or ignored, and its `test ... ok` lines are exactly the required cases. A path that matches nothing
  runs nothing, so a renamed or moved case fails here rather than passing unseen.
It prints each tested executable's SHA-256 (`tested-executable <target> sha256=<hex>`) inside the target's section and
writes a machine-readable summary, which the workflow retains on success. Standard library only.
"""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys

POLICY = "src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json"
MAX_POLICY_BYTES = 65536
PLACEHOLDER = "synthetic_placeholder"
KINDS = ("s2-c", "s3-b2", "cr-s4-1")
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


def required_cases(policy_bytes, kind):
    """The kind's (job name, cases grouped by target in ordinal order) from W1b's bytes."""
    if len(policy_bytes) > MAX_POLICY_BYTES:
        raise Refused(f"the policy exceeds {MAX_POLICY_BYTES} bytes")
    try:
        policy = json.loads(policy_bytes.decode("utf-8", errors="strict"), object_pairs_hook=_no_duplicates)
    except (UnicodeDecodeError, ValueError) as error:
        raise Refused(f"the policy is not strict UTF-8 JSON: {error}") from None
    if kind not in KINDS:
        raise Refused(f"unknown kind {kind!r}")
    capabilities = policy.get("capabilities") if isinstance(policy, dict) else None
    entries = [entry for entry in capabilities or [] if isinstance(entry, dict) and entry.get("kind") == kind]
    if len(entries) != 1:
        raise Refused(f"the policy has no single {kind} capability")
    entry = entries[0]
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


def command(target, cases):
    selector = ["--lib"] if target == "lib" else ["--test", target]
    return ["cargo", "test", "--locked", "--features", "server", *selector, "--", "--exact", *cases]


def label(target, cases):
    return f"lib ({len(cases)} named tests)" if target == "lib" else target


def check(target, cases, code, lines):
    """The target's outcomes, counts and executables from its output; the problems list is empty only on a pass."""
    outcomes, results, executables, problems = {}, [], [], []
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
            continue
        found = RUNNING.match(line)
        if found:
            executables.append(found.group(2))
    if code != 0:
        problems.append(f"cargo exited {code}")
    if len(results) != 1:
        problems.append(f"{len(results)} test result lines, not one")
    else:
        passed, failed, ignored = (int(results[0].group(i)) for i in (2, 3, 4))
        if (passed, failed, ignored) != (len(cases), 0, 0) or results[0].group(1) != "ok":
            problems.append(f"{passed} passed, {failed} failed, {ignored} ignored; expected {len(cases)} passed")
    if sorted(outcomes) != sorted(cases) or any(outcome != "ok" for outcome in outcomes.values()):
        missing = [case for case in cases if outcomes.get(case) != "ok"]
        extra = [case for case in outcomes if case not in cases]
        problems.append(f"not exactly the required cases ok: missing or not ok {missing}, unexpected {extra}")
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
    """Runs cargo, echoing its merged output, and returns (exit code, lines)."""
    lines = []
    with subprocess.Popen(argv, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                          encoding="utf-8", errors="replace") as process:
        for line in process.stdout:
            sys.stdout.write(line)
            lines.append(line)
        code = process.wait()
    sys.stdout.flush()
    return code, lines


def main(argv=None, runner=run_cargo, hasher=sha256_file):
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--kind", required=True)
    parser.add_argument("--root", default=".")
    parser.add_argument("--summary", required=True)
    args = parser.parse_args(argv)
    try:
        with open(os.path.join(args.root, POLICY), "rb") as handle:
            policy_bytes = handle.read()
        job, groups = required_cases(policy_bytes, args.kind)
    except (OSError, Refused) as error:
        print(f"::error title=Required cases refused::{error}")
        return 2
    print(f"{args.kind}: job {job}, {sum(len(cases) for cases in groups.values())} required cases from {POLICY}")
    targets, failed = [], 0
    for target, cases in groups.items():
        print(f"::group::{label(target, cases)}", flush=True)
        code, lines = runner(command(target, cases), args.root)
        outcomes, executables, problems = check(target, cases, code, lines)
        hashes = []
        for path in executables:
            try:
                # Cargo prints the path relative to its working directory; join keeps an absolute one as it is.
                hashes.append(hasher(os.path.join(args.root, path)))
            except OSError as error:
                problems.append(f"the test executable can't be hashed: {error}")
        # Inside the target's section, which is what W2 reads.
        for digest in hashes:
            print(f"tested-executable {target} sha256={digest}")
        print("::endgroup::", flush=True)
        for problem in problems:
            print(f"::error title=Required cases failed::{label(target, cases)}: {problem}")
        failed += bool(problems)
        targets.append({"target": target, "expected": len(cases), "passed": sum(o == "ok" for o in outcomes.values()),
                        "cases": [{"case": case, "outcome": outcomes.get(case, "missing")} for case in cases],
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
