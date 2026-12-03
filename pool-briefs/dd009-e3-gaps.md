# DD-009 E3 follow-up: close two mutation gaps found by independent replay

Repository mahpate/Vlite. The base is this snapshot: E3 at dd615cf5, which is the K3 closure journal and replay. The code lives in:
- `src/server/reader_apply/closure.rs`
- `src/server/reader_apply/closure/journal.rs`
- `src/server/reader_apply/closure/replay.rs`

Its tests are `src/server/reader_apply/closure_tests.rs` (the fixtures and port fake) and `src/server/reader_apply/closure/replay_tests.rs`.

An independent replay of the seven spot mutants in pool-briefs/e3-mutants.json, run by pool-briefs/e3-replay.py, killed five. Two survived, and both are real test gaps. The production code is correct, so add tests only.

## Exclusive write scope (test files only)

You may write only:
- `src/server/reader_apply/closure/replay_tests.rs`
- `src/server/reader_apply/closure_tests.rs`, only if a fixture needs a new helper (for example a builder with several old closures). Keep existing helpers' behaviour unchanged.

Rules:
- Make no production-code change.
- Add no dependency.
- Leave no new file in the checkout: the runner's clone and target go to %TEMP%, as the runner already does.

## Gap 1: mutant E3-R3, "absent hold without intent accepted"

`replay.rs:77-84` preflights every old hold before any release: an absent old hold is admitted only if its release intent exists. The mutant admits every absent hold at that preflight.

The existing test `unexplained_absence_and_stale_owner_never_release` (`replay_tests.rs:107-135`) uses the default fixture, which has ONE old closure (`closure_tests.rs:220`). For that sole missing hold, the later `require_held` (`replay.rs:100-101`) still refuses, so the mutant survives. With several old holds, the mutant lets a healthy earlier hold be released before the walk reaches an unexplained missing later hold.

Add a test (or a parameterised pair):
- Build several (at least 3) old closures and reach Drained, interrupted before the first release.
- Remove a later old hold without writing its release intent. Do this once in the middle position and once in the last.
- Replay must refuse, with EVERY other hold unchanged and NO new release-intent or settled event appended.

## Gap 2: mutant E3-R7, "Closed accepted without settled release history"

`journal.rs:177-185` admits Drained to Closed only when the receipt matches AND every old hold has a settled release entry. The mutant drops the settlement-count requirement. The cooperative producer (`replay.rs:91-138`) always writes them, so no fixture distinguishes the mutant.

Add a test:
- Build a Closed history whose live hold state is otherwise valid.
- Remove the final ReleaseSettled entry; also cover an intent-and-settlement pair removed together.
- Recompute the following entries' `previous` digests (see `journal.rs:134-144`), so the chain check is NOT the reason for rejection.
- Assert that history loading or Closed replay refuses, with no new effects.

## Proof (red-first through the mutants)

1. Commit the tests. The runner clones the committed HEAD, so commit before running it.
2. Run `python pool-briefs\e3-replay.py` unchanged. Expected:
   - all seven mutants KILLED, including R3 and R7;
   - the baseline and the full lib suite green.
3. Show that the new tests are the killers. Name the killing tests for R3 and R7 from the runner's table.
4. Show that the new tests pass on the unmodified code.

## Also run, and report in the commit message

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`

Report exactly what you ran. Do not claim runs you did not do.
