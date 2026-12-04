# WP-B1 fix round: mutant synthesis and landing ruling (decision 37)

Coordinator synthesis of pool plan f60dd8f1. Its synthesis task was cancelled after M13-M23 failed. All reports are at their result commits.

## Campaign base and the landing SHA

- The campaign base was 080d31a7. Its `src` is identical to the fix 3387d833.
- The landing SHA is **60f0956b**: 3387d833, plus S2's CLI review 072828ee, the server_cli usage fix a1670a92, and docs.
- Between 3387d833 and 60f0956b, only `writer_authority/seed_publication.rs` (+70/-34) and its tests (+420) change. The files mutated by R2-R5 and MF1 (`seed/no_readers_authorization.rs`, `seed.rs`, `seed/bootstrap.rs`, `authority.rs`) are byte-identical.
- M01-M12's rows in `seed_publication.rs` therefore ran on the pre-review form. Their killers remain in the review's extended tests.

## Results (Windows; Linux qualification NOT RUN where noted)

| Family | Report | Executed | Killed | Survived | Notes |
|---|---|---:|---:|---:|---|
| M01-M12 | 71ba182f @ d1d51315 | 12 | 12 | 0 | M04 escaped its expected killer but failed the broad suite |
| M13-M23 | 2c45541b | 0 | - | - | NOT RUN: the model declined (provider content flag). Not gating (ruled earlier) |
| R4 comparisons | f959e6d0 @ 604a1373 | 15 | 15 | 0 | each killed by its own row of the parameterized R4 test |
| MF1-1..4 | b8dc2241 @ c69d0c56 | 4 | 4 | 0 | MF1-3 symlink half NOT RUN (Linux) |
| R2 | b8dc2241 | 5 | 5 | 0 | owner, sets and tombstones, reader-pins, writer-attempts, other origin |
| R3 | b8dc2241 | 23 | 11 | 12 | see below |
| R5 | b8dc2241 | 3 | 3 | 0 | target bound, canonical config, receipt digest |

## R3 survivors (12)

The shipped mappings are correct by inspection. The survivors are coverage gaps, and every one moves the classification in the fail-closed direction: a retryable 503 becomes Pending(Unreadable) in production, but a definitive Refused under the mutant.
- **R3-read-Unresolved** is equivalent under today's callers. `AuthorityStore::read()` cannot produce `Unresolved`.
- **R3-own-staging-sync-status** and **R3-write-local-sync-status** are Windows-equivalent only: `sync_directory` is a no-op off Unix. They need Linux.
- **The other 9 are test gaps:** R3-seed, R3-pristine-local-status, R3-write-local-present-status, R3-write-local-existing-read-status, R3-write-local-race-read-status, R3-write-local-readback-status, R3-seed-path-present-status, R3-seed-preflight-read-status and R3-seed-read-status. The report proposes a killing test for each (b8dc2241 § "Proposed killing fixtures").

## Decision 37 (coordinator, under the user's standing approval)

1. **WP-B1 60f0956b lands in batch 41.**
   - All safety semantics are killed: MF1, R2, the R4 comparisons and the R5 pre-effect predicates.
   - The R3 survivors cannot weaken a refusal or admit an unsafe effect. They can only refuse a transient local-I/O failure that should be Pending, and only if some future edit reverts one call site.
   - B2, K3 and the campaign-binding verb body depend on WP-B1 being on HA.
2. **Residual WPB1-R3:** local-I/O status mapping is not pinned per call site. It is open until R3T lands.
3. **Follow-up R3T** (pool, code), to close it:
   - Add a `#[cfg(test)]` site-keyed fault hook at each named local-I/O call site in `seed/no_readers_authorization.rs`. It returns the real 503 path, deterministically on every platform. Production behaviour must not change.
   - Add the proposed killing tests, and `#[cfg(unix)]` permission fixtures where unprivileged.
   - Add one helper-contract test, `authority_read_error(Unresolved) == Pending(Unreadable)`.
   - Then re-run all 12 survivors: each must be killed behaviourally on Windows.
   - The coordinator reviews R3T, which is mechanical (tests plus cfg(test) hooks), to keep S2 and S5 free. CI's Linux jobs run the `cfg(unix)` fixtures.
4. **Still NOT RUN:**
   - M13-M23 (model refusal);
   - MF1-3's symlink half and T-F1d (Linux);
   - Unix directory-sync failure paths (Linux).

   These are recorded as qualification gaps, and WP-B1's gate stays NOT PASSED for Linux until they run.
