"""Offline tests of s8-required-cases.py: a fake cargo stands in, so nothing is built or run."""

import contextlib
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import re
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("s8_required_cases", HERE / "s8-required-cases.py")
cases = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cases)

LIB = ["server::m::tests::b_case", "server::m::tests::a_case"]
CLI = ["cli_case"]
LIB_EXE = "target/debug/deps/x-1"
CLI_EXE = "target/debug/deps/cli_target-2"
# Batch 57's ha-s3-b2 log (run 47454456182): cargo 1.100's build-dir layout, and its `Running` line, coloured
# because the toolchain action exports CARGO_TERM_COLOR=always.
BUILD_EXE = "target/debug/build/vlite/1557b68eb92f3716/out/vlite-1557b68eb92f3716"
BUILD_RUNNING = f"     Running unittests src/lib.rs ({BUILD_EXE})\n"
COLOURED = f"\x1b[1m\x1b[92m     Running\x1b[0m unittests src/lib.rs ({BUILD_EXE})\n"


def policy(capabilities=None, **override):
    entry = {"kind": "cr-s4-1", "protocol": "vlite.cr-s4-1/1", "job_name": "ha-cr-s4-1", "residuals": ["r"],
             "required_cases": [{"case": c, "target": "lib"} for c in LIB] + [{"case": c, "target": "cli_target"} for c in CLI]}
    entry.update(override)
    others = [{"kind": k, "protocol": "p", "job_name": "j", "residuals": [],
               "required_cases": [{"case": "synthetic_placeholder", "target": "lib"}]} for k in ("s2-c", "s3-b2")]
    return {"schema": "vlite.s8-acceptor-policy/1", "capabilities": capabilities if capabilities is not None else others + [entry]}


def encoded(document=None):
    return json.dumps(policy() if document is None else document).encode()


def output(names, *, outcome="ok", result=None, executables=(LIB_EXE,), extra=()):
    """Libtest's stdout for names that all end with one outcome, and cargo's stderr naming the executables."""
    errors = ["   Compiling vlite v0.1.0\n"] + [f"     Running unittests src/lib.rs ({path})\n" for path in executables]
    lines = ["\n", f"running {len(names)} tests\n"] + [f"test {name} ... {outcome}\n" for name in names]
    lines += [f"{line}\n" for line in extra]
    count = {kind: len(names) if outcome == kind else 0 for kind in ("ok", "FAILED", "ignored")}
    lines += ["\n", result or f"test result: {'FAILED' if count['FAILED'] else 'ok'}. {count['ok']} passed; "
              f"{count['FAILED']} failed; {count['ignored']} ignored; 0 measured; 3990 filtered out; finished in 0.10s\n"]
    return lines, errors


def name(path):
    return hashlib.sha256(os.path.basename(path).encode()).hexdigest()


S7_CASES = [("ha_target", "alpha"), ("ha_target", "beta"), ("lib", "server::m::tests::gamma")]
HA_EXE = "target/debug/deps/ha_target-3"
S7_ARGS = ("--kind", "s7", "--logs", "{root}/logs")


def with_s7(document=None, **override):
    document = policy() if document is None else document
    entry = {"job_name": "ha-azurite", "required_cases": [{"case": c, "target": t} for t, c in S7_CASES],
             "workflow_path": ".github/workflows/ci.yml"}
    entry.update(override)
    document["s7"] = entry
    return document


def mixed(pairs, *, executables=(HA_EXE,), result=None):
    """Libtest's stdout for (case, outcome) pairs, as the ha-azurite job's tee keeps it, and cargo's stderr."""
    count = {kind: sum(outcome == kind for _, outcome in pairs) for kind in ("ok", "FAILED", "ignored")}
    errors = [f"     Running tests/ha_target.rs ({path})\n" for path in executables]
    lines = ["\n"] + [f"test {case} ... {outcome}\n" for case, outcome in pairs] + ["\n"]
    lines += [result or f"test result: {'FAILED' if count['FAILED'] else 'ok'}. {count['ok']} passed; "
              f"{count['FAILED']} failed; {count['ignored']} ignored; 0 measured; 0 filtered out; finished in 1.00s\n"]
    return lines, errors


