# DD-009 C1 independent review (report only)

Repository mahpate/Vlite at this snapshot. C1 is commit c9fd5b6e on HA b417e420: the writer-image capacity input and volume ledger, in the new files `src/server/writer_authority/image/capacity.rs` and `capacity/tests.rs`.

Its binding brief is pool-briefs/dd009-c1-capacity.md. Read it first: it defines the types, the ledger, the volume-id rule, measurement, the transactions, the tests and the mutants.

Task: a skeptical, evidence-based review of the implementation against that brief.
- Do not change any code.
- Your only output is your report file.

## Focus

Give file:line evidence for every finding.

1. **Brief conformance.** Check every type, constant, error code, refusal and ordering in the brief. Report anything missing, extra or weaker.
2. **Concurrency.**
   - Are ledger writes exclusive across processes? Check the `File::lock` use, that the lock file is never replaced, and the `try_lock` loop with its 10 s deadline.
   - Check the CAS on the revision and on the re-derived sample, and the read-back after the rename.
   - What happens on a crash between the tmp write, the rename and the directory fsync? A leftover tmp must be counted in U and never deleted.
   - Can two processes both admit when exactly one reservation fits?
3. **Fail-closed accounting.**
   - The lstat walk: no symlink following, (dev, ino) dedupe, refusal of another device, any error gives Unreadable and never 0, and the 100,000-entry cap.
   - The statvfs arithmetic is checked, and `f_files == 0` refuses.
   - Equality is admitted at every bound, and +1 is refused.
4. **Identity.**
   - The first open happens only on a root holding nothing but `capacity-v1`.
   - (st_dev, st_ino, f_fsid) are recorded from the opened root and rechecked on every open.
   - A reincarnated or aliased root is refused.
   - Off Linux: default builds refuse; test and ha-fault-barriers builds use only the canonical path.
5. **Parser.**
   - Strict JSON: `deny_unknown_fields` at every level, duplicate keys refused, integer-only u64 values, and the exact schema.
   - The read is bounded and only of a regular file.
   - Errors never echo file content.
6. **Test quality.** For each mutant the brief lists, name the test that kills it, or state that none does:
   - an in-process mutex instead of `File::lock`;
   - unknown usage counted as 0;
   - a skipped subtree;
   - the CAS skipped;
   - no fresh re-measure;
   - a path-derived id, or the identity check skipped;
   - over-release clamped instead of refused;
   - `<` instead of `<=`;
   - `f_files == 0` accepted.

   Also identify any test that cannot fail.
7. **Already known, do not report.** On Linux, `fresh_volume_is_durable_and_incomplete_or_nonempty_roots_refuse` fails because the test creates `capacity-v1` with mode 0755. A separate fix task covers it. Likewise, a missing off-Linux filesystem seam for `check_platform` is being added separately.

## Severity

- Blocker: unsafe admission, a lost charge, or a wrong identity.
- Major.
- Minor.

For each finding give the file:line, the scenario, the consequence and a concrete fix. End with a verdict table.

You may build and run tests on Windows to support findings; report exactly what you ran.
