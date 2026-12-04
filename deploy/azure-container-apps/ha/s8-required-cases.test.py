"""Offline tests of s8-required-cases.py: a fake cargo stands in, so nothing is built or run."""

import contextlib
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("s8_required_cases", HERE / "s8-required-cases.py")
cases = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cases)

LIB = ["server::m::tests::b_case", "server::m::tests::a_case"]
CLI = ["cli_case"]
LIB_EXE = "target/debug/deps/x-1"
CLI_EXE = "target/debug/deps/cli_target-2"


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
    """Libtest's output for names that all end with one outcome, as cargo prints it."""
    lines = ["   Compiling vlite v0.1.0\n"] + [f"     Running unittests src/lib.rs ({path})\n" for path in executables]
    lines += ["\n", f"running {len(names)} tests\n"] + [f"test {name} ... {outcome}\n" for name in names]
    lines += [f"{line}\n" for line in extra]
    count = {kind: len(names) if outcome == kind else 0 for kind in ("ok", "FAILED", "ignored")}
    lines += ["\n", result or f"test result: {'FAILED' if count['FAILED'] else 'ok'}. {count['ok']} passed; "
              f"{count['FAILED']} failed; {count['ignored']} ignored; 0 measured; 3990 filtered out; finished in 0.10s\n"]
    return lines


def name(path):
    return hashlib.sha256(os.path.basename(path).encode()).hexdigest()


class Fake:
    """A cargo stand-in: answers each target with the lines a scenario gives, and records the commands."""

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
    def run_main(self, document, answers, raw=None, hasher=None, write=True):
        with tempfile.TemporaryDirectory() as root:
            path = pathlib.Path(root, *cases.POLICY.split("/"))
            path.parent.mkdir(parents=True)
            if write:
                path.write_bytes(raw if raw is not None else encoded(document))
            summary = pathlib.Path(root, "summary.json")
            fake, printed, hasher = Fake(answers), io.StringIO(), hasher or Hasher()
            with contextlib.redirect_stdout(printed):
                code = cases.main(["--kind", "cr-s4-1", "--root", root, "--summary", str(summary)], runner=fake,
                                  hasher=hasher)
            written = json.loads(summary.read_text()) if summary.exists() else None
            return code, printed.getvalue(), fake.commands, written, [os.path.relpath(p, root) for p in hasher.paths]

    def happy(self):
        return {"lib": (0, output(sorted(LIB))), "cli_target": (0, output(CLI, executables=(CLI_EXE,)))}

    def test_runs_exactly_the_policy_cases_per_target_inside_the_w2_sections(self):
        code, printed, commands, summary, hashed = self.run_main(policy(), self.happy())
        self.assertEqual(code, 0, printed)
        # Ordinal: cli_target before lib, and each target's cases sorted.
        self.assertEqual(commands, [
            ["cargo", "test", "--locked", "--features", "server", "--test", "cli_target", "--", "--exact", "cli_case"],
            ["cargo", "test", "--locked", "--features", "server", "--lib", "--", "--exact",
             "server::m::tests::a_case", "server::m::tests::b_case"]])
        self.assertIn("::group::cli_target\n", printed)
        self.assertIn("::group::lib (2 named tests)\n", printed)
        self.assertEqual(printed.count("::endgroup::"), 2)
        self.assertEqual(hashed, [os.path.normpath(CLI_EXE), os.path.normpath(LIB_EXE)])
        # Each hash sits inside its target's section, the part of the log that W2 reads.
        sections = {part.split("\n", 1)[0]: part.split("\n", 1)[1].split("::endgroup::", 1)[0]
                    for part in printed.split("::group::")[1:]}
        self.assertEqual(sections, {"cli_target": f"tested-executable cli_target sha256={name(CLI_EXE)}\n",
                                    "lib (2 named tests)": f"tested-executable lib sha256={name(LIB_EXE)}\n"})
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
        one_failed = [line.replace(" ... ok", " ... FAILED") if "b_case" in line else line for line in output(cases_ok)]
        for scenario, lib in [
            ("failed", (101, output(cases_ok, outcome="FAILED"))),
            ("ignored", (0, output(cases_ok, outcome="ignored"))),
            ("missing", (0, output(cases_ok[:1]))),
            ("extra", (0, output(cases_ok + ["server::m::tests::c_case"]))),
            # Each of these breaks one check and leaves every other one satisfied.
            ("renamed", (0, output(["server::m::tests::a_case", "server::m::tests::z_case"]))),
            ("one outcome not ok", (0, one_failed)),
            ("twice", (0, output(cases_ok, extra=["test server::m::tests::a_case ... ok"]))),
            ("exit", (1, output(cases_ok))),
            ("no result", (0, output(cases_ok)[:-1])),
            ("two results", (0, output(cases_ok) + output(cases_ok)[-1:])),
            ("miscounted", (0, output(cases_ok, result="test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n"))),
            ("failed count", (0, output(cases_ok, result="test result: ok. 2 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out\n"))),
            ("ignored count", (0, output(cases_ok, result="test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 1 filtered out\n"))),
            ("result not ok", (0, output(cases_ok, result="test result: FAILED. 2 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n"))),
            ("no executable", (0, output(cases_ok, executables=()))),
            ("two executables", (0, output(cases_ok, executables=(LIB_EXE, "target/debug/deps/x-2")))),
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

    def test_only_a_prerequisite_kind_runs(self):
        document = policy()
        document["capabilities"].append(dict(document["capabilities"][-1], kind="s9-z"))
        self.assertEqual(cases.required_cases(encoded(document), "cr-s4-1")[0], "ha-cr-s4-1")
        with self.assertRaisesRegex(cases.Refused, "unknown kind 's9-z'"):
            cases.required_cases(encoded(document), "s9-z")

    def test_the_repository_policy_parses_for_the_real_kinds(self):
        raw = (HERE.parents[2] / cases.POLICY).read_bytes()
        for kind, count in (("s3-b2", 32), ("cr-s4-1", 21)):
            job, groups = cases.required_cases(raw, kind)
            self.assertEqual(job, f"ha-{kind}")
            self.assertEqual(sum(len(names) for names in groups.values()), count)
        with self.assertRaisesRegex(cases.Refused, "placeholder"):
            cases.required_cases(raw, "s2-c")


if __name__ == "__main__":
    unittest.main()