def s7_logs(ha=None):
    ha = ha if ha is not None else mixed([("alpha", "ok"), ("beta", "ok"), ("extra_case", "ok")])
    lib = output(["server::m::tests::gamma"])
    return {"ha_target.log": ha[0], "ha_target.stderr": ha[1], "lib.log": lib[0], "lib.stderr": lib[1]}


class Fake:
    """A cargo stand-in: answers each target with the (exit code, stdout, stderr) a scenario gives, and records the
    commands."""

    def __init__(self, answers):
        self.answers, self.commands = answers, []

    def __call__(self, argv, cwd):
        self.commands.append(argv)
        target = "lib" if "--lib" in argv else argv[argv.index("--test") + 1]
        return self.answers[target]


class Hasher:
    """Digests an executable's file name instead of its bytes, and records each path it was given."""

    def __init__(self, error=None):
        self.error, self.paths = error, []

    def __call__(self, path):
        self.paths.append(path)
        if self.error:
            raise self.error
        return name(path)


class RequiredCases(unittest.TestCase):
    def run_main(self, document, answers, raw=None, hasher=None, write=True, args=("--kind", "cr-s4-1"), logs=None):
        """Runs main in a scratch root: the policy at its path, any `logs` ({file: lines}) under root/logs."""
        with tempfile.TemporaryDirectory() as root:
            path = pathlib.Path(root, *cases.POLICY.split("/"))
            path.parent.mkdir(parents=True)
            if write:
                path.write_bytes(raw if raw is not None else encoded(document))
            for file, lines in (logs or {}).items():
                pathlib.Path(root, "logs").mkdir(exist_ok=True)
                pathlib.Path(root, "logs", file).write_text("".join(lines), encoding="utf-8")
            summary = pathlib.Path(root, "summary.json")
            argv = [part.replace("{root}", root) for part in args] + ["--root", root]
            if "--tested-executable" not in args:
                argv += ["--summary", str(summary)]
            fake, printed, hasher = Fake(answers), io.StringIO(), hasher or Hasher()
            with contextlib.redirect_stdout(printed):
                code = cases.main(argv, runner=fake, hasher=hasher)
            written = json.loads(summary.read_text()) if summary.exists() else None
            return code, printed.getvalue(), fake.commands, written, [os.path.relpath(p, root) for p in hasher.paths]

    def happy(self):
        return {"lib": (0, *output(sorted(LIB))), "cli_target": (0, *output(CLI, executables=(CLI_EXE,)))}

    def test_runs_exactly_the_policy_cases_per_target_inside_the_w2_sections(self):
        code, printed, commands, summary, hashed = self.run_main(policy(), self.happy())
        self.assertEqual(code, 0, printed)
        # Ordinal: cli_target before lib, and each target's cases sorted. Cargo's stderr uncoloured, whatever
        # CARGO_TERM_COLOR says.
        self.assertEqual(commands, [
            ["cargo", "test", "--locked", "--color", "never", "--features", "server", "--test", "cli_target", "--",
             "--exact", "cli_case"],
            ["cargo", "test", "--locked", "--color", "never", "--features", "server", "--lib", "--", "--exact",
             "server::m::tests::a_case", "server::m::tests::b_case"]])
        self.assertIn("::group::cli_target\n", printed)
        self.assertIn("::group::lib (2 named tests)\n", printed)
        self.assertEqual(printed.count("::endgroup::"), 4)
        self.assertEqual(hashed, [os.path.normpath(CLI_EXE), os.path.normpath(LIB_EXE)])
        # Each hash sits inside its target's section, the part of the log that W2 reads; each target's stderr
        # follows in a group of its own.
        sections = {part.split("\n", 1)[0]: part.split("\n", 1)[1].split("::endgroup::", 1)[0]
                    for part in printed.split("::group::")[1:]}
        self.assertEqual({key: value for key, value in sections.items() if not key.endswith(" (stderr)")},
                         {"cli_target": f"tested-executable cli_target sha256={name(CLI_EXE)}\n",
                          "lib (2 named tests)": f"tested-executable lib sha256={name(LIB_EXE)}\n"})
        self.assertEqual(sorted(sections), ["cli_target", "cli_target (stderr)", "lib (2 named tests)",
                                            "lib (2 named tests) (stderr)"])
        self.assertEqual({key: summary[key] for key in ("schema", "kind", "job_name", "result")},
                         {"schema": "vlite.s8-required-cases-run/1", "kind": "cr-s4-1", "job_name": "ha-cr-s4-1",
                          "result": "pass"})
        self.assertEqual(summary["policy_sha256"], hashlib.sha256(encoded()).hexdigest())
        self.assertEqual([t["target"] for t in summary["targets"]], ["cli_target", "lib"])
        lib = summary["targets"][1]
        self.assertEqual((lib["expected"], lib["passed"], lib["result"]), (2, 2, "pass"))
        self.assertEqual(lib["cases"], [{"case": c, "outcome": "ok"} for c in sorted(LIB)])
        self.assertEqual(lib["tested_executables"], [name(LIB_EXE)])

    def test_each_check_alone_fails_the_target(self):
        cases_ok = sorted(LIB)
        good, errors = output(cases_ok)
        one_failed = [line.replace(" ... ok", " ... FAILED") if "b_case" in line else line for line in good]
        for scenario, lib in [
            ("failed", (101, *output(cases_ok, outcome="FAILED"))),
            ("ignored", (0, *output(cases_ok, outcome="ignored"))),
            ("missing", (0, *output(cases_ok[:1]))),
            ("extra", (0, *output(cases_ok + ["server::m::tests::c_case"]))),
            # Each of these breaks one check and leaves every other one satisfied.
            ("renamed", (0, *output(["server::m::tests::a_case", "server::m::tests::z_case"]))),
            ("one outcome not ok", (0, one_failed, errors)),
            ("twice", (0, *output(cases_ok, extra=["test server::m::tests::a_case ... ok"]))),
            ("exit", (1, good, errors)),
            ("no result", (0, good[:-1], errors)),
            ("two results", (0, good + good[-1:], errors)),
            ("miscounted", (0, *output(cases_ok, result="test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n"))),
            ("failed count", (0, *output(cases_ok, result="test result: ok. 2 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out\n"))),
            ("ignored count", (0, *output(cases_ok, result="test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 1 filtered out\n"))),
            ("result not ok", (0, *output(cases_ok, result="test result: FAILED. 2 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n"))),
            ("no executable", (0, *output(cases_ok, executables=()))),
            ("two executables", (0, *output(cases_ok, executables=(LIB_EXE, "target/debug/deps/x-2")))),
            # Each stream is read for its own lines only: an outcome or a result on stderr, or the executable on
            # stdout, is not taken.
            ("case on stderr", (0, [line for line in good if "b_case" not in line],
                                errors + ["test server::m::tests::b_case ... ok\n"])),
            ("result on stderr", (0, good[:-1], errors + good[-1:])),
            ("executable on stdout", (0, errors[1:] + good, errors[:1])),
        ]:
            with self.subTest(scenario):
                answers = self.happy()
                answers["lib"] = lib
                code, printed, _, summary, _ = self.run_main(policy(), answers)
                self.assertEqual(code, 1, printed)
                self.assertIn("::error title=Required cases failed::lib (2 named tests): ", printed)
                self.assertNotIn("::error title=Required cases failed::cli_target", printed)
                self.assertEqual(summary["result"], "fail")
                self.assertEqual([t["result"] for t in summary["targets"]], ["pass", "fail"])

    def test_an_executable_that_cannot_be_hashed_fails_the_target(self):
        code, printed, _, summary, _ = self.run_main(policy(), self.happy(), hasher=Hasher(OSError("gone")))
        self.assertEqual(code, 1, printed)
        self.assertIn("::error title=Required cases failed::lib (2 named tests): the test executable can't be hashed: gone",
                      printed)
        self.assertEqual(summary["result"], "fail")
        self.assertEqual(summary["targets"][1]["tested_executables"], [])

    def test_a_coloured_running_line_names_no_executable_in_any_mode(self):
        # The runner and ha-azurite pass --color never; a coloured line, as batch 57's CI printed, never counts.
        lines, errors = output(sorted(LIB))
        answers = self.happy()
        answers["lib"] = (0, lines, errors[:1] + [COLOURED])
        code, printed, _, summary, hashed = self.run_main(policy(), answers)
        self.assertEqual(code, 1, printed)
        self.assertIn("::error title=Required cases failed::lib (2 named tests): 0 test executables ran, not one\n",
                      printed)
        self.assertEqual([t["result"] for t in summary["targets"]], ["pass", "fail"])
        self.assertEqual(hashed, [os.path.normpath(CLI_EXE)])
        args = ("--tested-executable", "lib", "--log", "{root}/logs/lib.stderr")
        code, printed, _, _, hashed = self.run_main(policy(), {}, args=args, logs={"lib.stderr": [COLOURED]})
        self.assertEqual((code, printed, hashed),
                         (1, "::error title=Tested executable unknown::lib: 0 test executables ran, not one\n", []))
        logs = s7_logs()
        logs["lib.stderr"] = [COLOURED]
        code, printed, _, summary, _ = self.run_main(with_s7(), {}, args=S7_ARGS, logs=logs)
        self.assertEqual(code, 1, printed)
        self.assertIn("::error title=Required cases failed::lib (1 named tests): 0 test executables ran, not one\n",
                      printed)
        self.assertEqual([t["result"] for t in summary["targets"]], ["pass", "fail"])

    def test_a_build_dir_executable_is_hashed_under_the_root(self):
        # Cargo names the executable relative to its working directory, the root, in its new build-dir layout too.
        lines, errors = output(sorted(LIB))
        answers = self.happy()
        answers["lib"] = (0, lines, errors[:1] + [BUILD_RUNNING])
        code, printed, _, summary, hashed = self.run_main(policy(), answers)
        self.assertEqual(code, 0, printed)
        self.assertEqual(hashed, [os.path.normpath(CLI_EXE), os.path.normpath(BUILD_EXE)])
        self.assertIn(f"tested-executable lib sha256={name(BUILD_EXE)}\n", printed)
        self.assertEqual(summary["targets"][1]["tested_executables"], [name(BUILD_EXE)])
        args = ("--tested-executable", "lib", "--log", "{root}/logs/lib.stderr")
        code, printed, _, _, hashed = self.run_main(policy(), {}, args=args, logs={"lib.stderr": [BUILD_RUNNING]})
        self.assertEqual((code, printed, hashed),
                         (0, f"tested-executable lib sha256={name(BUILD_EXE)}\n", [os.path.normpath(BUILD_EXE)]))

    def test_the_policy_must_name_real_cases_once(self):
        valid = encoded()
        for scenario, document, raw in [
            ("placeholder", policy(required_cases=[{"case": "synthetic_placeholder", "target": "lib"}]), None),
            ("no kind", policy(capabilities=[]), None),
            ("two kinds", policy(capabilities=policy()["capabilities"] + policy()["capabilities"][-1:]), None),
            ("no cases", policy(required_cases=[]), None),
            ("no job", policy(job_name=""), None),
            ("extra field", policy(required_cases=[{"case": "a", "target": "lib", "x": 1}]), None),
            ("bad target", policy(required_cases=[{"case": "a", "target": "Lib"}]), None),
            ("bad case", policy(required_cases=[{"case": "a b", "target": "lib"}]), None),
            ("flag as case", policy(required_cases=[{"case": "--ignored", "target": "lib"}]), None),
            ("repeated", policy(required_cases=[{"case": "a", "target": "lib"}, {"case": "a", "target": "lib"}]), None),
            ("not an object", None, b"[]"),
            # Each of these would otherwise be a policy that runs.
            ("duplicate key", None, valid.replace(b'"job_name": "ha-cr-s4-1"', b'"job_name": "x", "job_name": "ha-cr-s4-1"', 1)),
            ("not utf-8", None, valid.replace(b'["r"]', b'["r\xff"]', 1)),
            ("byte order mark", None, b"\xef\xbb\xbf" + valid),
            ("too big", None, valid + b" " * cases.MAX_POLICY_BYTES),
        ]:
            with self.subTest(scenario):
                if raw is not None:
                    self.assertNotEqual(raw, valid)
                code, printed, commands, summary, _ = self.run_main(document, self.happy(), raw=raw)
                self.assertEqual(code, 2, printed)
                self.assertIn("::error title=Required cases refused::", printed)
                self.assertEqual(commands, [])
                self.assertIsNone(summary)

    def test_a_missing_policy_refuses(self):
        code, printed, commands, summary, _ = self.run_main(None, self.happy(), write=False)
        self.assertEqual((code, commands, summary), (2, [], None), printed)
        self.assertIn("::error title=Required cases refused::", printed)

    def test_each_kind_builds_with_its_own_features(self):
        # s2-c's start tests run in fault-barrier builds; the other kinds build the ordinary server.
        cases_of = [{"case": c, "target": "lib"} for c in LIB] + [{"case": c, "target": "cli_target"} for c in CLI]
        placeholder = [{"case": "synthetic_placeholder", "target": "lib"}]
        for kind, features in (("s2-c", "server,ha-fault-barriers"), ("s3-b2", "server"), ("cr-s4-1", "server")):
            with self.subTest(kind):
                document = policy(capabilities=[
                    {"kind": k, "protocol": "p", "job_name": f"ha-{k}", "residuals": [],
                     "required_cases": cases_of if k == kind else placeholder} for k in ("s2-c", "s3-b2", "cr-s4-1")])
                code, printed, commands, summary, _ = self.run_main(document, self.happy(), args=("--kind", kind))
                self.assertEqual((code, summary["job_name"]), (0, f"ha-{kind}"), printed)
                self.assertEqual([command[command.index("--features") + 1] for command in commands], [features, features])

    def test_only_a_prerequisite_kind_runs(self):
        document = policy()
        document["capabilities"].append(dict(document["capabilities"][-1], kind="s9-z"))
        self.assertEqual(cases.required_cases(encoded(document), "cr-s4-1")[0], "ha-cr-s4-1")
        with self.assertRaisesRegex(cases.Refused, "unknown kind 's9-z'"):
            cases.required_cases(encoded(document), "s9-z")
        # S7 is recorded from the ha-azurite job's logs, never run by this runner.
        with self.assertRaisesRegex(cases.Refused, "unknown kind 's7'"):
            cases.required_cases(encoded(with_s7(document)), "s7")

    def test_s7_records_the_azurite_logs_without_a_section_or_a_cargo_run(self):
        code, printed, commands, summary, hashed = self.run_main(with_s7(), {}, args=S7_ARGS, logs=s7_logs())
        self.assertEqual(code, 0, printed)
        self.assertEqual(commands, [])
        # The run step printed the sections and their hashes; a second section would make W2 refuse the log.
        for marker in ("::group::", "::endgroup::", "tested-executable"):
            self.assertNotIn(marker, printed)
        self.assertEqual(hashed, [os.path.normpath(HA_EXE), os.path.normpath(LIB_EXE)])
        self.assertEqual({key: summary[key] for key in ("kind", "job_name", "result")},
                         {"kind": "s7", "job_name": "ha-azurite", "result": "pass"})
        self.assertEqual(summary["policy_sha256"], hashlib.sha256(encoded(with_s7())).hexdigest())
        ha, lib = summary["targets"]
        self.assertEqual((ha["target"], ha["expected"], ha["passed"], ha["result"]), ("ha_target", 2, 3, "pass"))
        # Every executed case is recorded, the required ones and the others.
        self.assertEqual(ha["cases"], [{"case": c, "outcome": "ok"} for c in ("alpha", "beta", "extra_case")])
        self.assertEqual(ha["tested_executables"], [name(HA_EXE)])
        self.assertEqual((lib["target"], lib["expected"], lib["passed"], lib["tested_executables"]),
                         ("lib", 1, 1, [name(LIB_EXE)]))

    def test_s7_fails_a_target_missing_a_required_case_or_showing_any_failure(self):
        both = [("alpha", "ok"), ("beta", "ok")]
        lines, errors = mixed(both)
        for scenario, ha in [
            ("missing", mixed([("alpha", "ok"), ("extra_case", "ok")])),
            ("required failed", mixed([("alpha", "ok"), ("beta", "FAILED")])),
            ("required ignored", mixed([("alpha", "ok"), ("beta", "ignored")])),
            ("other failed", mixed(both + [("extra_case", "FAILED")])),
            ("other ignored", mixed(both + [("extra_case", "ignored")])),
            ("twice", mixed(both + [("alpha", "ok")], result="test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n")),
            ("miscounted", mixed(both, result="test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n")),
            ("result not ok", mixed(both, result="test result: FAILED. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n")),
            ("two results", (lines + lines[-1:], errors)),
            ("no executable", mixed(both, executables=())),
            # The executable is read from cargo's stderr alone, and the outcomes from libtest's stdout alone.
            ("executable on stdout", (errors + lines, [])),
            ("case on stderr", ([line for line in lines if "beta" not in line], errors + ["test beta ... ok\n"])),
            ("no log", None),
            ("no stderr", "no stderr"),
        ]:
            with self.subTest(scenario):
                logs = s7_logs(ha if isinstance(ha, tuple) else None)
                if ha is None:
                    del logs["ha_target.log"]
                elif ha == "no stderr":
                    del logs["ha_target.stderr"]
                code, printed, commands, summary, _ = self.run_main(with_s7(), {}, args=S7_ARGS, logs=logs)
                self.assertEqual((code, commands), (1, []), printed)
                self.assertIn("::error title=Required cases failed::ha_target: ", printed)
                self.assertNotIn("::error title=Required cases failed::lib", printed)
                self.assertEqual([t["result"] for t in summary["targets"]], ["fail", "pass"])
                self.assertEqual(summary["result"], "fail")
                if ha is None:
                    self.assertIn("ha_target: its log can't be read", printed)
                elif ha == "no stderr":
                    self.assertIn("ha_target: its stderr can't be read", printed)

    def test_s7_refuses_a_policy_without_real_s7_cases(self):
        document = policy()
        document["s7"] = []
        for scenario, policy_document in [
            ("no s7", policy()),
            ("not an object", document),
            ("placeholder", with_s7(required_cases=[{"case": "synthetic_placeholder", "target": "lib"}])),
            ("bad case", with_s7(required_cases=[{"case": "Alpha", "target": "ha_target"}])),
            ("no job", with_s7(job_name="")),
        ]:
            with self.subTest(scenario):
                code, printed, commands, summary, _ = self.run_main(policy_document, {}, args=S7_ARGS, logs=s7_logs())
                self.assertEqual((code, commands, summary), (2, [], None), printed)
                self.assertIn("::error title=Required cases refused::", printed)

    def test_each_mode_takes_only_its_own_arguments(self):
        for scenario, args in [
            ("s7 without logs", ("--kind", "s7")),
            ("logs without s7", ("--kind", "cr-s4-1", "--logs", "{root}/logs")),
            ("log without tested-executable", ("--kind", "cr-s4-1", "--log", "{root}/logs/lib.log")),
            ("tested-executable without log", ("--tested-executable", "lib")),
            ("tested-executable with a kind", ("--tested-executable", "lib", "--log", "{root}/logs/lib.log", "--kind", "s7")),
            ("tested-executable with logs", ("--tested-executable", "lib", "--log", "{root}/logs/lib.log", "--logs", "{root}/logs")),
            ("no kind", ()),
        ]:
            with self.subTest(scenario), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as raised:
                    self.run_main(with_s7(), self.happy(), args=args, logs=s7_logs())
                self.assertEqual(raised.exception.code, 2)

    def test_tested_executable_prints_the_one_executable_its_log_ran(self):
        args = ("--tested-executable", "ha_target", "--log", "{root}/logs/ha_target.stderr")
        code, printed, commands, summary, hashed = self.run_main(policy(), {}, args=args, logs=s7_logs())
        self.assertEqual((code, commands, summary), (0, [], None), printed)
        self.assertEqual(printed, f"tested-executable ha_target sha256={name(HA_EXE)}\n")
        self.assertEqual(hashed, [os.path.normpath(HA_EXE)])

    def test_tested_executable_refuses_unless_one_named_executable_ran_and_hashes(self):
        both = [("alpha", "ok"), ("beta", "ok")]
        for scenario, target, ha, hasher in [
            ("none", "ha_target", mixed(both, executables=())[1], None),
            ("two", "ha_target", mixed(both, executables=(HA_EXE, LIB_EXE))[1], None),
            ("not a target name", "ha target", mixed(both)[1], None),
            # Libtest's stdout never names the executable.
            ("stdout", "ha_target", mixed(both)[0], None),
            ("no log", "ha_target", None, None),
            ("unhashable", "ha_target", mixed(both)[1], Hasher(OSError("gone"))),
        ]:
            with self.subTest(scenario):
                logs = {} if ha is None else {"ha_target.stderr": ha}
                args = ("--tested-executable", target, "--log", "{root}/logs/ha_target.stderr")
                code, printed, _, _, _ = self.run_main(policy(), {}, args=args, logs=logs, hasher=hasher)
                self.assertEqual(code, 1, printed)
                self.assertTrue(printed.startswith(f"::error title=Tested executable unknown::{target}: "), printed)
                self.assertNotIn("sha256=", printed)

    def test_stderr_follows_its_section_with_workflow_commands_stopped(self):
        answers = self.happy()
        code, lines, errors = answers["lib"]
        # Stderr that would close the section or forge an outcome, and a last line without its newline.
        errors = errors + ["::endgroup::\n", "test server::m::tests::a_case ... ok\n", '{"event":"x"}']
        answers["lib"] = (code, lines, errors)
        code, printed, _, summary, _ = self.run_main(policy(), answers)
        self.assertEqual((code, summary["result"]), (0, "pass"), printed)
        section = printed[printed.index("::group::lib (2 named tests)\n"):]
        block = re.match(r"::group::lib \(2 named tests\)\ntested-executable lib sha256=[0-9a-f]{64}\n::endgroup::\n"
                         r"::group::lib \(2 named tests\) \(stderr\)\n::stop-commands::([0-9a-f]{32})\n(.*?)"
                         r"::\1::\n::endgroup::\n", section, re.S)
        self.assertIsNotNone(block, section)
        self.assertEqual(block.group(2), "".join(errors) + "\n")
        tokens = re.findall(r"^::stop-commands::([0-9a-f]{32})$", printed, re.M)
        self.assertEqual(len(set(tokens)), 2, "each stderr group stops commands with a fresh token")

    def test_run_cargo_keeps_each_stream_whole_however_they_interleave(self):
        # Libtest's `test <case> ... ` is flushed before the case runs; a test's stderr then arrives before `ok`.
        child = ("import sys\n"
                 "sys.stdout.write('test a ... '); sys.stdout.flush()\n"
                 "sys.stderr.write('{\"event\":1}\\n'); sys.stderr.flush()\n"
                 "sys.stdout.write('ok\\n'); sys.stdout.flush()\n"
                 "sys.stderr.write('     Running unittests src/lib.rs (target/x)\\n'); sys.stderr.flush()\n"
                 "sys.stdout.write('test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\\n')\n")
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            code, lines, errors = cases.run_cargo([sys.executable, "-I", "-S", "-c", child], HERE)
        self.assertEqual(code, 0)
        self.assertEqual(lines, ["test a ... ok\n",
                                 "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"])
        self.assertEqual(errors, ['{"event":1}\n', "     Running unittests src/lib.rs (target/x)\n"])
        # Stdout is echoed as it arrives; stderr is printed later, after the section.
        self.assertEqual(printed.getvalue(), "".join(lines))

    def test_run_cargo_drains_both_pipes_at_once(self):
        # A MiB of stderr before any stdout: pipes read one after the other would stall the child and the runner.
        # The child's own watchdog ends such a stall after 20 seconds, so the test fails rather than hangs.
        child = ("import os, sys, threading\n"
                 "threading.Timer(20, os._exit, (3,)).start()\n"
                 "sys.stderr.write('e' * 1048575 + '\\n'); sys.stderr.flush()\n"
                 "sys.stdout.write('done\\n'); sys.stdout.flush()\n"
                 "os._exit(0)\n")
        start = time.monotonic()
        with contextlib.redirect_stdout(io.StringIO()):
            code, lines, errors = cases.run_cargo([sys.executable, "-I", "-S", "-c", child], HERE)
        self.assertLess(time.monotonic() - start, 15)
        self.assertEqual((code, lines, [len(line) for line in errors]), (0, ["done\n"], [1048576]))

    def test_the_repository_policy_parses_for_the_real_kinds(self):
        raw = (HERE.parents[2] / cases.POLICY).read_bytes()
        for kind, count in (("s2-c", 131), ("s3-b2", 32), ("cr-s4-1", 21)):
            job, groups = cases.required_cases(raw, kind)
            self.assertEqual(job, f"ha-{kind}")
            self.assertEqual(sum(len(names) for names in groups.values()), count)
        # S2's 131: the lib cases and the CLI's capacity precheck, both built with the fault barriers.
        self.assertEqual({target: len(names) for target, names in cases.required_cases(raw, "s2-c")[1].items()},
                         {"lib": 130, "server_writer_authority_cli": 1})
        job, groups = cases.s7_cases(raw)
        self.assertEqual(job, "ha-azurite")
        listed = json.loads(raw)["s7"]["required_cases"]
        self.assertEqual(sum(len(names) for names in groups.values()), len(listed))
        self.assertEqual(sorted(groups), sorted({case["target"] for case in listed}))
        self.assertIn("lib", groups)


if __name__ == "__main__":
    unittest.main()
