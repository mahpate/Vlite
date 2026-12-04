# DD-009 WP-B1 R3T mutant campaign (report task)

You are running a mutation campaign. Your only writable output is the report file the pool assigns (`reports/<plan>/<task>.md`). **Do not modify, create or delete any file inside this checkout.**

**External scratch is explicitly authorized and required.** Do not do this work inside the checkout:
- Create ONE external copy of this checkout, outside the checkout directory. For example, `git worktree add --detach <TEMP>\r3t-mut HEAD`, or a plain file copy.
- Use ONE external `CARGO_TARGET_DIR`, also outside the checkout.
- Apply mutants only in the external copy, one at a time.
- After each mutant, restore the original bytes. Check that the file's SHA-256 equals the pristine value before applying the next mutant.
- At the end, delete the external copy and the target directory.
- Disk is tight on some machines. Use `CARGO_INCREMENTAL=0`, and remove nothing else.

## Code under test

The file under test is `src/server/tenant_provisioning/seed/no_readers_authorization.rs`, called **A**. At this commit it carries R3T's test-only per-site fault hooks (`mod local_fault` and the `local_io!` macro) and its killing tests in `no_readers_authorization_tests.rs`.

For background, read the "R3T: per-site local-I/O mapping coverage" section of `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`.

## Commands

Run these in the external copy.
- **Pristine baseline first:** `cargo test --locked --features server --lib -- server::tenant_provisioning::seed` must pass. Record the counts.
- **Each mutant:** run the same broad selector and record:
  - whether it compiled, i.e. whether `Compiling vlite` appeared;
  - the passed, failed and ignored counts;
  - each failing test's name and its first assertion or panic message.
- A mutant is **KILLED** only if it compiles and at least one test fails behaviourally, by an assertion or panic.
- If a mutant fails to compile, record `build-failed (invalid mutant)` and do not count it as killed.

## Mutants

Each is an exact one-site edit in A. Change only the occurrence on the statement whose `local_io!` names the site.
- **S** is `.map_err(|error| api_error(error, Code::Store))?` → `.map_err(|_| refused(Code::Store))?`
- **R** is `.map_err(|error| api_error(error, Code::ReceiptBinding))?` → `.map_err(|_| refused(Code::ReceiptBinding))?`

| ID | Site (first argument of `local_io!`) | Edit |
|---|---|---|
| R3-pristine-local-status | `PristinePresent` | S |
| R3-own-staging-sync-status | `OwnStagingSync` | S |
| R3-write-local-present-status | `LocalPresent` | S |
| R3-write-local-sync-status | `LocalSync` | S |
| R3-write-local-existing-read-status | `LocalExistingRead` | R |
| R3-write-local-race-read-status | `LocalRaceRead` | R |
| R3-write-local-readback-status | `LocalReadback` | R |
| R3-seed-path-present-status | `SeedPresent` | R |
| R3-seed-preflight-read-status | `SeedPreflightRead` | R |
| R3-seed | `Seed` | R |
| R3-seed-read-status | `SeedRead` | R |
| R3-read-Unresolved | the authority-error mapper `AuthorityError::Unavailable \| AuthorityError::Unresolved => {` | → `AuthorityError::Unavailable => {`. Expected to SURVIVE: it is equivalent because `AuthorityStore::read()` cannot return `Unresolved`. Report the observed outcome honestly. |
| H1 (hook control) | `local_fault::check` | Make it always return `Ok(())`, i.e. the hook never fires. Expected KILLED by the R3T tests. |

## Report

- **Table columns:** ID; the exact before and after lines; compiled?; counts; the killing tests and their first assertion; the outcome.
- **Summary line:** `R3T mutant campaign: X/11 site mutants killed; R3-read-Unresolved: <outcome>; H1: <outcome>`.
- **Honesty:** never claim a run you did not execute; mark anything not executed as NOT RUN. Gates stay NOT PASSED.
