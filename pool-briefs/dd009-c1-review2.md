# DD-009 C1 code review (report only)

Repository mahpate/Vlite at this commit. C1 is commit c9fd5b6e on HA b417e420. It is the disk-capacity accounting for the disposable writer's image root, in the new files:
- `src/server/writer_authority/image/capacity.rs`
- `src/server/writer_authority/image/capacity/tests.rs`

The specification is pool-briefs/dd009-c1-capacity.md. Read it first.

Task: review the implementation against that specification and report correctness issues, with evidence.
- Do not change any code.
- Your only output is your report file.

## What to check

Give file:line evidence for every finding.

1. **Specification conformance.** Check every type, constant, error code, refusal and ordering in the specification. Report anything missing, extra or weaker.
2. **Cross-process coordination.**
   - The ledger lock (`File::lock`): the lock file is never replaced, and the `try_lock` retry loop has a 10 s deadline.
   - The compare-and-swap on the ledger revision and on the re-derived sample.
   - The read-back after the rename.
   - Behaviour after an interruption between the temp-file write, the rename and the directory sync. A leftover temp file stays counted and is never deleted.
   - Whether two processes can both reserve when only one reservation fits.
3. **Accounting completeness.**
   - The directory walk: lstat only, (dev, ino) de-duplication, refusal of entries on other devices, any error refuses rather than counting zero, and the 100,000-entry cap.
   - The statvfs arithmetic.
   - Every inequality boundary: equality is admitted and one more is refused.
4. **Volume identity.**
   - The first open happens only on a root that holds nothing but `capacity-v1`.
   - Device, inode and filesystem id are recorded from the opened root and compared on every open.
   - A root that was replaced or renamed is refused.
   - Off Linux: default builds refuse; test and ha-fault-barriers builds use the canonical path only.
5. **Parser strictness.**
   - Unknown fields are refused at every level, duplicate keys are refused, numbers are integer-only u64, and the schema is exact.
   - The read is bounded and only of a regular file.
   - Error messages never include file content.
6. **Test coverage.** For each mutation in the specification's MUTANTS list, name the test that detects it, or state that none does. Also name any test that cannot fail.
7. **Already known, skip these.**
   - On Linux, `fresh_volume_is_durable_and_incomplete_or_nonempty_roots_refuse` fails because the test creates `capacity-v1` with mode 0755.
   - An off-Linux filesystem seam for `check_platform` is being added separately.

## Severity

- Blocker: the module could admit a reservation that does not fit, lose a recorded charge, or confuse two volumes.
- Major.
- Minor.

For each finding give the file:line, the scenario, the consequence and a concrete fix. End with a summary table.

You may build and run tests on Windows to support findings. Report exactly what you ran.
