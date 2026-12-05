# DD-009 E7 item 9: integrated interleavings, phases 1 and 2

**Status: phase 1 EXECUTED; phase 2 part 1 EXECUTED; phase 2 part 2 EXECUTED, with I+E6 a residual; every gate NOT PASSED.**
- Phase 1 covers four things:
  - the D2 inventory at every resource boundary, with new real-emulator tests where a boundary had none;
  - the design's pair compositions, with new pair tests;
  - the refusal inventory;
  - the phase-2 selector list.
- Phase 2 part 1 (§8) covers four more. It landed in batch 63 (`6c311456`):
  - ruling 1's three `#[cfg(test)]` hooks, at K3's ledger, the operation journal and the lifecycle guard, each with its killing test (§2.1);
  - BK-G3, the B+K pair under E5 (§3.3.1);
  - KV-G1, the K+V pair through lane I's custody view (§3.4);
  - this document, re-based to batch 59.
- Phase 2 part 2 (§9) is item 9 over item 8's wiring, S5's `production::run` (batch 61) and its end-to-end tests (D3):
  - KV-G4, the K+V pair under E5 over `production::run` (§3.5);
  - SA-R2, the S+A pair through `production::run`'s construction (§3.6);
  - I+E6, ruled a residual: no production run reaches E6 while V's producer 4 is deferred (§3.7, §6 ruling 8);
  - the integrated run of design §7 steps 3-5 on the integrated sources (§5, §9);
  - this document, re-based to the part-2 tree, with §3's introduction and §4 re-verified for item 8's wiring;
  - since batch 67, §4 re-based to this branch's merge of batch 67 (`fd132f97`), with rows for the D9 readers batch 67 wired into G (§4.3.11, §9.8);
  - since batch 69, §4 re-based to its merge of batch 69 (`a444b359`): G-09 is rewritten for S2's readers (batch 68), and §4 reads d9-accept's command-line arm (batch 69), whose verb this inventory doesn't cover (§4.3.11, §4.7.2, §9.9).
- The production, D9 qualification, S7/S8, production C4 and `aca-old-volume-closure` gates all remain **NOT PASSED**.
- The D2 tests are local Azurite 3.38.0 evidence on loopback, and the pair and hook tests are in-process fixture evidence. None qualifies ACA, a production invocation or old-volume closure.

**Sources**
- The coordinator's assignment of 2026-12-04 11:15, its rulings on §6, and its phase-2 scoping of 2026-12-05: the hooks, BK-G3, KV-G1 and the re-base ship as one commit range, for batch 63, and the integrated run waits for S5's `production::run` slice, which batch 61 landed. Its ruling on I+E6, of 2026-12-05, is §6's ruling 8. Its notice of batch 65 (`0540140b`, 2026-12-05 02:48) puts the serialized final-source run on that base, which carries S5's D3.
- The coordinator's notice of batch 67 (`4d401639`, 2026-12-05 04:37): it carries P5's `authorize`, S3's `live_s3` and the pool's `live_s7` (S5's `ce384643`), and clears this record's §4.3.11 update. S5's note on `live_s7`'s landing: the item-8 table's `verify_s7` row expects the evidence reader's NotFound.
- The coordinator's notice of batch 69 (`23f58f40`, 2026-12-05 06:18): it carries batch 68's `live_s2` (S2's `e5afb5f9`) and batch 69's d9-accept command-line arm (S5's `f2448313`), with S5's fixes for S7a's drift notes, and asks for this record's re-base. S5's note of the same day: at `f2448313` `authorize.rs`, `policy.rs` and `s7.rs` have no module allowance (`scope:1915-1918`), and S5's next push corrects `scope:1125`.
- S5's D3 handoff of 2026-12-05: D3's helpers, the `item9` mount S5 approved in D3's test module, what D3 pins (and that it leaves KV-G4 and SA-R2's construction arguments to item 9), and D3's pushed commit, `84f555cf`.
- The E7 design adopted by decision 34: report commit `81399d40`, `reports/d63743b70af54e6fb28b90532fc22137/ed5b4164893249a5ac585eac5cddc88c.md`; "the design" below. This phase follows its §7, "Validation interleaving required of implementers", steps 2, 3 and 5.
- The lane documents `dd009-e7-r.md`, `dd009-e7-b.md`, `dd009-e7-k.md` and `dd009-e7-v.md`.

**Base.** Branch `mahpate-ha-s7a-e7i`.
- The mutant campaign measured HA `0f8e4572` (batch 51) plus this branch's changes. Its source snapshot is SHA-256 `95b6e61ec66d262d9d71955c18f63a1606684d4e03dcc3ac0842729e34ada89c` (§7.1).
- The branch then moved by fast-forward four times. The pristine control, the lists and the repository checks ran again on each base (§7):
  - to HA `21e9a23b` (batch 52);
  - to batch 55 (`291888f4`), which carries W1b's draft;
  - to batch 56 (`df0061aa`), which carries lane I's item 8 §13, the composition slice;
  - to batch 57 (`20a7b268`), which carries S5's transfer-stage follow-up, successor-route checks (PA) and custody view (PC), S2's P2, S7a's P2a oracle delta and the CI child's prerequisite-kind jobs.
- **Phase 1's commits.** Two, and neither changes a production source. The first carries everything in phase 1 but BK-G1 and BK-G2. The second, stacked on it, adds those tests (§3.3) and records them, with their mutant campaign (§7.2). Both landed in batch 58: `3e499469` merged the first (`71fee329`), and `b16c099f` the second (`9858a2fd`).
- **Parent.** The first commit stacks on the CI child's `2c9f7a16`, on batch 57: its `--color never` fix (`7009b00d`) and its s2-c slice. They change CI, its scripts and documents, and W1b's draft, and no Rust source. Of their files, this document cites only `readiness`: they edit two of its lines in place (316 and 623 in the parent; 316 and 625 at `85ac50c8`), and no cite here is on either.
- **Batches 58 and 59.** Batch 58 also carries S5's item 8 slices (CR-I8-2's flag mode, PB r1, and K's and V's views wired), S3's P4, PE's d9-accept core, S2's P2 follow-up, the CI child's W2 producer, the F.5 erratum and a Dockerfile change. Batch 59 (`85ac50c8`) adds tests, documents and CI only: W3, PD's connect tests, S3's golden vectors and S2's J18 to J20.
- **Phase 2 part 1's commits.** Six, on batch 59, in this order:
  1. `ee17fe20`: BK's module comment names PB's view, which item 8 wired (`no_reader_sources_bk_tests.rs`, comments only);
  2. `d80050d4`: this document, re-based to batch 59, with §3's introduction and §4 re-verified there;
  3. `637393af`: ruling 1's hooks and their killing tests (§2.1);
  4. `2592fb3c`: BK-G3 (§3.3.1);
  5. `83136254`: KV-G1 (§3.4);
  6. this record (§8).

  Commits 3 to 5 were written, and their mutants run, on batch 58 (`b16c099f`), as `ccd91d2c`, `e62111bf` and `266dbc8d`. They were then cherry-picked onto batch 59 without a change: batch 59 touches none of their files (§8.1). The six landed in batch 63 (`6c311456`), which merged `bc4241e5`.
- **Phase 2 part 2's commits.** On HA batch 65 (`0540140b`), in this order. Batch 65 carries batch 63, batch 64's Dockerfile fix (`6c8ca85a`), S5's D3 (`84f555cf`), which part 2's tests mount under, S5's P5 skeleton (`c26efca9`) and S2's transfer fix (`7a84ffba`).
  1. `1277173d`: `mod item9`, the mount S5 approved at the end of D3's test module, with part 2's two module stubs;
  2. `7b2e6535`: KV-G4 (§3.5);
  3. `34f315c3`: SA-R2 (§3.6);
  4. `a70870b9`: the record (§9);
  5. `fd132f97`: a merge of HA batch 67 (`4d401639`), for §4.3.11;
  6. `054f2d88`: §4 re-based to commit 5's tree, with the rows of the D9 readers batch 67 wired into G (§4.3.11, §9.8);
  7. `a444b359`: a merge of HA batch 69 (`23f58f40`);
  8. this update: §4 re-based to commit 7's tree, for S2's readers and d9-accept's arm (§4.3.11, §9.9).

  Commits 1 to 3 were first written at `8dbbbf0d`, the scaffold on D3 as first merged (`ba1b8212`) on batch 61, and KV-G4 and SA-R2 ran their mutant campaigns there, as `0c4abc17` and `701e1a5e`. They were then cherry-picked onto batch 65. The mount moved after D3's L5 test, which now ends D3's test module, and the two test files carry over byte for byte. No file they mutate changed, and §9.4 re-ran the clean control and nine of the mutants at `34f315c3` (§9.1).

  Commits 1 to 4 landed in batch 68 (`ad5265a6`), with S2's `live_s2`. Commits 5 to 8 are this record's updates for batches 67 and 69 (§9.8, §9.9).
- Every line cite in this document is at this branch's batch-69 tree, commit 7's (`a444b359`): batch 69, which carries commits 1 to 4. The phase-2 tree's cites (`83136254`) were moved by line maps, each to identical text: first to `8dbbbf0d` (498 moved; 37 flagged, where the code changed, and rewritten), then to the part-2 tree, `34f315c3` (335 moved in two steps, through the scaffold's first base on batch 64; 18 flagged, all in `tp/trusted_invocation.rs`, where batch 65's P5 skeleton delegated G's readers, and rewritten), then to `fd132f97` (236 moved; 11 flagged, all at the G readers batch 67 wired, and rewritten), then to `a444b359` (366 moved; 41 flagged, all where batches 68 and 69 changed the cited code, and rewritten). See §4's introduction and §4.7.1 item 11.

## 1. Scope and changes

**Phase 1 changed no production source.** Every change is a test, its mount, the CI lane, W1b's draft policy and its pins, or a document.

| File | Change |
|---|---|
| `src/server/reader_apply/closure/production_azurite_tests.rs` | New. K3's D2 test (§2, rows 4 and 5). |
| `src/server/tenant_provisioning/e6_azurite_tests.rs` | New. E6's three D2 tests (§2, rows 8 to 10). |
| `src/server/failover_suffix/route_adapter_rb_tests.rs` | New. The R+B pair tests RB-G1 to RB-G3 (§3). |
| `src/server/image_quarantine/production_kv_tests.rs` | New. The K+V pair test KV-G3 (§3). |
| `src/server/tenant_provisioning/no_reader_sources_bk_tests.rs` | New, in the second commit. The B+K pair tests BK-G1 and BK-G2 (§3.3). |
| `src/server/reader_apply/closure/production_tests.rs`, `src/server/tenant_provisioning/landed_fixture.rs`, `src/server/failover_suffix/route_adapter_tests.rs`, `src/server/image_quarantine/production_tests.rs`, and in the second commit `src/server/tenant_provisioning/no_reader_sources_tests.rs` | One `#[path]` mount each, appended after the last line. |
| `.github/workflows/ci.yml` | In the ha-azurite job, four names appended to `HA_AZURITE_LIB_TESTS`, plus its comment. |
| `tests/ci_workflows.py` | The same four names in its pinned list. |
| `src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json` | W1b's draft, regenerated: `s7.required_cases` gains the four D2 tests (§7.6). Nothing else in it changes. |
| `deploy/azure-container-apps/ha/s8-acceptor-policy.test.ps1` | The S7 pins: 121 cases, `d54c85a3…`. |
| `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-acceptor-policy.md` | The `s7` row and the pin bullet, now 121. |
| This document | New. |

- **Placement.** Each new module is a child of its lane's own test module, so it reuses that lane's private fixtures without widening any visibility. The first commit edits no in-flight file: `no_reader_sources_tests.rs` and `trusted_invocation*.rs` are untouched. The second appends BK's mount to `no_reader_sources_tests.rs`, by ruling 2 (§6), and changes nothing else there.
- **D2 tests.** They are `#[ignore]` and run only in the ha-azurite job's lib row, against a fresh disposable container named by `VLITE_AZURITE_E7_CONTAINER`.
- **Pair tests.** They are ordinary in-memory lib tests, so every existing `--lib` lane runs them.

**Phase 2 part 1 adds `#[cfg(test)]` hunks to four product files, and nothing else to them.** No build without `cfg(test)` changes: the server binary and the integration targets compile none of these lines.

| File | Change |
|---|---|
| `src/server/reader_apply/closure/production.rs` | `#[cfg(test)]` only. The ledger hook: a thread-local step, its setter and its runner, and one call in `Backend::update`, after the installed-owner check and before `commit` (§2.1). |
| `src/server/tenant_provisioning.rs` | `#[cfg(test)]` only. The journal hook, called in `update_journal_at` after the fenced read and `change`, and before `put` (§2.1). |
| `src/server/tenant_provisioning/guard.rs` | `#[cfg(test)]` only. The guard hook, called in `move_to` after the holder and transition checks, and before `write`; and its test's mount, at the end of the file (§2.1). |
| `src/server/tenant_provisioning/no_reader_sources.rs` | `#[cfg(test)]` only. One re-export, `pub(in crate::server) use tests::bk_composition::SuffixComposition;`, by ruling 3 (§3.3.1). |
| `src/server/reader_apply/closure/production_r1_hook_tests.rs`, `src/server/tenant_provisioning/journal_r1_hook_tests.rs`, `src/server/tenant_provisioning/guard_r1_hook_tests.rs` | New. The hooks' killing tests (§2.1). |
| `src/server/failover_suffix/driver_bk_tests.rs` | New. BK-G3 (§3.3.1). |
| `src/server/tenant_provisioning/suffix_custody_kv_tests.rs` | New. KV-G1 (§3.4). |
| `src/server/reader_apply/closure/production_tests.rs`, `src/server/tenant_provisioning/tests.rs`, `src/server/failover_suffix/driver_tests.rs`, `src/server/tenant_provisioning/suffix_custody_tests.rs` | One `#[path]` mount each, appended after the last line. |
| `src/server/tenant_provisioning/no_reader_sources_tests.rs` | BK's mount becomes `pub(super) mod bk_composition;`, so the re-export can name it. |
| `src/server/tenant_provisioning/no_reader_sources_bk_tests.rs` | Its module comment names PB's view, which batch 58 wired. It also gains `SuffixComposition`, a `pub(in crate::server)` handle on lane B's approved-empty campaign, for BK-G3 (§3.3.1). |
| This document | Re-based to batch 59, plus this record. |

- **No CI or W1b change.** Every phase-2 test is an ordinary in-memory lib test, and none is ignored. So the existing `--lib` lanes run them, and ha-azurite's lib row and S7's 121 cases don't change.
- **Placement.** The K3 and journal tests are children of their lanes' test modules, so they reuse those lanes' private fixtures. The guard test is a sibling mounted at the end of `guard.rs`. Each hook's setter is private, which its test can call because it is a descendant of the module that defines it. BK-G3 is a child of E5's driver tests, where K's `ClosureAdapter` can be named (§3.3.1). KV-G1 is a child of PC's tests, where a claimed invocation can be built (§3.4).
- **Decision 41.** The four D2 names join S7's required set. By the coordinator's ruling of 2026-12-04, the first commit regenerates W1b's draft with them: `s7.required_cases` goes from 117 to 121 cases, SHA-256 `d54c85a308179466a2b638e0134db26c55647cd53b459bd2ff16793db33d3035`. The suite's pins and the policy's document move with it (§7.6). The regeneration runs once, on the CI child's s2-c slice, so the draft carries both S7's 121 cases and s2-c's 131.

**Phase 2 part 2 changes no product file.** Its commits add test files and one mount, and two merge HA batches 67 and 69 (§9.8, §9.9).

| File | Change |
|---|---|
| `src/server/tenant_provisioning/suffix_context_tests.rs` | D3's test module, S5's. One mount appended after its last line, `mod item9`, which S5 approved. |
| `src/server/tenant_provisioning/suffix_context_item9_tests.rs` | New. `mod item9`, which mounts KV-G4's and SA-R2's files. |
| `src/server/tenant_provisioning/suffix_context_item9_kv_tests.rs` | New. KV-G4 (§3.5). |
| `src/server/tenant_provisioning/suffix_context_item9_sa_tests.rs` | New. SA-R2 (§3.6). |
| This document | Re-based to the part-2 tree, with §3's introduction and §4 re-verified, plus this record (§9); then §4 re-based to the batch-67 merge, with G-11 to G-13 added (§9.8), and to the batch-69 merge, with G-09 rewritten for S2's readers (§9.9). |

- **No CI or W1b change.** Every part-2 test is an ordinary in-memory lib test, and none is ignored. So the existing `--lib` lanes run them, and ha-azurite's lib row and S7's 121 cases don't change.
- **Placement.** The tests are children of D3's test module, so they reuse D3's helpers and S2's world, which is `pub(super)` and reachable only in `suffix_context`'s subtree, without widening anything.
- **D3.** Batch 65 carries S5's D3 (`84f555cf`), which part 2's tests mount under, so this branch merges nothing of S5's. S5 owns D3 and its review.

## 2. D2 at every resource boundary (design §7 step 2)

**Method.** Each test pauses the old owner A on the real emulator after its final owner check and before its store commit.
1. While A is held, B's takeover or retirement lands and reads back.
2. A resumes.
3. The test asserts that A's stale commit is refused and has no later effect.

- **Backend.** Azurite 3.38.0 on loopback. The resource under test lives in a disposable container under a fresh prefix, reached through a test-side `Split` store. Every other object of the fixture stays in the Memory store.
- **The pause.**
  - A test-side `ObjectStore` wrapper around the real emulator store holds A inside its conditional write, before the request is sent. This follows lane V's `RequestPause` precedent.
  - The slot release instead uses the control state's existing test step, `on_prepared_for_test` (`control_state.rs:2039`). `update_guarded` runs it after A's change and slot check, and before A's guard and write (`:2149`).
  - Phase 1 added no product hook. Ruling 1's hooks are phase 2's (§2.1).
  - A and B synchronize through channels with a 60 s bound, never a sleep.
- **No stale effect.** Each test compares the resource's exact bytes and ETag, as B installed them, at three points: before A resumes, after A resumes, and after A retries.
- **What a write-time pause can't kill.** An R1-class mutant reads the version again after the final owner check. A pause inside the write comes after that read, which therefore still sees the version from before B acted. The mutant's CAS fails just as the original's does, and the mutant survives.
  - Guard handoff and route publication kill R1-class mutants through their `check_owner` callback (lane R's R2).
  - The slot release kills them through `on_prepared_for_test` (M-SR1 below).
  - K3's ledger, the operation journal and the guard release check and capture the version in one read, with no store access in between, so they had no such seam. By ruling 1 (§6), phase 2 part 1 adds a `#[cfg(test)]` hook at each, and an in-memory test there kills the R1-class mutant (§2.1).

| # | Boundary (lane) | Owner-fenced store effect | Real-emulator test | Where A pauses | Mutants killed on the emulator (§7) | Status |
|---|---|---|---|---|---|---|
| 1 | Guard handoff (R) | `Guards::handoff_suffix` (`tenant_provisioning/guard_suffix.rs:29`): the guard's If-Match write | `server::tenant_provisioning::guard::suffix::tests::guard_azurite_paused_after_final_owner_check` (`guard_suffix.rs:278`) | Inside `check_owner`, after the real ownership check | R2-guard (lane R's owner run, `dd009-e7-r.md`); M-GR (row 9's mutant, at the same `write`) | Existing; in CI's lib row |
| 2 | Route publish (R) | `Objects::publish_suffix_route` (`control_state_suffix.rs:358`): the control state's If-Match write | `server::failover::operations::phase_two::lifecycle::suffix::route_adapter::tests::route_azurite_paused_after_final_owner_check` (`failover_suffix/route_adapter_tests.rs:446`) | Inside `check_owner` | R2-ROUTE; R7 (§3), at the test's last check (`route_adapter_tests.rs:497`): A's orphan link, left by its rejected publication, counts as history | Existing; in CI's lib row |
| 3 | K3 hold (K) | None on this tree. `Backend::hold` (`reader_apply/closure/production.rs:581`) refuses `Invalid` on ABSENT and `Unavailable` on reader enrollment, and nothing inserts a ledger hold | Not applicable. Pinned by `absent_refuses_holds_and_ambiguous_checkpoint_settles_without_them` (`reader_apply/closure/production_tests.rs:620`) and `reader_enrollment_never_uses_absent_inputs_closures_or_ledger_holds` (`:1027`) | None | None | No store effect to interleave |
| 4 | K3 index append (K) | `ClosureIndex::append` (`reader_apply/closure/production.rs:750`), then `Backend::update` (`:277`), then `commit` (`:256`): the ledger head's If-Match write | `server::reader_apply::closure::production::tests::azurite::k3_azurite_paused_after_final_owner_check` (`reader_apply/closure/production_azurite_tests.rs:126`), case "index append" | In the head write, after `update`'s installed-owner check | M-K3 | New |
| 5 | K3 checkpoint admission (K) | `ClosurePort::journal` (`reader_apply/closure/production.rs:686`): a create-only payload, then the head write that admits it | The same test, case "checkpoint admission" | In the head write, with A's payload already written | M-K3 | New |
| 6 | K3 release (K) | None on this tree. `release` (`reader_apply/closure/production.rs:602`) refuses `unexplained old hold` before any write, since no ledger hold can exist | Not applicable. Pinned by `absent_release_cannot_create_or_release_an_unplanned_hold` (`reader_apply/closure/production_tests.rs:735`) | None | None | No store effect to interleave |
| 7 | S6 append (V) | `ObjectRecordStore::append` (`image_quarantine/records.rs:420`): the lineage head's If-Match write | `server::image_quarantine::production::tests::azurite_old_owner_append_rejected_at_actual_store_request` (`image_quarantine/production_tests.rs:1531`), which provisions its own container | In the head request (V's `RequestPause`) | VM2-AZ; lane V had killed VM2 on Memory only | Existing; in CI's lib row |
| 8 | E6 terminal (I) | `seal_transfer_suffix` (`tenant_provisioning/suffix_seal.rs:285`) makes two writes: the `SealPrepared` append (`append_suffix_event_at`, `failover_suffix/journal.rs:429`) and the close (`close_transfer_suffix`, `:592`). Each is the operation journal's If-Match write in `update_journal_at` (`tenant_provisioning.rs:1204`). The terminal is created only from a closed suffix's frozen manifest (`sealed_suffix`, `suffix_seal.rs:376`), so these two writes guard it | `server::tenant_provisioning::landed_fixture::e6_azurite::e6_seal_azurite_paused_after_final_owner_check` (`e6_azurite_tests.rs:245`), cases "SealPrepared append" and "close" | In the journal write, after the suffix-owner check inside the CAS | M-E6S | New |
| 9 | E6 guard release (I and R) | `Guards::release` (`tenant_provisioning/guard.rs:372`), then `move_to` (`:467`), then `write` (`:450`). It runs after the seal, by any attempt (D8) | `server::tenant_provisioning::landed_fixture::e6_azurite::e6_guard_release_azurite_paused_after_final_owner_check` (`e6_azurite_tests.rs:310`) | In the guard write, after `move_to`'s holder check | M-GR | New |
| 10 | E6 slot release (I) | `release_suffix` (`suffix_seal.rs:435`), then `lifecycle_cas` (`tenant_provisioning.rs:1689`), then `update_guarded` (`control_state.rs:2130`). It works from the exact terminal (D8) | `server::tenant_provisioning::landed_fixture::e6_azurite::e6_slot_release_azurite_paused_after_final_owner_check` (`e6_azurite_tests.rs:376`) | In `on_prepared_for_test`, after A's slot check and before its write | M-SR; M-SR1 | New |
| 11 | C4 invocation consumption (B; batch 51's StagedSuffix uses it too) | `consume_c4_invocation` (`tenant_provisioning/no_reader_sources.rs:1576`): a create-only record, then an exact readback | None added | Not applicable | Not applicable | Not owner-fenced; see note |

**Notes**
- **K3 hold and release (rows 3 and 6).** They have no effect on this tree, because ABSENT plans never hold. A K3 hold or release D2 test becomes possible only when a reader-enrollment backend can hold a reference.
- **C4 consumption (row 11).**
  - It has no owner: staging is pre-claim, and SuffixLive consumes after its checks.
  - Its record is create-only, so a stale consumer can't overwrite it.
  - A different stage refuses after the exact readback (§4, row B-14).
  - Its race reduces to the emulator's create-only precondition. S7's R01 already exercises that on the emulator: two same-E contenders, exactly one claim receipt.
- **Counter-test runs.** Every mutant also ran its lane's own selectors without this phase's tests. §7 records whether the lane also kills it.

### 2.1 Added in phase 2 part 1: ruling 1's hooks

**The hook.** Each is a `#[cfg(test)]` thread-local step: a private setter arms it, and a private runner, called at one site after the function's final check and before its write, runs it once. It follows `control_state::on_prepared_for_test` (`control_state.rs:2039`).
- The runner takes the step before running it. So B's own writes through the same function find it disarmed, and can't re-enter it.
- libtest runs each test on its own thread, so an armed step never reaches another test.
- S5 reviewed the three hunks and accepted them (2026-12-05).

**The tests.** Each is an in-memory lib test, not ignored. B acts inside the step, through the real API, and records the resource's exact bytes and ETag. The test then asserts:
1. that the step ran: B's record exists only if it did;
2. A's exact refusal;
3. B's bytes and ETag, after A's refusal and again at the end;
4. that A's retry is refused, or that A has no later effect.

An R1-class mutant reads the version again after the hook and uses it as the write's If-Match. It therefore sees B's version and overwrites B, and the test fails (§8.2).

| Hook | Call site | Test | B, inside the step | A's refusal | Mutant (§8.2) |
|---|---|---|---|---|---|
| `on_ledger_checked_for_test` (`reader_apply/closure/production.rs:49-69`) | `Backend::update` (`reader_apply/closure/production.rs:277-292`): after `drop(installed)` (`:289`), which follows the installed-owner check, and before `commit` (`:292`) | `server::reader_apply::closure::production::tests::ledger_r1_hook::k3_takeover_after_the_final_owner_check_refuses_the_stale_commit` (`reader_apply/closure/production_r1_hook_tests.rs:25`), cases "index append" and "checkpoint admission" (§2, rows 4 and 5) | A second `Backend` takes over at `owner(2)` | `Changed("closure resource CAS")`, then on retry `Changed("closure owner or fence")`. A's checkpoint payload stays unindexed. | M-K3-R1: killed, by this test only |
| `on_journal_checked_for_test` (`tenant_provisioning.rs:711-732`) | `update_journal_at` (`tenant_provisioning.rs:1204-1225`): inside its CAS loop, after the fenced read and `change`, and before `put` (`:1225`) | `server::tenant_provisioning::tests::journal_r1_hook::journal_takeover_after_the_final_fence_check_refuses_the_stale_mutation` (`tenant_provisioning/journal_r1_hook_tests.rs:28`), cases `record_fenced`, `observe_fenced` and `settle_fenced` | worker-b claims with an `ActuatorStopped` proof of worker-a's fence 1, and gets fence 2 | `actuator_fence_stale`, then the same on retry. The journal keeps worker-b, fence 2 and its steps. | M-J-R1: killed. The suffix seal's single-flight test also kills it. |
| `on_guard_checked_for_test` (`tenant_provisioning/guard.rs:119-140`) | `move_to` (`tenant_provisioning/guard.rs:467-516`): after the holder and transition checks, and before `write` (`:516`) | `server::tenant_provisioning::guard::guard_r1_hook::guard_suffix_handoff_after_the_final_check_refuses_the_stale_transition` (`tenant_provisioning/guard_r1_hook_tests.rs:36`), cases `enable_writes` and `release` (§2, row 9's `release`) | The operation's suffix owner takes the guard over (`take_over_suffix`) and makes its fenced `handoff_suffix` | `lifecycle_guard_conflict`. The guard stays WriteEnabled with B's suffix owner, and a retried `enable_writes` is refused `lifecycle_guard_suffix_owned`. | M-G-R1: killed, by this test only |

- **Mounts.** The ledger and journal tests are children of their lanes' test modules (`reader_apply/closure/production_tests.rs:1488`, `tenant_provisioning/tests.rs:10784`), so they reuse those lanes' fixtures. The guard test is mounted at the end of `guard.rs` (`tenant_provisioning/guard.rs:1380-1383`).
- **The journal's lane kill is real.** The suffix append writes its event object between its check and its journal compare-and-swap. So the existing single-flight test already sees an R1 overwrite: 2 events instead of 3. The generic fenced verbs make no such write, and only the new test reaches them.
- **`release` isn't retried.** After B's handoff, a retried `release` would be a new and legitimate decision on the handed-off guard, which owner review R-F1 keeps as the terminal release.
- **Row 9 and the slot.** The guard hook also covers §2 row 9, the E6 guard release, since `release` calls `move_to`. §2's emulator rows still kill the CAS-class mutants (M-K3, M-E6S, M-GR), and the slot release keeps M-SR1 through `on_prepared_for_test`.

## 3. Pair compositions (design §7 step 3)

The design names five pairs: S+A, R+B provenance, B+K ABSENT, K+V dependency binding, and I+E6 exact-history recovery. Since batch 61, lane I's production composition of all its ports exists, but only tests reach it:
- without the suffix flags, `work` injects `transfer::Unqualified` (`tenant_provisioning/admin.rs:2363`);
- with them, `StagedSuffix::runner` reads the successor route first (CR-I8-2), then composes lane I with B's staged C4 and G, in CR-I8-1's order (`tenant_provisioning/suffix_context.rs:300-366`; `dd009-e7-scope.md` §13-14). G refuses `qualification_missing` in production, so no qualified runner is built there and nothing is claimed;
- past G (tests only, with CR-I8-3's `for_test`), the qualified runner's `run` binds the invocation and checks the successor route again. It then resolves the reservation T ran under, lane I's context and the successor's expected startup context, and calls `production::run` (`tenant_provisioning/suffix_context.rs:190-232`; the context at `:67-84`, the startup context at `:99-124`);
- `production::run` checks that the startup context is the one the identity binds, and builds `ProductionPorts`: R's handoff and route, S's startup, A's admission, K's replay and V's classification (`failover_suffix/production.rs:529-555`, `ProductionPorts::new` at `:185-269`; `dd009-e7-scope.md` §16). Unless cancellation was requested, it installs the guard's and the control state's suffix owner, then runs E5;
- K's replay and V's classification take I's views, wired since batch 58: `absent_plan_inputs(route)` is PB's `absent_inputs`, and `suffix_custody(observed)` is PC's `held_custody` (`tenant_provisioning/trusted_invocation.rs:1267-1285`; `tenant_provisioning/absent_inputs.rs:18-26`; `tenant_provisioning/suffix_custody.rs:30-39`). PC maps K3's kind and `ResolvedClosure::digest()` to V's reader (`tenant_provisioning/suffix_custody.rs:178-183`, at `:216`);
- V's production `assess` is Pending for every member, producer 4 (`image_quarantine/production.rs:299-313`). So every run ends at E5's `PendingClassification`, custody held, and none reaches Complete or E6. S5's D3 drives `production::run` end to end over S2's offline world and pins that (`dd009-e7-scope.md` §16).

So every pair below is composed in tests only. Each new test is in-memory; its mutants are in §7, §8 and §9. Every mutant a pair test kills is also killed by its own lane's suite (§7.2, §8.3, §8.4), except these:
- M-BK-ROSTER is killed only by BK-G1 and BK-G2 (§3.3), M-BK3-STARTUP only by BK-G3 (§3.3.1), and M-KV4-PEND only by KV-G4 (§3.5);
- M-KV4-OBSERVED and M-KV4-VEPOCH (§3.5) and SA-R2's nine construction mutants (§3.6) are killed by S5's D3 too, and by none of the lanes their campaigns ran (§9.2, §9.3); the whole library wasn't run against them.

For the rest, these tests add the kill at the composition, not a first kill.

| Pair | Composing tests before this phase | Added here | Mutants it kills (§7, §8, §9) | Not composable yet |
|---|---|---|---|---|
| S+A | 7, in `failover_suffix/admission_adapter_tests.rs` (`:558`, `:588`, `:615`, `:655`, `:677`, `:702`, `:750`). Five chain S's result into A, and two run real S and real A side by side. They cover all three composition cases of the design's §4.3. | SA-R2, through `ProductionPorts`, in phase 2 part 2 (§3.6) | SA-R2: the nine construction mutants of `ProductionPorts::new`, each shared with D3, and none killed by the lanes run; M-SA2-A-CLAIMREV, which only SA-R2's second test kills among D3's and item 9's, shared with A's lane | SA-R3: S2's claim publisher is still `pub(super)` (`writer_authority/disposable.rs:601`), so S2's world writes the successor's claim receipt itself |
| R+B provenance | 4 over the unrouted reservation genesis (`no_reader_sources_tests.rs:95`, `:469`, `:2199`, `:2238`). Since batch 51, also lane B's round-4 `published_route_history_refuses_integrated_no_readers_authorization` (`:2110`) and `integrated_manifest_readback_tamper_refuses_no_readers_authorization` (`:2163`). | RB-G1, RB-G2, RB-G3 | B6 (all three), R6 (RB-G2), R7 (RB-G3) | None. My RB-G4 (an integrated B9 tamper) is now lane B's `no_reader_sources_tests.rs:2163`. |
| B+K ABSENT | 0 | BK-G1 (two tests) and BK-G2, in phase 1's second commit (§3.3); BK-G3, B+K under E5, in phase 2 part 1 (§3.3.1) | M-BK-K10, M-BK-B10, M-BK-CACHE and M-BK3-NR, each shared with a lane; M-BK-ROSTER and M-BK3-STARTUP, which no lane kills | None. Since batch 61, `production::run` composes B and K in K's replay port, and S5's D3 drives it over S2's world (§3); no S7a test is added for it. |
| K+V binding | 0 | KV-G3; KV-G1, through lane I's custody view, in phase 2 part 1 (§3.4); KV-G4, under E5 over `production::run`, in phase 2 part 2 (§3.5) | KV-V (KV-G3, and KV-G1 as M-KV1-V154), KV-K; M-KV1-PREP, M-KV1-PLAN and M-KV1-KIND. Each is shared with a lane. KV-G4: M-KV4-PEND, which no other lib test kills; M-KV4-CLOSED, M-KV4-RPREP and M-KV4-REV, shared with the driver lane; M-KV4-OBSERVED and M-KV4-VEPOCH, shared with D3. | KV-G2 (resolved: custody keeps it, §6) |
| I+E6 recovery | E6's own recovery tests, on E6's side only (design §4.7 cites `suffix_seal_tests.rs:486, 600, 720, 929, 1125, 1225, 1287`) | None | None | All of it, a residual by ruling 8 (§6): no `production::run` reaches E6 while V's producer 4 is deferred (§3.7) |

### 3.1 Added: R+B (`failover_suffix/route_adapter_rb_tests.rs`)

**Mount and selector.** The tests are mounted as `mod rb_composition` under lane R's test module (`route_adapter_tests.rs:508`). The selector is `server::failover::operations::phase_two::lifecycle::suffix::route_adapter::tests::rb_composition`.

**Shared arrange**
1. R's real `RouteAdapter` claims the suffix and takes over the route resource. Its arrange is `adapter`'s, also returning the owner.
2. The suffix appends its authentic `LandedBound` identity. `retain_identity` is copied, because its home `no_reader_sources_tests.rs` is in flight.
3. B's sources are built with `Operations::no_reader_sources`.
4. Every test first asserts that B's `custody()` is live. So no mutant can hide behind a Pending custody, which is how B6 had hidden from `:95`.

**RB-G1, `rb_g1_published_e4_link_reaches_b_exactly_as_r_retains_it`**
- R publishes for real (E4).
- Through B, the history has exactly one link, and `current` is the published route's digest.
- The link's `slot_receipt` is the live slot's receipt.
- The history equals R's own accessor result, so B adds nothing of its own.
- It kills B6. That kill is shared with lane B's round-4 `published_route_history_…`. Its exact-equality oracle is what RB-G2 and RB-G3 build on.

**RB-G2, `rb_g2_current_writer_only_route_without_genesis_is_unsupported_through_b`**
- After a real publication, the control state loses its `transfer_provenance` head, exactly as R's own test does.
- The test asserts that the snapshot still decodes, the route is still current, and custody is still live.
- B must then return `Unsupported`.
- It kills R6, R's synthesized one-link history (`dd009-e7-r.md:306-327`). This is R6's first pair-level kill; R's own suite kills it alone.
- It also kills B6, with custody live.

**RB-G3, `rb_g3_orphan_e4_link_stays_invisible_through_b`**
1. A real publication's link is written, but its control-state CAS fails. The test asserts that the orphan link is retained.
2. Through B, the committed genesis still resolves with no link and no current route.
3. After the settled publication, the history has exactly one link.

It kills R7, the two-site "any retained link is history" mutant (`dd009-e7-r.md:329-349`), at the pair level. It also kills B6, whose custody-derived literal has no link even after the settled publication.

### 3.2 Added: K+V (`image_quarantine/production_kv_tests.rs`)

**Mount and selector.** The test is mounted as `mod kv_binding` under lane V's production tests (`image_quarantine/production_tests.rs:1736`). The selector is `server::image_quarantine::production::tests::kv_binding`.

**`kv_g3_v_readback_binds_the_exact_k3_closed_digest`**

*K side*
1. Two fresh fixtures run K's production `Backend` through `begin` and `finish`. One of them first supersedes its route through a real route advance and the `.superseding()` backend.
2. `reresolve` of the first Closed digest returns that digest.
3. The two digests differ, and both kinds are `NoReadersRequired`.

*The mapping*
- The kind and Closed digest map to `Lifecycle.reader`. Here that mapping is test glue.
- Lane I's own mapping is batch 57's custody view (PC). Its `expected_lifecycle` builds `reader` from `readers.digest()` (`tenant_provisioning/suffix_custody.rs:216`, through `reader_requirement`, `:178-183`), as `SuffixCustody` specifies (`tenant_provisioning/trusted_invocation.rs:1464`). Since batch 58, `suffix_custody()` returns PC's `held_custody` (`tenant_provisioning/trusted_invocation.rs:1280-1285`), but only tests call it (§3.5). KV-G1 runs this test's oracle through it (§3.4).
- This test is the oracle that mapping must meet (KV-G1).

*V side*
1. V's S6 core completes a round for the first closure's requirement.
2. V's fenced ledger appends that round.
3. V's `committed` projection is `Committed` for the re-resolved closure.
4. It is `Pending` with a `Changed` reason for the other closure.

That other closure differs from the first only in `reader`. `ResourceOwner` excludes `reader` (`records.rs:39-59`), so the only check that refuses it is the lifecycle comparison at `records.rs:154`.

*Kills*
- KV-V: that comparison reduced to the round. V's own `exact_readback_requires_index_full_lifecycle_and_current_boundary` kills it too.
- KV-K: `reresolve` reporting the Prepared checkpoint as its digest (`reader_apply/closure.rs:687-688`). Eight of K's own `closure` tests kill it too.

### 3.3 Added: B+K (`tenant_provisioning/no_reader_sources_bk_tests.rs`, and BK-G3's `failover_suffix/driver_bk_tests.rs`)

This is the second commit. It follows ruling 2 (§6): a test-only child module, with no fixture extraction.

**Mount and selector.** The tests are mounted as `mod bk_composition` at the end of lane B's test module (`no_reader_sources_tests.rs:2315`). The selector is `server::tenant_provisioning::no_reader_sources::tests::bk_composition`. The mount was the commit's only edit to an existing file, and no product file changed. Phase 2 part 1 makes the mount `pub(super)`, for BK-G3's re-export (§3.3.1).

**Shared arrange**
1. `Composition::new(false)` (`no_reader_sources_tests.rs:1402`, `:1411`) builds lane B's approved-empty campaign over `VectorWorld` (`:941`), with the correct seed authorization.
2. K's production `Backend` binds B's verified enrollment and a startup taken from it. Its no-readers authorizer is B's real one (`tenant_provisioning/no_reader_sources.rs:1618`), and one owner takes it over.
3. `Glue` stands in for lane I's `AbsentPlanInputs` (`tenant_provisioning/trusted_invocation.rs:1408`). Since batch 58, `absent_plan_inputs()` returns PB's `absent_inputs` (`:1270-1275`; `tenant_provisioning/absent_inputs.rs:18-26`). But PB needs a claimed invocation, which `Composition` doesn't build, and only tests call the accessor until item 8's `production::run` does (§3).
   - Its roster is B's real `no_reader_roster` (`tenant_provisioning/no_reader_sources.rs:1812`).
   - Its target route is the successor's writer-only route, and its control generation is the live one.
   - Its live route is that route, already published one generation later.
4. Every test first asserts that B's side is real and live: custody resolves, B's roster resolves, the live C4 packet is retained, and B has neither consumed C4 nor persisted an inventory yet. So no mutant can hide behind a vacuous arrangement.

**BK-G1, `bk_g1_real_b_authorizes_k_production_absent_from_prepared_to_closed`**
- K's `begin` reaches Prepared through B's `authorize`.
  - Exactly one C4 consumption record then exists, so B's suffix-live C4 ran.
  - Exactly one inventory manifest exists, so B reloaded and persisted its inventory inside K's `begin`.
- K's `finish` reaches Closed, with kind `NoReadersRequired`.

**BK-G1, `bk_g1_lost_c4_after_prepared_is_b_changed_at_k_finish`**
- On its own fresh fixture, the live C4 packet is removed after `begin`.
- K's `finish` must return exactly B's `Changed("no-readers live evidence changed")`: B's C4 recheck, passed through K.
- It is a separate test so that each kill is attributed to one assertion.

**BK-G2, `bk_g2_b_roster_names_k_absent_plan_and_begin_accepts_it`**
- K's ABSENT plan names WP-B1's approval digest (`configuration_sha256`) and B's roster revision.
- `begin`'s Prepared receipt binds exactly that plan: its plan digest is the plan's.

*Kills* (§7.2, BK's campaign)
- **M-BK-K10**, K10's round-3 form (`dd009-e7-k.md:910`): K's `verify_no_readers_authorization` returns a fabricated projection in place of its freshness check and B's `authorize` (`reader_apply/closure/production.rs:508`). Both BK-G1 tests kill it: no C4 record exists, and K closes without B's live C4. Six of K's own `closure` tests kill it too.
- **M-BK-B10**, lane B's B10 (`dd009-e7-b.md:503`): B's ABSENT authorizer calls K2b (`tenant_provisioning/no_reader_sources.rs:1527`). All three tests kill it at `begin`, with `Invalid("K2b on ABSENT")`. Five of B's own tests kill it too.
- **M-BK-CACHE**, "Authorizer caches an earlier proof" (`dd009-e7-b.md:507`, `:565-570`). Only the lost-C4 test kills it: K closes on the cached proof. One of B's own tests kills it too.
- **M-BK-ROSTER**: `no_reader_roster` names its revision as its configuration (`tenant_provisioning/no_reader_sources.rs:1851`).
  - All three tests kill it: BK-G2 on the configuration digest, and both BK-G1 tests at `begin`, with `Invalid("seed authorization refused: Configuration")`.
  - **No other lib test kills it.** Lane B's suite passes, and so does the whole library without BK's tests (§7.2).
  - In phase 1 it was the only mutant in item 9 that no lane suite kills. Phase 2 part 1 adds M-BK3-STARTUP (§3.3.1) and the hooks' M-K3-R1 and M-G-R1 (§2.1), which their lane selectors don't kill; the whole library wasn't run against those three.

#### 3.3.1 Added in phase 2 part 1: BK-G3, B+K under E5 (`failover_suffix/driver_bk_tests.rs`)

**Mount and selector.** The test is mounted as `mod bk_e5` under E5's driver tests (`failover_suffix/driver_tests.rs:1791`), where K's `pub(super)` `ClosureAdapter` can be named. The selector is `server::failover::operations::phase_two::lifecycle::suffix::driver::tests::bk_e5`.

**Visibility, by ruling 3.** Lane B's campaign reaches the suffix tree through one `#[cfg(test)]` re-export (`tenant_provisioning/no_reader_sources.rs:1861`). It re-exports `SuffixComposition`, a `pub(in crate::server)` handle on `Composition` declared in BK's test module (`tenant_provisioning/no_reader_sources_bk_tests.rs:298-334`). Nothing is widened, and `ClosureAdapter` is untouched.

**`bk_g3_e5_drives_k_adapter_with_real_b_from_prepared_to_closed`** (`failover_suffix/driver_bk_tests.rs:423`)

*Arrange*
1. B's side is `SuffixComposition::approved_empty()`, lane B's approved-empty campaign. BK-G1's checks that B is real and live run first.
2. K's side is K's real `ClosureAdapter` over K's production backend. Its authorizer is B's real one (`no_readers_authorizer`), and its `AbsentPlanInputs` is BK-G1's `Glue`, whose target route takes K's binding generation, which E5 checks.
3. A pass-through port records every call E5 makes on the adapter.
4. E5's other ports are test glue: handoff, startup, admission, route and classification. They belong to other packets. A real R publication between K's `begin` and `finish` would also change B's route history, which would make this the R+B+K triple.
5. E5 runs under its own context digest (`e` x64). `Composition` pre-appended a `LandedBound` under `d` x64, with a receipt E5 never writes, so E5 would otherwise refuse its first record as changed evidence.

*Assertions*
1. E5 calls the adapter exactly in this order:
   - binding;
   - resume, `NotStarted`;
   - begin, `Prepared`;
   - finish, Closed `NoReadersRequired`;
   - binding;
   - reresolve, Closed.
2. `run_suffix` returns `Complete`, with E5's 11 events in order.
3. B's (C4 records, manifests) are (1, 1), (1, 2) and (1, 3) after Prepared, Closed and the re-resolve. C4 is consumed once, and B persists the inventory it authorizes against on each authentication.
4. K's Closed results agree:
   - `finish`'s Closed equals `reresolve`'s;
   - K's no-readers proof names B's real roster;
   - E5's `ReaderPlanPrepared` is at K's Prepared checkpoint, and its `ReaderClosed` and completion are at K's Closed digest.
5. K's ledger, read afresh, is Closed, with the same digest.

*Kills* (§8.3)
- **M-BK3-NR.** The adapter drops B's authorizer (`failover_suffix/closure_adapter.rs:126`), so K's `begin` is Pending. Two of K's adapter tests kill it too.
- **M-BK3-STARTUP.** The adapter hands K a startup one epoch later than the one `binding()` checked (`failover_suffix/closure_adapter.rs:134`).
  - K's plan then names the wrong route.
  - B authorizes it anyway, because B never reads the route, so K reaches Prepared.
  - E5 compares K's planned route with its target, and stops before `finish`.
  - No lane selector kills it: K's fake sources check only the writer, and nothing else in the lanes drives the adapter.

*Not composed here:* lane I's `ProductionPorts` and `production::run`, which S5's D3 composes over S2's world (§3); and E6, a residual (§3.7).

### 3.4 Added in phase 2 part 1: K+V through lane I's custody (`tenant_provisioning/suffix_custody_kv_tests.rs`)

**Mount and selector.** The test is mounted as `mod kv_custody` under PC's test module (`tenant_provisioning/suffix_custody_tests.rs:686`), so it reuses PC's `World`. The selector is `server::tenant_provisioning::suffix_custody::tests::kv_custody`.

**Why under PC.**
- A `ClaimedInvocation` needs T's `TransferLanded`, which only `tenant_provisioning`'s private `transfer` makes, so the test can't live under V.
- From PC's tests, V's `fixture`, `run` and `committed` (`image_quarantine/production.rs:124`) are private, and `committed` can't be re-exported without widening it.
- So the test runs V's real S6 core, `assess`, over minimal views of PC's lifecycle, and seals into V's fenced ledger. It asserts `read_exact`, which `committed` maps one to one: the receipt's record is Committed, and `Changed` is Pending with a Changed reason.

**`kv_g1_custody_carries_each_k3_closed_digest_into_v_readback`** (`tenant_provisioning/suffix_custody_kv_tests.rs:159`)

*K side.* As in KV-G3, K's production backend closes on fresh fixtures:
- R1;
- R1b, R1's `reresolve`;
- R2, after a real route supersession.

R1b's digest is R1's, R2's differs, and all three are `NoReadersRequired`.

*The mapping, through lane I.* PC's custody, reached through the wired accessor `suffix_custody()` (`tenant_provisioning/suffix_custody_tests.rs:279-283`), builds each lifecycle with `expected_lifecycle`.
- Each `reader` is `NoReadersRequired` of that closure's exact Closed digest.
- R1b's lifecycle equals R1's.
- R1's and R2's lifecycles differ only in `reader`.

*V side*
1. V's fenced ledger, in the authority pair's store, takes PC's custody as its ownership, as `SuffixCustody` specifies. R1's lifecycle takes it over.
2. `assess` completes a round for R1's lifecycle and seals it into that ledger. The record's lifecycle is R1's.
3. `read_exact` returns that record for R1's lifecycle and for R1b's.
4. PC still owns R2's lifecycle, but `read_exact` refuses it with `Changed`. The ledger's resource owner omits `reader`, so only the lifecycle comparison at `image_quarantine/records.rs:154` refuses it.

*Kills* (§8.4)
- **Lane I's three wrong mappings.** KV-G1 kills each of them, and so do PC's own tests:
  - M-KV1-PREP: `suffix_custody.rs:216` maps the Prepared checkpoint;
  - M-KV1-PLAN: it maps the plan digest;
  - M-KV1-KIND: `suffix_custody.rs:181` maps `NoReadersRequired` to `Handoff`.
- **M-KV1-V154.** This is KV-V's edit, run again: KV-G1 fails at R2's readback, so its V half is load-bearing.

*Not composed here:* E5 and `production::run`. KV-G4 composes them (§3.5).

### 3.5 Added in phase 2 part 2: KV-G4, K+V under E5 over `production::run` (`tenant_provisioning/suffix_context_item9_kv_tests.rs`)

**Mount and selector.** The tests are mounted as `mod kv_g4` under `mod item9` (`tenant_provisioning/suffix_context_item9_tests.rs`), which S5 approved appending to D3's test module (`tenant_provisioning/suffix_context_tests.rs:755-757`). They reach D3's helpers and S2's world through `use super::super::*;`. The selector is `server::tenant_provisioning::suffix_context::tests::item9::kv_g4`.

**What is composed.** `production::run` over S2's started world, with every production port. K's port is K's replay: K's `ClosureAdapter` over K3's production ledger, with B's ABSENT authorization. V's port is V's `ClassificationAdapter` over E's sealed membership and PC's custody. E5 drives both.

**The oracle: K3 as stored.** `K3::stored` (`tenant_provisioning/suffix_context_item9_kv_tests.rs:24`) reads only the authority's coordination store, as raw bytes:
- K3's one ledger head, whose index names its checkpoints in order;
- the checkpoint objects. They must be exactly the indexed ones, each admitted, and each `sha_hex(bytes) == digest`: K3 content-addresses them. Each records its `phase`.

Prepared and Closed are the digests stored at those phases. No E5, K or V code computes an expected value. V's expected verdict is built from E's sealed membership, as stored, and V's producer-4 subject.

**`assert_classified_at`** (`tenant_provisioning/suffix_context_item9_kv_tests.rs:120`), for one attempt's events. Let `receipt(d)` be `ReceiptRef { locator: "reader-closure/<operation>", digest: d, revision: d }`.
1. K3's ledger is the transfer's, and its Prepared and Closed checkpoints differ (`tenant_provisioning/suffix_context_item9_kv_tests.rs:123`, `:125`).
2. ReaderPlanPrepared is `receipt(Prepared)` (`tenant_provisioning/suffix_context_item9_kv_tests.rs:153`), ReaderClosed is `receipt(Closed)` (`:158`), and the PendingClassification's checkpoint is `receipt(Closed)` (`:163`).
3. The journaled round is on E's sealed roster, as stored (`tenant_provisioning/suffix_context_item9_kv_tests.rs:174`).
4. The PendingClassification is exactly V's verdict (`tenant_provisioning/suffix_context_item9_kv_tests.rs:191`): that round, V's producer-4 Missing for each sealed member on its volume, the round's dependencies as its evidence, no unresolved action, at `receipt(Closed)`.

**`kv_g4_e5_records_vs_verdict_at_k3s_stored_closed_digest`** (`tenant_provisioning/suffix_context_item9_kv_tests.rs:210`). One qualified run is Pending, with `TO_CLASSIFICATION` (`:214`, `:220`). K3 stored Prepared, Drained and Closed, once each (`:222`). Then `assert_classified_at`.

**`kv_g4_a_takeover_records_vs_verdict_at_the_same_stored_closed_digest`** (`tenant_provisioning/suffix_context_item9_kv_tests.rs:236`), over D3's takeover.
- The second claim's run resumes K3's Closed closure under its own owner (`tenant_provisioning/suffix_context_item9_kv_tests.rs:250`) and writes no checkpoint (`:256`).
- Through E5's resumed-Closed arm (`failover_suffix/driver.rs:649-665`), its record names the same stored digests (`:260`), and the first attempt's still does (`:261`).

**Not written: a rerun test.** D3's `d3_a_rerun_resumes_without_new_effects` already pins an unchanged journal and unchanged K3 head bytes, which fix K3's index and so its Closed digest. A rerun can't show it re-verified up to V: a refusal and a re-verification both return "suffix evidence pending" and append nothing.

*Kills* (§9.2)
- **M-KV4-PEND.** E5 records V's verdict at K3's Prepared checkpoint (`failover_suffix/driver.rs:715`). Both tests kill it (`tenant_provisioning/suffix_context_item9_kv_tests.rs:163`). **No other lib test kills it:** D3, the driver lane and the whole library without part 2's tests all pass. At the final tree (§9.4) D3, with its L5 test, passes 12/0/0, and the whole library without part 2's tests passes 4407/0/17.
- **M-KV4-CLOSED** (`failover_suffix/driver.rs:669`: ReaderClosed at the Prepared checkpoint), **M-KV4-RPREP** (`:650`: the resumed arm's plan at the Closed digest; only the takeover test) and **M-KV4-REV** (`:241`: a receipt's revision is not its digest). The driver lane kills each too, M-KV4-REV only through BK-G3 (§3.3.1).
- **M-KV4-OBSERVED** (`failover_suffix/production.rs:392`: V's startup loses its first head) and **M-KV4-VEPOCH** (`:466`: V reads the successor's epoch as E's). D3 kills each too; the production lane kills neither.
- **M-KV4-VREADER survives KV-G4 and D3.** V's lifecycle names K3's Prepared checkpoint (`tenant_provisioning/suffix_custody.rs:216`). V's production `assess` is producer-4 Pending and writes nothing, so the K3 digest V's lifecycle binds can't be observed through `production::run`: the same reason I+E6 is a residual (§3.7). PC's lane and KV-G1 kill it: it is M-KV1-PREP (§3.4).

### 3.6 Added in phase 2 part 2: SA-R2, S+A through `ProductionPorts` (`tenant_provisioning/suffix_context_item9_sa_tests.rs`)

**Mount and selector.** The tests are mounted as `mod sa_r2` under `mod item9`, beside KV-G4 (§3.5), and reach D3's helpers and S2's world through `use super::super::*;`. The selector is `server::tenant_provisioning::suffix_context::tests::item9::sa_r2`.

**What is composed.** `production::run` builds S's `StartupAdapter` and A's `AdmissionAdapter` once per run, in `ProductionPorts::new` (`failover_suffix/production.rs:213-225`):
- S over the invocation's sets and archive target, the transfer target's store ID, the expected startup context, and E+1's attempt membership through `MembershipClaimHistory` at T's epoch (`failover_suffix/production.rs:213-219`);
- A over the same sets and archive target, T's record and the route's binding generation (`failover_suffix/production.rs:220-225`).

E5 journals what they observe: S's ClaimObserved, and A's FirstHeadObserved and AdmissionConfirmed. D3 drives them and pins the event names. The S and A lanes build their own adapters, so none of their tests goes through `ProductionPorts::new`. Lane I's item 8 tests do, but with no successor started they stop Pending at S (`tp/trusted_invocation_tests.rs:2816-2821`).

**The oracle: the successor's evidence as stored.** `stored` (`tenant_provisioning/suffix_context_item9_sa_tests.rs:34`) reads one object straight from the world's coordination store, through `ObjectStore::get`. E5's receipt of it is its name, the SHA-256 of its exact bytes and its ETag, and its JSON gives the fields. No expected value calls S's or A's code: the test uses only the naming helpers the world wrote with, `coordination_name`, `first_head_name`, D3's `admission` and `Membership`'s name helpers.

**`sa_r2_s_and_a_observe_the_successors_evidence_as_stored`** (`tenant_provisioning/suffix_context_item9_sa_tests.rs:113`). One qualified run over S2's started world. For its attempt:
1. ClaimObserved is exactly S's startup (`tenant_provisioning/suffix_context_item9_sa_tests.rs:127`; `startup_of`, `:51`): the claim receipt at `coordination_name(prefix, E+1, CLAIM_FILE)` as stored, the epoch, writer and nonce its JSON names, and no first head.
2. FirstHeadObserved is exactly that startup with the first head as stored (`tenant_provisioning/suffix_context_item9_sa_tests.rs:132`): the object at `first_head_name(prefix, E+1)`, which A's strict enrollment reads.
3. AdmissionConfirmed is exactly the admission record as stored (`tenant_provisioning/suffix_context_item9_sa_tests.rs:140`).
4. The boundary is T's, and the successor attempt's:
   - the epoch is T's (`tenant_provisioning/suffix_context_item9_sa_tests.rs:146`);
   - E+1's membership links one attempt (`tenant_provisioning/suffix_context_item9_sa_tests.rs:149`), whose member has T's epoch and the observed nonce (`:155`) and requested its claim (`:161`);
   - the stored authority record has T's epoch and the observed writer (`tenant_provisioning/suffix_context_item9_sa_tests.rs:166`). A membership member has no writer field, so the writer is the one the successor's claim installed;
   - the first head and the admission record each name that epoch, writer, nonce and claim digest (`tenant_provisioning/suffix_context_item9_sa_tests.rs:171-189`), and the admission record names the first head's digest (`:191`).

**`sa_r2_a_holds_a_claim_rewritten_after_s_to_ss_revision`** (`tenant_provisioning/suffix_context_item9_sa_tests.rs:207`). S and A share one expected boundary, never one cached read. A step on the control store (`before_nth`, `:216`) fires just before E5's third suffix-event Put, ClaimObserved, when S has read the claim and A hasn't. It rewrites the claim receipt with its own bytes: the same digest at a new ETag. Then:
1. ClaimObserved is the claim as S read it, before the rewrite (`tenant_provisioning/suffix_context_item9_sa_tests.rs:222`);
2. there is no FirstHeadObserved or AdmissionConfirmed (`tenant_provisioning/suffix_context_item9_sa_tests.rs:227`): A reads the claim again in its strict enrollment and holds it to S's revision (`writer_admission.rs:300`);
3. the claim kept its digest at a new revision (`tenant_provisioning/suffix_context_item9_sa_tests.rs:232`, `:236`);
4. the run's events are `TO_CLASSIFICATION`'s first three (`tenant_provisioning/suffix_context_item9_sa_tests.rs:240`), it is Pending (`:245`), nothing is published (`:246`), and custody holds (`:247`).

D3 perturbs only the admission record (A3, and the plan digest's re-read). A's lane checks the claim's ETag on hand-built bindings (`writer_admission_tests.rs:699`), not across a real S read and a real A read.

*Kills* (§9.3)
- **The nine construction mutants of `ProductionPorts::new`.** Each stops the run at S or at A, and SA-R2 kills it:
  - S's, both tests (`tenant_provisioning/suffix_context_item9_sa_tests.rs:127`, `:222`): M-SA2-SETS-X (`failover_suffix/production.rs:214`: S over sets on the archive's store), M-SA2-ARCHIVE (`:215`: another data container, refused at the claim binding), M-SA2-STOREID (`:216`), M-SA2-CTX (`:217`: another measurement profile, refused only against the registered member's context) and M-SA2-HISTEPOCH-M1 and -P1 (`:218`: E's membership, or E+2's);
  - A's, test 1 (`tenant_provisioning/suffix_context_item9_sa_tests.rs:132`): M-SA2-ATARGET (`failover_suffix/production.rs:222`: A's archive target with another container), M-SA2-RECORD (`:223`: T's record at another revision) and M-SA2-BINDGEN (`:224`). Test 2 passes under these, since A refuses the rewritten claim either way.

  D3 kills each too, 8 of its 11 tests at `ba1b8212`, or 9 of 12 with its L5 test at the final tree (§9.4), and none of the four lanes run (§9.3) kills one. Every argument is checked before S or A returns, so a wrong one is a refusal, never a different observation: SA-R2 adds the exact-content kill at the composition, not a first kill. `Sets` itself isn't mutated: `invocation.sets()` is the only one in scope.
- **M-SA2-A-CLAIMREV** (`writer_admission.rs:300` deleted: A no longer holds the claim to S's revision). Of item 9's and D3's tests, only test 2 kills it (`tenant_provisioning/suffix_context_item9_sa_tests.rs:227`). A's lane kills it too, at `the_adapter_observes_matching_changed_and_superseded_first_heads` (`writer_admission_tests.rs:699`), and at the final tree no other lib test does: the whole library without part 2's tests fails only that one, 4406/1/17 (§9.4).

### 3.7 Not written

- **SA-R1** (S over producer 1's central `MembershipClaimHistory`, composed with A under E5) can be written now, as a child of `admission_adapter_tests.rs`. It is not written: by the pair inventory's reading, its only mutant (`startup_adapter.rs:142`) is not pair-unique. That reading was not executed. SA-R2 (§3.6) runs S over that same history, at T's epoch, inside `production::run`.
- **KV-G2** is resolved by ruling 4 (§6): V's custody view keeps the comparison of `lifecycle.reader` with K3's readers, so `assess` gets no test of its own.
- **I+E6 is a residual.** It is the design's exact-history recovery: E6 sealing and releasing from the history E5 resolved. No production run reaches E6, so no production composition of the pair exists to test.
  - E5 reaches E6 only through `CompletionResolved`, after every round's `QuarantineCommitted`. V's production `assess` never commits: every member of a round is Pending, producer 4, "no exact root observation" (`image_quarantine/production.rs:299-313`). So every `production::run` ends at `PendingClassification`, with custody held. D3 pins exactly that end over S2's world (§3), and KV-G4 pins its checkpoint (§3.5).
  - A world with a root observation could reach E6 through `production::run`. It needs V's producer 4, or a test-only V seam, and production has neither. S2's world has no root observation.
  - E6's own recovery tests stay the pair's only evidence, on E6's side (design §4.7 cites `suffix_seal_tests.rs:486, 600, 720, 929, 1125, 1225, 1287`).
  - **Ruled a residual** (§6, ruling 8). S7a proposed it, and the coordinator accepted it on 2026-12-05: producer 4 is deferred until after S8 (decision 38). It is written when producer 4 lands.

## 4. Refusal inventory (design §7 step 5)

- **Scope:**
  - the `transfer-stage` verb;
  - the `work` verb on a transfer, with or without the staged suffix run's flags;
  - E5: the E1 claim and journal, and the driver;
  - the E6 seal;
  - the E7 lanes R, S, A, B, K, V and G;
  - since batch 61, lane I's production run (`fs/production.rs`; §4.3.12).

  The inventory has 229 rows.
- **Read, not run; not a gate.** The inventory was researched by a background agent of this session, reading source and docs at `8c38424b`, then checked by S7a. A background agent re-verified it at HA batch 56 (`df0061aa`), at batch 57 (`20a7b268`), and again at batch 59 (`85ac50c8`), which carries batch 58 (`b16c099f`). S7a re-ran that audit at this branch's phase-2 tree (§4.7.1 item 10). A background agent re-verified it again at `8dbbbf0d`, which carries batches 60 and 61 and S5's D3 as first merged (`ba1b8212`). S7a then moved it to this branch's phase-2 part-2 tree (`34f315c3`), which adds batches 62 to 64 and D3's last two commits (`84f555cf`), re-read the rows those commits pin, and re-ran the audit there. Then S7a moved it to the branch's merge of batch 67 (`fd132f97`), re-read the G rows that batch 67's D9 readers change, added G-11 to G-13, and re-ran the audit again; last, to its merge of batch 69 (`a444b359`), re-reading the rows that batches 68 and 69 change and re-running the audit (§4.7.1 item 11).
  - A pinning test is a test whose source asserts the code. It was found by reading, not by running.
  - Every gate in §4.5 is **NOT PASSED**.
- **S7a's checks** (at `20a7b268`, over its 210 rows).
  - **Mechanical.** 139 rows name a code literal or a raising function. For 138 of them, the literal, its helper or the function appears within 12 lines of a cited "Raised at" line at that commit. The helpers are `fence_stale()`, `ended()`, `not_owner()`, `missing(`, `state_invalid`, `indeterminate()`, `invalid(` and `unavailable()`.
    - The remaining row, WK-29, re-codes the connector's refusal (`unconnected`, `tp/trusted_invocation.rs:96-100`), so no literal stands at its raising line. Its pin asserts `invalid_input` (`tp/trusted_invocation_tests.rs:412`, `:422`), found by hand.
    - The other 71 rows are typed outcomes.
    - The same check at `21e9a23b`, over that commit's 192 rows, passed 119 of 120. Its exception, WK-02, the CLI preamble, passes now.
  - **By hand.** K-04, K-07, V-03 and V-06 match their cited lines exactly. So do the two Pending translations: E5's `outcome` (`failover_suffix/driver.rs:168-196`, with the Invalid arm batch 61 added at `:174-181`, E5-33) and K's `pending` (`failover_suffix/closure_adapter.rs:24-34`).
- **Re-verification at `85ac50c8`.** An inline Python audit read the whole document against `git show 85ac50c8:<path>`. It runs no code, so pins are still found by reading.
  - All 2049 file:line cites resolve, through the aliases and the bare-cite rule, to a file at `85ac50c8` and fall within it; 1963 of them are in §3's introduction and this section. The design's 5 cites are at its report commit, and weren't checked. Eight bare cites in §3 give their file in prose, not in a cite (`failover_suffix/admission_adapter_tests.rs` and `no_reader_sources_tests.rs`); neither file changed after the document's commit. No bare cite in §3's introduction or this section continues a file from another table cell.
  - 346 cites follow a `Name::name` label. Each of the 338 test cites among them lands on its `fn`. The other eight were read by hand: seven are call sites, such as the call of `transfer::work` at `tp/admin.rs:2066` and the calls in `run` (WK-47, WK-53), and `for_test`'s range starts at its doc comment.
  - 145 of the 216 rows name a code, helper or function in the Code column; 71 are typed outcomes. For 139, the code literal or a status helper appears within 12 lines of a cited "Raised at" line. The other six (WK-29, B-03, B-05, B-08, B-13 and B-14) name a function, or for WK-29 a re-coding helper, found by hand at its cited line. The six new rows, WK-49 to WK-54, pass on their literals.
- **Re-verification at this branch's batch-69 tree (`a444b359`).** The same audit read the whole document against `git show <tree>:<path>`: at `8dbbbf0d`, after every cite whose code changed was re-read and rewritten, then at the part-2 tree (`34f315c3`), then at `fd132f97`, then at `a444b359` (§4.7.1 item 11). It runs no code, so pins are still found by reading. The counts below are at `a444b359`. At `fd132f97` the audit checked 2507 cites, 2279 of them in §3's introduction and this section; 398 of 407 labels landed on their `fn`; and 146 of 152 code rows passed the 12-line check. At `34f315c3` it checked 2401 cites, 2173 of them in §3's introduction and this section; 381 of 390 labels landed on their `fn`; and 143 of 149 code rows passed.
  - All 2606 checked file:line cites resolve, through the aliases and the bare-cite rule, to a file at `a444b359` and fall within it; 2376 of them are in §3's introduction and this section. The design's 5 cites weren't checked, and the same eight bare cites in §3 give their file in prose. No bare cite continues a file from another table cell.
  - 415 cites follow a `Name::name` label. 406 of them land on their `fn`, the nine new ones in G-01, G-09 and G-10 among them (`TI2::`, `D9A::`). The other 9 were read by hand: the same seven call sites as at `85ac50c8`, `for_test`'s doc comment, and §3.6's range of S's and A's construction inside `ProductionPorts::new`.
  - 152 of the 229 rows name a code, helper or function in the Code column; 77 are typed outcomes. For 146, the code literal or a status helper appears within 12 lines of a cited "Raised at" line. The other six, WK-29, B-03, B-05, B-08, B-13 and B-14, were found by hand, as at `85ac50c8`. The rewritten G-09 passes on P2's `missing`.
- **Line numbers hold at this branch's batch-69 tree** (`a444b359`: batches 60 to 69, which carry S5's D3, P5, every owner's G reader and d9-accept's arm, and phase 2 parts 1 and 2).
  - Batch 51 changed `tp/no_reader_sources.rs` and its tests. Rows B-11 to B-14 cover its `C4Expected::StagedSuffix` and the consumption record it shares.
  - Batch 52 moved 28 `readiness` cites.
  - Batches 55 and 56 landed lane I's item 8 slices: `work`'s staged suffix run, G's `LiveBindings` view and the composition slice (`scope` §11-13). They changed `tp/admin.rs`, `tp/transfer.rs`, `tp/suffix_context.rs`, `tp/trusted_invocation.rs`, `tp/campaign_binding.rs`, `tp.rs`, `fs/journal.rs`, `fs/qualification.rs`, their tests, `scope` and `e7-g`. Rows WK-35 to WK-48, G-09 and G-10 were added.
  - Batch 57 landed `transfer-stage`'s review follow-up (`scope:886-926`), PA's successor route and PC's suffix custody (wired in by batch 58; 4.7.2), and S2's P2. In scope it changed `tp/transfer.rs`, `tp/suffix_context.rs`, `tp/campaign_binding.rs`'s tests, `tp.rs`'s module lines, `tests/admin_tools.test.cjs`, `scope`, `readiness` and `HA-ACA`. Rows TS-24 and TS-25 were added, TS-11 lost its non-transfer case, and TS-15, TS-19, TS-21 and TS-22 gained pins.
  - Batch 58 (`b16c099f`) landed S5's item 8 slices: CR-I8-2's flag mode, whose `--successor-route-file` is read first and checked before and after the staged claim (`scope` §14), and K's and V's views wired into the claimed invocation (PB and PC, `scope` §15), which deleted the `Unwired` scaffold and its two pins. It also landed S3's P4 readers, PE's d9-accept core and `drv_request` deltas, and two protocol constants, none of which production calls (4.7.2). In scope it changed `tp/admin.rs`, `tp/suffix_context.rs`, `tp/successor_route.rs`, `tp/transfer.rs`'s `not_landed`, `tp/trusted_invocation.rs`, `tp/absent_inputs.rs`, `tp/suffix_custody.rs`, `tp/drv_request.rs`, `fs/qualification.rs`, `ra/closure/production.rs`, `tp.rs`'s module lines, their tests, `scope`, `readiness` and `d9-values`. Rows WK-49 to WK-54 were added; K-10 and V-09 were rewritten for the wired views; WK-01, WK-12, WK-27, WK-34, WK-35, WK-47, WK-48, TS-15 and G-08 changed.
  - Batch 59 (`85ac50c8`) adds tests, docs and CI only. It moved cites in `readiness` and `tp/trusted_invocation.rs`, and PD's connect tests add a pin to WK-29 (`TIC::`).
  - Phase 2 part 1 (§2.1) inserts `#[cfg(test)]` lines into three product files. At `85ac50c8` line numbers, `ra/closure/production.rs` gains 22 after line 48 and 2 after 267, `tp.rs` 23 after 710 and 2 after 1199, and `tp/guard.rs` 23 after 118, 2 after 490 and 5 at its end. No row's code or pin changes, and no row is added.
  - Batches 60 and 61 and S5's D3 as first merged (`ba1b8212`; re-verified at `8dbbbf0d`). Batch 60 landed decision 41's W3 and B-D9 part 1, the D9 candidate assembler, in `deploy/` scripts, docs and CI; none passes a suffix flag (§4.7.1 item 11). Batch 61 landed S5's item 8 D1 and D2 (`scope` §16):
    - `Operations::suffix_context` resolves E5's identity context, and `startup_context` the successor's expected startup context;
    - `QualifiedSuffixRunner::run`, after the route's second check, resolves T's reservation and both contexts, then calls `production::run`;
    - `production::run` builds E5's ports, takes the guard's and the control state's suffix owner over, and runs E5's driver (§4.3.12);
    - both of item 0's `qualification_missing` scaffolds past G are deleted, `production::run`'s and `tp/suffix_context.rs`'s `unwired`;
    - E5's `outcome` logs an Invalid Pending at warn (E5-33).

    It also landed S2's offline suffix world (`tp/suffix_world.rs`, test-only), and D3 adds `production::run`'s end-to-end tests over it (`SCX::`). In scope they changed `tp/suffix_context.rs`, `tp/trusted_invocation.rs` (which drops its module-level `allow(dead_code)`), `fs/production.rs`, `fs/driver.rs`, `fs/route_adapter.rs`, `fs/qualification.rs`, `fs/startup_adapter.rs`, `fs.rs`'s module lines, their tests, `scope` and `readiness`. G-07 and G-08 were removed, and WK-48 was rewritten for the wired run. WK-55, E5-33 and lane I's I-01 to I-10 were added. WK-45, WK-47, E5-13, E5-14, E5-27, R-01, R-03, R-14, S-01, S-04, A-11, K-01, K-10, V-05, V-09 and G-02 changed.
  - Batches 62 to 64 and D3's last two commits (`84f555cf`).
    - Batch 62 (`b74ea6dd`) landed the CI child's ordinal guard and W1b at s2-c's 134 cases, S3's B-D9 cross-check and S2's J18 to J20, in `deploy/` scripts, D9's readers' tests, docs and CI. Batch 63 (`6c311456`) is this branch's phase 2 part 1, and batch 64 (`6c8ca85a`) a Dockerfile fix. None changes a cited product file; batch 62 moved `readiness` cites.
    - D3's L5 commit (`b74e4a95`) adds `SCX::d3_l5_only_a_definitive_refusal_is_visible_at_warn` and two imports to `tp/suffix_context_tests.rs`. Its record commit (`84f555cf`) changed `scope` and `e7-r`.
    - 120 cites moved from `8dbbbf0d` to the scaffold's first base on batch 64, each to identical text: `scope` 55, `tp/suffix_context_tests.rs` 39, `readiness` 23 and `e7-r` 3. None was flagged. E5-33 and I-07 gained the L5 test's pin; no row was added or removed.
  - Batch 65 (`0540140b`) landed D3 (`84f555cf`), S5's P5 skeleton (`c26efca9`) and S2's transfer fix (`7a84ffba`).
    - P5 moves G's `LiveBindings` readers into one file per owner, `tp/trusted_invocation_live_s2.rs`, `tp/trusted_invocation_live_s3.rs` and `tp/trusted_invocation_live_s7.rs`, each still refusing with `unauthentic` until its owner wires it. `artifact` becomes G's evidence reader `read_evidence` at G's 1 MiB, clamped at the raw job log's 64 MiB. P5 also adds G's call point (`at_publication`, `call_point`, `retained_capacity`, which only tests call) and the compiled W1b (`acceptor_policy`), and lets `drv_request`'s `artifact_form` take its caller's bound. Production still refuses at the same readers with the same messages.
    - S2's fix adds a test- and barrier-only `prepare_transfer_proven` for the S7 bootstrap's shared CAS (`authority.rs`, `writer_authority.rs`, `writer_authority/bootstrap.rs` and the barrier's control tests). Production's transfer CAS, and every cited line of those files, are unchanged.
    - 215 cites moved, each to identical text: `tp/trusted_invocation.rs` 65 and `tp/trusted_invocation_tests.rs` 150. 18 were flagged, all in `tp/trusted_invocation.rs`'s `new` and `LiveBindings` view, and rewritten by hand: G-09 and G-10 restate the delegated readers and `read_evidence`, G-10 gains P5's `TI::p5_g_reads_evidence_within_the_callers_bound`, and WK-34, WK-45, the D9 gate row, 4.3.11's introduction and 4.1's fact on G were re-cited. No row was added or removed.
  - Phase 2 part 2's tests (§3.5, §3.6) are new test files under `tp/`, mounted at the end of `tp/suffix_context_tests.rs`. They move no cite.
  - Batches 66 and 67, which this branch merged as `fd132f97`.
    - Batch 66 (`bb95ea7f`) landed S2's `4cc72116`: the S7 barrier's control answers a transfer CAS whose outcome is unresolved with `transfer_unresolved`, and fails the run (`src/server/writer_authority/barrier/control.rs` and its tests). This record cites neither file.
    - Batch 67 (`4d401639`) landed S5's P5 integration (`ce384643`; `scope` §17): lane I's `authorize`, under the compiled W1b and W1a with W5's controls; S3's `live_s3` (`c078fbf1`); and the pool's `live_s7` (`8e1190c1`). G's view now calls decision 41's readers in production code, every reader but S2's three, which still refuse with `unauthentic` (G-09). W5's `check_not_revoked` names its marker with P4's `revocation_marker`, and `drv_request::consume`'s two 503 messages now say "never reuse this n: a retry takes the step's next n". In scope it changed `tp/trusted_invocation.rs` and its tests, S3's and S7's owner files and their new tests, `tp/d9_readers/controls.rs`, `tp/drv_request.rs` and `scope`.
    - 236 cites moved, each to identical text: `tp/trusted_invocation_tests.rs` 154, `tp/trusted_invocation.rs` 80 and `tp/drv_request.rs` 2. 11 were flagged, all at the readers batch 67 wired: six in G-09, two in WK-45, and one each in 4.1's fact on G, 4.3.11's introduction and the D9 gate row. All were rewritten by hand:
      - G-09 now lists only S2's readers;
      - G-10 gains the wired readers' reads;
      - G-11 to G-13 were added, for `authorize`, S3's readers and S7's reader;
      - WK-45, 4.1's fact on G, 4.3.11's introduction, the D9 gate row and 4.7's notes on decision 41's readers say where a published acceptance's run now refuses: at S3's provenance check (G-12), or past it at `authorize`, under the compiled draft W1b (G-11).
  - Batches 68 and 69, which this branch merged as `a444b359`.
    - Batch 68 (`97ab0ecb`, `41aaadc2`, `ad5265a6`) landed S2's `live_s2` (`e5afb5f9`): G's `runtime`, `capacity_file` and `verify_capacity` over S2's P2 readers (G-09). With every G reader wired, lane I's `unauthentic` is deleted. It also landed an operator-runbook note (`64ca6a26`) and this branch's phase 2 part 2 (`a70870b9`).
    - Batch 69 (`23f58f40`) landed S5's d9-accept command-line arm (`f2448313`): the `tenant-deployment d9-accept` verb and its production connection (4.7.2). For it:
      - `connect`'s parsing and connecting moved into `connect_stores`, and `assemble`'s checks into `assemble_parsed`, whose product-half refusal names the binding's source (WK-34);
      - the admin directory's lock moved into `hold_admin_dir`, which the other verbs share (TS-01, TS-06, TS-07);
      - `c4_refused` became `pub(super)`, for d9-accept's seed-preflight C4;
      - G gained `acceptance_object`, d9-accept's read-back of its acceptance (G-01).

      S5's drift fixes drop the `dead_code` allowances of `fs/reservation_context.rs` and `fs/closure_adapter.rs`, of G's call point (`at_publication`, `call_point` and `retained_capacity`), and of the D9 readers `authorize.rs`, `policy.rs` and `s7.rs` (`scope:1915-1918`). The batch also re-pins a deploy harness test to `hold_admin_dir` (`c87a9731`).
    - 366 cites moved, each to identical text: `tp/trusted_invocation_tests.rs` 118, `tp/trusted_invocation.rs` 78, `fs/qualification.rs` 54, `tp/admin.rs` 39, `fs/closure_adapter.rs` 31, `d9-values` 15, `fs/reservation_context.rs` 9, `tp/d9_readers/authorize.rs` 7, `tp/suffix_context.rs` 4, `scope` 4, `tp/d9_readers/s7.rs` 4, `tests/admin_tools.test.cjs` 2 and `tp/d9_accept.rs` 1. 41 were flagged, on 24 lines, and rewritten by hand:
      - G-09 is now S2's readers over P2's, pinned by S2's tests (`TI2::`) and the item-8 table's S2 rows;
      - G-10 gains S2's reads, and G-01 gains `acceptance_object`, pinned by one of d9-accept's tests (`D9A::`);
      - WK-26, WK-28, WK-29, WK-34 and I-02 cite `connect_stores` and `assemble_parsed`;
      - TS-01, TS-06, TS-07 and WK-02 cite `hold_admin_dir`;
      - WK-42, 4.1's fact 1 and §4.3.8's note on B's outcomes cite `c4_refused`'s new lines;
      - 4.1's fact on G, its list of what production never reaches, 4.3.11's introduction and production path, §4.6's scan and 4.7's notes cover d9-accept's arm. It gives `publish_acceptance` a production caller, which under the compiled draft W1b refuses inside `check_candidate` (G-11).

      No row was added or removed.
  - Every cite was re-based with `git diff` line maps, from `21e9a23b` to `df0061aa`, then to `20a7b268`, then to `85ac50c8`, then to this branch's phase-2 tree, then to `8dbbbf0d`, then through the scaffold's first base on batch 64 to its phase-2 part-2 tree (`34f315c3`), then to its merge of batch 67 (`fd132f97`), then to its merge of batch 69 (`a444b359`). Each cite whose code changed was re-read and rewritten.
- **What S8 reaches today** (§4.1, facts 2 and 3). S8's driver binds no `transfer-stage` or `work` step yet (`driver-steps:33-35`; `readiness:983`). So this reads the documented path, whose `work` takes no suffix flags:
  - the first `work` lands T, then refuses 409 `qualification_missing` before any claim, with custody held;
  - any rerun of `work` refuses 409 `actuator_fence_unproven`;
  - `transfer-stage` reaches only its fault-driven or operator-error codes;
  - a `work` with the suffix flags, which no S8 step passes yet, runs no sweep, no prefix and no T, and claims nothing. It reads the successor route file first (WK-49), then refuses in CR-I8-1's order: the connect (WK-26 to WK-34), the held transfer, T landed and the route's check (WK-36 to WK-41, WK-50 to WK-52), B's C4 for the stage (WK-42, WK-43), the stage check (WK-44), then G (WK-45), which always refuses in production. Its only possible write is B's create-only consumption record (B-14). A rerun with the same stage adopts that record and refuses at G again.

### 4.1 Key facts at the base

1. **`work` has a staged-suffix branch. In production it refuses before any claim.**
   - `work --operation X --authority-target-file F` builds `Command::TransferWork` (`tp/admin.rs:2601-2613`). With the suffix flags it also carries a `StagedSuffix` (`:2604-2611`; `tp/suffix_context.rs:235-264`). The flags are listed in `SUFFIX` (`tp/admin.rs:1596-1605`) and parsed by `suffix_flags` (`:1651-1685`, at `:2506`).
   - The run arm (`tp/admin.rs:2354-2376`) decides the runner first (`:2360-2364`; ruling 5(c)):
     - **without the suffix flags**, it passes `&transfer::Unqualified` (`tp/admin.rs:2363`) to `work_with` (`:2365-2375`), then `work_transfer` (`:2029`), then `transfer::suffix` (`tp/transfer.rs:957-992`);
     - **with them**, `StagedSuffix::runner` (`tp/suffix_context.rs:300-317`) first reads and decodes the successor route file (`successor_route::read`, `:304`; CR-I8-2, `scope:1345-1348`), then qualifies the stage in CR-I8-1's order (`scope:256-264`, §13). It connects the invocation (`TrustedInvocation::connect`, `tp/trusted_invocation.rs:365-374`), whose one read of `--target-file` gives the `Control` that `work` would run over (`tp/trusted_invocation.rs:200-238`). Then come the held-transfer checks (`staged_transfer`, `tp/suffix_context.rs:411-467`), which end with T landed and the route's check (`:458-465`; `check_route`, `:493-544`), B's C4 for the stage (`verify_stage`, `:380-398`, refused through `c4_refused`, `:587-618`), the stage check (`stage_claim`, `:550-573`), and G's `read_acceptance` and `verify` (`:348-357`).
   - **In production G always refuses `qualification_missing`.** With no published acceptance it refuses at the read-back (`fs/qualification.rs:617`), and nothing in production publishes one. Since batch 69 the d9-accept verb calls `publish_acceptance` (`:532`) through `accept` (`tp/d9_accept.rs:130-131`; 4.7.2). But `publish_acceptance` runs `check_candidate` (`fs/qualification.rs:544`) before it creates its receipt or the acceptance (`:564`, `:577`), and under the compiled draft W1b that refuses at `authorize` (G-11). Otherwise `verify` first runs S3's provenance check, P4's `acceptance_provenance`, which lane I's view delegates to S3's reader (`fs/qualification.rs:728`; `tp/trusted_invocation.rs:1156-1164`; `tp/trusted_invocation_live_s3.rs:44-58`; G-12). Past it, `check_candidate`'s `authorize` (`fs/qualification.rs:997`) refuses every candidate while the compiled W1b is a draft (`tp/d9_readers/authorize.rs:19-21`; G-11), and S2's `runtime`, which `verify` calls next (`fs/qualification.rs:998`), is S2's reader over P2's (G-09).
     - So production never builds a `QualifiedSuffixRunner` (`tp/suffix_context.rs:358-365`), and `work_with` never runs on a staged run. Nothing is swept, claimed or written, except B's create-only consumption record (B-14), and no T is sent.
     - Only tests get past G, with CR-I8-3's `VerifiedSuffixQualification::for_test` (`fs/qualification.rs:475-481`, `#[cfg(test)]` only), which since batch 61 takes G's measurement. They drive `transfer::suffix` with a `QualifiedSuffixRunner`: the staged claim, then `run`'s `claimed_shared` (`tp/suffix_context.rs:196-202`) and the route's second check over a fresh read of the control state (`:204-211`). Since batch 61 `run` then resolves T's reservation, E5's identity context and the successor's expected startup context (`:216-223`; WK-55, WK-48), and calls `production::run`, at `:224-231` (§4.3.12), which takes the attempt's resources over and drives E5.
   - In `suffix`, `landed` (`tp/transfer.rs:968`) and `ends_at_t` (`:969`) run, then `runner.ready()` (`:972`). For `Unqualified`, `ready` refuses 409 `qualification_missing` (`tp/transfer.rs:746-748`, `:760-765`) **before** the claim (`:974-984`). The claim is `claim_staged_suffix` when the runner has a staged claim (`:975-982`; `SuffixRunner::staged`, `:714-716`), else `claim_suffix` (`:983`).
   - `resumable` returns `None` while the runner isn't ready (`tp/transfer.rs:811-818`). So every `work` without the suffix flags re-runs the prefix `transfer::work` (`tp/admin.rs:2066`). A staged runner that isn't ready refuses there instead (`tp/transfer.rs:814-816`); the qualified runner is always ready (`tp/suffix_context.rs:173-175`).
   - The suffix flags:
     - `work` accepts `--operation`, `--aca-job`, the two authority flags (`tp/admin.rs:2456`) and the eight suffix flags (`:2469-2474`). No other verb admits the suffix flags (`gateway_mode.rs:1283`).
     - The seven required ones, `--successor-route-file` among them (`scope:1343`), come together, need `--operation` and `--authority-target-file`, and take the attempt and fence in `transfer-stage`'s grammar (`tp/admin.rs:1660-1675`, `:2506-2511`; `scope:1021-1026`).
     - The staged run connects its control target with `--shared-key-file` alone (`tp/admin.rs:2512-2514`; `scope:1283`).
     - Neither `deploy/` nor `readiness` nor `protocol` passes them. The driver binds only its seed and binding steps: "Each transfer's transfer-stage, live C4 and work steps wait for item 8" (`driver-steps:33-35`; `readiness:983`).
   - Production never reaches these:
     - `QualifiedSuffixRunner::new` and its `run` (`tp/suffix_context.rs:151-167`, `:190-232`), and so neither `claim_staged_suffix` (`fs/journal.rs:235-248`) nor `claimed_shared` (`tp/trusted_invocation.rs:838-886`), nor `production::run` (`fs/production.rs:529-555`) and the ports it builds (§4.3.12);
     - `claimed` (`tp/trusted_invocation.rs:813-830`), which only tests call, and K's and V's views of the claimed invocation, `absent_plan_inputs(route)` and `suffix_custody(observed)` (`:1267-1285`), which batch 58 wired to PB's `absent_inputs` (`tp/absent_inputs.rs:18-26`) and PC's `held_custody` (`tp/suffix_custody.rs:30-39`). Since batch 61 `production::run`'s ports call the views (`fs/production.rs:232`, `:475`; `scope:1596`), so they run only past G;
     - G's `publish_acceptance` (`fs/qualification.rs:532`) past its `check_candidate` (`:544`). Since batch 69 its one caller outside tests, d9-accept's `accept` (`tp/d9_accept.rs:130-131`), has a production caller, the `tenant-deployment d9-accept` verb (4.7.2). But under the compiled draft W1b `check_candidate` refuses at `authorize` (G-11) before the receipt or the acceptance is created (`fs/qualification.rs:564`, `:577`);
     - the constructors of the route, handoff, startup, closure and classification adapters.
   - `TrustedInvocation::connect` has one production caller, `StagedSuffix::runner` (`tp/suffix_context.rs:305`).
   - Batch 61 deleted item 0's two `qualification_missing` scaffolds past G: `production::run`'s and `tp/suffix_context.rs`'s `unwired` (G-07 and G-08 at `85ac50c8`). The context (`Operations::suffix_context`, `tp/suffix_context.rs:67-84`) and the run are wired, so past G a staged run takes its resources over and drives E5 (§4.3.12). In production nothing gets past G.
2. **What production does after T** (`work` without the suffix flags). This is pinned by `TV::dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing` (`tv.rs:4063`).
   - The first `work` lands T, then refuses 409 `qualification_missing` (asserted at `tv.rs:4088`). It writes no suffix claim (`journal.suffix` is `None`, `:4070`).
   - Custody stays held: the guard is WriteEnabled, the slot is Reserved with `receipt: None`, and there is no terminal (helper `custody`, `tv.rs:3712-3723`).
   - The same attempt refuses the same way and writes nothing (`tv.rs:4095-4096`). A fresh attempt refuses 409 `actuator_fence_unproven` (`tv.rs:4097-4105`).
   - Every CLI `work` mints a fresh attempt (`tp/admin.rs:2597-2598`, which calls `tp/worker.rs:140-156`). So **any second S8 `work` run without the suffix flags gets `actuator_fence_unproven` today**.
   - The CLI appends "; T landed and is recorded, but the transfer did not end; operation …, attempt …, outcome transferred" to a refusal after T (`tp/admin.rs:2144-2154`).
   - A `work` with the suffix flags never reaches T. It refuses in the runner (fact 1; WK-26 to WK-45, WK-49 to WK-52) before `work_with` runs, so the CLI prints it bare, with no "T landed" decoration (`tp/admin.rs:2670-2671`). A rerun refuses the same way, never with `actuator_fence_unproven`.
   - Tests drive the staged order through `StagedSuffix::qualify`, with B as a seam: `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`) and `TI::item8_b_then_g_qualify_a_stage_before_any_claim` (`tp/trusted_invocation_tests.rs:1983`), and CR-I8-2's route checks the same way: `TI::cr_i8_2_a_staged_run_checks_its_successor_route_before_b` (`tp/trusted_invocation_tests.rs:2416`). No test drives `StagedSuffix::runner` itself. Offline, every staged CLI `work` refuses at the route file's read or, with a valid route, at the binding parse (`TV::cli_a_staged_work_decides_its_runner_first_from_its_own_files`, `tv.rs:2928`; `:3027`, `:3071-3074`, `:2994-2997`; `scope:1090`).
3. **The S8 bootstrap path, per the docs.**
   - S8 runs one transfer: the bootstrap, E=1 to E=2 (`readiness:714`). Every transfer that runs is on the driver and waits for S5 slice E (`readiness:718`).
   - The tenant is routed, not headless: seed-publish publishes the E=1 head (`PRD:3046`).
   - Closure takes the no-reader path. Its only source is decision 32(b)'s seeded-ABSENT proof (`readiness:267`).
   - The designed end state is "Pending with custody held (33(b))" (`readiness:271`, `:717`; `PRD:3475`, `:3482`).
   - The collector reads `transfer-stage`'s stage line (`readiness:401`).
   - S8 runs neither verb yet: its driver binds only the seed and binding steps (`driver-steps:33-35`, `:48-58`; `readiness:983`). Decision 41's design makes the post-checkpoint `work` two steps, both still unimplemented (`d9-values:19`, `:21`, `:36`): an unstaged `work --request <n>`, which runs steps 1-6 and T, and a staged `work --suffix-request <n>` (`scope:1285`).

### 4.2 Legend

**File aliases** (relative to the worktree):

| Alias | Path |
|---|---|
| `tp.rs` | `src/server/tenant_provisioning.rs` |
| `tp/` | `src/server/tenant_provisioning/` |
| `tv.rs` | `src/server/tenant_provisioning/admin/tests/transfer_verbs.rs` |
| `tc.rs` | `src/server/tenant_provisioning/admin/tests/transfer_composition.rs` |
| `fs.rs` | `src/server/failover_suffix.rs` |
| `fs/` | `src/server/failover_suffix/` |
| `fl.rs` | `src/server/failover_lifecycle.rs` |
| `fl_tests.rs` | `src/server/failover_lifecycle_tests.rs` |
| `cs.rs` | `src/server/control_state.rs` |
| `css.rs` | `src/server/control_state_suffix.rs` |
| `ra/` | `src/server/reader_apply/` |
| `iq.rs` | `src/server/image_quarantine.rs` |
| `iq/` | `src/server/image_quarantine/` |
| `server.rs` | `src/server.rs` |
| `authority.rs`, `writer_admission.rs`, `writer_admission_tests.rs`, `cloud_recovery.rs`, `gateway_mode.rs` | the same names under `src/server/` |
| `PRD` | `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md` |
| `readiness`, `protocol` | `dd009-s8-readiness.md`, `dd009-s8-protocol.md` in the PRD's directory |
| `scope`, `e7-b`, `e7-g`, `e7-k`, `e7-r`, `e7-s`, `e7-v` | `dd009-e7-scope.md` and `dd009-e7-{b,g,k,r,s,v}.md` in the PRD's directory |
| `d9-values`, `d9-v1`, `c4-evidence` | `dd009-d9-v1-values.md`, `dd009-d9-v1.md`, `dd009-s8-c4-evidence.md` in the PRD's directory |
| `driver-steps` | `deploy/azure-container-apps/ha/s8-driver-steps.ps1` |
| `HA-ACA` | `docs/HA-ACA.md` |
| `design` | the E7 design report adopted by decision 34 (report commit `81399d40`, `reports/d63743b70af54e6fb28b90532fc22137/ed5b4164893249a5ac585eac5cddc88c.md`) |

A bare cite (`:NNN`) continues the file of the nearest explicit cite before it on the same line.

**Test prefixes.** Each test is cited as `Prefix::name` (`file:fn-line`; assertion lines after the `;`).

| Prefix | Module path | File (and where it is mounted) |
|---|---|---|
| `TV::` | `server::tenant_provisioning::admin::tests::transfer_verbs::` | `tv.rs` |
| `TV::composition::` | `…::transfer_verbs::composition::` | `tc.rs` (mounted at `tv.rs:4571-4572`) |
| `AT::` | `server::tenant_provisioning::admin::tests::` | inline in `tp/admin.rs` |
| `TT::` | `server::tenant_provisioning::transfer::tests::` | inline in `tp/transfer.rs` |
| `TPT::` | `server::tenant_provisioning::tests::` | `tp/tests.rs` (`tp.rs:3126`) |
| `CB::` | `server::tenant_provisioning::campaign_binding::tests::` | inline in `tp/campaign_binding.rs` |
| `SJ::` | `server::tenant_provisioning::suffix_journal::tests::` | `fs/journal_tests.rs`. `fs/journal.rs` is mounted as `suffix_journal` at `tp.rs:2987-2988`. |
| `SJ::e1_review::` | `…::suffix_journal::tests::e1_review::` | `fs/e1_review_tests.rs` (`fs/journal_tests.rs:1251-1252`) |
| `SS::` | `server::tenant_provisioning::suffix_seal::tests::` | `tp/suffix_seal_tests.rs` (`tp/suffix_seal.rs:467-468`) |
| `TI::` | `server::tenant_provisioning::trusted_invocation::tests::` | `tp/trusted_invocation_tests.rs` (`tp/trusted_invocation.rs:1478-1479`) |
| `TIC::` | `server::tenant_provisioning::trusted_invocation::connect_tests::` | `tp/trusted_invocation_connect_tests.rs` (`tp/trusted_invocation.rs:1475-1476`) |
| `TI2::` | `server::tenant_provisioning::trusted_invocation::live_s2::tests::` | `tp/trusted_invocation_live_s2_tests.rs` (`tp/trusted_invocation_live_s2.rs:44-46`; S2's `live_s2` is mounted at `tp/trusted_invocation.rs:1098-1099`) |
| `D9A::` | `server::tenant_provisioning::d9_accept::tests::` | `tp/d9_accept_tests.rs` (`tp/d9_accept.rs:331-333`) |
| `TI3::` | `server::tenant_provisioning::trusted_invocation::live_s3::tests::` | `tp/trusted_invocation_live_s3_tests.rs` (`tp/trusted_invocation_live_s3.rs:104-105`; S3's `live_s3` is mounted at `tp/trusted_invocation.rs:1100-1101`) |
| `TI7::` | `server::tenant_provisioning::trusted_invocation::live_s7::tests::` | `tp/trusted_invocation_live_s7_tests.rs` (`tp/trusted_invocation_live_s7.rs:53-54`; the pool's `live_s7` is mounted at `tp/trusted_invocation.rs:1102-1103`) |
| `SR::` | `server::tenant_provisioning::successor_route::tests::` | `tp/successor_route_tests.rs` (`tp/successor_route.rs:174-175`) |
| `AI::` | `server::tenant_provisioning::absent_inputs::tests::` | `tp/absent_inputs_tests.rs` (`tp/absent_inputs.rs:135-136`) |
| `SCU::` | `server::tenant_provisioning::suffix_custody::tests::` | `tp/suffix_custody_tests.rs` (`tp/suffix_custody.rs:260-261`) |
| `SCX::` | `server::tenant_provisioning::suffix_context::tests::` | `tp/suffix_context_tests.rs` (`tp/suffix_context.rs:629-630`), D3's tests over S2's offline world (`tp/suffix_world.rs`, mounted at `tp/suffix_context.rs:624-625`) |
| `NRS::` | `server::tenant_provisioning::no_reader_sources::tests::` | `tp/no_reader_sources_tests.rs` (`tp/no_reader_sources.rs:1856-1857`) |
| `GD::` | `server::tenant_provisioning::guard::tests::` | inline in `tp/guard.rs` |
| `GS::` | `server::tenant_provisioning::guard::suffix::tests::` | inline in `tp/guard_suffix.rs` (mounted at `tp/guard.rs:541-542`) |
| `WT::` | `server::tenant_provisioning::worker::tests::` | inline in `tp/worker.rs` (`tp/worker.rs:545`) |
| `SUF::` | `server::failover::operations::phase_two::lifecycle::suffix::` | `fs.rs`. The mount chain is `failover.rs:1020-1021`, `failover_operations.rs:282-283`, `failover_phase_two.rs:1205-1206`, `fl.rs:1112-1113`. |
| `SUF::driver::tests::` | | `fs/driver_tests.rs` (`fs/driver.rs:909-910`) |
| `SUF::route_adapter::tests::` | | `fs/route_adapter_tests.rs` (`fs/route_adapter.rs:341-342`) |
| `SUF::startup_adapter::tests::` | | `fs/startup_adapter_tests.rs` (`fs/startup_adapter.rs:386-387`) |
| `SUF::production::tests::` | | `fs/production_tests.rs` (`fs/production.rs:558-559`) |
| `SUF::qualification::tests::` | | `fs/qualification_tests.rs` (`fs/qualification.rs:1166-1167`) |
| `SUF::admission_adapter_tests::` | | `fs/admission_adapter_tests.rs` (`fs.rs:31-32`) |
| `SUF::closure_adapter::tests::` | | inline in `fs/closure_adapter.rs` |
| `LT::` | `server::failover::operations::phase_two::tests::lifecycle_tests::` | `fl_tests.rs` (`failover_phase_two_tests.rs:24-25`; `failover_phase_two.rs:1214-1215`) |
| `CS::` | `server::control_state::tests::` | inline in `cs.rs` (`cs.rs:2648`) |
| `CSS::` | `server::control_state::suffix::tests::` | inline in `css.rs` (`css.rs:584`; mounted at `cs.rs:2642-2643`) |
| `WA::` | `server::writer_fence::admission_record::tests::` | `writer_admission_tests.rs`. `writer_admission.rs` is mounted at `writer_fence.rs:23-24`, and its tests at `writer_admission.rs:380-381`. |
| `NR::` | `server::reader_apply::no_readers::tests::` | `ra/no_readers_tests.rs` (`ra/no_readers.rs:668-669`) |
| `KP::` | `server::reader_apply::closure::production::tests::` | `ra/closure/production_tests.rs` (`ra/closure/production.rs:777-778`) |
| `IQP::` | `server::image_quarantine::production::tests::` | `iq/production_tests.rs` (`iq/production.rs:390-391`) |

**HTTP status column**

| Value | Meaning |
|---|---|
| a number | The `StatusCode` the `ApiError` carries. |
| `CLI` | A CLI string error `code: message`, with no `ApiError` and no status. |
| `—` | A typed internal outcome. It has no code of its own; the row says what it becomes. |

The CLI prints every `ApiError` as `code: message` (`tp/admin.rs:2671`). So for these two verbs the status is never shown to the operator. It matters to HTTP routes and to the dashboard.

Status helpers:

| Helper | Status and code |
|---|---|
| `invalid` (`tp.rs:158-164`) | 422 `operation_request_invalid` |
| `indeterminate` (`tp.rs:582-588`) | 503 `operation_indeterminate` |
| `unavailable` (`tp.rs:590-596`) | 503 `operation_store_unavailable` |
| `state_invalid` (`tp.rs:598-604`) | 503 `operation_state_invalid` |
| `conflict` (`tp.rs:606-608`) | 409 |
| `lifecycle_error` (`cs.rs:243-245`) | 409 |
| `unavailable` (`cs.rs:470-472`) | 503 |
| `refused` (`fs/route_adapter.rs:24-30`) | 409, as `PortError::Refused` |
| `internal` (`server.rs:2221-2231`) | 500 `internal_error` |
| `lifecycle_refusal` (`fl.rs:1072-1103`) | 503 for codes ending `_unavailable` or `_indeterminate`, otherwise 409 (`fl.rs:1097-1101`) |

**S8 column**

| Value | Meaning |
|---|---|
| **Yes (now)** | Reachable on today's production path of the S8 bootstrap, under the condition stated. No qualification is needed. |
| **No (now); Yes once qualified** | Behind `qualification_missing` today. It is on S8's designed path once D9 passes **and** the pieces still missing land (§4.7.3 item 10): G's authentic inputs, a published acceptance and S8's staged step. The run past G is wired since batch 61 (§4.3.12), but no production run gets past G, so this reads design intent, not code. |
| **No (now); Unknown once qualified** | Behind qualification today. The docs don't settle whether S8 would reach it later. |
| **No** | Not on S8's documented path, for the reason given. |
| **Unknown** | The reason is given. |

### 4.3 Inventory

#### 4.3.1 transfer-stage

Flow, in line order:
1. Parse the arguments (`tp/admin.rs:2427-2595`; the allowed flags are at `:2477-2479`). Since batch 69 a `d9-accept` verb branches off to its own parser before any of this (`:2437-2443`; 4.7.2).
2. Build `Command::TransferStage` (`tp/admin.rs:2588-2595`). This mints an attempt with `worker::attempt_id(None)` (`:2590-2591`) and connects the authority through the `connect` closure (`:2516-2518`), which calls `transfer::Authority::connect`.
3. Check and lock the admin directory (`tp/admin.rs:2643-2647`, through `hold_admin_dir`, `:2385-2420`), then connect the deployments (`:2653-2654`).
4. `run` (`tp/admin.rs:2216-2227`) calls `campaign_binding::transfer_stage_verb` (`tp/campaign_binding.rs:615-651`), which loads the operation (TS-09 to TS-12), calls `transfer::suffix_stage` (`tp/transfer.rs:892-942`) and prints the stage line. `suffix_stage` checks, in order: a transfer (TS-24) that hasn't ended (TS-25), both new in batch 57 (`scope:893-897`); the authority (TS-14); T landed (TS-15, TS-17, TS-20) and not headless (TS-16); the reservation (TS-18, TS-21); its claim's read (TS-19, TS-22); the reservation again (TS-18, TS-21); and the predecessor's fence (TS-10, TS-11, TS-13).

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| TS-01 | `invalid_arguments` | CLI | `tp/admin.rs:2429-2436`, `:2444-2452`, `:2495-2499`, `:2533-2537`, `:2593`, `:2643-2645` (`usage`), and `hold_admin_dir`'s missing directory (`:2390-2399`, mapped at `:2646-2647`); `gateway_mode.rs:1283`, `:1289`, `:1292`, `:1302` (argument parser) | transfer-stage | A flag is unknown (including `work`'s suffix flags), missing, repeated or malformed, or `--authority-target-file` or `--admin-dir` is missing | `CB::e7_the_cli_stage_verb_takes_the_operation_and_the_authority_target` (`tp/campaign_binding.rs:1878`; rows `:1894-1924`); `TV::cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer` (`tv.rs:2795`; `:2860-2872`, the suffix flags on other verbs) | Yes (now), on operator error only |
| TS-02 | `invalid_target` | CLI | `tp/transfer.rs:78-83`, `:87`, `:93-100` (`Authority::connect`); `cloud_recovery.rs:192-214` (`read_target`), `:257-261` (`connect_explicit`), reported through `tp/transfer.rs:91-92` | transfer-stage | The authority target file is unreadable, changed between its two reads, invalid, or names no store | `CB::e7_the_cli_stage_verb_takes_the_operation_and_the_authority_target` (`tp/campaign_binding.rs:1878`; row `:1923`); `TT::dd009_a_transfer_verb_connects_only_the_target_file_it_is_given` (`tp/transfer.rs:1163`); `TT::dd009_the_store_id_names_the_path_the_connection_reads` (`tp/transfer.rs:1259`); `TV::cli_transfer_verbs_take_the_targets_store_only_where_they_act_on_it` (`tv.rs:2690`; `:2782-2785`) | Yes (now), on a bad or changing target file |
| TS-03 | `invalid_shared_key` | CLI | `cloud_recovery.rs:227-239` (`shared_key`) and `:262-265` (`connect_explicit`), through `tp/transfer.rs:91-92` | transfer-stage | The `--authority-shared-key-file` key is unusable | none found | No: S8's targets are managed identity, and S8 passes no shared key file (`d9-values:30`). Its bound steps pass none (`driver-steps:41-44`, `:54-57`). |
| TS-04 | (connector codes) | CLI | `cloud_recovery.rs:266` (`cloud::azure::connect`), through `tp/transfer.rs:91-92` | transfer-stage | The Azure connection failed | not enumerated | Unknown: not enumerated (see "Method") |
| TS-05 | `internal_error` | 500 | `server.rs:2221-2231` (`internal`). Raised from `tp/worker.rs:149` (the attempt nonce; `tp/admin.rs:2590-2591` prints it as a CLI string) and from `tp/campaign_binding.rs:642-644` (the stdout write) | transfer-stage | OS randomness failed, or stdout couldn't be written | none found | Yes (now), on an OS fault only |
| TS-06 | `admin_dir_invalid` | CLI | `tp/admin.rs:2648-2650`: the lock (`hold_admin_dir`, `:2400-2411`, mapped at `:2646-2647`), the audit log (`:2651`) and the tenants file (`:2652`) | transfer-stage (shared CLI preamble) | The admin directory's lock, audit log or tenants file can't be opened | none found | Yes (now), on a local I/O fault |
| TS-07 | `admin_dir_busy` | CLI | `tp/admin.rs:2412-2418` (`hold_admin_dir`, mapped at `:2646-2647`) | transfer-stage (shared) | Another control-state command holds the admin-directory lock | `AT::cli_work_takes_an_optional_operation_under_the_admin_lock` (`tp/admin.rs:5641`; `:5674`); `AT::an_opened_runtime_holds_the_admin_directory_against_the_cli` (`tp/admin.rs:5738`). Both drive `work` over the same lock. | Yes (now), if two commands overlap on one admin directory |
| TS-08 | (control-connect codes) | CLI | `tp/admin.rs:2653-2654` (`Deployments::connect`, `:53-59`) | transfer-stage (shared) | The operations or control store connection failed | not enumerated | Unknown: not enumerated (see "Method") |
| TS-09 | `operation_not_found` | 404 | `tp/campaign_binding.rs:623-629` (`transfer_stage_verb`: the ID isn't 32 hex characters); `tp.rs:992-1001` (`load`, called at `tp/campaign_binding.rs:630`) | transfer-stage | `--operation` is malformed or unknown | `CB::e7_transfer_stage_refuses_another_authority_a_transfer_without_a_suffix_or_no_operation` (`tp/campaign_binding.rs:1655`; `:1683`, `:1694`) | Yes (now), on operator error |
| TS-10 | `operation_store_unavailable` | 503 | `tp.rs:590-596` (`unavailable`), through `get` (`tp.rs:814-821`): in `load` (`tp.rs:992-1023`, at `tp/campaign_binding.rs:630`), in the terminal read (`terminal`, `tp.rs:1497-1501`, at `tp/transfer.rs:902`) and in `suffix_predecessor` (`fs/journal.rs:206`, at `tp/transfer.rs:932`) | transfer-stage | The operations store can't be read | None through this verb. Through `work`: `TV::dd009_t_landed_but_unrecorded_keeps_the_slot_held` (`tv.rs:2047`; `:2057`); `TV::dd009_e5w_a_headless_transfer_of_an_unrouted_tenant_never_runs_a_suffix` (`tv.rs:4453`; `:4478`) | Yes (now), on a store fault |
| TS-11 | `operation_state_invalid` | 503 | `tp.rs:598-604` (`state_invalid`), at: `load` (`tp.rs:1002-1005`); the record parse (`:823-825`); `get` on TooLarge (`:818`); `read_terminal` (`tp.rs:1507-1510`, from `terminal`, at `tp/transfer.rs:902`); `read_journal_at` (`tp.rs:1122-1124`); `read_mark` (`:1150-1152`); the fence overflow (`tp/transfer.rs:931-935`) | transfer-stage | A stored record (the intent, its terminal record, the journal or the mark) is corrupt or too large, or the fence would overflow. Since batch 57 an operation that isn't a transfer is TS-24 instead. | `TPT::stored_intent_with_unknown_fields_is_refused_on_recovery` (`tp/tests.rs:498`); `TPT::journal_is_strict` (`tp/tests.rs:1722`). Both are generic, not through this verb. | Yes (now), on corruption |
| TS-12 | `operation_input_unavailable` | 503 | `tp.rs:1006-1020` (`load`) | transfer-stage | The operation's retained input is missing or corrupt | `TPT::missing_or_corrupt_retained_input_blocks_recovery` (`tp/tests.rs:262`) | Unknown: whether a Transfer intent retains input wasn't checked |
| TS-13 | `operation_journal_rolled_back` | 409 | `tp.rs:657-662` (`rolled_back`), through `current` (`tp.rs:667-675`), at `tp/transfer.rs:932` | transfer-stage | The journal is older than its fence high-water mark: it was restored or rolled back | `TPT::a_restored_journal_never_revives_a_superseded_fence` (`tp/tests.rs:1440`) | Yes (now), only after a store rollback or restore |
| TS-14 | `lifecycle_target_mismatch` | 409 | `tp/binding.rs:65-70`, through `Authority::names` (`tp/transfer.rs:124-130`), at `:905` | transfer-stage | The authority file names a different target from the transfer's | `CB::e7_transfer_stage_refuses_another_authority_a_transfer_without_a_suffix_or_no_operation` (`tp/campaign_binding.rs:1655`; `:1671`); `TV::dd009_a_transfer_names_exactly_the_authority_it_read` (`tv.rs:1311`); `TV::dd009_work_and_cancel_act_only_over_the_authority_the_transfer_names` (`tv.rs:1362`) | Yes (now), on operator error (the wrong target file) |
| TS-15 | `transfer_not_landed` | 409 | `tp/transfer.rs:844-849` (`not_landed`), at `:906`. Since batch 58 a staged `work` raises it through the same helper (WK-50). A Dispatched T returns `Stage::Dispatched` (`fl.rs:985-987`) and ends here too. | transfer-stage | T hasn't landed: it wasn't sent, or it was dispatched with no landed record | `CB::e7_transfer_stage_refuses_a_non_transfer_an_unlanded_transfer_and_an_ended_one` (`tp/campaign_binding.rs:1819`; row `:1868`, asserted at `:1861-1871`): a second transfer whose T never ran | Unknown: only if `transfer-stage` runs before T lands. The S8 docs cite the stage line (`readiness:401`) but not when it is taken. |
| TS-16 | `suffix_headless` | 409 | `tp/transfer.rs:907-912` | transfer-stage | The tenant had no route, so the transfer has no suffix | `CB::e7_transfer_stage_refuses_another_authority_a_transfer_without_a_suffix_or_no_operation` (`tp/campaign_binding.rs:1655`; `:1677`) | No: the S8 tenant is routed (seed-publish publishes the E=1 head, `PRD:3046`) |
| TS-17 | `transfer_indeterminate` | 503 | `fl.rs:1036-1043` (`refusal`), from `stage` (`fl.rs:964-992`: `:971`, `:973`, `:988-990`) | transfer-stage | A phase-two read's outcome is unknown, or its store is unavailable | `TV::dd009_e2_only_an_exact_landed_t_settles` (`tv.rs:3404`); `TV::dd009_a_replayed_cancel_reads_the_dispatch_before_requesting_cancellation` (`tv.rs:1814`) | Yes (now), on a store fault |
| TS-18 | `transfer_indeterminate` | 503 | `fs/reservation_context.rs:96-105`, from `:48-57`, at `tp/transfer.rs:921` and `:930` | transfer-stage | The phase-two reservation record or its claim can't be read | `SUF::production::tests::lane_i_an_unreadable_record_or_claim_is_indeterminate` (`fs/production_tests.rs:173`); `CB::e7_transfer_stage_resolves_the_reservation_again_after_reading_its_claim` (`tp/campaign_binding.rs:1705`; `:1724`, with the fault on the second resolution, `tp/transfer.rs:930`) | Yes (now), on a store fault |
| TS-19 | `transfer_indeterminate` | 503 | `tp/transfer.rs:858-864` (`stage_unreadable`), at `:925` | transfer-stage | The stage's evidence can't be read | `CB::e7_transfer_stage_tells_a_vanished_claim_from_an_unreadable_one` (`tp/campaign_binding.rs:1778`; row `:1793`, asserted at `:1804-1806`) | Yes (now), on a store fault |
| TS-20 | `transfer_refused` | 409 | `fl.rs:1061-1069` (`refused`), from `refusal` (`fl.rs:1044-1057`: the MissingProof, Binding, Ownership, Generation, Conflict and Invalid arms) and `phase_two_id` (`fl.rs:687`) | transfer-stage | The landed proof is missing, foreign, moved or invalid | `TV::dd009_e2_a_settlement_refuses_what_it_cannot_prove` (`tv.rs:3487`); `TV::dd009_e2_only_an_exact_landed_t_settles` (`tv.rs:3404`) | Yes (now), on tampering, a concurrent change or corruption |
| TS-21 | `transfer_refused` | 409 | `fs/reservation_context.rs:106-110`, from `resolve` (`:59-94`), at `tp/transfer.rs:921` and `:930` | transfer-stage | The reservation's receipt, target, seal or claim isn't T's | `SUF::production::tests::lane_i_refuses_another_receipt_or_target` (`fs/production_tests.rs:88`); `…::lane_i_refuses_a_record_t_did_not_seal` (`:106`); `…::lane_i_refuses_a_forged_seal` (`:146`); `…::lane_i_refuses_a_missing_corrupt_foreign_or_superseded_claim` (`:193`); `CB::e7_transfer_stage_refuses_a_reservation_superseded_before_its_read` (`tp/campaign_binding.rs:1751`; `:1764-1769`), a newer claim that only the second resolution (`tp/transfer.rs:930`) sees | Yes (now), on forgery or corruption |
| TS-22 | `transfer_refused` | 409 | `tp/transfer.rs:851-856` (`stage_changed`), at `:924` | transfer-stage | The stage's evidence changed between reads | `CB::e7_transfer_stage_tells_a_vanished_claim_from_an_unreadable_one` (`tp/campaign_binding.rs:1778`; row `:1799`, asserted at `:1804-1806`): a claim removed just before the read | Yes (now), on a concurrent change |
| TS-23 | `campaign_binding_unencodable` | 500 | `tp/campaign_binding.rs:405-411` (checks at `:386-389`, `:418-424`), reached from `transfer_stage` and `line` (`tp/campaign_binding.rs:632-641`) | transfer-stage | The stage line wouldn't be printable ASCII within its length bound | `CB::amendment2_a_line_is_printable_ascii_and_bounded` (`tp/campaign_binding.rs:848`); `CB::amendment3_the_transfer_stage_is_in_the_packets_grammar` (`tp/campaign_binding.rs:1495`) | Unknown: only for a claim too large for the line's bound (about 12 KiB, `scope:527`) |
| TS-24 | `not_a_transfer` | 422 | `tp/transfer.rs:867-873` (`not_a_transfer`), at `:899-901` (`suffix_stage`) | transfer-stage | `--operation` names an operation that isn't a transfer, so it has no suffix stage. Nothing is printed. Before batch 57 this was 503 `operation_state_invalid` (TS-11; `scope:891`, `:894`). | `CB::e7_transfer_stage_refuses_a_non_transfer_an_unlanded_transfer_and_an_ended_one` (`tp/campaign_binding.rs:1819`; row `:1865`, asserted at `:1861-1871`) | Yes (now), on operator error (an ID that isn't a transfer) |
| TS-25 | `operation_terminal` | 409 | `tp.rs:610-612` (`ended`), at `tp/transfer.rs:902-904` (`suffix_stage`), when `terminal` (`tp.rs:1497-1501`) finds a terminal record | transfer-stage | The transfer has ended, so it has no stage to print, even though its T landed and its reservation still resolves (`scope:895`). Nothing is printed. | `CB::e7_transfer_stage_refuses_a_non_transfer_an_unlanded_transfer_and_an_ended_one` (`tp/campaign_binding.rs:1819`; row `:1869`, asserted at `:1861-1871`) | No on the documented path: the bootstrap never ends (Pending with custody held, `readiness:271`) |

#### 4.3.2 work-staged (the `work` verb on a transfer)

`work --operation X --authority-target-file F` has two branches (fact 1). Both share the CLI preamble (WK-01 to WK-03), including the parse-time `Authority::connect` (WK-02).
- **Without the suffix flags**, the run arm passes `Unqualified` (`tp/admin.rs:2363`). Then come:
  - `work_with`'s malformed-ID check, the release sweep and the load (WK-04 to WK-10);
  - the prefix up to T (WK-11 to WK-22);
  - `qualification_missing` after T (WK-13);
  - WK-23.
- **With the suffix flags** (all seven of `--suffix-attempt`, `--suffix-fence`, `--campaign-binding-file`, `--evidence-target-file`, `--c4-foundation-file`, `--c4-live-file` and, since batch 58, CR-I8-2's `--successor-route-file`, plus an optional `--evidence-shared-key-file`; `tp/admin.rs:1596-1605`), the parse checks them (WK-35). The run arm then decides the runner first (`tp/admin.rs:2360`; ruling 5(c)). It reads the route file before any other file (`scope:1345`), then follows CR-I8-1's order (`scope:256-264`):
  1. the successor route file (`successor_route::read`; WK-49);
  2. `TrustedInvocation::connect` (WK-26 to WK-34);
  3. the held transfer (`staged_transfer`; WK-36 to WK-41), then T landed (WK-50, WK-51) and the route's check against it (WK-52; `scope:1356`), so a run that can't act consumes no C4 invocation;
  4. B's C4 for the stage (WK-42, WK-43; B-01 to B-04 and B-11 to B-14 give the reasons). Its create-only consumption record is the only pre-claim write;
  5. the stage check (WK-44);
  6. G (WK-45), which always refuses in production (fact 1).

  So in production `work_with` never runs on a staged run: WK-04 to WK-25, WK-46 to WK-48 and WK-53 to WK-55 aren't reached, nor is `production::run` (§4.3.12), no T is sent, and no audit event is written. A malformed `--operation` is refused after the route file's read and the connect, by the held transfer's load (WK-36; `scope:1091`).
- **Past G** (tests only, with CR-I8-3's `for_test`, `fs/qualification.rs:475-481`), the runner is a `QualifiedSuffixRunner`. `work_with` then runs over the control state and operation records of the connect's one read (`Control::deployments`, `tp/admin.rs:2361-2364`; `scope:1278-1281`). `transfer::suffix` takes the staged claim (WK-24, WK-25, WK-46; `tp/transfer.rs:975-982`), then `run` binds the invocation (WK-47) and checks the route again over the claimed T and a fresh read of the control state (WK-53, WK-54; `scope:1357`). Since batch 61 it then resolves T's reservation (WK-55), E5's identity context and the successor's expected startup context (WK-48; `scope:1591-1594`), and runs `production::run`, which takes the guard and the control state's suffix fence over and drives E5 (§4.3.12). Every refusal leaves custody held, and E5's Pending keeps it (§4.4). A staged runner that isn't ready refuses in `resumable`, before any prefix step or T (`tp/transfer.rs:814-816`); the qualified runner is always ready (`tp/suffix_context.rs:173-175`).

**S8.** The cells of WK-01 to WK-23 read S8's documented path (fact 3), whose `work` takes no suffix flags. S8 runs no staged `work` yet:
- no S8 script, `readiness` or `protocol` passes the suffix flags, and the driver binds no `transfer-stage` or `work` step (`driver-steps:33-35`; `readiness:983`);
- the designs differ on how S8 will pass the stage:
  - `c4-evidence:344` has the driver pass `work --suffix-attempt` and `--suffix-fence` from the stage ("still to come");
  - decision 41's W6 makes the staged run its own `suffix` step, `work --suffix-request <n>`, exclusive of those flags and, under its amendment 1, of `--successor-route-file` (`d9-values:21`, `:38-42`, `:257`; `scope:1285`). `src/server/` has no `--suffix-request`.

So WK-24 to WK-55 read **No (now)**, and the clause after it reads the design.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| WK-01 | `invalid_arguments` | CLI | `tp/admin.rs:2501-2505` (`--authority-target-file` without `--operation`), `:2521-2532` (`--aca-job`); the generic flag checks at `gateway_mode.rs:1283`, `:1289`, `:1292` and `:1302`. `work`'s allowed flags are at `tp/admin.rs:2469-2474`; they include the eight suffix flags (`SUFFIX`, `:1596-1605`), whose own checks are WK-35. | work-staged (CLI preamble) | A flag is unknown, has no value, is repeated or isn't UTF-8, `--aca-job` is malformed, or `--authority-target-file` is given without `--operation` | `TV::cli_transfer_verbs_take_the_targets_store_only_where_they_act_on_it` (`tv.rs:2690`; `:2728-2731`); `AT::cli_work_takes_an_optional_operation_under_the_admin_lock` (`tp/admin.rs:5641`; `:5643-5653`) | Yes (now), on operator error |
| WK-02 | `invalid_target`, `invalid_shared_key`, connector codes, `admin_dir_invalid`, `admin_dir_busy`, control-connect codes | CLI | The same sites as TS-02 to TS-04 and TS-06 to TS-08. The `connect` closure (`tp/admin.rs:2516-2518`) serves both verbs. `work` calls it at the parse (`:2612`), with or without the suffix flags, before the admin lock (`:2646-2647`; `hold_admin_dir`, `:2385-2420`). | work-staged (CLI preamble) | as in those rows | As in those rows. With the suffix flags, the authority target file is still read here first: `TV::cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer` (`tv.rs:2795`; `:2892-2899`). | as in those rows |
| WK-03 | `internal_error` | 500 | `server.rs:2221-2231`, from `tp/worker.rs:149` (the attempt nonce; `attempt_id(aca_job)` at `tp/admin.rs:2597-2598`) | work-staged (CLI preamble) | OS randomness failed | none found | Yes (now), on an OS fault only |
| WK-04 | `operation_not_found` | 404 | `tp/admin.rs:1833-1840` (the malformed-ID check, before the sweep); `load` at `:1877` (`tp.rs:992-1001`) | work-staged (no suffix flags: `work_with`) | `--operation` is malformed or names no operation. With the suffix flags, the held transfer's load refuses it instead (WK-36). | `AT::cli_work_takes_an_optional_operation_under_the_admin_lock` (`tp/admin.rs:5641`; `:5682`); `TV::cli_a_staged_work_decides_its_runner_first_from_its_own_files` (`tv.rs:2928`; `:2974`, without the flags) | Yes (now), on operator error |
| WK-05 | `control_state_missing` | 503 | `cs.rs:2065-2068` (`read`), in the release sweep (`tp/worker.rs:288`), which `work_with` runs before loading the operation (`tp/admin.rs:1841-1869`) | work-staged (no suffix flags: sweep) | No control state is published | `CS::poller_fails_closed_without_a_snapshot_and_after_s_ctl` (`cs.rs:3020`; `:3028`), which is generic | No on the documented path: the bootstrap transfer needs a published control state (`readiness:838`). Yes (now) only if one is missing. |
| WK-06 | `control_state_unavailable` | 503 | `cs.rs:2076-2081` (`read_published`), `:2094-2097` (`write`) | work-staged (no suffix flags: sweep) | The control store can't be read or written | `CS::poller_fails_closed_without_a_snapshot_and_after_s_ctl` (`cs.rs:3020`; `:3026`) | Yes (now), on a control-store fault |
| WK-07 | `control_state_invalid` | 503 | `cs.rs:792-794` (`invalid`), at `:2075` | work-staged (no suffix flags: sweep) | The control state doesn't parse | `CS::parse_refuses_unknown_schema_fields_and_invalid_content` (`cs.rs:2917`) | Yes (now), on corruption |
| WK-08 | (sweep pass-through: the read, load and release codes) | as raised | `tp/worker.rs:300-307` (the terminal read; message "cannot read terminal record…"); `:315-321` (`load`; message "cannot load operation…"); `:322-327` (`operation_state_invalid`: the record disagrees with its slot); `:328-342` (the release; message "…is unconfirmed") | work-staged (no suffix flags: sweep) | Releasing another sealed cancellation in the control state failed | `WT::a_partial_sweep_failure_reports_the_previously_recovered_operation` (`tp/worker.rs:1766`); `WT::an_unreadable_sealed_record_fails_the_sweep_closed` (`tp/worker.rs:1908`); `WT::an_unknown_release_write_is_resolved_by_readback_never_masked` (`tp/worker.rs:1706`) | Unknown: needs a Reserved slot with a sealed cancellation (`tp/worker.rs:290-313`). The S8 docs read don't describe one. |
| WK-09 | `transfer_cli_only` | 409 | `tp/transfer.rs:164-169` (`cli_only`), at `tp/admin.rs:1892` | work-staged (no suffix flags) | A transfer was worked without an authority target (plain `work --operation`, or over HTTP) | `TV::dd009_a_transfer_acts_only_from_the_command_line_over_its_store` (`tv.rs:2507`); `TV::dd009_an_https_cancel_of_a_transfer_changes_nothing_at_any_stage` (`tv.rs:2601`) | Yes (now), on operator error |
| WK-10 | `operation_request_invalid` | 422 | `tp/admin.rs:1953-1955` (`not_a_transfer`, through `invalid`, `tp.rs:158-164`), at `tp/admin.rs:1893`. `tp/admin.rs:1897` covers a missing `--operation`, which the CLI already refuses (`tp/admin.rs:2501-2505`). | work-staged (no suffix flags) | An authority target was given for an operation that isn't a transfer. With the suffix flags, the held transfer's check refuses it instead (WK-37). | `TV::dd009_a_transfer_acts_only_from_the_command_line_over_its_store` (`tv.rs:2507`; `:2590`) | Yes (now), on operator error |
| WK-11 | `operation_terminal` | 409 | `tp/transfer.rs:355-357` (`ended`, `tp.rs:610-612`) | work-staged (no suffix flags: prefix) | The transfer has already ended | `TV::dd009_a_headless_transfer_ends_at_t_and_frees_the_tenant` (`tv.rs:857`; `:943`); `TV::dd009_a_cancel_sealed_before_the_dispatch_persisted_leaves_t_unlandable` (`tv.rs:1940`; `:1972`) | No on the documented path: the bootstrap never ends (Pending with custody held, `readiness:271`) |
| WK-12 | `actuator_fence_unproven` | 409 | `tp.rs:643-648` (`fence_unproven`), in `claim` (`tp.rs:1266-1272`). It is carried through `fl.rs:201-203` and `:258-259` to `refusal` (`fl.rs:1030`) and `lifecycle_refusal` (`fl.rs:1085-1087`; status `:1097-1101`). | work-staged (no suffix flags: prefix) | Another `work` attempt claimed this transfer, and only it may continue | `TV::dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing` (`tv.rs:4063`; `:4098`, `:4104`); `TV::dd009_a_work_that_lost_the_claim_reports_unknown_while_the_claimant_may_send_t` (`tv.rs:1594`; `:1605`) | **Yes (now).** Every `work` after the first mints a new attempt (`tp/worker.rs:140-156`) and refuses here, unless it passes the suffix flags (then the runner refuses first, WK-26 to WK-45 or WK-49 to WK-52). |
| WK-13 | `qualification_missing` | 409 | `tp/transfer.rs:760-765` (`unqualified`, from `Unqualified::ready`, `:746-748`; `Unqualified` is passed at `tp/admin.rs:2363`), called at `runner.ready()` (`tp/transfer.rs:972`). `resumable` returns `None` (`tp/transfer.rs:811-818`). It leaves `work_transfer` at `tp/admin.rs:2085`, and the CLI decorates it (`tp/admin.rs:2144-2154`). | work-staged (no suffix flags: after T) | There is no qualified suffix runner: refuse after T and before any claim | `TV::dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing` (`tv.rs:4063`; `:4088`); `TV::dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` (`tv.rs:674`; `:817`); `TV::dd009_the_slot_binding_adapter_and_handoff_agree_on_one_transfer` (`tv.rs:1084`; `:1134`); `TV::dd009_e2_a_resumer_settles_a_landed_t_and_mints_it_from_the_sealed_bytes` (`tv.rs:3314`; `:3365`) | **Yes (now).** The first S8 `work` reaches it as soon as T lands. |
| WK-14 | `transfer_acknowledgement_mismatch` | 409 | `fl.rs:1031-1035` (`Error::Acknowledgement` or `Error::Stale`) | work-staged (no suffix flags: prefix) | The acknowledged loss report no longer matches the authority record, so T wasn't sent | `TV::dd009_a_report_the_authority_outran_is_never_acknowledged` (`tv.rs:1542`; `:1552`); `TV::dd009_work_acknowledges_with_the_requests_acknowledgement_only` (`tv.rs:1732`; `:1752`) | Yes (now), if the authority record changes after `transfer-report` |
| WK-15 | `transfer_indeterminate`, `transfer_refused` | 503, 409 | `fl.rs:1036-1069` (as in TS-17 and TS-20), reached from the prefix `transfer::work` (`tp/admin.rs:2066`) and from `landed` (`tp/transfer.rs:968`) | work-staged (no suffix flags: prefix) | as in TS-17 and TS-20 | as in TS-17 and TS-20 | Yes (now), on a fault, a race or tampering |
| WK-16 | `lifecycle_slot_unavailable` | 503 | `fl.rs:227-229`; message `:1074-1076`; status `:1097-1101` | work-staged (no suffix flags: prefix) | The tenant's lifecycle slot can't be read | `LT::dd009_lifecycle_owner_must_be_exact_before_any_effect` (`fl_tests.rs:282`; `:293`); `TV::dd009_the_slot_binding_adapter_and_handoff_agree_on_one_transfer` (`tv.rs:1084`; `:1095`) | Yes (now), on a control-store fault |
| WK-17 | `lifecycle_slot_not_held` | 409 | `fl.rs:230`; message `:1077` | work-staged (no suffix flags: prefix) | The operation doesn't hold the slot | `LT::dd009_every_managed_transition_rechecks_the_lifecycle_owner` (`fl_tests.rs:392`; `:398`); `TV::dd009_a_cancel_sealed_before_the_dispatch_persisted_leaves_t_unlandable` (`tv.rs:1940`; `:1955`) | Unknown: needs the slot released under the operation, which isn't on the documented path |
| WK-18 | `lifecycle_slot_foreign` | 409 | `fl.rs:231-233`; message `:1078` | work-staged (no suffix flags: prefix) | Another operation holds the slot | `LT::dd009_control_slots_report_the_holder_and_the_target_it_bound` (`fl_tests.rs:1120`; `:1166`); `TV::dd009_e2_a_settlement_refuses_what_it_cannot_prove` (`tv.rs:3487`; `:3525`) | Unknown: needs a second operation on the tenant, and S8 runs one transfer (`readiness:271`) |
| WK-19 | `lifecycle_target_mismatch` | 409 | `fl.rs:234-236`; message `:1079-1081` | work-staged (no suffix flags: prefix) | The reservation binds another target or generation | `TV::dd009_the_slot_binding_adapter_and_handoff_agree_on_one_transfer` (`tv.rs:1084`; `:1113`) | Unknown: tampering or a race only |
| WK-20 | `lifecycle_cancellation_requested` | 409 | `fl.rs:237-239`; message `:1082-1084` | work-staged (no suffix flags: prefix) | Cancellation was requested, so no new step runs | `LT::dd009_a_requested_cancellation_still_settles_a_landed_transfer` (`fl_tests.rs:793`; `:824`); `TV::dd009_a_cancellation_requested_after_a_headless_t_keeps_the_slot_held` (`tv.rs:976`; `:1012`) | Unknown: needs a `cancel` of the bootstrap, and none appears in the S8 rows read (`readiness:730-759`) |
| WK-21 | `lifecycle_transfer_write_enabled` | 409 | `tp/guard.rs:308-313`; message `fl.rs:1089-1091` | work-staged (no suffix flags: prefix) | Writes are already enabled on the target, so no transfer is admitted | `LT::dd009_writes_are_never_enabled_before_t_and_t_refuses_once_they_are` (`fl_tests.rs:2192`; `:2211`); `LT::dd009_e2_a_resumer_seals_a_landed_t_only_with_custody` (`fl_tests.rs:2273`; `:2332`) | Unknown: the prefix paths that reach it weren't traced (see "Method") |
| WK-22 | `actuator_fence_stale` | 409 | `tp.rs:650-655` (`fence_stale`), through `owned` (`tp.rs:685-687`) and `current` (`tp.rs:668-670`); message `fl.rs:1088` | work-staged (no suffix flags: prefix) | Another `work` attempt took the transfer over | `LT::dd009_every_managed_transition_rechecks_the_lifecycle_owner` (`fl_tests.rs:392`; `:423`); `LT::dd009_the_managed_step_four_rechecks_the_lifecycle_owner` (`fl_tests.rs:1797`; `:1818`) | Unknown: needs two concurrent `work` attempts |
| WK-23 | `operation_state_invalid` | 503 | `tp/admin.rs:2047` and `:2137` (the `(Ok(()), None)` arm); `tp/transfer.rs:968` | work-staged (no suffix flags) | An internal invariant broke (for example, success with no landed T) | none found | Unknown: an invariant only |

**work-staged, continued: the staged run (the suffix flags).** Production reaches WK-35, the connect (WK-26 to WK-34), the held transfer (WK-36 to WK-41), B (WK-42, WK-43), the stage check (WK-44) and G (WK-45). Only tests reach the staged claim (WK-24, WK-25, WK-46) and the run (WK-47, WK-48 and WK-53 to WK-55, then §4.3.12).

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| WK-24 | `actuator_fence_stale` | 409 | `fs/journal.rs:244-246` (`claim_staged_suffix`, `:235-248`). `transfer::suffix` takes it when its runner has a staged claim (`tp/transfer.rs:975-982`). | work-staged (staged claim pre-check) | The stage's fence isn't the predecessor's fence plus one: a stale stage, or one already claimed. Nothing is written. | `SJ::item8_a_staged_claim_takes_exactly_its_attempt_and_fence` (`fs/journal_tests.rs:379`; `:386`, `:405`, `:412`); `TV::dd009_e7_i8_a_staged_run_claims_exactly_its_stage` (`tv.rs:4360`; `:4372`, `:4393`), through `work` with a staged test runner; `TI::item8_a_qualified_run_claims_exactly_its_verified_stage` (`tp/trusted_invocation_tests.rs:2153`; `:2183-2187`, `:2214`), with a `QualifiedSuffixRunner` | No (now): G refuses first in production (WK-45), so only tests build a runner with a staged claim. Yes once qualified, for a stale or reused stage. |
| WK-25 | `actuator_fence_stale` | 409 | `fs/journal.rs:352-355`, in `claim_suffix_with` (`fs/journal.rs:253`), the body shared with `claim_suffix`, without adoption | work-staged (staged claim) | The journal already names this attempt, so a lost acknowledgement costs a new stage | `SJ::item8_a_staged_claim_never_adopts_a_lost_acknowledgement` (`fs/journal_tests.rs:423`; `:431`, `:448`) | No (now), as WK-24. Yes once qualified, on a retry of the same stage after a lost acknowledgement. |
| WK-26 | `invalid_target` | 400 | `tp/trusted_invocation.rs:84-88` (helper). Raised at `tp/trusted_invocation.rs:383-386` (an unreadable target file) and `:110-117` (`parse_target`, from `connect_stores`, `:168-170`, and `assemble`, `:439-442`). Also `tp/campaign_binding.rs:232-239` (`evidence_scope`, from `tp/trusted_invocation.rs:171` and `:522`), and, through `product_binding` (`tp/trusted_invocation.rs:493-507`), `tp/campaign_binding.rs:292-294`, `:249-253` (`operations_scope`) and `:199-201` (`scope_of`). | work-staged (suffix flags: `TrustedInvocation::connect`, from `tp/suffix_context.rs:305`) | A control, authority or evidence target file is unreadable or invalid; the evidence target names a coordination container; or the authority bytes or the operation records' prefix don't fit the targets | `TI::item8_connect_reads_every_file_before_connecting` (`tp/trusted_invocation_tests.rs:285`; `:322`, `:331`, `:340`, `:376`); `TI::item8_connect_refuses_what_is_not_the_live_binding` (`tp/trusted_invocation_tests.rs:820`; `:891`, `:896`, `:903`); through `work`: `TV::cli_a_staged_work_decides_its_runner_first_from_its_own_files` (`tv.rs:2928`; `:3007`, `:3027`) | No (now): S8 runs no staged `work` yet (see above). Then on a bad or changed target file. |
| WK-27 | `invocation_file_invalid` | 400 | `tp/trusted_invocation.rs:90-94` (helper), raised at `tp/trusted_invocation.rs:387-390` (unreadable) and `:444-451` (not a campaign binding or an artifact reference) | work-staged (suffix flags: `TrustedInvocation::connect`) | The campaign binding or a C4 reference file is unreadable, or isn't one. A bad successor route file refuses with the same code first (WK-49). | `TI::item8_connect_reads_every_file_before_connecting` (`tp/trusted_invocation_tests.rs:285`; `:349`, `:358`, `:367`, `:431`); `TI::item8_connect_refuses_what_is_not_the_live_binding` (`tp/trusted_invocation_tests.rs:820`; `:908`, `:913`, `:918`); through `work`: `TV::cli_a_staged_work_decides_its_runner_first_from_its_own_files` (`tv.rs:2928`; `:2994-2997`, `:3003`, `:3011`, `:3015`, `:3027`) | No (now), as WK-26. Then on a bad binding or C4 reference file. |
| WK-28 | `invalid_shared_key` | 502 | `tp/trusted_invocation.rs:172-180` (`connect_stores`): the control target's key (`--shared-key-file`), then the authority and evidence keys | work-staged (suffix flags: `TrustedInvocation::connect`) | A `--shared-key-file`, `--authority-shared-key-file` or `--evidence-shared-key-file` is unusable | `TI::item8_connect_reads_every_file_before_connecting` (`tp/trusted_invocation_tests.rs:285`; `:386`, the control key; `:392`, `:402`); through `work`: `TV::cli_a_staged_work_decides_its_runner_first_from_its_own_files` (`tv.rs:2928`; `:3021`, `:3027`) | No: S8's targets are managed identity, and its steps pass no shared key file (`d9-values:30`; `driver-steps:41-44`, `:54-57`; `scope:1283`) |
| WK-29 | (connector re-code, for example `invalid_input`) | 502 | `tp/trusted_invocation.rs:96-100` (`unconnected`), applied to `azure::connect` in the production connector (`tp/trusted_invocation.rs:368-373`). Since batch 69 `connect_stores` (`tp/trusted_invocation.rs:162-188`) connects the control target (`:181`), then the authority, its archive and the evidence target (`:182-186`). | work-staged (suffix flags: `TrustedInvocation::connect`) | The Azure connection failed, or a target needs a shared key file that wasn't given | `TI::item8_connect_reads_every_file_before_connecting` (`tp/trusted_invocation_tests.rs:285`; `:412`, `:422`: `invalid_input`, "needs a shared key file"); `TIC::item8_connect_evidence_never_uses_an_ambient_key` (`tp/trusted_invocation_connect_tests.rs:202`; `:252-254`: 502 `invalid_input`, "needs a shared key file"), for an emulator evidence target with no key file even with the ambient key variable set (`:218`), through the production `azure::connect` and `unconnected` (`:239-242`) | No (now), as WK-26. Then Unknown: the codes aren't enumerated. |
| WK-30 | `writer_authority_missing` | 503 | `authority.rs:171` (in the mapping at `authority.rs:166-206`), through `AuthorityStore::read` (`tp/trusted_invocation.rs:484-486`) | work-staged (suffix flags: `TrustedInvocation::connect`) | The authority record is missing | `TI::item8_connect_refuses_what_is_not_the_live_binding` (`tp/trusted_invocation_tests.rs:820`; `:928`) | No (now), as WK-26. Then Unknown. |
| WK-31 | `writer_authority_unavailable` | 503 | `authority.rs:191` (in `authority.rs:166-206`), through `tp/trusted_invocation.rs:484-486` | work-staged (suffix flags: `TrustedInvocation::connect`) | The authority record can't be read | none found | No (now), as WK-26. Then Yes, on an authority-store fault. |
| WK-32 | `writer_authority_invalid` | 502 | `authority.rs:201` (in `authority.rs:166-206`), through `tp/trusted_invocation.rs:484-486` | work-staged (suffix flags: `TrustedInvocation::connect`) | The authority record is invalid | none found | No (now), as WK-26. Then Unknown. |
| WK-33 | `profile_unsupported` | 409 | `tp/trusted_invocation.rs:487-492` | work-staged (suffix flags: `TrustedInvocation::connect`) | The authority isn't a disposable-v1 writer | `TI::item8_connect_refuses_what_is_not_the_live_binding` (`tp/trusted_invocation_tests.rs:820`; `:923`). The campaign-binding verb's own check (`tp/campaign_binding.rs:516`) is pinned by `CB::e7_the_verb_names_only_a_disposable_v1_authority` (`tp/campaign_binding.rs:1057`; `:1074`). | No: S8's only writer, w0, is disposable-v1 (`readiness:715`) |
| WK-34 | `invocation_binding_mismatch` | 409 | `tp/trusted_invocation.rs:76-82` (helper); `assemble_parsed` (`tp/trusted_invocation.rs:508-515`), which since batch 69 names the binding's source, here "the campaign binding file" (`:460`); `new` (`:563-637`). The held transfer's tenant check (WK-38), `claimed_shared` (WK-47) and CR-I8-2's route checks (WK-52, WK-53) raise it too. | work-staged (suffix flags: `TrustedInvocation::connect`) | The binding file's product half isn't the live one, or the invocation's pairs aren't the binding's | `TI::amendment3_every_pair_must_be_the_bindings` (`tp/trusted_invocation_tests.rs:982`; `:1105`) | No (now), as WK-26. Then Unknown: for example, a binding file from another run, or a changed target. |
| WK-35 | `invalid_arguments` | CLI | `suffix_flags` (`tp/admin.rs:1651-1685`, called at `:2506`) refuses: a required flag missing (`SUFFIX[..7]`, `:1660-1666`); a value that isn't UTF-8 (`:1668`, `:1674`, through `gateway_mode.rs:1302`); the attempt outside the packet's grammar (`tp/admin.rs:1669-1673`; `tp/campaign_binding.rs:352-357`); the fence not a canonical positive safe integer (`tp/admin.rs:1674-1675`; `tp/campaign_binding.rs:362-370`). `tp/admin.rs:2507-2511` refuses the flags without `--authority-target-file`. On any other verb they are unknown flags (`gateway_mode.rs:1283`). | work-staged (suffix flags: parse) | The suffix flags aren't all given (the seven required ones include `--successor-route-file`), aren't in `transfer-stage`'s grammar, or don't name the work of one transfer. The errors never echo a value (`scope:1026`). | `TV::cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer` (`tv.rs:2795`; the assertion `:2837` runs for each of the seven missing flags `:2841-2848` (the route flag's row is `:2826`), the key flag alone `:2849-2852`, no `--authority-target-file` `:2853-2859`, other verbs `:2860-2872`, and the attempt and fence grammar `:2873-2891`) | No (now): S8 passes no suffix flags. Unknown once S8 runs its staged step: `c4-evidence:344` passes `--suffix-attempt` and `--suffix-fence`, while decision 41's W6 passes `--suffix-request` instead (`d9-values:38-42`). |
| WK-36 | `operation_not_found` | 404 | `tp.rs:992-1001` (`load`), from `staged_transfer` (`tp/suffix_context.rs:418`) | work-staged (suffix flags: held transfer) | `--operation` names no operation. A malformed ID also gets here, after the connect, rather than before any store request as without the flags (`scope:1091`). Nothing is written, and B is never asked. | `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`; row `:1806`, asserted at `:1951-1956`; B never asked `:1957`; nothing written `:1958-1962`) | No (now), as WK-26. Then on operator error (a wrong `--operation`). |
| WK-37 | `not_a_transfer` | 422 | `tp/transfer.rs:867-873` (`not_a_transfer`), at `tp/suffix_context.rs:419-421` (`staged_transfer`). Since batch 57 `transfer-stage` raises it through the same helper (TS-24). | work-staged (suffix flags: held transfer) | The operation isn't a transfer, so it has no suffix to stage. Nothing is written. | `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`; row `:1824`, asserted at `:1951-1956`) | No (now), as WK-26. Then on operator error. |
| WK-38 | `invocation_binding_mismatch` | 409 | `tp/suffix_context.rs:422-428` (`staged_transfer`) | work-staged (suffix flags: held transfer) | The transfer isn't the campaign binding's tenant. Nothing is written. | `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`; row `:1783`, asserted at `:1951-1956`) | No (now), as WK-26. Then on operator error (a binding file for another tenant). |
| WK-39 | `operation_terminal` | 409 | `tp/suffix_context.rs:429-431` (a terminal record; `ended`, `tp.rs:610-612`). `slot_ended` (`tp/suffix_context.rs:578-583`) at `:433-435` (no slot), `:436-445` (not a Reserved Transfer) and `:446-451` (another operation, request digest or L). | work-staged (suffix flags: held transfer) | The transfer has ended, or its tenant's slot is no longer its reservation at its L (ruling (a)). Nothing is claimed or written. | `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`; rows `:1850`, `:1860`, `:1872`, `:1882`, `:1892`, `:1908`, asserted at `:1951-1956`) | No (now), as WK-26. Then No on the documented path: the bootstrap never ends (`readiness:271`), and S8 runs one transfer. |
| WK-40 | `operation_store_unavailable`, `operation_state_invalid`, `operation_input_unavailable`, `control_state_missing`, `control_state_unavailable`, `control_state_invalid` | 503 | `staged_transfer`'s reads: `ops.load` (`tp/suffix_context.rs:418`; `tp.rs:992-1023`, through `get`, `tp.rs:814-821`), `ops.terminal` (`tp/suffix_context.rs:429`; `tp.rs:1497-1501`) and `objects.read()` (`tp/suffix_context.rs:432`; as WK-05 to WK-07) | work-staged (suffix flags: held transfer) | A read of the held transfer, its terminal or the control state failed, or found corruption. Nothing is written. | none found through this path | No (now), as WK-26. Then Yes, on a store fault or corruption. |
| WK-41 | `operation_cancelled` | 409 | `tp/suffix_context.rs:452-457` (`staged_transfer`) | work-staged (suffix flags: held transfer) | Cancellation was requested, so a staged run claims nothing, and the attempt settling it keeps its grant (ruling (a)). Nothing is written. | `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`; row `:1925`, asserted at `:1951-1956`; the settler's grant holds, `:1964-1968`) | No (now), as WK-26. Then Unknown: needs a `cancel` of the bootstrap, and none appears in the S8 rows read (`readiness:730-759`). |
| WK-42 | `cloud_store_unavailable` | 503 | `c4_refused` (`tp/suffix_context.rs:587-618`; the arm `:589-596`), at `:346`, for B's Pending `Unreadable` from `verify_stage` (`tp/suffix_context.rs:380-398`; `verify_campaign_c4`, `tp/no_reader_sources.rs:1703-1810`) | work-staged (suffix flags: B's C4 for the stage) | B couldn't read the stage's C4 evidence or a source it checks (the Unreadable arms of B-02 to B-04, B-13 and B-14). Nothing was claimed. | `TI::item8_b_then_g_qualify_a_stage_before_any_claim` (`tp/trusted_invocation_tests.rs:1983`; row `:2028`, asserted at `:2047-2052`) | No (now), as WK-26. Then Yes, on an evidence- or operations-store fault. |
| WK-43 | `qualification_missing` | 409 | `c4_refused` (`tp/suffix_context.rs:597-611`), at `:346`, for B's other Pending, Refused or Unsupported outcome from `verify_campaign_c4` (`tp/no_reader_sources.rs:1703-1810`): the input check (`:1718-1730`), the evidence reads (`:1734-1735`), `verify_packets` (`:1736-1743`), the `StagedSuffix` arm (`:1745-1764`) and the consumption record (`:1802`) | work-staged (suffix flags: B's C4 for the stage) | B's C4 doesn't verify this stage: B-01 to B-04 and B-11 to B-14 give the reasons. The message names B's outcome and ends "nothing was claimed". | `TI::item8_b_then_g_qualify_a_stage_before_any_claim` (`tp/trusted_invocation_tests.rs:1983`; rows `:2010`, `:2019`, `:2034`, asserted at `:2047-2052`; B's real `verify_stage` refuses Pending Changed for unretained packets, `:2122-2129`) | No (now), as WK-26. Then Unknown: it depends on the live C4 evidence (production C4 is NOT PASSED, `scope:279`). A retry with another stage refuses here (B-14). |
| WK-44 | `qualification_missing` | 409 | `stage_claim` (`tp/suffix_context.rs:550-573`; the refusal `:555-561`, raised at `:562-564` and `:569-571`), at `:347` | work-staged (suffix flags: the stage check) | The stage B verified isn't suffix-live, or isn't this transfer's at the flags' attempt and fence (finding 1). Refused before G and before any claim. | `TI::item8_b_then_g_qualify_a_stage_before_any_claim` (`tp/trusted_invocation_tests.rs:1983`; `:2074-2084`) | No: with B's real `verify_stage`, B-11 refuses such a stage first (`tp/no_reader_sources.rs:1751-1761`), so this check guards only the seam. |
| WK-45 | `qualification_missing` | 409 | G, at `tp/suffix_context.rs:348-357`: `read_acceptance` (`fs/qualification.rs:608-651`), then `verify` (`fs/qualification.rs:701-746`), over lane I's `LiveBindings` view (`tp/trusted_invocation.rs:1125-1208`), whose readers batch 65's P5 skeleton delegates by owner and batch 67 wired, all but S2's (G-09 to G-13). In production it refuses at the read-back while no acceptance is published (`fs/qualification.rs:617`, G-01). Otherwise it refuses at S3's provenance check (`fs/qualification.rs:728`; `tp/trusted_invocation_live_s3.rs:44-58`, G-12), or past it at `authorize`, under the compiled draft W1b (`fs/qualification.rs:997`, G-11). | work-staged (suffix flags: G) | The stage has no accepted, authentic D9 qualification. Nothing was claimed; B's consumption record, if written, stays (`scope:253`). | `TI::item8_b_then_g_qualify_a_stage_before_any_claim` (`tp/trusted_invocation_tests.rs:1983`; `:2091-2096`, G's real read-back); `TI::item8_g_reads_its_acceptance_from_the_one_read_of_the_control_target` (`tp/trusted_invocation_tests.rs:719`; `:784-791`) | No (now), as WK-26. Once S8 runs its staged step: Yes, on every run, until G's live readers authenticate every input (`scope:1088-1089`, `:1200`) and D9 passes. |
| WK-46 | `operation_cancelled` | 409 | `fs/journal.rs:318-323` (`claimable`, `fs/journal.rs:316-325`, in `claim_suffix_with`), checked before the CAS (`:326`) and inside it (`:341`). Only a staged, non-adopting claim refuses (ruling (b)). | work-staged (staged claim) | Cancellation was requested after the held-transfer check, so the staged claim refuses before it raises the mark. Nothing is written, and the settler keeps its grant. | `SJ::item8_a_staged_claim_refuses_a_cancelled_transfer_and_keeps_its_settler` (`fs/journal_tests.rs:463`; `:478`, `:509`); `TI::item8_a_cancellation_after_qualification_claims_nothing` (`tp/trusted_invocation_tests.rs:2263`; `:2292`) | No (now), as WK-24. Then Unknown, as WK-41. |
| WK-47 | `invocation_binding_mismatch` | 409 | `claimed_shared` (`tp/trusted_invocation.rs:838-886`: `:849`, `:854`, `:858`, `:864`, `:873`; helper `invalid`, `:76-82`), from `QualifiedSuffixRunner::run` (`tp/suffix_context.rs:196-202`), after the staged claim. The route's second check raises it too (WK-53). | work-staged (`run`) | The held transfer, its T or the grant isn't the invocation's: another tenant, target, installation, scope or lineage. Custody stays held, and the journal names the stage. | `TI::item8_a_qualified_run_claims_exactly_its_verified_stage` (`tp/trusted_invocation_tests.rs:2153`; `:2239-2249`; the journal names the stage, `:2250-2254`); `TI::amendment3_claimed_refuses_a_transfer_that_is_not_the_bindings` (`tp/trusted_invocation_tests.rs:1137`; `:1220`), through `claimed` | No (now), as WK-24. Then Unknown: a changed target or binding. |
| WK-48 | `operation_state_invalid` | 409 | `context_mismatch` (`tp/suffix_context.rs:126-129`, through `conflict`, `tp.rs:606-608`), in `QualifiedSuffixRunner::run` (`tp/suffix_context.rs:190-232`): the held operation isn't a transfer (`:213-215`), before WK-55; after it, `suffix_context` (`:222`; `:67-84`) and `startup_context` (`:223`; `:99-124`) refuse a non-transfer (`:104-106`), a T that isn't this transfer's (`:107-115`), or a startup context that doesn't encode (`:75-77`). Since batch 61, which deleted `run`'s `unwired` refusal (G-08 at `85ac50c8`). | work-staged (`run`) | E5's identity context or the successor's expected startup context can't be resolved from the held transfer and its T: the operation isn't a transfer, or T isn't this transfer's (another operation or L, or another installation, scope or lineage; `scope:1519`). It refuses after the staged claim, with custody held: the journal names the stage, the mark is its fence, and the slot stays reserved. | `TI::item8_the_identity_context_is_ts_reservation_and_gs_measurement` (`tp/trusted_invocation_tests.rs:2713`; five edits of the transfer, `:2766-2789`, asserted at `:2797-2801`), over `suffix_context` directly; none found through `run` | No (now), as WK-24. Then Unknown: `claimed_shared` refuses a non-transfer and another operation's T first (WK-47), and `minted` gives T its transfer's L (`tp/transfer.rs:500-520`); whether T's record can name another installation, scope or lineage wasn't traced. |
| WK-49 | `invocation_file_invalid` | 400 | `successor_route::read` (`tp/successor_route.rs:35-51`): the file can't be read (`:43-49`); then `decode` (`:14-29`): over the 16 KiB bound (`:15-20`), or not exactly a route (`:22-28`). `StagedSuffix::runner` calls it first (`tp/suffix_context.rs:304`), before `connect` (`:305`). | work-staged (suffix flags: the successor route file) | `--successor-route-file` can't be read, is over 16 KiB, or isn't exactly a `control_state::Route`: not JSON, a duplicate key, or an unknown or missing field (`scope:1345-1348`). The error names the flag, never the contents. No other file is read, and nothing is written. | `TV::cli_a_staged_work_decides_its_runner_first_from_its_own_files` (`tv.rs:2928`; unreadable `:3017-3020`, asserted at `:3027`; over the bound, not a route, an extra field and a duplicate key `:3037-3056`, asserted at `:3071-3074`, ahead of a missing evidence target file; a route at the bound is read, `:3076-3087`); `SR::decode_refusals` (`tp/successor_route_tests.rs:75`; `:112-113`) | No (now): S8 passes no suffix flags. Then Unknown: decision 41's request mode reads the route from the request's `values.successor_route`, so no job bakes a route file (`scope:1341`, `:1413`; `d9-values:257`), and `decode` refuses that source the same way (`tp/successor_route.rs:11-14`). |
| WK-50 | `transfer_not_landed` | 409 | `tp/transfer.rs:844-849` (`not_landed`), at `tp/suffix_context.rs:458` (`staged_transfer`), after the slot and cancellation checks | work-staged (suffix flags: held transfer) | T hasn't landed and been sealed, so the route's check 1 has no landed epoch to compare (`scope:1356`). Nothing is written, and B is never asked. | `TI::item8_a_staged_run_checks_its_transfer_before_b` (`tp/trusted_invocation_tests.rs:1757`; row `:1785-1800`, asserted at `:1951-1956`; B never asked `:1957`; nothing written `:1958-1962`) | No (now), as WK-26. Then Unknown, as TS-15: the stage the flags name comes from `transfer-stage`, which refuses the same way before T lands. |
| WK-51 | `transfer_indeterminate`, `transfer_refused` | 503, 409 | `fl.rs:1036-1069` (as in TS-17 and TS-20), through `transfer::landed` (`tp/transfer.rs:527-532`), at `tp/suffix_context.rs:458` (`staged_transfer`) | work-staged (suffix flags: held transfer) | as in TS-17 and TS-20. Nothing is written, and B is never asked. | none found through this path | No (now), as WK-26. Then Yes, on a fault, a race or tampering, as WK-15. |
| WK-52 | `invocation_binding_mismatch` | 409 | `check_route` (`tp/suffix_context.rs:493-544`), at `:459-465` (`staged_transfer`, after T landed): its own check 3, published (`:515-520`) and expected_route (`:524-529`), then `successor_route::check` (`tp/successor_route.rs:92-171`: check 1 `:93-124`, check 2 `:126-155`, check 3 `:157-169`), each through `mismatch` (`:83-89`). `check_route`'s slot check (`slot_ended`, `tp/suffix_context.rs:511`) can't refuse here: the slot check before it (WK-39) read the same snapshot. | work-staged (suffix flags: the successor route) | The successor route isn't this transfer's (CR-I8-2): another tenant, kind, reader, read routing, authority mode, epoch, binding generation, lineage or audience (check 1); a writer that isn't an `https` host of the target's app (check 2); or, for a routed tenant, a predecessor that isn't the slot's anchored route or whose audience or lineage differs, or a route other than the one the transfer published (check 3). The message names the check, never a value. Nothing is written, and B is never asked. | `TI::cr_i8_2_a_staged_run_checks_its_successor_route_before_b` (`tp/trusted_invocation_tests.rs:2416`; 21 rows `:2418-2512`, asserted at `:2517` through `route_refused`, `:2391-2404`; nothing written and the settler's grant held, `:2374-2379`); `TI::cr_i8_2_a_routed_tenant_checks_its_anchored_predecessor` (`tp/trusted_invocation_tests.rs:2531`; rows `:2550-2579`, asserted at `:2590`); `TI::cr_i8_2_a_published_route_admits_only_itself` (`tp/trusted_invocation_tests.rs:2601`; `:2622-2626`). PA's own: `SR::malformed_expected_lineage` (`tp/successor_route_tests.rs:179`; `:191`), `SR::writer_refusals` (`:207`; `:242`, `:248`), `SR::predecessor_digest` (`:284`; `:291`), `SR::predecessor_audience` (`:295`; `:304`), `SR::predecessor_lineage` (`:308`; `:317`), `SR::first_failure_order` (`:321`; `:325`, `:334`) and the check-1 tests of the `mismatch!` macro (`:124-176`), each through `refused` (`:24-48`; the code, `:26-27`) | No (now), as WK-26. Then Unknown: the writer's domain and a bootstrap's audience are the operator's (CR-I8-2's addition 5, `scope:1413`), so a wrong or stale route file. |
| WK-53 | `invocation_binding_mismatch` | 409 | `check_route` (`tp/suffix_context.rs:493-544`) again, in `QualifiedSuffixRunner::run` (`:205-211`), after `claimed_shared` (`:196-202`), over the claimed T's epoch and a fresh read of the control state (`:204`); through `successor_route::mismatch` (`tp/successor_route.rs:83-89`) | work-staged (`run`) | As WK-52, now against the control state read after the claim: for example, another run of the transfer published a different route after this one was qualified (check 3, published). Custody stays held, and the journal names the stage (`scope:1357`). | `TI::cr_i8_2_a_claimed_run_checks_its_route_again` (`tp/trusted_invocation_tests.rs:2637`; `:2682`, `:2693`; custody held, `:2683`, `:2694`, through `held`, `:2663-2677`) | No (now), as WK-24. Then Unknown: a route published by a concurrent run of the same transfer. |
| WK-54 | `operation_terminal`, `control_state_missing`, `control_state_unavailable`, `control_state_invalid` | 409, 503 | `QualifiedSuffixRunner::run`'s fresh read of the control state (`tp/suffix_context.rs:204`; as WK-05 to WK-07), then `check_route`'s slot check (`slot_ended`, `:511`; helper `:578-583`), after `claimed_shared` | work-staged (`run`) | The control state can't be read or is invalid, or the tenant's slot is no longer Reserved. Custody stays held. | none found | No (now), as WK-24. Then Yes, on a control-store fault; Unknown otherwise. |
| WK-55 | `transfer_indeterminate`, `transfer_refused` | 503, 409 | `unresolved` (`fs/reservation_context.rs:96-112`: `:98-105`, `:106-110`), through `resolve_suffix_reservation` (`:48-57`; `resolve`, `:59-94`), at `tp/suffix_context.rs:216-221`, in `QualifiedSuffixRunner::run`, after the route's second check (WK-53, WK-54). Since batch 61. | work-staged (`run`) | The reservation T ran under can't be read now, or the sealed record and its retained claim don't name it, as in TS-18 and TS-21 (`scope:1592`). It refuses after the staged claim: custody stays held, and the journal names the stage. | none found through `run`. The resolver's own are TS-18's and TS-21's, and D3's tests resolve it as `run` does (`tp/suffix_context_tests.rs:51-56`). | No (now), as WK-24. Then Yes, as TS-18 and TS-21: on a store fault, forgery or corruption. |

#### 4.3.3 E5: the E1 claim and journal, and the driver

The acting claim (`claim_suffix`) and the journal live in `fs/journal.rs`, which is mounted as `tp::suffix_journal`. The driver is `fs/driver.rs`. The staged claim (`claim_staged_suffix`, `fs/journal.rs:235-248`; WK-24, WK-25, WK-46) shares the claim body (`claim_suffix_with`, `fs/journal.rs:253`), so E5's claim rows apply to it too. `transfer::suffix` takes it when its runner has a staged claim (`tp/transfer.rs:975-982`).

The driver's `outcome` (`fs/driver.rs:168-196`) translates port errors as follows:

| Port error | What the driver does |
|---|---|
| `PortError::Refused(e)` | Returns `e` as an error (`fs/driver.rs:170`). |
| `PortError::Pending(r)` with category Invalid | Since batch 61, logs it at warn, because waiting can't make it valid (`fs/driver.rs:174-181`; E5-33), and returns `Ok(SuffixResult::Pending)` with reason "suffix evidence pending". |
| `PortError::Pending(r)`, any other category | Logs it at debug (`fs/driver.rs:183`) and returns `Ok(SuffixResult::Pending)` with reason "suffix evidence pending". |
| `PortError::Unresolved` | Logs it at warn (`fs/driver.rs:187-191`) and returns `Ok(SuffixResult::Pending)` with reason "suffix effect unresolved". |

`work` reports a Pending result as success, in `transfer.suffix_pending` (`tp/admin.rs:2087`, `:2111-2113`, `:2131`). E5-33, added by batch 61, follows E5-14 because it is `outcome`'s arm too.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| E5-01 | `actuator_fence_stale` | 409 | `fs/journal.rs:363-368`; `:130-133` (at `:391`); `:392-395` | E5 (E1 claim) | Another resumer holds the suffix, or the expected fence or generation moved | `SJ::two_concurrent_resumers_have_one_acting_winner` (`fs/journal_tests.rs:300`; `:322`, `:325`); `SJ::suffix_claim_requires_exact_landed_transfer` (`:517`; `:564`); `SJ::review_f4_an_ambiguous_claim_retry_needs_the_exact_resulting_generation` (`:1095`; `:1105`); `SJ::expected_fence_is_compared_even_when_owner_and_generation_match` (`:770`; `:777`); `SJ::e1_review::review_ambiguous_retry_requires_exact_resulting_generation` (`fs/e1_review_tests.rs:294`) | No (now): the claim never runs in production. Without the suffix flags `Unqualified` refuses first (`tp/transfer.rs:972`, WK-13), and with them G does (WK-45). Yes once qualified, on concurrent `work` runs. |
| E5-02 | `actuator_not_owner` | 409 | `fs/journal.rs:282-302` (`not_owner`, `tp.rs:636-641`) | E5 (E1 claim) | Another attempt owns the operation | none found | No (now); Unknown once qualified |
| E5-03 | `suffix_headless` | 409 | `fs/journal.rs:303-308` | E5 (E1 claim) | The landed transfer has no route | none found | No: S8 is routed (`PRD:3046`) |
| E5-04 | `operation_request_invalid` | 422 | `fs/journal.rs:91`, `:113-115`, `:203-205`, `:262-264`, `:439`, `:489`, `:523-525` (through `invalid`, `tp.rs:158-164`) | E5 (E1) | A claim, event or context input is malformed | `SUF::driver::tests::identity_rejects_a_foreign_landed_transfer_and_invalid_context` (`fs/driver_tests.rs:1497`; asserts `is_err` only) | No (now); Unknown once qualified (an invariant) |
| E5-05 | `operation_state_invalid` | 503 | `fs/journal.rs:137-143`, `:265-281`, `:335-339`, `:345-349`, `:534-578` (through `state_invalid`) | E5 (E1) | The journal or suffix record is inconsistent | none found | No (now); Unknown once qualified (corruption only) |
| E5-06 | `operation_terminal` | 409 | `fs/journal.rs:134-136`, `:342-344` (through `ended`) | E5 (E1) | The operation or its suffix is already closed | `SJ::closed_suffix_refuses_further_events_and_claims` (`fs/journal_tests.rs:742`; `is_err` only) | No: the S8 suffix never closes (it stays Pending, `readiness:271`) |
| E5-07 | `suffix_capacity` | 409 | `fs/journal.rs:186-196` (the byte-bound check; called at `:375`, `:507`, `:630`) | E5 (E1) | The encoded suffix exceeds its byte bound | none found | No (now); Unknown once qualified |
| E5-08 | `suffix_capacity` | 409 | `fs/journal.rs:469-474` (`MAX_EVENTS` = 256, `fs/contract.rs:10`) | E5 (E1) | The suffix already holds 256 events | `SJ::review_f2_a_suffix_holds_at_most_256_events` (`fs/journal_tests.rs:1016`; `:1042`); `SJ::pending_invalid_and_capacity_refusals_do_not_write_payloads` (`:783`; `:846`) | No (now); Unknown once qualified (needs 256 events) |
| E5-09 | `operation_indeterminate` | 503 | `tp.rs:582-588` (`indeterminate`; the code is the constant at `:573`). Raised at `tp.rs:834-837` (`create`, called from `fs/journal.rs:496`), `tp.rs:1184` (`raise_mark`) and `:1228` (`update_journal_at`), and at `fs/journal.rs:497-499`, `:511-513`, `:633-644` | E5 (E1) | A journal write's outcome is unknown | `SJ::review_f6_close_refuses_a_readback_without_its_exact_completion_digest` (`fs/journal_tests.rs:1210`; `:1246`) | No (now); Yes once qualified, on a store fault |
| E5-10 | `operation_journal_conflict` | 409 | `tp.rs:1232-1235` (`update_journal_at`) | E5 (E1) | The journal compare-and-swap lost | none found | No (now); Yes once qualified, on a race |
| E5-11 | `operation_state_invalid` | 409 | `fs/driver.rs:225-235` (`hash`, as `PortError::Refused`; called at `:151-154`, `:250`, `:392`, `:474`, `:499`) | E5 (driver) | Suffix evidence failed to encode. The status is 409 here, unlike `state_invalid`'s 503. | none found | No (now); Unknown once qualified (an encoding fault) |
| E5-12 | (any port refusal) | the port's | `fs/driver.rs:168-170` (`outcome`); the acting check (`:279-286`); `suffix_holds` (`fs/journal.rs:399-403`). It propagates through `tp/transfer.rs:985` and is decorated at `tp/admin.rs:2144-2154`. | E5 (driver) | A port's definite refusal ends the run with the port's own code | `SUF::driver::tests::unresolved_and_refused_stop_without_later_effect_or_blind_retry` (`fs/driver_tests.rs:1042`; `:1053`). It uses the test-only code `operation_fence_stale` from the helper `step` (`:205-212`). | No (now); Yes once qualified (for example S-01, A-01 and the R rows) |
| E5-13 | `PortError::Pending`, reported as `suffix_pending: "suffix evidence pending"` | — (success) | `fs/driver.rs:182-185`, `:195`; `SuffixRun::Pending` is reported at `tp/admin.rs:2087`, `:2111-2113`, `:2131` | E5 (driver) | The evidence can't decide yet; the landed checkpoint and custody stay. An Invalid Pending takes E5-33's arm instead, with the same result. | `SUF::driver::tests::pending_port_keeps_the_landed_checkpoint_without_completing` (`fs/driver_tests.rs:819`); `…::pending_at_each_boundary_stops_then_restart_adopts_effects` (`:986`); `…::replay_refuses_every_supersession_but_its_own_single_step` (`:1294`; `:1343`); `TV::composition::dd009_compose_a_pending_classification_keeps_custody_until_it_commits` (`tc.rs:854`; `:865`); `TV::dd009_e5w_the_driver_keeps_a_pending_suffix_durable` (`tv.rs:4510`; `:4520`, `:4547`). Through `production::run` since batch 61: `TI::item8_a_qualified_run_claims_exactly_its_verified_stage` (`tp/trusted_invocation_tests.rs:2153`; `:2194-2198`), through `work`; `SCX::d3_a_qualified_run_drives_e5_from_t_to_classification` (`tp/suffix_context_tests.rs:284`; `:295`, custody `:296`) | No (now). **Yes once qualified: this is S8's designed end state** (`readiness:271`, `:717`; `PRD:3475`, `:3482`). |
| E5-14 | `PortError::Unresolved`, reported as `suffix_pending: "suffix effect unresolved"` | — (success) | `fs/driver.rs:186-193`, `:195`. Sources: `fs/journal.rs:376-402`, `:622-629`; `fs/route_adapter.rs:238-247` | E5 (driver) | An effect's outcome is unknown, and only the same owner's retry settles it | `SUF::driver::tests::unapplied_append_stops_before_the_next_step_then_restart_records_once` (`fs/driver_tests.rs:1381`; `:1389`); `…::an_unapplied_supersession_append_is_adopted_by_the_same_owner_retry` (`:1222`; `:1234`); `…::an_unapplied_adoption_stops_unresolved_then_the_next_retry_adopts` (`:1267`; `:1278`); through `production::run`, R's unapplied publication: `SCX::d3_an_unknown_publication_is_read_back_or_left_unresolved` (`tp/suffix_context_tests.rs:530`; `:541-546`) | No (now); Yes once qualified, on a lost write response |
| E5-33 | `PortError::Pending` Invalid, reported as `suffix_pending: "suffix evidence pending"` | — (success) | `fs/driver.rs:174-181` (logged at warn, `:175-179`), `:195`. Batch 61 added the arm (S3's review L5). | E5 (driver) | A Pending whose category is Invalid is definitive: waiting can't make it valid. It is visible at warn, and custody is kept as for E5-13. Every Pending Invalid row takes this arm, for example E5-31, E5-32, S-02, A-03, B-01, K-02 and lane I's I-06, I-07 and I-09. | `SCX::d3_l5_only_a_definitive_refusal_is_visible_at_warn` (`tp/suffix_context_tests.rs:701`; through `production::run`, under `test_globals::logged`: B's definitive refusal is one warn line with `(Invalid)`, `:726-731`, and a wait logs nothing at warn and `(Unreadable)` at debug, `:740-750`). `TI::item8_b_refusals_are_pending_in_their_own_category` (`tp/trusted_invocation_tests.rs:3041`) and `SUF::production::tests::item8_enrollment_refusals_are_pending_in_their_own_category` (`fs/production_tests.rs:239`) pin only the category. | No (now): the driver never runs in production (WK-13, WK-45). Then Unknown: S8's designed Pending is V's producer-4 Missing (E5-27, V-05), which logs at debug. |

**E5, continued: the driver's own Pending reasons.** Each is a `PortError::Pending` the driver raises itself (`pending`/`changed`, `fs/driver.rs:198-207`), and each ends as E5-13, or as E5-33 if it is Invalid (E5-31, E5-32). The category and subject are only logged: at warn for an Invalid one (`fs/driver.rs:174-181`), otherwise at debug (`:183`). `work` reports only "suffix evidence pending", and no test asserts the subject strings, so the tests listed pin the behaviour.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| E5-15 | Changed: "startup evidence is not at T's epoch" | — (Pending) | `fs/driver.rs:217-223` (`at_t`; called at `:559`, `:568`) | E5 (driver) | The startup claim or first head isn't at T's epoch | `TV::composition::dd009_compose_a_startup_claim_not_at_ts_epoch_is_never_acted_on` (`tc.rs:1010`); `TV::composition::dd009_compose_a_first_head_not_at_ts_epoch_is_never_acted_on` (`tc.rs:1030`) (behaviour) | No (now); Unknown once qualified |
| E5-16 | Changed: "operation cancelled" | — (Pending) | `fs/driver.rs:279-282`, `:687-695` | E5 (driver) | The acting step saw a cancellation | `SUF::driver::tests::cancelled_grant_only_settles_and_keeps_custody` (`fs/driver_tests.rs:1455`); `…::cancellation_after_publication_never_commits_classification_or_completion` (`:1676`) (behaviour) | No (now); Unknown once qualified (needs a cancel) |
| E5-17 | Changed: "fresh suffix evidence differs from its event" | — (Pending) | `fs/driver.rs:322-332`, `:353-362` | E5 (driver) | Evidence read again differs from the recorded event | `SUF::driver::tests::restart_rejects_changed_prepared_or_route_evidence_from_closed_k3` (`fs/driver_tests.rs:1629`); `…::completion_rereads_every_dependency_instead_of_trusting_events` (`:1402`) (behaviour) | No (now); Yes once qualified, on a concurrent change |
| E5-18 | Changed: "completion is followed by non-seal evidence" | — (Pending) | `fs/driver.rs:343-352` | E5 (driver) | Something other than the seal follows the completion | none found | No: S8 reaches no completion |
| E5-19 | Changed: "completed suffix evidence changed" | — (Pending) | `fs/driver.rs:364-366` | E5 (driver) | A completed suffix's evidence changed | none found | No: S8 reaches no completion |
| E5-20 | Changed: "route target differs from the reader plan" | — (Pending) | `fs/driver.rs:459-466` | E5 (driver) | The route target isn't the reader plan's | `SUF::driver::tests::route_target_rejects_digest_tenant_epoch_and_binding_before_publish` (`fs/driver_tests.rs:1068`) (behaviour) | No (now); Unknown once qualified |
| E5-21 | Changed: "route epoch absent" | — (Pending) | `fs/driver.rs:490-493` | E5 (driver) | The route has no epoch | none found | No (now); Unknown once qualified |
| E5-22 | Changed: "route receipt differs from the reader plan" | — (Pending) | `fs/driver.rs:506-510` | E5 (driver) | The route receipt isn't the reader plan's | `SUF::driver::tests::restart_rejects_changed_prepared_or_route_evidence_from_closed_k3` (`fs/driver_tests.rs:1629`) (behaviour) | No (now); Unknown once qualified |
| E5-23 | Changed: "reader plan encoding" | — (Pending) | `fs/driver.rs:601-603` | E5 (driver) | The reader plan failed to encode | none found | No (now); Unknown once qualified |
| E5-24 | Changed: "route plan superseded" | — (Pending) | `fs/driver.rs:630-637` (in the handling at `:626-641` of R-04) | E5 (driver) | A control-state race superseded the route plan | `SUF::driver::tests::publish_conflict_supersedes_or_stays_pending_without_retrying_another_a` (`fs/driver_tests.rs:1100`) (behaviour) | No (now); Yes once qualified, on a control-state race |
| E5-25 | Changed: "published route absent" | — (Pending) | `fs/driver.rs:659-662` | E5 (driver) | The published route isn't there | none found | No (now); Unknown once qualified |
| E5-26 | Changed: "closed volume roster differs from its events" | — (Pending) | `fs/driver.rs:845-847` | E5 (driver, completion) | The closed roster disagrees with the recorded events | `SUF::driver::tests::completion_rejects_missing_duplicate_or_changed_volume_rosters` (`fs/driver_tests.rs:1605`) (behaviour) | No: S8 reaches no completion |
| E5-27 | Missing: "volume classification pending" | — (Pending) | `fs/driver.rs:722-742` (writes a durable `PendingClassification`) | E5 (driver) | Some volume isn't classified yet | `SUF::driver::tests::pending_classification_is_durable_and_later_resolves_without_losing_a_volume` (`fs/driver_tests.rs:1571`); `TV::composition::dd009_compose_a_pending_classification_keeps_custody_until_it_commits` (`tc.rs:854`); through `production::run`: `SCX::d3_a_qualified_run_drives_e5_from_t_to_classification` (`tp/suffix_context_tests.rs:284`; E5's events through `PendingClassification`, `:290-294`, whose one reason is V's producer 4, `:335-350`) | No (now). **Yes once qualified: the designed S8 Pending.** An inaccessible old volume stays Unknown (V-05; `design:265`). |
| E5-28 | Missing: "reader Closed event absent" | — (Pending) | `fs/driver.rs:775-788` | E5 (driver) | There is no reader Closed event yet | none found | No (now); Unknown once qualified |
| E5-29 | Missing: "route receipt absent" | — (Pending) | `fs/driver.rs:817-820` | E5 (driver) | There is no route receipt yet | none found | No (now); Unknown once qualified |
| E5-30 | Missing: "classification is not committed" | — (Pending) | `fs/driver.rs:863-865` | E5 (driver, completion) | Completion needs a committed classification | none found | No (now); Unknown once qualified |
| E5-31 | Invalid: "invalid suffix completion" | — (Pending) | `fs/driver.rs:886-888` | E5 (driver, completion) | The completion record is invalid | none found | No: S8 reaches no completion |
| E5-32 | Invalid: "closed volume roster is empty, duplicate or unbounded" | — (Pending) | `fs/driver.rs:894-906` | E5 (driver, completion) | The roster can't support a completion | `SUF::driver::tests::completion_rejects_missing_duplicate_or_changed_volume_rosters` (`fs/driver_tests.rs:1605`); `TV::composition::dd009_compose_an_empty_roster_never_completes` (`tc.rs:907`; `:919`) | No: S8 reaches no completion |

#### 4.3.4 E6: the seal (`tp/suffix_seal.rs`)

E6 runs only after `SuffixResult::Complete`: `end_suffix` (`tp/transfer.rs:664-678`), then `finish_suffix` (`:689-703`). S8's bootstrap never completes (it stays Pending, `readiness:271`; `PRD:3482`). So a row whose reason is "E6 never runs on S8" is not reachable on S8 now or once qualified.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| E6-01 | `suffix_completion_mismatch` | 409 | `tp/suffix_seal.rs:82-87` (helper; raised at `:298-301`, `:311-317`, `:339-341`) | E6 | The seal's completion isn't its owner's completion of the published route | `SS::dd009_e6_a_completed_suffix_seals_then_releases_the_guard_then_the_slot` (`tp/suffix_seal_tests.rs:486`; `:566`); `SS::dd009_e6_the_seal_takes_only_its_owners_completion_of_the_published_route` (`:720`; `:731`) | No: E6 never runs on S8 |
| E6-02 | `operation_cancelled` | 409 | `tp/suffix_seal.rs:89-94`, through `slot_receipt` (`:151-153`) | E6 | A cancellation raced the suffix claim | `SS::dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed` (`tp/suffix_seal_tests.rs:1127`; `:1154`, `:1169`, `:1186`) | No: E6 never runs on S8 |
| E6-03 | `operation_cancelled` | 409 | `fs/journal.rs:155-163` (`uncancelled`; used at `:402`, `:441-443`, `:598`) | E6 / E5 (E1 claim and acting appends) | The claim or an acting append saw a cancellation | `SJ::review_f5_a_claim_captures_cancellation_at_its_final_read` (`fs/journal_tests.rs:1115`; `:1131`, `:1142`); `SJ::e1_review::review_cancelled_owner_appends_all_nine_settling_variants_and_refuses_acting` (`fs/e1_review_tests.rs:355`); `SJ::e1_review::review_claim_captures_cancellation_at_readback` (`fs/e1_review_tests.rs:310`) | No (now); Unknown once qualified (needs a cancel) |
| E6-04 | `operation_not_terminal` | 409 | `tp/suffix_seal.rs:96-101` (unrouted), at `:308-309` | E6 | The route isn't published, so there is nothing to seal | `SS::dd009_e6_the_seal_takes_only_its_owners_completion_of_the_published_route` (`tp/suffix_seal_tests.rs:720`; `:867`) | No: E6 never runs on S8 |
| E6-05 | `operation_not_terminal` | 409 | `tp/suffix_seal.rs:103-108` (unsealed), at `:378-387`; `finish_suffix` (`tp/transfer.rs:698`) | E6 | The frozen terminal isn't sealed yet | `SS::dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again` (`tp/suffix_seal_tests.rs:929`; `:995`); `SS::dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed` (`:1127`; `:1208`) | No: E6 never runs on S8 |
| E6-06 | `operation_terminal_conflict` | 409 | `tp/suffix_seal.rs:110-115`, at `:419-421`; `cs.rs:1984-1985` (`release_lifecycle`), reached through the release at `tp/suffix_seal.rs:459` | E6 | Another terminal or release already exists | `SS::dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again` (`tp/suffix_seal_tests.rs:929`; `:1020`); `TV::dd009_a_transferred_release_reads_t_again_on_every_attempt` (`tv.rs:2416`; `:2429`) | No: E6 never runs on S8 |
| E6-07 | `actuator_not_owner` | 409 | `tp/suffix_seal.rs:126-150` (`slot_receipt`) | E6 | An old end would touch the next operation's slot or guard | `SS::dd009_e6_an_old_end_never_touches_the_next_operations_slot_or_guard` (`tp/suffix_seal_tests.rs:1289`; `:1307`, `:1310`); `SS::dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again` (`:929`; `:1041`); `SS::dd009_e6_the_seal_takes_only_its_owners_completion_of_the_published_route` (`:720`; `:899`) | No: E6 never runs on S8 |
| E6-08 | `operation_state_invalid` | 503 | `tp/suffix_seal.rs:117-121`, `:232`, `:242`, `:249-260`, `:293-297`, `:335`, `:389-412`, `:442-446` | E6 | The seal's inputs or history are inconsistent | `SS::dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again` (`tp/suffix_seal_tests.rs:929`; `:979`) | No: E6 never runs on S8 |
| E6-09 | `operation_indeterminate` | 503 | `tp/suffix_seal.rs:243`, `:416-418`; the `lifecycle_cas_guarded` remap (`tp.rs:1719-1724`) | E6 | A seal or release write's outcome is unknown | none found | No: E6 never runs on S8 |
| E6-10 | `suffix_tail_changed` | 409 | `fs/journal.rs:148-153` (helper; raised at `:449-454`, `:475-477`, `:621-623`), at `tp/suffix_seal.rs:346-353` and `:356` | E6 / E5 (E1 appends) | The suffix tail moved past the one the step validated | The helper `SS::assert_refused_and_held` (`tp/suffix_seal_tests.rs:1347`; `:1357`) is used by `SS::dd009_e7_single_flight_the_seal_never_appends_past_an_unvalidated_tail` (`:1381`), `SS::dd009_e7_single_flight_the_close_never_closes_past_an_unvalidated_tail` (`:1397`), `SS::dd009_e7_single_flight_the_close_closes_only_over_the_seal_it_committed` (`:1428`) and `SS::dd009_e7_single_flight_the_seal_adopts_only_its_validated_tails_successor` (`:1460`) | Seal sites: No (E6 never runs on S8). The journal append sites (`fs/journal.rs:449-454`, `:475-477`): No (now); Unknown once qualified. |
| E6-11 | `prior_action_unknown` | 409 | `fs/journal.rs:605-614` | E6 / E5 (E1 close) | A prefix action's outcome is still uncertain, so the suffix can't close | `SJ::uncertain_prefix_action_prevents_suffix_close` (`fs/journal_tests.rs:992`; `:1006`) | No: closing follows completion |
| E6-12 | `operation_suffix_only` | 409 | `tp.rs:697-702` (`suffix_only`), from `owned` (`:681-684`) and `claim` (`:1264`). Its message on the prefix is at `fl.rs:1092-1094`. | E6 (generic verbs) | A generic claim, change, seal or cancel of a transfer its suffix owns | `SS::dd009_e6_the_generic_seal_refuses_a_suffix_owned_transfer_first` (`tp/suffix_seal_tests.rs:1227`); `SS::dd009_e6_a_generic_cancellation_refuses_a_suffix_owned_transfer` (`:1268`); `SS::dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed` (`:1127`; `:1194`, `:1206`) | No (now): production never writes a suffix claim (fact 2). Yes once qualified, if anyone runs a generic step (for example `cancel`) on the claimed bootstrap. |
| E6-13 | `lifecycle_guard_held` | 409 | `tp/guard.rs:299-302`, through `finish_suffix` (`tp/transfer.rs:699-701`) | E6 | The end won't release a guard another operation holds | `TV::dd009_the_end_never_releases_a_guard_another_operation_holds` (`tv.rs:2214`; `:2227`); `SS::dd009_e6_an_old_end_never_touches_the_next_operations_slot_or_guard` (`tp/suffix_seal_tests.rs:1289`; `:1317`, `:1320`) | No: E6 never runs on S8 |
| E6-14 | `lifecycle_conflict` | 409 | `tp.rs:1719-1724` (`lifecycle_cas_guarded` maps `control_state_conflict` to it), through `tp/suffix_seal.rs:447-461` | E6 | The release's compare-and-swap lost | none found | No: E6 never runs on S8 |

#### 4.3.5 R: route, control-state suffix and guard

The R lane spans three files. The route and handoff adapter is `fs/route_adapter.rs`. The control-state suffix seam is `css.rs`: `publish_suffix_route` (`css.rs:358-393`) calls `check_suffix_slot` (`:335-353`) and then `cs.rs`'s `transfer_route` (`css.rs:376`). The guard's suffix seam is `tp/guard_suffix.rs`, over `tp/guard.rs`.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| R-01 | `qualification_missing` | 409 | `fs/route_adapter.rs:32-37` (`unwired`, through `refused` `:24-30`); used at `:136`, `:146`, `:179`, `:308`, `:320` | R (route and handoff adapter) | An unwired adapter's methods refuse. Since batch 61 `ProductionPorts::new` builds both adapters with `new` (`fs/production.rs:203-208`, `:248-254`); only a test builds an unwired one (`fs/route_adapter_tests.rs:43`, `:47`). | `SUF::route_adapter::tests::item0_the_route_and_handoff_scaffolds_refuse_every_method` (`fs/route_adapter_tests.rs:14`) | No: production never builds an unwired adapter. |
| R-02 | `suffix_resource_changed` | 409 | `fs/route_adapter.rs:39-44` (`changed`); raised at `:47`, `:55-69`, `:158`, `:166`, `:180-189`, `:193`, `:202-209`, `:229-232`, `:251`, `:263-265`, `:321-325`, `:334` | R (route adapter) | The live resource differs from the frozen suffix plan | `SUF::route_adapter::tests::route_target_is_frozen_and_requires_current_authentic_plan_evidence` (`fs/route_adapter_tests.rs:161`; `is_err` only); `…::route_rejects_wrong_l_epoch_route_proof_and_plan` (`:133`; `is_err` only) | No (now); Yes once qualified, on a concurrent change |
| R-03 | (Unresolved route publish; it absorbs `control_state_indeterminate`) | — (becomes E5-14) | `fs/route_adapter.rs:238-247` | R (route adapter) | A route publication's outcome is unknown | `SUF::route_adapter::tests::route_lost_applied_and_unapplied_response_is_settled_before_retry` (`fs/route_adapter_tests.rs:102`; `:110-120`); through `production::run`: `SCX::d3_an_unknown_publication_is_read_back_or_left_unresolved` (`tp/suffix_context_tests.rs:530`; applied and read back within the run, `:533-536`; not applied, left unresolved with custody held, `:540-549`) | No (now); Yes once qualified, on a lost response |
| R-04 | `control_state_generation_mismatch` | 409 | `css.rs:388-393` (`publish_suffix_route`); `cs.rs:1851-1860` (`transfer_route`, reached through `css.rs:376`); `cs.rs:2186-2190` (`apply`). The driver handles it at `fs/driver.rs:626-641` (see E5-24). | R (control state) | The control state moved off the planned generation | `SUF::route_adapter::tests::route_planned_a_conflict_never_moves_the_plan` (`fs/route_adapter_tests.rs:226`; `:234`); `…::route_a_cas_race_requests_supersession_without_moving_a` (`:248`; `:262`); `CS::dd009_e4_a_retried_route_cas_never_publishes_at_an_unplanned_generation` (`cs.rs:5151`; `:5171`); `CS::dd009_e4_a_transfer_route_refuses_what_its_slot_does_not_hold` (`cs.rs:4886`; `:4960`) | No (now); Yes once qualified, on a concurrent control-state write |
| R-05 | `suffix_resource_changed` | 409 | `css.rs:88-93` (`changed`); used at `:161`, `:194`, `:276` (through `update_guarded`, `cs.rs:2145`), `:298`, `:320`, `:330`, `:352`, `:374` | R (control state) | The suffix fence or slot changed under the step | none found | No (now); Yes once qualified, on a fence change |
| R-06 | `transfer_provenance_unavailable` | 503 | `css.rs:95-100` (`persistence`; used at `:116`, `:121`, `:123`, `:186`). Reached through `update_guarded` (`cs.rs:2146`) and `publish_suffix_route` (`css.rs:385`). | R (control state) | The transfer-provenance record can't be read or written | none found | Through `update_guarded`: Unknown (now), because its callers on these verbs' prefix weren't traced (the `transfer` verb's reservation reaches it, outside this scope). Through `publish_suffix_route`: No (now); Yes once qualified, on a store fault. |
| R-07 | `transfer_provenance_capacity` | 409 | `css.rs:187-192` (`link_transfer_provenance`, `:129-192`) | R (control state) | The provenance history is full | none found | Unknown |
| R-08 | `control_state_indeterminate` | 503 | `cs.rs:2090-2093` (`write`). `css.rs:321` (`take_over_suffix`) and `fs/route_adapter.rs:238` absorb it as Unresolved. `tp.rs:1719-1724` remaps it to `operation_indeterminate`. | R (control state) | A control-state write's outcome is unknown | `CS::update_reports_unknown_outcomes_and_exhausted_contention` (`cs.rs:2994`; `:2999`) | No (now) on the suffix path; Yes once qualified, on a lost response (it surfaces as E5-14) |
| R-09 | `control_state_conflict` | 409 | `cs.rs:2158-2162` (`update_guarded`); `tp.rs:1719-1724` remaps it to `lifecycle_conflict` | R (control state) | Control-state contention was exhausted | `CS::update_reports_unknown_outcomes_and_exhausted_contention` (`cs.rs:2994`; `:3015`) | No (now) on the suffix path; Yes once qualified, under contention |
| R-10 | `lifecycle_not_reserved` | 409 | `cs.rs:1302-1315` (`slot_index`), through `check_suffix_slot` (`css.rs:341`) and `transfer_route` (`cs.rs:1833`) | R (control state) | The tenant's slot isn't Reserved | `CS::dd009_e4_a_transfer_route_refuses_what_its_slot_does_not_hold` (`cs.rs:4886`; `:4908`) | No (now); Unknown once qualified (the slot stays Reserved throughout) |
| R-11 | `lifecycle_transition_unavailable` | 409 | `cs.rs:1894-1907` (`transfer_route`, reached through `css.rs:376`). It is 409 through `lifecycle_error` (`cs.rs:243-245`) despite its name. | R (control state) | The route or slot doesn't allow the transition | `CS::dd009_e4_a_transfer_route_refuses_what_its_slot_does_not_hold` (`cs.rs:4886`; `:4887`); `CS::dd009_a_transfer_reserves_a_routed_or_unrouted_tenant` (`cs.rs:3993`; `:4067`) | No (now); Unknown once qualified |
| R-12 | `route_epoch_regression` | 409 | `cs.rs:837-850`, through `keep_route_epochs` (`:863-864`) in `update_guarded` (`:2143`). `publish_suffix_route` doesn't reach it. | R (control state) | A write would lower a route epoch floor | `CS::dd009_cas_retry_rechecks_the_winners_epoch_floor` (`cs.rs:3560`; `:3585`); the helper `CS::assert_epoch_refusal` (`cs.rs:3194`) | Unknown: `update_guarded`'s callers on this path weren't traced |
| R-13 | `lifecycle_guard_suffix_owned` | 409 | `tp/guard.rs:477-482` | R (guard) | A generic guard transition hit a suffix-owned guard | `GS::generic_transitions_never_bypass_the_suffix_fence` (`tp/guard_suffix.rs:224`; `:241`) | No (now); Unknown once qualified |
| R-14 | `suffix_resource_changed` | 409 | `tp/guard_suffix.rs:71-76` (used at `:16`, `:37`, `:57`) | R (guard) | The guard isn't the one handed off. Since batch 61 `production::run`'s handoff take-over reaches it at `tp/guard_suffix.rs:16` for an attempt a later fence took over (I-04). | Behaviour: `GS::guard_requires_exact_handoff_readback` (`tp/guard_suffix.rs:200`); `GS::guard_rejects_wrong_owner_and_legacy_bytes_are_identical` (`:262`); `GS::guard_takeover_after_final_check_rejects_old_cas` (`:163`); through `production::run`: `SCX::d3_a_takeover_fences_the_previous_attempt_out` (`tp/suffix_context_tests.rs:395`; `:419-424`, the status 409 only, and nothing written) | No (now); Yes once qualified, on a guard change or a take-over |
| R-15 | `lifecycle_guard_not_held` | 409 | `tp/guard.rs:533-538` (used at `:294`, `:296-297`) | R (guard) | The caller doesn't hold the guard | `GD::only_the_holder_moves_it_and_only_forward` (`tp/guard.rs:596`); `GD::only_the_holder_at_its_current_fence_may_transfer_while_it_holds` (`:1004`); `GD::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer` (`:1203`) | Unknown |
| R-16 | `lifecycle_guard_held` | 409 | `tp/guard.rs:299-302` (also `:352`, `:509`) | R (guard) | Another holder has the guard | `GD::only_the_holder_at_its_current_fence_may_transfer_while_it_holds` (`tp/guard.rs:1004`; `:1051`, `:1056`); `GD::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer` (`:1203`; `:1274`) | Unknown |
| R-17 | `operation_terminal` | 409 | `tp/guard.rs:314` (the guard is Released) | R (guard) | The guard was already released | none found | No: the S8 guard is never released (custody is held, `readiness:271`) |
| R-18 | `lifecycle_guard_conflict` | 409 | `tp/guard.rs:454-457` (also `:266`, `:356`) | R (guard) | The guard's compare-and-swap lost | `GD::writes_are_compare_and_swap` (`tp/guard.rs:644`; `:653`) | No (now); Yes once qualified, under contention |
| R-19 | `lifecycle_guard_indeterminate` | 503 | `tp/guard.rs:458-462`; `tp/guard_suffix.rs:61-68` absorbs it | R (guard) | A guard write's outcome is unknown | `GD::writes_are_compare_and_swap` (`tp/guard.rs:644`; `:660`); `GS::guard_lost_applied_and_unapplied_responses_are_read_first` (`tp/guard_suffix.rs:117`) | No (now); Yes once qualified, on a lost response |
| R-20 | `lifecycle_guard_unavailable` | 503 | `tp/guard.rs:88-116` (`Refusal::Unavailable`; status at `:111-114`); read at `:173-191` | R (guard) | The guard can't be read | `GD::checks_fail_closed_on_an_unreadable_or_invalid_guard` (`tp/guard.rs:749`; `:775`); `TV::dd009_a_dispatched_transfer_is_never_cancelled` (`tv.rs:1775`; `:1784`) | Unknown (now): the prefix's guard reads weren't traced. Yes once qualified, on a guard-store fault. |
| R-21 | `lifecycle_guard_invalid` | 503 | `tp/guard.rs:88-116` (`Refusal::Invalid`); read at `:173-191` | R (guard) | The guard is invalid | `GD::checks_fail_closed_on_an_unreadable_or_invalid_guard` (`tp/guard.rs:749`; `:775`); `TV::dd009_a_dispatched_transfer_is_never_cancelled` (`tv.rs:1775`; `:1784`) | As R-20, on corruption |
| R-22 | `operation_request_invalid` | 422 | `tp/guard.rs:520-523` | R (guard) | The guard identifiers are malformed | none found | No (now); Unknown once qualified |
| R-23 | (typed `Unsupported`) | — (becomes B-07, then Pending) | `css.rs:398-530` (route history) | R, consumed by B | The route history is legacy or lacks provenance | `CSS::missing_legacy_history_is_unsupported` (`css.rs:608`); `CSS::provenance_missing_or_unknown_ancillary_record_is_unsupported` (`css.rs:679`) | No (now); Unknown once qualified: whether S8's seeded history counts as legacy wasn't checked |

#### 4.3.6 S: the startup adapter (`fs/startup_adapter.rs`)

Only S-01 is a terminal refusal. Every other S outcome is a `PortError::Pending` with the category and subject shown, and it ends as E5-13.

For the S8 column of the Pending rows: S8-01 faults w0 and records Pending (`readiness:735`), but it doesn't say which subject results.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| S-01 | `writer_fenced` (`PortError::Refused`) | 409 | `fs/startup_adapter.rs:234-241`, `:260-289`; the code and status come from `authority.rs:184-188` | S | The authority epoch is higher than the startup's, a definite fencing refusal | `SUF::startup_adapter::tests::only_a_higher_authority_epoch_is_a_definite_fencing_refusal` (`fs/startup_adapter_tests.rs:368`; `:377`); `…::a_later_epoch_fences_even_without_valid_claim_evidence` (`:404`; `:425`); `…::membership_history_under_a_later_epoch_is_fenced` (`:920`; `:925`) | No: it needs a later transfer, and S8 runs one (`readiness:271`). Only a qualified run constructs the adapter (`ProductionPorts::new`, at `fs/production.rs:213-219`). |
| S-02 | Pending Invalid: "startup context" | — (Pending) | `fs/startup_adapter.rs:291-311` (the headless check at `:308`) | S | The store prefix or history context differs from the trusted inputs | `SUF::startup_adapter::tests::store_prefix_and_history_context_must_match_the_trusted_inputs` (`fs/startup_adapter_tests.rs:469`) | No (now); Unknown once qualified |
| S-03 | Pending Invalid: "T base" | — (Pending) | `fs/startup_adapter.rs:312-315` | S | T's base doesn't match | none found | No (now); Unknown once qualified |
| S-04 | Pending Missing, Invalid or Unreadable: `<claim name>` | — (Pending) | `fs/startup_adapter.rs:192-211`, `:318-322` | S | The claim object is absent, oversized or malformed, or unreadable | `…::absent_claim_is_pending_and_does_not_allocate_or_reclaim` (`fs/startup_adapter_tests.rs:241`); `…::oversized_and_malformed_claims_are_pending_invalid` (`:261`). Through `production::run`, a successor that hasn't started (behaviour): `SCX::d3_i2_an_unstarted_successor_waits_without_reentering_the_prefix` (`tp/suffix_context_tests.rs:662`; `:672-676`); `TI::item8_a_qualified_run_fences_its_resources_then_drives_e5` (`tp/trusted_invocation_tests.rs:2823`; `:2864-2868`, `:2892`) | No (now); Unknown once qualified (S8-01 faults w0, `readiness:735`) |
| S-05 | Pending Invalid: "claim binding" | — (Pending) | `fs/startup_adapter.rs:323-340` | S | The claim names another writer, nonce, target, revision or store | `…::wrong_target_native_t_revision_and_base_are_not_accepted` (`fs/startup_adapter_tests.rs:303`); `…::each_store_identity_field_mismatch_is_pending_invalid_claim_binding` (`:543`); `…::another_nonce_at_the_same_epoch_is_not_accepted` (`:295`); `…::wrong_full_writer_with_the_same_prefix_is_not_accepted` (`:282`) | No (now); Unknown once qualified |
| S-06 | Pending, with the history seam's category | — (Pending) | `fs/startup_adapter.rs:341-351`; the local "claim nonce" seam (`:108-114`); the central "attempt membership" seam (`:137-141`) | S | The claim-history seam is missing or unreadable | `…::history_seam_missing_and_unreadable_are_pending_never_fencing` (`fs/startup_adapter_tests.rs:704`); `…::history_seam_another_nonces_registration_is_pending_invalid` (`:724`) | No (now); Unknown once qualified |
| S-07 | Pending Invalid: "claim history" | — (Pending) | `fs/startup_adapter.rs:352-361` | S | The history registers another nonce or attempt | `…::history_seam_another_nonces_registration_is_pending_invalid` (`fs/startup_adapter_tests.rs:724`); `…::claim_evidence_must_name_the_receipts_attempt` (`:793`) | No (now); Unknown once qualified |
| S-08 | Pending Missing: "claim request" | — (Pending) | `fs/startup_adapter.rs:362-364` | S | The membership member isn't linked or requested | `…::membership_history_pends_on_an_unlinked_unrequested_or_foreign_member` (`fs/startup_adapter_tests.rs:877`); `…::membership_history_is_pending_until_the_member_is_linked` (`:908`) | No (now); Unknown once qualified |
| S-09 | Pending Missing, Invalid or Unreadable: "authority" | — (Pending) | `fs/startup_adapter.rs:213-224` | S | The authority record is absent, invalid or unreadable | `…::missing_history_and_unreadable_authority_are_not_fencing_evidence` (`fs/startup_adapter_tests.rs:351`); `…::an_unreadable_fence_read_stays_pending` (`:458`) | No (now); Unknown once qualified |
| S-10 | Pending Invalid: "authority context" | — (Pending) | `fs/startup_adapter.rs:225-233` | S | A foreign lineage at a later epoch | `…::a_foreign_lineage_at_a_later_epoch_stays_pending` (`fs/startup_adapter_tests.rs:437`) | No (now); Unknown once qualified |
| S-11 | Pending Invalid: "claim authority" | — (Pending) | `fs/startup_adapter.rs:242-249` | S | The authority doesn't match the claim | none found | No (now); Unknown once qualified |
| S-12 | Pending Changed: `<claim name>` | — (Pending) | `fs/startup_adapter.rs:366-369` | S | The claim's ETag changed, even with identical bytes | `…::changed_claim_etag_is_pending_even_when_bytes_are_identical` (`fs/startup_adapter_tests.rs:270`) | No (now); Unknown once qualified |

In S-04 to S-12, `…::` stands for `SUF::startup_adapter::tests::`.

#### 4.3.7 A: the admission adapter (`writer_admission.rs`, the `Adapter` implementing `AdmissionPort`)

Only A-01 is a terminal refusal. The rest are `PortError::Pending`, which ends as E5-13. In A-02 to A-12, `WA::` is `server::writer_fence::admission_record::tests::`.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| A-01 | `writer_fenced` (`PortError::Refused`) | 409 | `writer_admission.rs:234-241` (`authority`, `:227-257`; `AuthorityError::Fenced` is converted by `authority.rs:184-188`) | A | A later authority epoch fences A as it fences S | `SUF::admission_adapter_tests::a_later_transfer_fences_s_and_a_alike` (`fs/admission_adapter_tests.rs:702`; `:712`, `:739`); `SUF::admission_adapter_tests::a_fence_dominates_missing_or_invalid_claim_evidence` (`:750`; `:782`, `:788`) | No: S8 runs one transfer (`readiness:271`) |
| A-02 | Pending Unreadable or Missing: "authority" | — (Pending) | `writer_admission.rs:228-232` (`authority`) | A | The authority record is unreadable or absent | none found | No (now); Unknown once qualified |
| A-03 | Pending Invalid: "authority" | — (Pending) | `writer_admission.rs:242-247` (`authority`) | A | A lower epoch, not disposable-v1, or another writer | none found | No (now); Unknown once qualified |
| A-04 | Pending Changed: "authority" | — (Pending) | `writer_admission.rs:248-255` (`authority`) | A | The authority isn't Serving, or its head isn't at the startup epoch | none found | No (now); Unknown once qualified |
| A-05 | Pending Changed or Invalid: "first-head" | — (Pending) | `writer_admission.rs:276-294` (`observe_first_head`: `reader_enrollment_stale` becomes Changed at `:287-288`, anything else Invalid) | A | The first-head enrollment is stale or invalid | `WA::the_adapter_observes_matching_changed_and_superseded_first_heads` (`writer_admission_tests.rs:699`) | No (now); Unknown once qualified |
| A-06 | Pending Invalid: "claim" | — (Pending) | `writer_admission.rs:296-304` (`observe_first_head`) | A | The verified binding disagrees with the startup claim | none found | No (now); Unknown once qualified |
| A-07 | Pending Invalid: "lifecycle" | — (Pending) | `writer_admission.rs:322-324` | A | The admission's lifecycle check failed (subject "lifecycle"; condition not re-read for this inventory) | none found | No (now); Unknown once qualified |
| A-08 | Pending Invalid: "first-head" | — (Pending) | `writer_admission.rs:330-333`, `:351-353` | A | The first head wasn't observed | `WA::admitted_needs_the_first_head_observed` (`writer_admission_tests.rs:602`) | No (now); Unknown once qualified |
| A-09 | Pending Invalid: "locators" | — (Pending) | `writer_admission.rs:334-338` | A | The admission locators are invalid | none found | No (now); Unknown once qualified |
| A-10 | Pending Changed: `<locator>` | — (Pending) | `writer_admission.rs:342-346` | A | A located object changed when read again | `WA::admitted_rereads_the_claim_and_first_head` (`writer_admission_tests.rs:523`) | No (now); Unknown once qualified |
| A-11 | Pending Missing, Invalid or Unreadable: `<admission name>` | — (Pending) | `writer_admission.rs:259-271` (`read`: NotFound becomes Missing, TooLarge Invalid, anything else Unreadable), `:355-356` | A | The admission record is absent, too large or unreadable | `WA::admitted_reads_a_missing_unreadable_or_malformed_record_as_pending` (`writer_admission_tests.rs:504`); `SUF::admission_adapter_tests::missing_changed_or_unreadable_admission_makes_no_route_call` (`fs/admission_adapter_tests.rs:615`); through `production::run` (behaviour): `SCX::d3_a3_a_resumed_run_reads_its_admission_again` (`tp/suffix_context_tests.rs:601`; `:606-608`), and the plan digest's re-read (I-10) | No (now); Unknown once qualified |
| A-12 | Pending Invalid: `<admission name>` | — (Pending) | `writer_admission.rs:357-370` | A | The admission record binds another startup | `WA::admitted_refuses_a_record_that_binds_another_startup` (`writer_admission_tests.rs:473`) | No (now); Unknown once qualified |

Other lane-A behaviour tests, not mapped to one row:
- `SUF::admission_adapter_tests::the_production_port_composes_ss_claim_with_its_first_head_and_record` (`fs/admission_adapter_tests.rs:558`);
- `…::the_route_binding_generation_is_the_profiles_never_l_or_a` (`fs/admission_adapter_tests.rs:588`);
- `…::admission_may_lag_a_latch_that_is_already_open` (`fs/admission_adapter_tests.rs:655`);
- `…::a_rerun_rereads_admission_and_never_trusts_its_event` (`fs/admission_adapter_tests.rs:677`);
- `WA::admitted_requires_the_claim_to_hold_the_authority_now` (`writer_admission_tests.rs:555`).

#### 4.3.8 B: no-reader sources (`tp/no_reader_sources.rs`, `ra/no_readers.rs`)

`tp/no_readers_seam.rs` (107 lines) constructs no refusal by the patterns in "Method".

The translation chain to the driver:
1. A `no_readers::Outcome` enters `closure_outcome` (`tp/no_reader_sources.rs:1462-1473`):
   - Pending Changed becomes `ClosureError::Changed("no-readers live evidence changed")`;
   - any other Pending, or Unsupported, becomes `ClosureError::Unavailable("no-readers evidence unavailable")`;
   - Refused becomes `ClosureError::Invalid("no-readers evidence refused")`.
2. K's `pending` (`fs/closure_adapter.rs:24-34`) turns that into `PortError::Pending`, with category Invalid, Changed or Unreadable and subject "K3: …".
3. The driver returns it as E5-13.

So **no B outcome is a terminal refusal on the driver's path**. On a staged `work`, B's pre-claim C4 for the stage (`C4Expected::StagedSuffix`) is terminal: `c4_refused` (`tp/suffix_context.rs:587-618`) makes each outcome 503 `cloud_store_unavailable` or 409 `qualification_missing` (WK-42, WK-43), before G. There, B-01 to B-04 and B-11 to B-14 give the reason. The S8 cells below read the driver's K3 path, except B-11 to B-14, which only the staged C4 reaches through the `StagedSuffix` arm.

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| B-01 | `c4_reader_capable_credential` (`Refused{Binding}`) | — (becomes Pending Invalid "K3: no-readers evidence refused") | `tp/no_reader_sources.rs:567-622` (`verify_findings`; the refusal at `:610-621`) | B | The C4 findings list a reader-capable credential | `NRS::c4_v1_closed_findings_report_codes_and_enforce_order_and_disposition` (`tp/no_reader_sources_tests.rs:1356`; `:1364`) | No (now); Unknown once qualified: it depends on the live C4 findings |
| B-02 | Pending Unreadable: C4 findings pending, unknown, unsorted, disagreeing or INCOMPLETE | — (becomes Pending Unreadable "K3: no-readers evidence unavailable") | `tp/no_reader_sources.rs:572`, `:588`, `:595`, `:608`, `:623-625` (`verify_findings`) | B | The C4 evidence isn't closed | `NRS::c4_v1_closed_findings_report_codes_and_enforce_order_and_disposition` (`tp/no_reader_sources_tests.rs:1356`; `:1366-1372`); `NRS::incomplete_c4_is_never_an_inventory_authority` (`:231`) | No (now). Once qualified, reached whenever the live C4 evidence is INCOMPLETE or pending; production C4 is NOT PASSED (see "Gates"). |
| B-03 | `evidence_error` | — | `tp/no_reader_sources.rs:167-180`: NotFound and Conflict become Changed "retained evidence is missing or changed"; Unknown and Failed become Unreadable "retained evidence is unreadable"; TooLarge becomes Refused `Code::Capacity` | B | Retained evidence is missing, changed, unreadable or too large | `NRS::oversize_product_refuses_capacity_but_oversize_evidence_is_changed` (`tp/no_reader_sources_tests.rs:321`; `:341`); `NRS::evidence_read_requires_exact_returned_version_hash_length_and_bounded_name` (`:271`; `:311`) | No (now); Yes once qualified, on an evidence-store fault |
| B-04 | `source_error` | — | `tp/no_reader_sources.rs:1095-1107`. `actuator_fence_stale`, `actuator_not_owner`, `operation_cancelled`, `operation_journal_rolled_back`, `lifecycle_not_reserved`, `lifecycle_target_mismatch` and `operation_terminal` become Changed. `operation_state_invalid` goes to `invalid_history`. Any other code becomes Unreadable. | B | A custody source refused or failed | `NRS::custody_reloads_journal_highwater_slot_target_l_and_cancellation` (`tp/no_reader_sources_tests.rs:409`; `is_err` only); `NRS::route_history_rechecks_custody_after_the_accessor` (`:469`; `:489`) | No (now); Yes once qualified, on a custody change or a store fault |
| B-05 | `store_error` | — | `ra/no_readers.rs:64-75`: NotFound and Conflict become Pending Changed; Unknown becomes Pending Unreadable; Failed becomes Refused `Code::Store`; TooLarge becomes Refused `Code::Capacity` | B | The store failed while listing | `NR::unreadable_listed_operation_is_pending_not_empty` (`ra/no_readers_tests.rs:359`; `:368`); the helper `NR::assert_changed` (`:254`) | No (now); Yes once qualified, on a store fault |
| B-06 | `no_readers::Code` refusals | — (becomes Pending Invalid) | The enum is at `ra/no_readers.rs:20-34` (Listing, Capacity, RawPins, Materializations, Binding, CreateIntent, InvalidHistory, RouteGenesis, RouteChain, Owner, Store, ManifestConflict, ManifestReadback). Sites: `:146-147`, `:164`, `:178`, `:190`, `:209-210`, `:330-331`, `:361`, `:370`, `:415-416`, `:459-460`, `:469`, `:478`, `:487`, `:509-510`, `:515-516`, `:524-525`, `:583-584`, `:622`, `:644-654` | B | The no-reader inventory is refused | `NR::corrupt_operation_record_refuses_even_if_tenant_unknown` (`ra/no_readers_tests.rs:408`; `:413`) | No (now); Unknown once qualified |
| B-07 | `Unsupported` | — (becomes Pending Unreadable "K3: no-readers evidence unavailable") | `ra/no_readers.rs:298-317` (for example "live exact Transfer target/slot and suffix-fence accessor required", `:302`); `css.rs:398-530` (R-23) | B | A required accessor or history is unsupported | `NR::missing_accessors_are_typed_unsupported` (`ra/no_readers_tests.rs:525`); `CSS::missing_legacy_history_is_unsupported` (`css.rs:608`) | No (now); Unknown once qualified: it depends on which accessors production wires |
| B-08 | `seed_outcome` | — | `tp/no_reader_sources.rs:1475-1488`. Pending Changed becomes Changed "seed authorization changed". Any other Pending, or Unsupported, becomes Unavailable "seed authorization unavailable". Refused Configuration becomes Invalid "seed authorization refused: Configuration"; any other Refused becomes Invalid "seed authorization refused". | B | The B1 seed-ABSENT authorization isn't usable | `NRS::changed_errors_remain_changed_at_the_b_to_k_seam` (`tp/no_reader_sources_tests.rs:775`; `:792-809`); `NRS::authorizer_refuses_nonempty_current_and_replacement_with_b1_configuration` (`:2259`; `:2292`) | No (now). Once qualified, this seam is S8's only closure source (`readiness:267`); which arm it takes is Unknown. |
| B-09 | (authorizer checks) | — | Invalid "C4 binds different seed authorization bytes" (`tp/no_reader_sources.rs:1557-1561`); Changed "custody changed during authorization" (`:1566-1570`) | B | The C4 and seed authorizations disagree, or custody moved | `NRS::authorizer_compares_c4_seed_authorization_before_inventory_reload` (`tp/no_reader_sources_tests.rs:2299`) | No (now); Unknown once qualified |
| B-10 | `closure_outcome` (the translation) | — | `tp/no_reader_sources.rs:1462-1473`, then `fs/closure_adapter.rs:24-34` | B, then K | Every B outcome reaches the driver as Pending | `NRS::changed_errors_remain_changed_at_the_b_to_k_seam` (`tp/no_reader_sources_tests.rs:775`) | No (now); Yes once qualified: every B outcome takes this path |
| B-11 | `InvalidHistory`: "C4 expected suffix-live" or "C4 suffix stage differs from staged arguments" | — (the staged run makes it 409 `qualification_missing`, WK-43) | `tp/no_reader_sources.rs:1745-1761` (`verify_campaign_c4`, the `C4Expected::StagedSuffix` arm added by batch 51) | B (CR-I8-1 pre-claim C4) | The live C4 stage isn't suffix-live, or its operation, attempt or fence differs from the trusted staged arguments | `NRS::staged_suffix_checks_trusted_stage_scope_and_reservation_without_writes` (`tp/no_reader_sources_tests.rs:1843`); `NRS::staged_suffix_claim_must_match_both_staged_attempt_and_fence` (`:2054`) | No (now): S8 runs no staged `work` yet. A staged `work` reaches it in production (`verify_stage`, `tp/suffix_context.rs:380-398`), before G, as WK-43. |
| B-12 | `live_transfer_target`: Changed "retained Transfer intent changed", "Transfer target binding is missing" or "Transfer target or lifecycle generation changed"; InvalidHistory "no-readers custody requires an authentic Transfer" | — | `tp/no_reader_sources.rs:1109-1134`, shared by `live_transfer` (`:1231`) and the `StagedSuffix` arm (`:1762`) | B | The retained Transfer intent or its target binding changed, or the operation isn't a Transfer | `NRS::custody_reloads_journal_highwater_slot_target_l_and_cancellation` (`tp/no_reader_sources_tests.rs:409`); `NRS::staged_suffix_checks_trusted_stage_scope_and_reservation_without_writes` (`:1843`) | No (now), as B-11. Then Yes, before G (WK-43), on a concurrent change or corruption. |
| B-13 | `verify_suffix_stage`: Unreadable "landed Transfer is missing"; InvalidHistory "C4 suffix scope differs from the held Transfer"; the reservation resolution's errors (through `source_error`) and `compare_product`'s refusals | — | `tp/no_reader_sources.rs:1136-1172`, shared by the `StagedSuffix` (`:1763`) and `SuffixLive` (`:1796`) arms | B | The landed Transfer is missing, the C4 scope isn't the held Transfer's, or the retained reservation product differs | `NRS::staged_suffix_missing_landed_transfer_is_unreadable_without_writes` (`tp/no_reader_sources_tests.rs:2011`); `NRS::staged_suffix_checks_trusted_stage_scope_and_reservation_without_writes` (`:1843`) | No (now), as B-11. Then Unknown. |
| B-14 | `consume_c4_invocation`: Unreadable "invalid C4 invocation identifier or live reference"; InvalidHistory "C4 invocation journal is bound to another stage or has no exact readback" | — | `tp/no_reader_sources.rs:1576-1616`, after every check (`:1802`). The record is create-only (`Cond::Create`), then read back exactly: a same-stage retry adopts it, a different stage refuses without writing. | B | The invocation was consumed by another stage, or its record doesn't read back exactly | `NRS::staged_suffix_consumes_once_then_live_verification_adopts_exact_readback` (`tp/no_reader_sources_tests.rs:1915`) | No (now), as B-11. Then Yes, on a retry with another stage (WK-43). |

#### 4.3.9 K: closure (`ra/closure/production.rs`, `fs/closure_adapter.rs`)

K's `pending` (`fs/closure_adapter.rs:24-34`) translates every `ClosureError`: Invalid becomes `PortError::Pending` Invalid, Changed becomes Pending Changed, and Unavailable becomes Pending Unreadable, each with the subject "K3: <subject>". The driver returns them as E5-13, or E5-33 if Invalid. **K's only terminal refusal is K-01**, which only an unwired adapter raises. Since batch 61 lane I's `Replay` builds K's adapter in production and adds only Pending (I-06 to I-08).

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| K-01 | `qualification_missing` | 409 | `fs/closure_adapter.rs:16-22` (`unavailable`: "DD-009 E7: no verified K3 backend was supplied") | K | No verified K3 backend was supplied: an unwired adapter (`fs/closure_adapter.rs:50-52`) | `SUF::closure_adapter::tests::missing_qualification_refuses_without_effects` (`fs/closure_adapter.rs:256`; `:283`) | No: production builds K's adapter with `ClosureAdapter::verified`, at `fs/production.rs:368`; only a test builds an unwired one (`fs/closure_adapter.rs:274`). |
| K-02 | `ClosureError::Invalid`, becoming Pending Invalid "K3: …" | — (Pending) | `ra/closure/production.rs:163`, `:181`, `:197`, `:202`, `:208`, `:236`, `:297`, `:443`, `:484`, `:491`, `:506`, `:540`, `:547`, `:558`, `:565`, `:573`, `:584`, `:689`; translated at `fs/closure_adapter.rs:26` | K | K3 evidence is invalid | `SUF::closure_adapter::tests::k3_unknowns_remain_explicit_pending_reasons` (`fs/closure_adapter.rs:289`; `:291-296`); `KP::absent_refuses_holds_and_ambiguous_checkpoint_settles_without_them` (`ra/closure/production_tests.rs:620`); `KP::archive_object_digests_and_etag_read_bound_are_enforced` (`:1258`) | No (now); Unknown once qualified |
| K-03 | `ClosureError::Changed`, becoming Pending Changed "K3: …" | — (Pending) | `ra/closure/production.rs:115`, `:130`, `:154`, `:251`, `:270`, `:287`, `:303`, `:333`, `:340`, `:365`, `:370`, `:431`, `:448`, `:511`, `:607`, `:612`, `:617`, `:627`, `:632`, `:637`, `:673`, `:694`, `:704`, `:718`, `:725`, `:734`, `:745`, `:763`, `:768`; the adapter at `fs/closure_adapter.rs:91`, `:102`, `:162`, `:176-177`, `:186-187`, `:194` | K | K3 evidence changed between reads | `SUF::closure_adapter::tests::k3_unknowns_remain_explicit_pending_reasons` (`fs/closure_adapter.rs:289`; `:292`); `SUF::closure_adapter::tests::replay_installs_resource_owner_but_never_turns_missing_sources_into_prepared` (`:302`; `:344`, `:349`); `KP::absent_inputs_fail_closed_without_startup_and_pass_each_error_through` (`ra/closure/production_tests.rs:988`); `KP::no_readers_seam_passes_each_authorizer_error_through_unchanged` (`:482`) | No (now); Yes once qualified, on a concurrent change |
| K-04 | `ClosureError::Unavailable(SOURCES)`: "authenticated closed selection/work/root inventory unavailable" | — (Pending Unreadable) | The constant is at `ra/closure/production.rs:19`; used at `:426`, `:435`, `:586`, `:592`, `:604`, `:657`, `:668` | K | The closed selection, work and root inventory sources aren't supplied | `KP::absent_verification_is_unavailable_without_authorizer_and_reader_sources_refuse` (`ra/closure/production_tests.rs:784`) | No (now). Once qualified, reached whenever these sources are absent; whether production wires them for S8 is Unknown. |
| K-05 | `ClosureError::Unavailable(AUTHORIZATION)`: "B-to-K verified seed ABSENT and live C4 seam unavailable" | — (Pending Unreadable) | The constant is at `ra/closure/production.rs:20`; used at `:504` | K | The B-to-K seed and live C4 seam aren't supplied | `KP::absent_verification_is_unavailable_without_authorizer_and_reader_sources_refuse` (`ra/closure/production_tests.rs:784`) | No (now). Once qualified, reached unless production supplies the B-to-K seam, which is S8's only closure source (`readiness:267`). |
| K-06 | `ClosureError::Unavailable`: "complete archive object references" | — (Pending Unreadable) | `ra/closure/production.rs:382`, `:575-577` | K | The archive object references are incomplete | none found (the pin-finder matches code literals, not subjects) | No (now); Unknown once qualified |
| K-07 | `ClosureError::Unavailable`: "authenticated reader serving identity" | — (Pending Unreadable) | `ra/closure/production.rs:646-648` | K | The reader serving identity isn't authenticated | none found | No (now); Unknown once qualified (S8 has no reader, `readiness:264`) |
| K-08 | `ClosureError::Unavailable`: "live exact E4 route and slot receipt" | — (Pending Unreadable) | `ra/closure/production.rs:660-662` | K | The E4 route and slot receipt aren't available | none found | No (now); Unknown once qualified |
| K-09 | `ClosureError::Unavailable` (store errors) | — (Pending Unreadable) | `ra/closure/production.rs:173`, `:245`, `:249`, `:267`, `:271`, `:285`, `:325`, `:338`, `:363`, `:397`, `:404`, `:530`, `:551`, `:563`, `:701`, `:705`, `:723`, `:738`; "adapter startup" at `fs/closure_adapter.rs:131`, `:184` | K | K3 store reads failed | none found that is specific to these sites | No (now); Yes once qualified, on a store fault |
| K-10 | `AbsentPlanInputs` errors: `ClosureError::Changed`, `ClosureError::Unavailable` or `ClosureError::Invalid`, becoming Pending | — (Pending) | PB's view, which `ClaimedInvocation::absent_plan_inputs` builds (`tp/trusted_invocation.rs:1270-1275`; `tp/absent_inputs.rs:18-26`). Changed: `target_route` at another epoch (`tp/absent_inputs.rs:82-84`), `control_generation` once the slot no longer holds (`:90-92`), and `live_route` (`:96-131`: the slot `:98-100`, no published receipt `:110`, no record `:114`, another receipt `:119`, readers `:123`). Unavailable: the control state can't be read (`:41`). Invalid: the operations scope (`:72-74`); otherwise `roster` passes B's `no_reader_roster` outcome through (`:75`). | K (item 8's PB view) | K's ABSENT plan inputs no longer hold for the claimed transfer, can't be read, or B's roster refuses. Before publication `live_route` is Changed, as K3 expects, and `Objects::read()` rejects some receipt faults first, as Unavailable (`scope:1430-1434`). Every error keeps custody (`tp/trusted_invocation.rs:1405-1407`). Since batch 58 this replaces the scaffold's `ClosureError::Unavailable(UNWIRED)`, deleted with its pin (`scope:1472`). | `TI::item8_k_absent_plan_inputs_are_the_claimed_invocations` (`tp/trusted_invocation_tests.rs:1247`; `:1256-1259`, `:1264-1267`), through the accessor. PB's, over `absent_inputs` directly: `AI::target_route_refuses_epochs_above_below_and_absent` (`tp/absent_inputs_tests.rs:263`; `:267-270`, `:274-277`), `AI::control_generation_refuses_each_slot_mismatch` (`:328`; `:333-339`), `AI::control_generation_read_fault_is_unavailable` (`:344`; `:350-353`), `AI::live_route_requires_a_receipt` (`:357`; `:359-362`, `:375-378`), `AI::live_route_refuses_each_slot_mismatch` (`:393`; `:399-402`), `AI::live_route_refuses_a_reader_in_either_routing_mode` (`:407`; `:426-429`), `AI::live_route_rejected_receipt_documents_are_unavailable` (`:434`; `:445-448`), `AI::live_route_read_fault_is_unavailable` (`:453`; `:460-463`) and `AI::roster_passes_b_errors_through` (`:237`; `:246-247`) | No (now): since batch 61 only `ProductionPorts::new` calls `absent_plan_inputs()` outside tests (`fs/production.rs:232`; I-06 to I-08), and G refuses first in production (WK-45). Yes once qualified, on a concurrent change or a control-store fault, as K-03 and K-09. |

#### 4.3.10 V: image quarantine (`iq/production.rs`, `iq/records.rs`)

V's outcomes are `Unknown` categories. They reach the driver as `PortError::Pending` with the same category (the mapping is at `iq.rs:20-27` and `iq/production.rs:147-163`), and the driver returns them as E5-13, or E5-33 if Invalid. **V has no terminal refusal.**

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| V-01 | Pending Missing: "V: E's membership is not sealed (producer 1): <detail>" | — (Pending) | `iq/production.rs:204-207`, `:235-247`, `:255-260` (the rounds and assess paths) | V | E's membership isn't sealed | `IQP::empty_real_membership_is_producer_named_pending` (`iq/production_tests.rs:917`; `:945-948`); `IQP::missing_fleet_membership_is_pending_not_an_empty_roster` (`:1210`; `:1215`) | No (now); Unknown once qualified |
| V-02 | `Unknown::Changed` (the successor epoch or roster) | — (Pending) | `iq/production.rs:209-211`, `:221-229` | V | The successor epoch doesn't match | `IQP::successor_epoch_mismatch_is_changed_before_membership_effects` (`iq/production_tests.rs:369`) | No (now); Unknown once qualified |
| V-03 | Pending Missing: "V: producer 1: suffix custody" | — (Pending) | `iq/production.rs:261-263` | V | The suffix custody is missing | none found | No (now); Unknown once qualified |
| V-04 | Pending: "V: round custody or inventory" | — (Pending) | `iq/production.rs:264-294` | V | The round's custody or inventory doesn't match | `IQP::assess_requires_the_requested_round_and_a_live_record_ownership_check` (`iq/production_tests.rs:431`); `IQP::assess_binds_the_record_lifecycle_reservation_to_the_identity` (`:1714`) | No (now); Unknown once qualified |
| V-05 | Pending Missing: "exact root observation" (producer 4) | — (Pending) | `iq/production.rs:299-313` (`inaccessible_members`) | V | An inaccessible old volume can't be observed, so it stays Unknown | `IQP::inaccessible_member_pending_names_nonce_volume_and_producer` (`iq/production_tests.rs:905`; `:912-913`); `IQP::faithful_real_rounds_assess_each_member_as_pending_and_recheck_custody` (`:647`; `:684`); through `production::run`: `SCX::d3_a_qualified_run_drives_e5_from_t_to_classification` (`tp/suffix_context_tests.rs:284`; the only reason is producer 4's Missing, `:344-350`) | No (now). **Yes once qualified: always Pending, by design** (`PRD:3467-3475`; the `aca-old-volume-closure` gate). |
| V-06 | Changed: "V: volume not in sealed membership" | — (Pending) | `iq/production.rs:314-319` | V | The volume isn't in the sealed membership | none found | No (now); Unknown once qualified |
| V-07 | (`Unknown` category mapping) | — (Pending) | `iq.rs:20-27`; `iq/production.rs:147-163`; the records' Persistence returns at `iq/records.rs:139`, `:230`, `:255-261`, `:289-334` | V | Each records error keeps its own Unknown category | `IQP::all_unknown_categories_remain_distinct_pending_reasons` (`iq/production_tests.rs:1225`; `:1231-1232`) | No (now); Yes once qualified, on a records-store fault |
| V-08 | `RoundSources`: Missing views | — (Pending) | `iq/production.rs:346-351`, `:356-358`, `:360-363`, `:368-370`, `:376-379`, `:382-385` | V | A round-source view isn't provided | none found | No (now); Unknown once qualified |
| V-09 | `SuffixCustody` errors: `Unknown::Changed`, `Unknown::Invalid`, `Unknown::Unreadable` or `Unknown::Persistence`, as Pending | — (Pending) | PC's view, which `ClaimedInvocation::suffix_custody` builds (`tp/trusted_invocation.rs:1280-1285`; `tp/suffix_custody.rs:30-39`). `live` (`tp/suffix_custody.rs:50-94`): Invalid for the operations root and the held transfer (`:57`, `:85`), Unreadable for the tenant slot (`:64`), Changed once the grant, the slot or the reservation no longer holds (`:60`, `:67`, `:76`, `:82`, `:93`). `successor` (`:96-167`): Unreadable or Invalid for the successor's claim and first head (`:105`, `:107`, `:112`, `:114`), Changed if they aren't the observed startup (`:127`), Invalid for its membership, context and nonce (`:132`, `:152`, `:159`). `expected_lifecycle` (`:186-224`): Changed for an identity that isn't the held grant's (`:194-203`), Persistence (`:221`). The ownership checks (`:228-239`, `:243-256`): Changed for a lifecycle never returned or a seal that isn't the grant's (`:235`, `:252`), then `live` again. | V (item 8's PC view) | V's custody of the claimed transfer no longer holds or can't be read: the grant, the tenant's slot, the reservation, the successor's claim and first head, or its membership. Every error is Pending, and custody stays held (`tp/trusted_invocation.rs:1426-1431`). Since batch 58 this replaces the scaffold's `UNWIRED_CUSTODY`, deleted with its pin (`scope:1472`). | `TI::item8_v_suffix_custody_is_the_claimed_invocations` (`tp/trusted_invocation_tests.rs:1277`; `:1304-1307`, `:1326`), through the accessor. PC's tests build most custody views through it too (`World::custody`, `tp/suffix_custody_tests.rs:279-283`) and assert only `is_err()`: `SCU::every_identity_ownership_mismatch_refuses_without_recording` (`tp/suffix_custody_tests.rs:359`; `:376-385`), `SCU::every_observed_startup_field_must_equal_live_receipts` (`:390`; `:410-415`, `:419-423`), `SCU::unreturned_lifecycle_and_every_changed_leaf_are_refused` (`:447`; `:466-471`), `SCU::seal_checks_exactly_its_five_ownership_fields_not_timestamp` (`:475`; `:489-492`, `:499`), `SCU::slot_release_rereservation_generation_kind_digest_and_cancellation_revoke_custody` (`:513`; through `assert_lost`, `:502-510`) and `SCU::store_faults_on_every_live_read_never_authorize` (`:638`; `:659-662`, `:678-681`) | No (now): since batch 61 only V's classification port calls `suffix_custody()` outside tests (`fs/production.rs:475`; I-09), and G refuses first in production (WK-45). Yes once qualified, on a concurrent change or a store fault, as V-07. |
| V-10 | (`committed()`) | — | `iq/production.rs:124-145`; its only callers are tests (`iq/production_tests.rs:887`, `:899`) | V | The committed projection refuses an unfenced read-back | `IQP::committed_projection_cannot_use_unfenced_read_back` (`iq/production_tests.rs:869`) | No: there is no production caller |

#### 4.3.11 G: D9 qualification (`fs/qualification.rs`)

Every G refusal is 409 `qualification_missing`. G-01 to G-06 are built by the helper `missing` (`fs/qualification.rs:484-490`), and G-10 by lane I's `unretained` (`tp/trusted_invocation.rs:890-896`) in its `LiveBindings` view of the invocation (`tp/trusted_invocation.rs:1125-1208`). Batch 65's P5 skeleton (`c26efca9`) moved the view's readers into one file per owner (`live_s2`, `live_s3` and `live_s7`), each refusing with lane I's `unauthentic` until its owner wired it, and made `artifact` the evidence reader `read_evidence` at G's 1 MiB (G-10). Batch 67 (`4d401639`) wired lane I's `authorize`, under the compiled W1b and W1a with W5's controls (G-11), S3's three readers over P4's (G-12) and the pool's `verify_s7` over P3's (G-13). Batch 68 (`97ab0ecb`) wired S2's three over P2's (G-09) and deleted `unauthentic`. Each refuses through its own module's `missing`, and reads retained evidence through `read_evidence` (G-10). Batch 61 deleted item 0's two scaffolds past G, `production::run`'s refusal and `tp/suffix_context.rs`'s `unwired`, with rows G-07 and G-08: a qualified run now drives E5 (§4.3.12), and its own refusals are WK-48, WK-55 and I-01 to I-04.

Production calls G's verifier on a staged `work` (WK-45; `tp/suffix_context.rs:348-357`), and since batch 69 through `publish_acceptance` on d9-accept, a verb this inventory doesn't cover (4.7.2). On a staged `work` it always refuses:
- `read_acceptance` refuses at the read-back while no acceptance is published (`fs/qualification.rs:617`, through `store_error`, `:1128-1130`; G-01), and nothing in production publishes one. d9-accept's `publish_acceptance` (`:532`; `tp/d9_accept.rs:130-131`) runs `check_candidate` (`fs/qualification.rs:544`) before it creates anything (`:564`, `:577`), and under the compiled draft W1b that refuses at `authorize` (G-11);
- otherwise `verify` first runs S3's provenance check (`fs/qualification.rs:728`, G-12), then `check_candidate` (`:733`), whose `authorize` (`:997`) reads the candidate's retained W1b and W1a (G-10), then refuses every candidate while the compiled W1b is a draft (G-11; `scope:1844`). Only past an approved W1b would `verify` reach S2's readers (`fs/qualification.rs:998`, `:1046`, `:1058`; G-09), then P3's S7 check (`:1076`, G-13) and P4's prerequisite and WP-B1 checks (`:1095`, `:1097`; G-12).

Without the suffix flags, `work` passes `Unqualified` (`tp/admin.rs:2363`), which refuses at `tp/transfer.rs:760-765` (WK-13). S8 runs no staged `work` yet (§4.3.2), so every G row is **No (now)**. Once it does, G refuses on every run until the D9 gate passes (`PRD:3252`; `scope:266`).

Only G-01 to G-03 and G-09 to G-13 have pins whose assertion lines were read. The other tests are mapped to a family **by name only**, and the D9 readers' own module tests (`tp/d9_readers/`) aren't mapped. `TI::item8_g_reads_the_invocations_clock_binding_and_operations_pair` (`tp/trusted_invocation_tests.rs:1388`) pins the readers that don't refuse: `now_unix_ms`, `trusted_binding` and `operations_store` (`tp/trusted_invocation.rs:1138-1154`).

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| G-01 | `qualification_missing` | 409 | `fs/qualification.rs:532-647` (`:542`, `:589`, `:617`, `:619`, `:626`, `:638`, `:647`); since batch 69, `acceptance_object`, d9-accept's read-back of the acceptance it published or adopted (`:668-691`; `:674`, `:678`, `:680`, `:683`) | G (acceptance publication and read) | The acceptance isn't published, readable or exact | `SUF::qualification::tests::unread_evidence_and_unpublished_acceptance_refuse` (`fs/qualification_tests.rs:332`; `:350`). By name: `…::positive_publish_read_verify_and_exact_retry` (`:664`), `…::contradictory_candidate_cannot_create_parallel_acceptance` (`:704`), `…::ambiguous_create_is_adopted_only_after_exact_readback` (`:1072`), `…::failed_readback_or_receipt_persistence_is_not_success` (`:1098`), `…::concurrent_publishers_adopt_one_exact_acceptance` (`:1255`). `acceptance_object`: `D9A::the_acceptance_object_is_read_back_byte_for_byte` (`tp/d9_accept_tests.rs:1163`; `:1178`, `:1187`, `:1189-1193`, `:1200`), for another operations root, no native revision and other bytes. | No (now): S8 runs no staged `work` yet. Once it does: Yes, at the read-back (`fs/qualification.rs:617`), until an acceptance is published and D9 passes. d9-accept reaches `publish_acceptance`'s own checks in production, but S8 doesn't run it yet (4.7.2). |
| G-02 | `qualification_missing` | 409 | `fs/qualification.rs:701-746` (`:710`, `:717`, `:726`, `:739`), `:1106` | G (verify and live bindings) | A live source is unavailable or revoked, or the binding changed | `SUF::qualification::tests::each_unavailable_or_revoked_live_source_refuses` (`fs/qualification_tests.rs:726`; `:748`). By name: `…::binary_image_and_platform_are_rechecked_after_publication` (`:769`), `…::expiry_and_not_yet_valid_refuse_including_exact_retries` (`:872`) | No (now): S8 runs no staged `work` yet. Once it does: only after an acceptance is published, since G-01 refuses first; then Yes until D9 passes. |
| G-03 | `qualification_missing` | 409 | `fs/qualification.rs:829-875` (`:848`, `:860`, `:870`, `:875`); `check_root` at `:1113` | G (binding, principal, identity and store scope) | The scope, principal, identity or root isn't the trusted one | `SUF::qualification::tests::foreign_resource_group_refuses` (`fs/qualification_tests.rs:401`; `:406`); `…::amendment2_every_store_is_the_resolved_form_and_keyed` (`:414`; `:455`). By name: `…::trusted_context_cannot_be_selected_by_record_or_invocation` (`:799`), `…::unauthenticated_or_wrong_acceptor_and_root_refuse` (`:1029`), `…::key_length_frames_prevent_ambiguous_scope_concatenation` (`:1151`) | No (now): S8 runs no staged `work` yet. Once it does: only after an acceptance is published, since G-01 refuses first; then Yes until D9 passes. |
| G-04 | `qualification_missing` | 409 | `fs/qualification.rs:937`, `:950`, `:958` | G (digests and artifacts) | A retained digest or artifact differs or is missing | By name: `SUF::qualification::tests::changed_or_missing_retained_evidence_refuses_every_invocation` (`fs/qualification_tests.rs:686`) | No (now): S8 runs no staged `work` yet. Once it does: only after an acceptance is published, since G-01 refuses first; then Yes until D9 passes. |
| G-05 | `qualification_missing` | 409 | `fs/qualification.rs:963-1106` (`:993`, `:1003`, `:1012`, `:1020`, `:1049`, `:1056`, `:1072`, `:1091`) | G (candidate) | The candidate's S7 counts, build, provenance, capacity, C4 or approvals don't hold | By name: `SUF::qualification::tests::c4_foundation_binding_and_seed_approval_are_checked` (`fs/qualification_tests.rs:897`), `…::invalid_s7_counts_build_and_provenance_refuse_before_publication` (`:931`), `…::capacity_measurement_and_target_cannot_be_mixed` (`:997`), `…::malformed_scope_prerequisites_and_missing_approvals_refuse` (`:1167`), `…::suffix_stage_is_consumed_but_cannot_publish_seed_acceptance` (`:1213`) | No (now): S8 runs no staged `work` yet. Once it does: only after an acceptance is published, since G-01 refuses first; then Yes until D9 passes. |
| G-06 | `qualification_missing` | 409 | `fs/qualification.rs:776-805`, `:1128-1129`, `:1141` | G (record and store) | The store record, receipt or provenance is missing | By name: `SUF::qualification::tests::missing_store_record_receipt_or_provenance_never_qualifies` (`fs/qualification_tests.rs:847`) | No (now): S8 runs no staged `work` yet. Once it does: only after an acceptance is published, since G-01 refuses first; then Yes until D9 passes. |
| G-09 | `qualification_missing` | 409 | S2's `live_s2`, over P2's readers, which refuse through P2's `missing` (`tp/d9_readers/capacity.rs:44-51`; `tp/d9_readers/runtime.rs:17` imports it). Batch 68 (`e5afb5f9`) wired them; until then lane I's deleted `unauthentic` refused here. The view delegates `runtime`, `capacity_file` and `verify_capacity` (`tp/trusted_invocation.rs:1126-1128`, `:1130-1132`, `:1193-1199`). Each first resolves P2's successor at G's call point, afresh from the authority pair (`successor`, `tp/trusted_invocation_live_s2.rs:141-149`; `tp/d9_readers/capacity.rs:118-205`), which refuses before w0's claim (pending). At `work`'s call point a retained capacity file is refused (`retained_file`, `tp/trusted_invocation_live_s2.rs:153-160`). `runtime` (`:50-52`, through `runtime_of`, `:56-77`) runs P2's `read_image_receipt` at W1b's image-receipt locator under the evidence prefix (`tp/d9_readers/runtime.rs:144-158`), then `runtime_observation` over this process (`:212-255`). `capacity_file` (`tp/trusted_invocation_live_s2.rs:80-88`) runs P2's `capacity_bytes` (`tp/d9_readers/capacity.rs:102-111`). `verify_capacity` (`tp/trusted_invocation_live_s2.rs:95-106`, through `verify_listed`, `:110-129`) runs P2's `verify_capacity` (`tp/d9_readers/capacity.rs:228-305`) under the compiled W1b's approved records, after the candidate's retained measurement and approved record are read (G-10). | G (S2's `live_s2`, over P2's readers) | The successor isn't resolved at G's call point (no claim yet: pending); W7's image receipt isn't retained, or isn't this campaign's and candidate's, or the running executable isn't its, or the claimed member's; the capacity file isn't the retained one, or the claimed member's; or the retained measurement and approved record don't generate the file, the approved record isn't listed in the compiled W1b, or the claim is in the future | The item-8 table's S2 rows (`tp/trusted_invocation_tests.rs:1574-1585`, `:1601-1605`, `:1617-1629`): this fixture retained no W7, and its record has no claim at its epoch. `TI2::capacity_file_is_the_retained_file_only_at_publication_in_mode_a` (`tp/trusted_invocation_live_s2_tests.rs:399`; `:427-431`); `TI2::runtime_observes_the_running_executable` (`tp/trusted_invocation_live_s2_tests.rs:453`; `:471-480`); `TI2::runtime_reads_w7_at_its_locator_for_the_binding` (`tp/trusted_invocation_live_s2_tests.rs:488`; `:504`, `:508-511`, `:520-523`, `:533-536`); `TI2::runtime_in_mode_b_is_the_claimed_members_executable` (`tp/trusted_invocation_live_s2_tests.rs:544`; `:563-566`); `TI2::verify_capacity_reads_the_retained_evidence_under_the_compiled_w1b` (`tp/trusted_invocation_live_s2_tests.rs:575`; `:589-592`, `:603-610`); `TI2::verify_capacity_in_mode_b_checks_the_claim_against_the_trusted_clock` (`tp/trusted_invocation_live_s2_tests.rs:617`; `:623-626`). Each asserts 409 `qualification_missing` and the message (`tp/trusted_invocation_live_s2_tests.rs:128-136`). | No (now): S8 runs no staged `work` yet. In `verify`, S2's `runtime` comes right after `authorize` (`fs/qualification.rs:997-998`), so it is reached only once an acceptance is published and an approved W1b is compiled in (G-11); then Yes, until D9 passes. Under the draft W1b, `verify_capacity` would refuse too: it lists no approved record (`tp/trusted_invocation_live_s2_tests.rs:589-592`). |
| G-10 | `qualification_missing` | 409 | `tp/trusted_invocation.rs:890-896` (`unretained`), raised by the evidence reader `read_evidence` (`tp/trusted_invocation.rs:707-731`) when the reference isn't a bounded content address (`:711-716`), the read fails (`:718-721`), the ETag isn't the retention revision (`:722-724`), or the bytes aren't the reference's (`:725-729`); and by `verify_target` (`:1174-1183`). `artifact` is `read_evidence` at G's 1 MiB (`:1134-1136`). Since batch 67 the wired readers read through it too: `authorize_under`'s two retained policies, through `artifact`, naming the candidate's field (`:750-760`; G-11), and S3's `verify_prerequisite` and S7's `verify_s7` at their readers' bounds (G-12, G-13): 1 MiB, or 64 MiB for a raw job log (`tp/d9_readers/s7.rs:15-16`). Since batch 68 S2's readers read through `artifact` too (G-09): `verify_capacity` the candidate's retained measurement and approved record (`tp/trusted_invocation_live_s2.rs:117-118`), and every reader, at d9-accept's publication call point, the retained capacity file (`:153-160`). Its clamp (`tp/trusted_invocation.rs:708-710`), a read above the raw job log's 64 MiB, can't fire: no reader asks for more. | G (lane I's `LiveBindings` view) | A retained artifact isn't the content-addressed, retained bytes its reference names, or the archive target isn't the bytes `connect` read | `TI::item8_g_reads_an_artifact_only_at_its_revision_and_digest` (`tp/trusted_invocation_tests.rs:1408`; `:1452`, `:1459`, `:1472`, `:1482`, `:1486`, `:1495-1498`); `TI::item8_g_verifies_the_target_against_the_bytes_connect_read` (`tp/trusted_invocation_tests.rs:1505`; `:1525`); `TI::p5_g_reads_evidence_within_the_callers_bound` (`tp/trusted_invocation_tests.rs:3091`; `:3097`, `:3100-3119`, `:3121-3125`); the item-8 table's `authorize` and `verify_s7` rows (`tp/trusted_invocation_tests.rs:1591-1595`, `:1606-1610`, `:1617-1629`); `TI::p5_authorize_checks_both_retained_policies_and_w5s_markers`'s unretained policies (`tp/trusted_invocation_tests.rs:3180`; `:3208-3219`); `TI3::p5_s3_prerequisite_reads_through_gs_evidence_reader_at_each_bound` (`tp/trusted_invocation_live_s3_tests.rs:437`; `:455-468`); `TI7::raw_log_retention_revision_is_enforced` (`tp/trusted_invocation_live_s7_tests.rs:271`; `:275-278`); `TI7::raw_log_missing_from_evidence_refuses_even_when_in_archive` (`tp/trusted_invocation_live_s7_tests.rs:282`; `:300-303`); `TI2::capacity_file_is_the_retained_file_only_at_publication_in_mode_a` (`tp/trusted_invocation_live_s2_tests.rs:399`; `:417-425`); `TI2::verify_capacity_reads_the_retained_evidence_under_the_compiled_w1b` (`tp/trusted_invocation_live_s2_tests.rs:575`; `:596-599`) | No (now), as G-09. In `verify`, first at `authorize`'s two retained reads (`fs/qualification.rs:997`), before P1's checks (G-11). Then Unknown: a missing or tampered artifact. |
| G-11 | `qualification_missing` | 409 | `tp/trusted_invocation.rs:743-774` (`authorize_under`), which the view's `authorize` (`:1166-1172`) calls with the compiled W1b and W1a (`ACCEPTOR_POLICY`, `:909`; `PRODUCER_POLICY`, `:914`). In order: the candidate's retained W1b and W1a, read through `artifact` (`:750-760`; G-10, naming the field); P1's `authorize` (`tp/d9_readers/authorize.rs:10-70`, through `missing`, `:104-110`), which refuses a draft compiled W1b first (`:19-21`), then a retained copy that isn't the compiled bytes, or an empty compiled W1a (`:22-34`), then the campaign's domain, resource group, S7 repository or run actor (`:35-62`) and the acceptor (`:63-68`); then W5's `check_controls` (`tp/d9_readers/controls.rs:8-20`): the evidence prefix (`:34-39`), the campaign-ended marker (`:14-18`), then `check_not_revoked` (`:22-32`) at P4's `revocation_marker`, each marker read by `absent` (`:41-47`), through `missing` (`:49-55`). | G (`authorize`: P1's check and W5's controls, in lane I's view) | The compiled W1b isn't approved; a retained policy isn't its compiled bytes; the campaign's domain, resource group, S7 repository or run actor isn't W1b's; the acceptor isn't drv under W1b's authentication kind; or a campaign-ended or revocation marker is present or unreadable | `TI::p5_authorize_checks_both_retained_policies_and_w5s_markers` (`tp/trusted_invocation_tests.rs:3180`; `:3186`, `:3188-3194`, `:3196-3207`, `:3221-3239`); `TI::p5_authorize_is_under_the_compiled_draft_policy` (`tp/trusted_invocation_tests.rs:3248`; `:3251-3257`); the item-8 table's `authorize` row (`tp/trusted_invocation_tests.rs:1591-1595`, `:1617-1629`), which refuses at the retained W1b's read (G-10) | No (now), as G-09. In `verify`, at `check_candidate`'s first `authorize` (`fs/qualification.rs:997`), past S3's provenance check (G-12); `verify` calls it again after the qualification (`:1100`). Once an acceptance is published: Yes, on every candidate while the compiled W1b is a draft (`scope:1844`), then until D9 passes. |
| G-12 | `qualification_missing` | 409 | S3's `live_s3`, over P4's readers, each refusing through its module's `missing`. `acceptance_provenance` (`tp/trusted_invocation_live_s3.rs:44-58`) runs P4's `acceptance_provenance` (`tp/d9_readers/provenance.rs:47-69`): G's acceptance key for the binding, the name under the trusted operations root (`:53-58`), then W5's revocation marker (`:59-68`; `revocation_marker`, `:77-92`; `missing`, `:94-100`). `verify_prerequisite` (`tp/trusted_invocation_live_s3.rs:62-86`) runs P4's `verify_prerequisite` under the compiled W1b (`tp/d9_readers/prerequisite.rs:94-181`, which refuses a draft W1b at `:105-107`; `missing`, `:183-189`), reading through `read_evidence` (G-10). `verify_wp_b1` (`tp/trusted_invocation_live_s3.rs:91-101`) runs P4's `verify_wp_b1` over the invocation's sets, the trusted binding's scope and the target bytes `connect` read (`tp/d9_readers/wp_b1.rs:43-72`; `missing`, `:74-80`). The view's readers are at `tp/trusted_invocation.rs:1156-1164`, `:1185-1191` and `:1205-1207`. | G (S3's `live_s3`, over P4's readers) | The acceptance isn't the binding's under the trusted operations root, or it is revoked; a prerequisite isn't the compiled W1b's, or its retained evidence doesn't hold; or the seed origin's no-readers authorization isn't the candidate's WP-B1 | The item-8 table's three S3 rows (`tp/trusted_invocation_tests.rs:1586-1590`, `:1596-1600`, `:1611-1615`, `:1617-1629`): G's acceptance key refuses the fixture's binding, outside G's S8 domain, with G-03's message (`check_binding`, `fs/qualification.rs:848-850`); the compiled W1b is a draft; and there is no seed authorization. `TI3::p5_s3_provenance_reads_the_markers_in_the_evidence_pair_under_its_prefix` (`tp/trusted_invocation_live_s3_tests.rs:228`; `:261-265`); `TI3::p5_s3_provenance_checks_the_name_g_read_back` (`tp/trusted_invocation_live_s3_tests.rs:271`; `:284-288`); `TI3::p5_s3_prerequisite_reads_the_compiled_acceptor_policy` (`tp/trusted_invocation_live_s3_tests.rs:408`; `:420-429`); `TI3::p5_s3_wp_b1_binds_the_target_bytes_the_invocation_connected_with` (`tp/trusted_invocation_live_s3_tests.rs:187`; `:195-199`). Passing: `TI3::p5_s3_wp_b1_verifies_the_chain_of_the_invocations_scope_and_target` (`tp/trusted_invocation_live_s3_tests.rs:156`) and `TI3::p5_s3_wp_b1_reads_the_trusted_bindings_scope_not_the_candidates` (`:166`) | No (now), as G-09. `acceptance_provenance` is `verify`'s first check once an acceptance is published (`fs/qualification.rs:728`): then Yes, until D9 passes. `verify_prerequisite` and `verify_wp_b1` (`:1095`, `:1097`) come only after `authorize` (G-11) and S2's readers (G-09) pass. |
| G-13 | `qualification_missing` | 409 | `tp/trusted_invocation_live_s7.rs:29-50` (`verify_s7`), which the view delegates (`tp/trusted_invocation.rs:1201-1203`): P3's `verify_s7_result` (`tp/d9_readers/s7.rs:191-318`, through `missing`, `:26-32`), under the compiled W1b's repository and `s7` section (`acceptor_policy`, `tp/trusted_invocation.rs:917-919`), reading through `read_evidence` (G-10) at P3's bounds: `MAX_JSON`, 1 MiB, for the W2 result and the raw run and job objects, and `MAX_LOG`, 64 MiB, for the raw job log (`tp/d9_readers/s7.rs:15-16`). | G (the pool's `live_s7`, over P3's reader) | The retained S7 evidence doesn't hold: the W2 result, run, job or raw job log isn't the compiled W1b's repository, workflow and job, a required case is missing or not ok, or the W2 head isn't the candidate's commit | The item-8 table's `verify_s7` row (`tp/trusted_invocation_tests.rs:1606-1610`, `:1617-1629`), which refuses at the retained W2 result's read (G-10); `TI7::expectation_pins_w1b_job_and_workflow` (`tp/trusted_invocation_live_s7_tests.rs:239`; `:249-252`); `TI7::expectation_requires_every_w1b_case` (`tp/trusted_invocation_live_s7_tests.rs:257`; `:264-267`); `TI7::w2_head_sha_must_match_candidate_commit` (`tp/trusted_invocation_live_s7_tests.rs:307`; `:312-315`). Passing: `TI7::complete_w1b_graph_uses_evidence_store_and_exact_bounds` (`tp/trusted_invocation_live_s7_tests.rs:202`) and `TI7::log_above_one_mib_passes_at_sixty_four_mib` (`:228`) | No (now), as G-09. In `verify`, only after `authorize` (G-11) and S2's readers (G-09) pass (`fs/qualification.rs:1076`); then Yes, until D9 passes. |

The wire and format tests of `fs/qualification_tests.rs` aren't mapped to a family: `item0_the_d9_wire_parses_and_re_encodes` (`fs/qualification_tests.rs:162`), `item0_every_d9_literal_is_closed` (`:170`), `item0_the_d9_wire_denies_unknown_fields_and_other_prerequisite_counts` (`:201`), `amendment2_the_binding_has_no_incarnation_or_storage_arm_id` (`:255`), `acceptance_key_excludes_candidate_evidence_and_build` (`:388`) and `canonical_wire_rejects_duplicate_unsafe_null_and_noncanonical_bytes` (`:1124`).

#### 4.3.12 I: the production run (`fs/production.rs`)

Batch 61 wired lane I's production run (`scope` §16). Past G, `QualifiedSuffixRunner::run` resolves T's reservation (WK-55) and both contexts (WK-48), then calls `production::run` (`fs/production.rs:529-555`), its only caller outside tests (`tp/suffix_context.rs:224`). `run`:
1. checks the startup context against the identity and G's measurement (I-01);
2. builds E5's ports over the claimed invocation, `ProductionPorts::new` (`fs/production.rs:185-269`; I-02, I-03);
3. unless cancellation was requested (`fs/production.rs:547`), takes the guard's and the control state's suffix owner over (I-04) before E5's driver dispatches anything;
4. runs E5's driver (`fs/production.rs:554`), whose refusals are E5-12 and whose Pending is E5-13 or E5-33.

K's replay and V's classification are built when E5 first reaches them (I-06 to I-09), and R's plan digest re-reads S, A and K3 (I-10). I-05 is the take-overs' mapping to an `ApiError`. These rows have their own prefix because `production::run` is a layer between `work`'s runner and E5's driver; the runner's own steps stay in the WK table (WK-47, WK-48, WK-53 to WK-55).

**S8.** In production G refuses first (WK-45), so nothing here runs: every row reads **No (now)**, and the clause after it reads a qualified run. The production clock can't fail, so `now_unix_ms()?` (`fs/production.rs:258`, `:551`) isn't a row (4.7.2).

| ID | Code | HTTP status | Raised at (file:line, function) | Lane / layer | Meaning | Pinning tests | S8 bootstrap reachable? |
|---|---|---|---|---|---|---|---|
| I-01 | `operation_state_invalid` | 409 | `mismatch` (`fs/production.rs:107-109`), in `production::run` (`fs/production.rs:529-555`) at `:537-544`: the startup context's digest isn't the identity's `context_digest`, its measurement isn't G's, or the identity's measurement profile isn't G's. A startup context that doesn't encode refuses the same way at `:537` (`sha`, `:130-135`, through `refusal`). | I (production run) | `run` was given a startup context its identity doesn't bind, or one without G's verified measurement (S3's review L1): "the successor's startup context is not the one the suffix identity binds". Refused before any port is built: nothing is fenced or written, and custody stays held. | `TI::item8_the_production_run_needs_the_startup_context_its_identity_binds` (`tp/trusted_invocation_tests.rs:2951`; three rows `:2984-3001`, asserted at `:3017-3022`; nothing written `:3023-3031`) | No (now): G refuses first in production (WK-45). Then No by reading: the runner resolves both contexts from its own qualification (`tp/suffix_context.rs:222-223`), so they agree. |
| I-02 | `operation_state_invalid` | 409 | `ProductionPorts::new` (`fs/production.rs:185-269`), through `mismatch` (`:107-109`): the invocation's archive target bytes don't decode as a target (`:210-212`), or the owner digest doesn't encode (`:243`; `sha`, `:130-135`, through `refusal`, `:114-128`) | I (production run: E5's ports) | E5's ports can't be built: "the invocation's archive target is not a target", or "suffix evidence encoding failed". Nothing is fenced or written. | none found | No (now), as I-01. Then No by reading: `connect` parsed the same bytes as a target (`tp/trusted_invocation.rs:169`, `:440`, kept at `:527`), and the owner digest encodes two strings. |
| I-03 | `operation_request_invalid`, `operation_state_invalid` | 422, 503 | `SuffixOwned::identity` (`fs/journal.rs:82-117`: `invalid` at `:91` and `:114`, `state_invalid` at `:94` and `:101`), at `fs/production.rs:195`, in `ProductionPorts::new` | I (production run: E5's ports) | E5's suffix identity can't be built from the grant, T and the identity context, as in E5-04 and E5-05. The driver builds the same identity again (`fs/driver.rs:269`). Nothing is fenced or written. | none found through `run`; E5-04's pin covers `identity` itself | No (now), as I-01. Then Unknown, as E5-04 and E5-05: an invariant or corruption only. |
| I-04 | `suffix_resource_changed`, and the take-overs' other refusals | 409, 503 (R-22: 422) | R's take-overs, at `fs/production.rs:547-553` (`run`), through `refusal` (`:114-128`). First the handoff's: `HandoffAdapter::take_over` (`fs/route_adapter.rs:307-315`), then `Guards::take_over_suffix` (`tp/guard_suffix.rs:8-27`), which refuses through `stale` (`tp/guard_suffix.rs:71-76`) at `:16` and through `exact_suffix` (`:52-59`), and passes `held_by`'s and the guard write's codes through (R-15 to R-22). Then the route's: `RouteAdapter::take_over` (`fs/route_adapter.rs:135-143`), then `Objects::take_over_suffix` (`css.rs:284-333`), which refuses through `changed` (`css.rs:88-93`) at `:298`, `:320` and `:330`, after `check_suffix_slot` (`:335-355`; R-05, R-10), and passes the control state's codes through (WK-05 to WK-07). Both check the owner through `suffix_holds` (`fs/journal.rs:399-403`; E5-01, E5-05, E5-06). | I (production run: R's fences) | Another attempt has taken the guard or the control state's suffix fence over at a later fence, the resource changed under the take-over, or the grant is no longer the journal's. The refused attempt writes nothing. | `SCX::d3_a_takeover_fences_the_previous_attempt_out` (`tp/suffix_context_tests.rs:395`; the fenced attempt refuses 409 and writes nothing, `:419-424`). It asserts the status only: by reading, the code is `stale`'s at `tp/guard_suffix.rs:16` (R-14). The take-overs' success: `TI::item8_a_qualified_run_fences_its_resources_then_drives_e5` (`tp/trusted_invocation_tests.rs:2823`; `:2869-2879`) (behaviour) | No (now), as I-01. Then Yes, once a later stage of the same transfer has taken the suffix over (two resumers), or on a guard or control-state fault or race; Unknown otherwise. |
| I-05 | `suffix_evidence_pending`, `suffix_effect_unresolved` | 503 | `refusal` (`fs/production.rs:111-128`: `:117-121`, `:122-126`), for a take-over's or `sha`'s Pending or Unresolved error | I (production run) | Evidence pending, or an effect unresolved, where only an `ApiError` can carry it | none found | No: unreachable by reading at this tree. Both take-overs map every error to `PortError::Refused` (`fs/route_adapter.rs:142`, `:314`), and `sha` only refuses (`fs/production.rs:130-135`), so `refusal` meets only its Refused arm. R's plan digest returns `PortError` (I-10). |
| I-06 | Pending Changed, Unreadable or Invalid: "K: the successor's enrollment (<code>: <message>)" | — (Pending) | `enrollment_pending` (`fs/production.rs:79-105`), at `:356`, for the refusal of the successor's strict enrollment (`:347-355`), in `Replay::connect` (`:339-372`), when E5 first binds K (`binding`, `:385-394`) | I (production run: K's replay) | The successor's strict enrollment at T's record and the route's binding generation doesn't verify. A stale enrollment (`reader_enrollment_stale`) is Changed; a 503, or a receipt it couldn't read, is Unreadable; any other refusal is Invalid, which is definitive and logged at warn (E5-33). Custody is kept. | `SUF::production::tests::item8_enrollment_refusals_are_pending_in_their_own_category` (`fs/production_tests.rs:239`; nine cases `:241-296`, asserted at `:302-303`), over `enrollment_pending` directly | No (now), as I-01. Then Unknown: it depends on the successor's enrollment, as A-05. |
| I-07 | Pending Invalid, Changed or Unreadable: "K: the seed's ABSENT authorization is refused (…)", "… is unsupported (…)", "… changed" or "… is unreadable"; Pending Invalid: "K: the held operation is not a transfer" | — (Pending) | `NoReadersCampaign::no_readers_authorization` (`tp/trusted_invocation.rs:1311-1332`: the non-transfer arm `:1315-1320`; B's loader, `load_no_readers_authorization`, at `:1329`), through `authorization_pending` (`tp/trusted_invocation.rs:1342-1365`), at `fs/production.rs:357`, in `Replay::connect` | I (production run: K's binding) | The seed's ABSENT authorization the held transfer names (WP-B1's retained object), which K's plan binding carries, can't be loaded. B's Refused or Unsupported is Invalid, logged at warn (E5-33); its Pending Changed is Changed; any other Pending is Unreadable. Custody is kept. | `TI::item8_b_refusals_are_pending_in_their_own_category` (`tp/trusted_invocation_tests.rs:3041`; six cases `:3044-3051`, asserted at `:3054-3057`), over `authorization_pending` directly; `SCX::d3_l5_only_a_definitive_refusal_is_visible_at_warn` (`tp/suffix_context_tests.rs:701`), through `production::run`: with the authorization object removed, B refuses it `MissingAuthorization`, the run is Pending at K's binding after AdmissionConfirmed, and custody holds (`:721-725`), logged once at warn as Invalid (`:726-731`); with its read faulted once, the run is Pending Unreadable, logged at debug only (`:736-750`), and the next run reaches V's classification (`:751-752`) | No (now), as I-01. Then Unknown, as B-08: once qualified this load is on S8's only closure source (`readiness:267`), and which arm it takes depends on WP-B1's record. |
| I-08 | Pending Changed: "K: replay before its binding", "K: the operation is cancelled" | — (Pending) | `Replay::bound` (`fs/production.rs:375-381`; `:379`), called at `:293`, `:412`, `:420`, `:424`, `:428` and `:437`; K's resume (`:404-413`), which refuses a cancelled grant before it reaches K3 (`:409-411`) | I (production run: K's replay) | K's replay was asked to act before E5 bound it, or the grant's cancellation was requested. A cancelled grant never takes K3 over, so it writes nothing to K3 (S3's review L3). Custody is kept. | Behaviour, through `production::run`: `SCX::d3_a_raced_cancellation_before_the_first_run_only_settles` (`tp/suffix_context_tests.rs:446`; Pending `:454-458`, no K3 ledger `:466-467`); `SCX::d3_a_raced_cancellation_after_the_plan_never_publishes` (`:483`; `:498-501`, no K3 write `:514`). By reading, E5's resume (`fs/driver.rs:586`) meets the cancellation check in both; no test asserts the subject. | No (now), as I-01. Then the cancellation arm is Unknown, as WK-41: it needs a `cancel` of the bootstrap. The binding arm is an invariant by reading: E5 binds K (`fs/driver.rs:584`) before it resumes K3 (`:586`). |
| I-09 | Pending Missing: "V: no successor startup is bound"; Pending Invalid: "V: the successor's epoch"; Pending Invalid for E's membership | — (Pending) | `Classification::adapter` (`fs/production.rs:455-480`: `:459-463`, `:464-467`), which builds V's adapter when E5 first reaches V (`:483-499`); `EpochMembership::membership` (`:510-513`), whose `Unknown::Invalid` ("E's attempt membership") V reports as Pending Invalid "V: E's membership is not sealed (producer 1)" (V-01's path, `iq/production.rs:239-246`) | I (production run: V's classification) | V was reached before K's replay bound a successor startup, the startup's epoch is 0, or E's attempt membership can't be opened. Custody is kept. | none found | No (now), as I-01. Then Unknown: the first two are invariants by reading (E5 binds K before it classifies, and S's startup is at T's epoch, E5-15); E's membership as V-01. |
| I-10 | Pending Changed: "K3 has no reader plan", "the route plan is not fresh startup, admission and K3 evidence"; S's, A's and K's Pending passed through | — (Pending) | `Fresh::digest` (`fs/production.rs:288-317`: `:305`, `:312-314`), which is R's `PlanDigest` (`fs/route_adapter.rs:17-22`), read at `fs/route_adapter.rs:160` for every route read and publication. It re-reads S's claim, A's first head and admission, and K3's plan under E5's owner (`fs/production.rs:290-298`; K's errors through `k_pending`, `:70-77`). | I (production run: R's plan digest) | The route plan's proof isn't the digest of a fresh startup, admission and K3 checkpoint, its route isn't K3's planned route, or K3 has no plan. A re-read's own Pending passes through unchanged: since batch 61 `PlanDigest` returns `PortError`, so it stays Pending rather than refusing (E5-13). A re-read's refusal, such as S-01's, refuses, as E5-12. Nothing is published or observed, and custody holds. | Behaviour, through `production::run`: `SCX::d3_the_plan_digest_rereads_the_admission` (`tp/suffix_context_tests.rs:617`; `:622-627`; nothing observed or published, `:628-629`), A's Missing passed through; `SCX::d3_the_plan_digest_needs_the_proof_of_the_fresh_admission` (`:638`; `:646-653`), the stale proof. R's pass-through: `SUF::route_adapter::tests::route_target_is_frozen_and_requires_current_authentic_plan_evidence` (`fs/route_adapter_tests.rs:161`; `:204-217`). No test asserts a subject. | No (now), as I-01. Then Yes, on a concurrent change of S's, A's or K3's evidence, as E5-17. |

Other lane-I behaviour tests, not mapped to one row:
- `SCX::d3_a_rerun_resumes_without_new_effects` (`tp/suffix_context_tests.rs:362`): a rerun re-verifies every step and writes nothing new;
- `SCX::d3_r_cr82_1_another_route_before_publication_never_publishes` (`tp/suffix_context_tests.rs:563`): before publication, a retry given another route meets K3's plan for the first and is Pending before R (residual R-CR82-1);
- `TI::item8_a_cancelled_suffix_installs_no_fence_and_only_settles` (`tp/trusted_invocation_tests.rs:2909`; `:2932-2943`): a cancelled suffix skips the take-overs (`fs/production.rs:547`), installs no fence and is Pending.

### 4.4 Pending/held limitation

After T, a transfer ends in one of three ways. Only one of them releases custody.

1. **Terminal success.** Only `SuffixResult::Complete` leads to `end_suffix` (`tp/transfer.rs:664-678`) and then `finish_suffix` (`:689-703`), which seals the operation and releases the guard and then the slot (E6).
2. **Pending.** The driver turns both `PortError::Pending` and `PortError::Unresolved` into `Ok(SuffixResult::Pending)`, with the reason "suffix evidence pending" or "suffix effect unresolved" (`fs/driver.rs:168-196`; an Invalid Pending is logged at warn, E5-33).
   - `work` then succeeds and reports `transfer.suffix_pending` (`tp/admin.rs:2087`, `:2131`).
   - Nothing is sealed or released. Custody stays held: the guard is WriteEnabled but unreleased, the slot is Reserved, the phase-two reservation is retained, and there is no terminal (`design:266`; `fs.rs:20-27`, `:59-75`).
   - `TV::dd009_e7_i8_a_staged_run_claims_exactly_its_stage` (`tv.rs:4360`; `:4390`) asserts the same custody after a staged test runner's Pending.
   - Past G (tests only), since batch 61 a qualified run ends this way through `production::run`: `work`'s staged run is Pending with the slot reserved (`tp/trusted_invocation_tests.rs:2194-2211`), and D3's end-to-end run stops Pending at V's producer 4 with custody held (`SCX::d3_a_qualified_run_drives_e5_from_t_to_classification`, `tp/suffix_context_tests.rs:284`; `:295-296`, `:344-350`).
   - A pending classification is durable (`fs/driver.rs:722-742`).
   - K never refuses after construction: every `ClosureError` becomes Pending (`fs/closure_adapter.rs:24-34`), and every B outcome becomes a `ClosureError` first (`tp/no_reader_sources.rs:1462-1488`). Lane I's replay adds only Pending (I-06 to I-08).
3. **Refused.** A port's `ApiError` (`fs/driver.rs:170`), or `qualification_missing` from `Unqualified` (`tp/transfer.rs:760-765`), returns through `tp/transfer.rs:972-985` as an error.
   - No terminal is written, and custody stays held exactly as for Pending. The `custody` helper (`tv.rs:3712-3723`) asserts this after `qualification_missing` in `TV::dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing` (`tv.rs:4063`).
   - A `work` with the suffix flags refuses earlier, in `StagedSuffix::runner` (`tp/suffix_context.rs:300-317`; WK-26 to WK-45 and WK-49 to WK-52), before `work_with` sweeps, loads, claims or writes anything (`tp/admin.rs:2360`). Custody stays as the previous `work` left it, and only B's create-only consumption record may be written (B-14).
   - Past G (tests only), the qualified runner's `run` can refuse after the staged claim (WK-47, WK-48, WK-53 to WK-55), and so can `production::run` (I-01 to I-04). The journal names the stage, the mark is its fence, and the slot, the reservation and the guard stay held (after the route's second check, `tp/trusted_invocation_tests.rs:2683`, `:2694`). A refused take-over writes nothing (`tp/suffix_context_tests.rs:419-424`).
   - Once a suffix claim exists, generic verbs refuse `operation_suffix_only` (`tp.rs:697-702`).

**ACA old-volume closure stays Unknown, so the suffix stays Pending.**
- An inaccessible old volume can't be observed (`iq/production.rs:299-313`), so its round stays retained `Unknown`. The suffix then stays Pending with custody held (guard, slot and reservation), and the tenant's next transfer stays blocked (`PRD:3475`).
- No closure may come from ARM revision or replica GET/LIST, the Activity Log, system logs, replica absence, desired readers = 0, a higher epoch, or elapsed, lease or termination time (`PRD:3467-3474`; `design` §6.2, `:278`).
- `design` §6.1 makes "Suffix Pending" and "Custody held; second transfer blocked" the first-transfer contract (`design:265-266`).
- The consequences on Container Apps (`PRD:3478-3482`; `HA-ACA:1490-1502`):
  - the successor serves, but the bootstrap stays Pending;
  - the tenant's next `transfer` refuses 409 `lifecycle_reserved`;
  - a restart of the claimed epoch refuses `writer_authority_claimed`.
- `HA-ACA:1497-1498` cites `control_state.rs:1326-1335` and `:239-240`. At this commit, `lifecycle_reserved` is raised at `cs.rs:1341-1342`, `:1532-1533` and `:2268-2269`, with its 409 from `lifecycle_error` (`cs.rs:243-245`). Those runbook cites look stale; this inventory doesn't change the runbook.

### 4.5 Gates

Every gate below is **NOT PASSED**. Nothing in this inventory claims otherwise.

| Gate | Status | Where the repository says so |
|---|---|---|
| D9 qualification | NOT PASSED | `PRD:3252` ("production keeps refusing until S2 C, S3 B2, a trusted CR-S4-1 producer, measured capacity and S7-positive process evidence all exist"); `scope:266` ("general production stays `qualification_missing` and its gates stay NOT PASSED"); `scope:1034` ("Until both exist it refuses 409 `qualification_missing`, so in production a staged run claims nothing"); `scope:1200` ("In production G refuses"); `d9-v1:3` ("Gates stay NOT PASSED. Outside `s8-campaign`, D9 stays `qualification_missing`"); `e7-g:3` ("integration and campaign gates NOT PASSED"); `e7-g:240-242`. In code: `Unqualified` (`tp/transfer.rs:738-765`); G's refusal on a staged `work` (`tp/suffix_context.rs:348-357`, WK-45); lane I's `LiveBindings` readers (`tp/trusted_invocation.rs:1125-1208`: delegated by owner since batch 65 and, all but S2's, wired since batch 67, G-09 to G-13; `authorize` refuses every candidate while the compiled W1b is a draft, G-11); `fs.rs:25-27`. Batch 61 deleted the two scaffolds past G that refused too (G-07 and G-08 at `85ac50c8`), so a qualified run now drives E5 (§4.3.12), and the gate rests on G and `Unqualified`. (`PRD:2675`'s `qualification_missing` row is the OD-006 profile gate, a different site.) |
| S7 process qualification | NOT PASSED | `PRD:3082` ("Only S7-qualified positive process evidence counts"); `PRD:3228` ("Gates remain NOT PASSED"); `PRD:3242`; `PRD:3297` ("Gates stay NOT PASSED"); `e7-k:3-4`; `e7-s:3-5` ("Gates remain NOT PASSED"); `e7-r:395-397` |
| S8 rows | NOT PASSED | `readiness:3` ("Status: not ready for a live run"); `readiness:734` (campaign-od-006 not-passed: `qualification_missing`, `quota_unproven`, `budget_unapproved`); `readiness:745-757` (the second-transfer rows are blocked and NOT EXECUTED; S8-09 is not-passed at `:752`); `readiness:841`; `protocol:67` ("Every gate stays NOT PASSED"); `PRD:2799-2800` |
| Production C4 | NOT PASSED | `PRD:2679`, `:3440`, `:3536`, `:3573`, `:3681`, `:3751`; `scope:279` ("Production C4 stays NOT PASSED"); `e7-b:3` ("PARTIAL / NOT PASSED"), `:177`, `:319`; `d9-v1:310` ("Production C4, general production D9, ACA old-volume closure and every second-transfer row stay NOT PASSED or BLOCKED") |
| `aca-old-volume-closure` | NOT PASSED | `PRD:2680`, `:3483` ("New gate, NOT PASSED"); `scope:675`; `design:276`; `e7-v:3-4`; `HA-ACA:1480`; `d9-v1:310`; `e7-g:240-242` |

### 4.6 Dashboard hints

**How this was checked.** The test's scan at `tests/admin_tools.test.cjs:1660-1688` was replicated in Python at `20a7b268`, again at `85ac50c8`, at `8dbbbf0d`, at this branch's phase-2 part-2 tree (`34f315c3`), at its batch-67 tree (`fd132f97`) and at its batch-69 tree (`a444b359`):
- the regex at `tests/admin_tools.test.cjs:1661`, over the six files at `:1664-1665`, each cut at `#[cfg(test)] mod tests`;
- the `DEPLOY_HINTS` keys at `src/dashboard/tenant-deployments.js:70-137`, which spread `DEPLOY_BLOCKED` (`:62-68`), 70 keys in all;
- `NOT_FROM_PANEL_ROUTES` at `tests/admin_tools.test.cjs:1679-1684`, 30 codes.

The scan finds 88 distinct codes across the six files, 75 of them in the three files below. **Every one is covered** by `DEPLOY_HINTS` or `NOT_FROM_PANEL_ROUTES`, so the test's assertion at `tests/admin_tools.test.cjs:1686-1687` holds at `20a7b268`, at `85ac50c8`, at `8dbbbf0d`, at `34f315c3`, at `fd132f97` and at `a444b359`. Since `df0061aa` the scan gained one code, batch 57's `not_a_transfer` (TS-24, WK-37). It is raised in `tp/transfer.rs` and listed in `NOT_FROM_PANEL_ROUTES` (`tests/admin_tools.test.cjs:1676`, `:1681`). Batch 58 added no code to the scan: its new refusals are raised in files the test doesn't scan (`tp/successor_route.rs`, `tp/suffix_context.rs`, `tp/absent_inputs.rs`, `tp/suffix_custody.rs`, `tp/d9_accept.rs`, `tp/drv_request.rs`, `tp/d9_readers/`), or through a scanned helper (`transfer::not_landed`, WK-50). Batches 60 and 61 and D3 add none either: lane I's new codes, `suffix_evidence_pending` and `suffix_effect_unresolved` (I-05), are raised in `fs/production.rs`, and its other refusals reuse codes already listed. Batches 66 and 67 add none: batch 67's new refusals are raised in `tp/trusted_invocation.rs`, its owners' files and `tp/d9_readers/`, and batch 66's `transfer_unresolved` in the S7 barrier's control, none of which the test scans. Batch 69 adds three, `invalid_arguments`, `admin_dir_invalid` and `admin_dir_busy` (TS-01, TS-06, TS-07). Its `hold_admin_dir` raises them as `ApiError`s (`tp/admin.rs:2394-2398`, `:2406-2410`, `:2413-2417`), which the regex sees, where the command line used to raise them as strings. Batch 69 lists the first two in `NOT_FROM_PANEL_ROUTES` (`tests/admin_tools.test.cjs:1677-1680`), and `admin_dir_busy` already had a hint (`src/dashboard/tenant-deployments.js:73`). Batch 68 adds none.

**(a) Inventory codes raised in `tp.rs`, `tp/admin.rs` or `cs.rs`**

| Code | Raised in | DEPLOY_HINTS | NOT_FROM_PANEL_ROUTES |
|---|---|---|---|
| `actuator_fence_stale` | `tp.rs` | no | yes |
| `actuator_fence_unproven` | `tp.rs` | no | yes |
| `actuator_not_owner` | `tp.rs` | no | yes |
| `lifecycle_conflict` | `tp.rs` | yes | no |
| `operation_indeterminate` | `tp.rs`, through the constant `INDETERMINATE` (`tp.rs:573`), which the test's regex doesn't see | yes | no |
| `operation_input_unavailable` | `tp.rs` | yes | no |
| `operation_journal_conflict` | `tp.rs` | yes | no |
| `operation_journal_rolled_back` | `tp.rs` | yes | no |
| `operation_not_found` | `tp.rs`, `tp/admin.rs` | yes | no |
| `operation_not_terminal` | `tp.rs` | yes | no |
| `operation_request_invalid` | `tp.rs` | yes | no |
| `operation_state_invalid` | `tp.rs` | yes | no |
| `operation_store_unavailable` | `tp.rs` | yes | no |
| `operation_suffix_only` | `tp.rs` | no | yes |
| `operation_terminal` | `tp.rs`, `cs.rs` | yes | no |
| `operation_terminal_conflict` | `tp.rs`, `cs.rs` | yes | no |
| `prior_action_unknown` | `tp.rs` | yes | no |
| `admin_dir_busy` | `tp/admin.rs`: since batch 69 also as `hold_admin_dir`'s `ApiError` (`tp/admin.rs:2413-2417`), which the test's regex sees; elsewhere CLI strings | yes | no |
| `admin_dir_invalid` | `tp/admin.rs`: since batch 69 also as `hold_admin_dir`'s `ApiError` (`tp/admin.rs:2406-2410`); elsewhere CLI strings | no | yes |
| `invalid_arguments` | `tp/admin.rs`: since batch 69 also as `hold_admin_dir`'s `ApiError` (`tp/admin.rs:2394-2398`); elsewhere CLI strings, and `ApiError`s in files the test doesn't scan (`tp/d9_accept.rs`) | no | yes |
| `control_state_conflict` | `cs.rs` | yes | no |
| `control_state_generation_mismatch` | `cs.rs` | yes | no |
| `control_state_indeterminate` | `cs.rs` | yes | no |
| `control_state_invalid` | `cs.rs` | yes | no |
| `control_state_missing` | `cs.rs` | yes | no |
| `control_state_unavailable` | `cs.rs` | yes | no |
| `lifecycle_not_reserved` | `cs.rs` | yes | no |
| `lifecycle_reserved` (follow-on refusal, see "Pending/held limitation") | `cs.rs` | yes | no |
| `lifecycle_transition_unavailable` | `cs.rs` | yes | no |
| `operation_cancelled` | `cs.rs` | yes | no |
| `route_epoch_regression` | `cs.rs` | yes | no |

`operation_cancelled` and `operation_terminal` are also raised outside the scanned files, for example on the staged run (`tp/suffix_context.rs`; WK-39, WK-41, WK-54) and in the staged claim (`fs/journal.rs`; WK-46).

**(b) The other codes the scan finds in those three files** (not on the first-transfer path). All are covered; H means `DEPLOY_HINTS`, N means `NOT_FROM_PANEL_ROUTES`.

- **`tp.rs`:** `activation_clock_regressed` H, `activation_route_invalid` N, `authority_identity_mismatch` N, `candidate_revocation_unconfirmed` H, `candidate_superseded` H, `cleanup_pending` H, `credential_delivery_unacknowledged` N, `credential_view_unpublished` H, `delivery_candidate_exists` H, `delivery_conflict` H, `delivery_stale` H, `operation_not_provisionable` H, `operation_request_conflict` H, `operation_step_conflict` H, `pin_scope_unproven` H, `projection_freshness_unproven` N, `readiness_unproven` N, `seed_mismatch` N, `seed_unrecorded` H.
- **`tp/admin.rs`:** `action_request_conflict` H, `admin_auth_required` H, `credential_view_unpublished` H, `insecure_transport` H, `invalid_query` H, `irreversible_ack_required` H, `operation_generation_stale` H, `operation_not_provisionable` H, `retirement_required` H, `tenant_deployment_action_unknown` H, `tenant_deployments_not_configured` H, `tenants_disabled` H, `transition_unavailable` H.
- **`cs.rs`:** `candidate_generation_invalid` H, `candidate_revocation_unconfirmed` H, `candidate_superseded` H, `control_state_exists` N, `control_state_regressed` H, `control_state_stale` H, `directory_invalid` N, `lifecycle_anchor_changed` H, `lifecycle_managed_tenant` N, `migration_source_released` N, `readers_in_progress` H, `retirement_in_progress` H, `retirement_receipt_mismatch` H, `retirement_required` H, `rollback_requires_reconciliation` N, `tenant_migration_ack_required` N, `tenant_suspended` H, `withdrawal_capacity` H.

**(c) Inventory codes raised only outside those three files.** The test still covers those raised in its other scanned files (`tp/transfer.rs`, `tp/binding.rs`, `fl.rs`); it requires nothing of the rest.

| Code | DEPLOY_HINTS | NOT_FROM_PANEL_ROUTES | Note |
|---|---|---|---|
| `transfer_cli_only` | yes | no | `tp/transfer.rs`, which the test scans |
| `not_a_transfer`, `qualification_missing`, `suffix_headless`, `transfer_not_landed`, `transfer_indeterminate`, `transfer_refused` | no | yes | `tp/transfer.rs`, which the test scans |
| `lifecycle_cancellation_requested`, `lifecycle_guard_held`, `lifecycle_target_mismatch` | no | yes | `tp/binding.rs`, which the test scans |
| `transfer_acknowledgement_mismatch` | no | yes | `fl.rs`, which the test scans |
| `internal_error` | yes | no | `server.rs` |
| `lifecycle_slot_unavailable`, `lifecycle_slot_not_held`, `lifecycle_slot_foreign`, `lifecycle_transfer_write_enabled` | no | no | The regex can't see them: `fl.rs` raises `Error::Lifecycle(…)`, and `lifecycle_refusal` builds the `ApiError` from a variable (`fl.rs:1072-1103`); the last code is in `tp/guard.rs`, which the test doesn't scan. They come only from the CLI `work`. |
| `suffix_tail_changed`, `suffix_capacity`, `suffix_completion_mismatch`, `suffix_resource_changed`, `suffix_evidence_pending`, `suffix_effect_unresolved`, `transfer_provenance_unavailable`, `transfer_provenance_capacity`, `campaign_binding_unencodable`, `lifecycle_guard_suffix_owned`, `lifecycle_guard_not_held`, `lifecycle_guard_conflict`, `lifecycle_guard_indeterminate`, `lifecycle_guard_unavailable`, `lifecycle_guard_invalid`, `writer_fenced`, `writer_authority_missing`, `writer_authority_unavailable`, `writer_authority_invalid`, `invocation_file_invalid`, `invocation_binding_mismatch`, `cloud_store_unavailable`, `profile_unsupported`, `invalid_target`, `invalid_shared_key` | no | no | Raised in files the test doesn't scan (`fs/`, `css.rs`, `tp/guard.rs`, `tp/campaign_binding.rs`, `tp/trusted_invocation.rs`, `tp/suffix_context.rs`, `tp/successor_route.rs`, `authority.rs`, `cloud_recovery.rs`), or as CLI strings |

### 4.7 Method

#### 4.7.1 Searches (reproducible; all read-only; items 1-7 at `8c38424b`, item 8 at `df0061aa` and `20a7b268`, item 9 at `85ac50c8`, item 10 at this branch's phase-2 tree, item 11 at `8dbbbf0d`, its phase-2 part-2 tree (`34f315c3`), its batch-67 tree (`fd132f97`) and its batch-69 tree (`a444b359`); cites at that tree)

1. **Code sites.** I used ripgrep/`git grep -n` over `src/server/` (top-level files, `tenant_provisioning/`, `failover_suffix/`, `reader_apply/`, `image_quarantine/`) and `src/server.rs` with these patterns:
   - `conflict\("`, `ApiError::new\(`, `StatusCode::`, `lifecycle_error\(`, `unavailable\(`, `refused\(`, `Error::Lifecycle\(`;
   - `PortError::(Pending|Unresolved|Refused)`, `ClosureError::(Invalid|Changed|Unavailable)`, `Unknown::`, `pending\("`, `changed\("`, `Outcome::(Pending|Refused|Unsupported)`;
   - the helper definitions `fn (invalid|unavailable|state_invalid|conflict|ended|not_owner|fence_stale|fence_unproven|rolled_back|suffix_only|indeterminate|lifecycle_error|refused|internal)\b`.
2. **Call paths.** I searched for `Command::TransferStage`, `Command::TransferWork`, `work_with`, `work_transfer`, `transfer::suffix`, `suffix_stage`, `claim_staged_suffix`, `TrustedInvocation::connect`, `Unqualified`, `transfer_route` and `update_guarded`, then read each hit with numbered views. I also searched `suffix-attempt|suffix-fence` over `src/`, `deploy/`, `dd009-s8-protocol.md` and `dd009-s8-readiness.md`; at `8c38424b` the only hit was `ra/no_readers.rs:302`. Item 8 gives the later searches.
3. **HTTP status.** An inline Python scan (stdin, nothing written) took each quoted code outside test modules and recorded the nearest preceding `StatusCode::X` or helper call within 7 lines. I resolved each helper by reading its definition: `tp.rs:158-164`, `:582-702`; `cs.rs:243-245`, `:470-472`, `:792-794`; `server.rs:2221-2231`; `fl.rs:1028-1103`; `fs/route_adapter.rs:24-44`; `fs/closure_adapter.rs:16-34`; `tp/guard.rs:87-116`; `authority.rs:166-206`; `fs/driver.rs:168-235`.
4. **Pinning tests.** An inline Python pin-finder walks `src/server/**/*.rs`. It matches `"code"` and `"code:` literals in test regions (files named `*_tests.rs` or `tests.rs`, and code after `mod tests`), and resolves the enclosing `fn` by scanning upward. Every cited (file, line) was then resolved to its enclosing `fn` the same way. Nested helpers were checked by hand: `tv.rs:3488` (`claim`), `fl_tests.rs:796` (`after_transfer`) and `iq/production_tests.rs:920` (`membership`) sit inside the tests cited.
5. **Module paths.** These come from `git grep -n '#\[path = "'` and the `mod` lines (see the test-prefix table in the Legend).
6. **Dashboard.** I replicated `tests/admin_tools.test.cjs:1660-1688` in Python (see "Dashboard hints").
7. **Docs.** I did numbered reads of the PRD, `readiness` (`readiness:1-6`, `:255-265`, `:386-396`, `:526-575`, `:668-676`), `protocol:67`, `scope` (`scope:266`, `:279`, `:527`, `:675`, `:947-960`), `e7-{b,g,k,r,s,v}` (status lines), `HA-ACA:1478-1503` and `design:256-278`.
8. **Re-verification** (batches 56 and 57; read-only, no build or test run):
   - Line maps: `git diff -U0 21e9a23b df0061aa` and `git diff -U0 df0061aa 20a7b268`, per cited file. An inline Python engine re-based every cite outside a changed hunk and flagged the rest, which were re-read and rewritten by hand.
   - New code, read in full with numbered views: `tp/suffix_context.rs`; `tp/trusted_invocation.rs`'s `connect`, `claimed_shared` and `LiveBindings`; `tp/transfer.rs`'s `suffix_stage` and `suffix`; `tp/admin.rs`'s suffix flags and run arm; `fs/journal.rs`'s staged claim; `fs/qualification.rs`'s `read_acceptance` and `verify`; and batch 57's `tp/suffix_custody.rs`, `tp/successor_route.rs` and `tp/absent_inputs.rs`.
   - Call paths: `git grep` for `StagedSuffix`, `QualifiedSuffixRunner`, `claim_staged_suffix`, `publish_acceptance`, `for_test`, `held_custody`, `successor_route::`, `d9_readers::`, `drv_request::`, `publish_capacity` and `.capacity(`. Every hit outside tests was read.
   - `suffix-attempt|suffix-fence` over `src/` now matches 18 lines: 7 in `tp/admin.rs`, 8 in `tv.rs`, and one each in `tp/campaign_binding.rs`, `tp/suffix_context.rs` and `ra/no_readers.rs`. `deploy/`, `readiness` and `protocol` have none. Other docs name them, for example `c4-evidence:344` and `d9-values:40`.
   - Pins: each new pin's `fn` line and assertion lines were read. The audit in the §4 introduction checks that every `Prefix::name` cite lands on its `fn`.
   - The dashboard scan (item 6) was re-run at `20a7b268`.
9. **Re-verification at batches 58 and 59** (`b16c099f`, then `85ac50c8`, which adds only tests, docs and CI; read-only, no build or test run):
   - Line maps: `git diff -U0 20a7b268 85ac50c8` per cited file, and from `9858a2fd`, this document's last commit, for item 9's own files. The same engine moved 577 of the document's cites, in 14 files, and flagged 43, which were re-read and rewritten by hand. Every moved cite was checked to point at the same text.
   - New code, read in full with numbered views: `tp/successor_route.rs`; `tp/absent_inputs.rs`; `tp/suffix_custody.rs`; `tp/suffix_context.rs`'s `runner`, `qualify`, `staged_transfer`, `check_route` and `run`; `tp/admin.rs`'s `SUFFIX` and `suffix_flags`; `tp/trusted_invocation.rs`'s accessors and connector; `tp/transfer.rs`'s `landed` and `not_landed`; `tp/d9_accept.rs`; and the heads and codes of `tp/drv_request.rs` and S3's P4 readers in `tp/d9_readers/`.
   - Call paths: `git grep` for `successor_route::`, `check_route`, `not_landed`, `absent_plan_inputs`, `suffix_custody(`, `absent_inputs(`, `held_custody`, `publish_acceptance`, `d9_accept`, `decode_candidate`, `acceptance_provenance(`, `verify_prerequisite`, `verify_wp_b1`, `S3B2_PROTOCOL`, `CR_S4_1_PROTOCOL`, `.runner(` and `allow(dead_code)`. Every hit outside tests was read.
   - `suffix-attempt|suffix-fence` over `src/` still matches the same 18 lines. `successor-route-file` matches 22: 3 in `tp/admin.rs`, 12 in `tv.rs`, 3 in `tp/suffix_context.rs`, one in `tp/successor_route.rs` and 3 in its tests. `deploy/`, `readiness` and `protocol` name neither.
   - Pins: the `fn` and assertion lines of every new or changed row's pins were read, including PD's connect tests (`TIC::`), PA's (`SR::`), PB's (`AI::`) and PC's (`SCU::`).
   - The dashboard scan (item 6) was re-run at `85ac50c8`: the same 85 codes, every one covered.
10. **Re-base to phase 2 part 1's tree** (read-only, no build or test run):
   - Line maps: `git diff -U0 85ac50c8 <phase-2 tree>` per cited file. The same engine moved 155 cites, all in the three hooked files: 85 in `ra/closure/production.rs`, 33 in `tp.rs` and 37 in `tp/guard.rs`. Every moved cite points at the same text.
   - It flagged three, which were re-read. BK's mount (`no_reader_sources_tests.rs:2315`) is edited in place, to `pub(super)`, so its line holds. Two are function ranges in §6 item 1 that now contain their hooks, and were rewritten by hand.
   - The §4 introduction's audit was re-run at `83136254`, commit 5, whose tree is this record's except for this document. All 2091 checked cites resolve within their files, and each of the 155 moved cites names the same text as at `85ac50c8`. 339 of the 347 labelled cites land on their `fn`; the other 8 are the same hand-read call sites and `for_test`. 139 of the 145 code rows pass the 12-line check, and the same 6 were checked by hand.
11. **Re-verification at this branch's phase-2 part-2, batch-67 and batch-69 trees** (at `8dbbbf0d`: batches 60 and 61 and S5's D3 as first merged; then at `34f315c3`; then at `fd132f97`; then at `a444b359`; read-only, no build or test run):
   - Line maps: S7a's engine moved 498 of the document's cites from `83136254` to `8dbbbf0d`, each checked to point at the same text, and flagged 37 whose code changed. The 29 flagged in this section, on 17 lines, were re-read and rewritten by hand, and so was every row or fact whose cited code or pins changed in `git diff bc4241e5 8dbbbf0d`.
   - New code, read in full with numbered views: `fs/production.rs` (`ProductionPorts`, `Fresh`, `Replay`, `Classification`, `EpochMembership` and `run`); `tp/suffix_context.rs`'s `suffix_context`, `startup_context` and `run`; `tp/trusted_invocation.rs`'s `no_readers_authorization` and `authorization_pending`; `fs/driver.rs`'s `outcome`; `fs/route_adapter.rs`'s `PlanDigest`; `fs/qualification.rs`'s `VerifiedSuffixQualification`; and the code they call: `fs/reservation_context.rs`, `fs/journal.rs`'s `identity` and `suffix_holds`, `tp/guard_suffix.rs`, `tp/guard.rs`'s `held_by` and `css.rs`'s `take_over_suffix`.
   - Call paths: `git grep` for `production::run(`, `ProductionPorts::new(`, `startup_context(`, `.suffix_context(`, `resolve_suffix_reservation`, `absent_plan_inputs(`, `.suffix_custody(`, `no_readers_authorization()`, `no_readers_authorizer`, `::unwired()`, `take_over_suffix`, `map_err(refusal)` and `allow(dead_code)`. Every hit outside tests was read: `production::run`'s one caller is `tp/suffix_context.rs:224`, only `fs/production.rs` calls K's and V's views (`fs/production.rs:232`, `:475`), and only tests build an unwired adapter.
   - `suffix-attempt|suffix-fence` over `src/` still matches the same 18 lines, and `successor-route-file` the same 22. `deploy/` (batch 60's D9 candidate assembler among it), `readiness` and `protocol` name neither.
   - Pins: the `fn` and assertion lines of every new or changed row's pins were read, including D3's (`SCX::`), batch 61's item 8 tests in `tp/trusted_invocation_tests.rs` and `fs/production_tests.rs`, and `fs/route_adapter_tests.rs`'s Pending pass-through.
   - The dashboard scan (item 6) was re-run at `8dbbbf0d`: the same 85 codes, every one covered.
   - The §4 introduction's audit was re-run at `8dbbbf0d`.
   - At `34f315c3`, in two line-map steps through the scaffold's first base on batch 64: S7a's engine moved 120 cites from `8dbbbf0d`, then 215, each to identical text, and flagged 18, all in `tp/trusted_invocation.rs`'s `new` and `LiveBindings` view, which were re-read and rewritten by hand (§4's introduction). Part 2's own files were cited at their final blobs and not mapped. `git diff 8dbbbf0d 34f315c3` changes these cited files: `scope`, `e7-r`, `readiness`, `authority.rs`, `tp/drv_request.rs`, `tp/suffix_context_tests.rs`, `tp/trusted_invocation.rs` and its tests, plus part 2's two test files and P5's three owner files, which are new. Their diffs were read. D3's L5 test adds pins to E5-33 and I-07; P5's delegation rewrites G-09 and G-10 and adds a pin to G-10; `authority.rs` and `tp/drv_request.rs` change no cited line or fact. The dashboard scan was re-run there: its six scanned files, `src/dashboard/tenant-deployments.js` and `tests/admin_tools.test.cjs` are unchanged, and it finds the same 85 codes, every one covered. The §4 introduction's audit was re-run there too; its counts are in §4's introduction.
   - At `fd132f97`, this branch's merge of batch 67: S7a's engine moved 236 cites from `34f315c3`, each to identical text, and flagged 11, all at the G readers batch 67 wired, which were re-read and rewritten by hand (§4's introduction). `git diff 0540140b 4d401639` changes these cited files: `scope`, `tp/drv_request.rs`, `tp/trusted_invocation.rs` and its tests, and S3's and S7's owner files, which gain new test files. It also changes `tp/d9_readers/controls.rs`, `dd009-s2-image.md` and the S7 barrier's control and its tests, which no cite named. Their diffs were read.
     - New code, read in full with numbered views: `tp/trusted_invocation.rs`'s `read_evidence`, `authorize_under` and `LiveBindings`; S3's and S7's owner files; the D9 readers they call, at their entry points and refusal helpers (`authorize`, `controls`, `provenance`, `prerequisite`, `wp_b1` and `s7`); and `fs/qualification.rs`'s `verify` and `check_candidate`, for the order of G's readers.
     - Pins: the `fn` and assertion lines of every new or changed G row's pins were read, including the owners' tests (`TI3::`, `TI7::`).
     - `drv_request::consume`'s new messages and `controls`' marker derivation change no cited fact. `scope:1125` still says G's `verify` "never reaches `authorize`", which batch 67 made untrue, so G-11 cites `scope:1844` instead.
     - The dashboard scan was re-run there: its six scanned files, `src/dashboard/tenant-deployments.js` and `tests/admin_tools.test.cjs` are unchanged, and it finds the same 85 codes, every one covered. The §4 introduction's audit was re-run too.
   - At `a444b359`, this branch's merge of batch 69, which carries batch 68: S7a's engine moved 366 cites from `fd132f97`, each to identical text, and flagged 41 on 24 lines, at S2's readers, d9-accept's arm and the code the arm moved, which were re-read and rewritten by hand (§4's introduction). Besides part 2's own files and this document, `git diff 4d401639 23f58f40` changes these cited files: `scope`, `d9-values`, `HA-ACA`, `fs/qualification.rs`, `fs/closure_adapter.rs`, `fs/reservation_context.rs`, `tp/admin.rs`, `tp/suffix_context.rs`, `tp/suffix_world.rs`, `tp/d9_readers/authorize.rs`, `tp/d9_readers/s7.rs`, `tp/trusted_invocation.rs` and its tests, S2's owner file and its new tests, `tp/d9_accept.rs` and its new tests, and `tests/admin_tools.test.cjs`. It also changes `tp/d9_readers/policy.rs`, `dd009-s2-d9-readers.md` and a deploy harness test, which no cite names. The cited files' diffs were read; of the two new test files, the tests this record cites.
     - New code, read in full with numbered views: `tp/trusted_invocation.rs`'s `connect_stores`, `connect_with`, `assemble`, `assemble_parsed` and `D9Connected`; S2's `live_s2`, and the P2 readers it calls, at their entry points and refusal helper (`missing`, `successor`, `capacity_bytes`, `verify_capacity`, `read_image_receipt` and `runtime_observation`); `tp/d9_accept.rs`'s `accept`, `cli` and `parse`; `tp/admin.rs`'s `hold_admin_dir` and d9-accept's route; and `fs/qualification.rs`'s `publish_acceptance` and `acceptance_object`.
     - Pins: the `fn` and assertion lines of every new or changed G row's pins were read, S2's tests (`TI2::`) and the item-8 table's S2 rows among them.
     - `d9-values` gains a status line, which moved its cites, and section I (amendment 2, d9-accept's output contract) at its end. `HA-ACA`'s one changed line (`HA-ACA:1737`) is past every cite, and `tp/suffix_world.rs` gains S2's test-only `World::rewritten` (FU-D3-1). None changes a cited fact. `scope:1125` still says G's `verify` "never reaches `authorize`"; S5 corrects it in a later push, so G-11 still cites `scope:1844`.
     - The dashboard scan was re-run there. `tp/admin.rs` and `tests/admin_tools.test.cjs` changed, and it finds 88 codes, every one covered: the three new ones are `hold_admin_dir`'s (§4.6).
     - The §4 introduction's audit was re-run too.

- `operation_fence_stale` is a test-only fake code (`fs/driver_tests.rs:205-212`).
- `operation_cancelled` in `transfer_route` (`cs.rs:1845-1850`) can be reached from `publish_suffix_route` (`css.rs:376`). I judged it shadowed by `check_suffix_slot` (`css.rs:335-353`) by reading the code; this wasn't proven.
- The worker and readers OD-006 `qualification_missing` (`tp/worker.rs`, `tp/worker/readers.rs`, `tp/aca.rs:1615`; `PRD:2675`) is a different gate and isn't on the transfer path.
- The internals of the prefix `lifecycle::transfer` are not inventoried beyond its `refusal` and `lifecycle_refusal` arms (`fl.rs:1028-1103`) and the owner-check codes (`fl.rs:227-239`).
- `C4Expected::StagedSuffix` doesn't exist at `8c38424b`. Lane B round 4 adds it (`4e3602f4`, merged as `385239b3` in batch 51); rows B-11 to B-14 cover it and the shared consumption record, at this document's commit. Since batch 56 a staged `work` composes it through `verify_stage` (WK-42, WK-43).
- `tp.rs:947` (`operation_input_unavailable` at intent creation, in the `transfer` verb) and `cs.rs:2421` (`control_state_unavailable` in `current`) are outside these verbs or untraced.
- `lifecycle_reserved` and `writer_authority_claimed` are follow-on refusals of other verbs (see "Pending/held limitation"), not rows.
- `suffix_not_ready_for_test` is a test runner's code (`NotReady`, `tv.rs:4404-4426`; the code at `tv.rs:4409`).
- Decision 41's D9 readers refuse G's `qualification_missing`. Since batch 68 G's `LiveBindings` calls all of them in production code:
  - P1's `authorize` and W5's `controls`, with `policy`'s parser (G-11);
  - S2's P2 readers (G-09): `runtime`'s `read_image_receipt` and `runtime_observation` (`tp/d9_readers/runtime.rs:144-158`, `:212-255`), and `capacity`'s `successor`, `capacity_bytes` and `verify_capacity` (`tp/d9_readers/capacity.rs:118-205`, `:102-111`, `:228-305`);
  - S3's P4 readers (G-12): `acceptance_provenance` and `revocation_marker` (`tp/d9_readers/provenance.rs:47`, `:77`), `verify_prerequisite` (`tp/d9_readers/prerequisite.rs:94`) and `verify_wp_b1` (`tp/d9_readers/wp_b1.rs:43`);
  - P3's `s7` (G-13).

  Since batch 69 `authorize.rs`, `policy.rs` and `s7.rs` have no module-level `dead_code` allowance, as `controls.rs` hasn't since batch 67 (`scope:1916`), and d9-accept calls `acceptor_from_claims` (`tp/d9_accept.rs:117`). P2's two modules keep an unconditional one, whose comments still say P5 delegates to them (`tp/d9_readers/capacity.rs:22`, `tp/d9_readers/runtime.rs:11`), though `live_s2` calls them now. S2's `s2c_live_fact` keeps a test-only allowance until lane I composes it into `verify_prerequisite` (`tp/trusted_invocation_live_s2.rs:135-138`). In production G refuses before any of them on a staged `work`, at the read-back, while no acceptance is published (G-01), and on d9-accept at `authorize`, under the compiled draft W1b (G-11). S3's `S3B2_PROTOCOL` (`src/server/cloud_backup/work.rs:37`) and S5's `CR_S4_1_PROTOCOL` (`ra/closure/production.rs:28`), both new in batch 58, are constants that only `verify_prerequisite` reads (`tp/d9_readers/prerequisite.rs:64-67`); they raise nothing.
- `tp/drv_request.rs` (decision 41 W6's requests; codes at `tp/drv_request.rs:192` and `:214`, in batch 58's `read_artifact` (`:182`), and at `:283`, `:364`, `:422`, `:493`, `:501`) has one production caller since batch 69: d9-accept reads its `d9` request and candidate and consumes the request (`tp/d9_accept.rs:80-98`, `:125`), so W6's refusals reach that verb. The post-checkpoint verbs still read none: "P5 wires this into the post-checkpoint verbs" (`tp/drv_request.rs:1`), an allowance S5's scope keeps until W6's request mode reads the other steps' values (`scope:1917`). `--request` is d9-accept's flag only (`tp/d9_accept.rs:180`), and `src/server/` has no `--suffix-request` flag.
- **d9-accept** (decision 41 section 1.8, the drv step `d9`: PE's core in batch 58, S5's command-line arm in batch 69) is wired since batch 69. The verb routes to its own command line (`tp/admin.rs:2437-2443`; `cli`, `tp/d9_accept.rs:228`), which parses its own flags (`parse`, `:273`; 400 `invalid_arguments`), takes the admin directory's lock (`:235`; TS-01, TS-06, TS-07) and connects through lane I's `D9Connected` (`tp/trusted_invocation.rs:921-1094`). `accept` (`tp/d9_accept.rs:75-134`) reads W6's `d9` request and its candidate (`:80-98`), refuses 409 `drv_request_mismatch` where they differ from the trusted input (`mismatch`, `:136-145`), and consumes the request (`:125`) before B's seed-preflight C4 and G. It passes W6's, B's and G's refusals through. It is `publish_acceptance`'s only production caller (`:130-131`; G-01), and it decodes the candidate with G's own `decode_candidate` (`fs/qualification.rs:821-827`), which adds no code. This inventory doesn't cover the verb: it is a drv step, not a transfer verb, and S8's driver binds only the seed and binding drv steps (`driver-steps:33-35`); `deploy/` names it only in W1b's acceptor and its tests (`deploy/azure-container-apps/ha/s8-acceptor-policy.ps1:410`). Under the compiled draft W1b, G refuses inside `check_candidate`, before `publish_acceptance` writes anything (G-11).
- `managed_identity_claims` (`src/server/cloud_backup/azure.rs:73`) refuses `qualification_missing` (`claims_missing`, `src/server/cloud_backup/azure.rs:157-163`). Since batch 69 `D9Connected::connect` calls it in production (`tp/trusted_invocation.rs:960`), but its comment and allowance still say "P5 wires the D9 acceptor" (`src/server/cloud_backup/azure.rs:71-72`), as do those of `ManagedIdentityClaims`, `claims_from_bearer` and `claims_missing` (`src/server/cloud_backup/azure.rs:62-63`, `:92-93`, `:155-156`). Only d9-accept reaches it (above).
- S2's capacity refusals (`capacity_refusal`, `src/server/writer_authority/image.rs:158`; for example `writer_attempt_work_unavailable`, `src/server/writer_authority/image.rs:169-175`) and batch 57's P2a capacity record (`publish_capacity`, `src/server/writer_authority/image/membership.rs:501-517`, called at `src/server/writer_authority/disposable.rs:668`) belong to the disposable writer's own start, before its claim request. None of these verbs or lanes runs it. P2a's reader (`src/server/writer_authority/image/membership.rs:522-534`) has one caller, `tp/d9_readers/capacity.rs:188`, which `live_s2` reaches since batch 68 (G-09). Neither batch 57 nor batch 58 changed the membership reads that lanes S and V use.
- Batch 58 wired batch 57's lane I pieces in, and rows cover them: PA's route read and checks (WK-49, WK-52, WK-53), PB's K view (K-10) and PC's V view (V-09). `check_route`'s own `not_a_transfer` (`tp/suffix_context.rs:500-502`) isn't a row: both its callers pass a transfer that the held-transfer check already passed (WK-37). Since batch 61 `production::run`'s ports call the K and V accessors (`tp/trusted_invocation.rs:1267-1285`; `fs/production.rs:232`, `:475`), and `tp/trusted_invocation.rs` has dropped its module-level `allow(dead_code)` (`scope:1596`).
- `now_unix_ms()?` in `production::run` and its ports (`fs/production.rs:258`, `:551`) isn't a row: the production clock can't fail (`tp/trusted_invocation.rs:409`), and `now_unix_ms` returns it unchanged (`:668-670`).

#### 4.7.3 Unresolved

1. **Connector codes** weren't enumerated: `cloud::azure::connect` (`cloud_recovery.rs:266`), `Deployments::connect` (`tp/admin.rs:53-59`), and `TrustedInvocation`'s connector re-code (`tp/trusted_invocation.rs:96-100`, `:368-373`). Rows: TS-04, TS-08, WK-29. Only `invalid_input` is pinned (`tp/trusted_invocation_tests.rs:412`, `:422`), and since batch 59 through the production `azure::connect` too (`tp/trusted_invocation_connect_tests.rs:252-254`).
2. **S8 flags (resolved):** S8 passes no shared key file (`d9-values:30`; `driver-steps:41-44`, `:54-57`), so TS-03 and WK-28 read No.
3. **Retained input:** I didn't check whether a Transfer intent retains input, which decides whether `operation_input_unavailable` can occur (TS-12).
4. **Stage-line timing:** when S8 takes the `transfer-stage` line relative to T (TS-15).
5. **Untraced prefix paths:**
   - which `lifecycle::transfer` paths raise `lifecycle_transfer_write_enabled` (WK-21);
   - the prefix's guard reads (R-20, R-21);
   - the `update_guarded` callers on `work` (R-06, R-12).
6. **Qualification tests** are mapped to the G families by name only, except the pins of G-01 to G-03 and G-09 to G-13, whose assertion lines were read. The D9 readers' own module tests (`tp/d9_readers/`) aren't mapped, nor are d9-accept's (`D9A::`), but for G-01's pin on `acceptance_object`.
7. **Driver Pending subjects** (E5-15 to E5-32): no test asserts the subject strings, which are only logged: at debug (`fs/driver.rs:183`), or at warn if Invalid (`:174-181`; E5-31, E5-32, E5-33). Several of them, and several S, A, K and V subjects, have no pin found. Of lane I's Pending subjects (I-06 to I-10), tests assert only that I-06's names the enrollment's code (`fs/production_tests.rs:303`), and, through E5's log, that I-07's names B's refusal (`tp/suffix_context_tests.rs:726-731`).
8. **Missing pins:** none was found for `writer_authority_unavailable` or `writer_authority_invalid` (WK-31, WK-32), the staged run's reads (WK-40), its `transfer::landed` faults (WK-51), `run`'s fresh read and slot check (WK-54), `run`'s reservation (WK-55), `actuator_not_owner` in the E1 claim (E5-02), `suffix_headless` in the E1 claim (E5-03), `operation_journal_conflict` (E5-10), the driver's `operation_state_invalid` (E5-11), `transfer_provenance_*` (R-06, R-07), `production::run`'s ports and `refusal` (I-02, I-03, I-05), V's classification port (I-09), or `lifecycle_conflict` and `operation_indeterminate` on the seal (E6-09, E6-14). Batch 57 pinned TS-15, TS-19 and TS-22, and batch 59 adds a pin to WK-29.
9. **Lane I** was outside the requested scope until batch 61 wired its production run. §4.3.12 now lists it, and the reservation resolver's `transfer_indeterminate` and `transfer_refused` are listed at `transfer-stage` (TS-18, TS-21) and in `run` (WK-55).
10. **"Once qualified" readings** assume production wiring that doesn't exist at this commit. `work` has the staged flags, CR-I8-2's route file among them, and `StagedSuffix::runner` is `TrustedInvocation::connect`'s caller (fact 1). Since batch 61 the run past G is wired too: the identity context, `production::run`, its ports and adapters, and K's and V's views (§4.3.12). Still missing: an approved compiled W1b (G-11), a published acceptance (since batch 69 d9-accept can publish one, but under the draft W1b G refuses it at `authorize`; 4.7.2), and S8's `d9` step (4.7.2) and staged step (item 14). So no production run gets past G, and these readings are design intent, not code.
11. **Runbook drift (observation only):** `HA-ACA:1497-1498` cites `control_state.rs` lines that no longer hold `lifecycle_reserved` (see "Pending/held limitation").
12. **A-07** ("lifecycle"): the exact condition at `writer_admission.rs:322-324` wasn't read for this inventory.
13. **Later commits:** see the §4 introduction ("Line numbers hold at this branch's batch-69 tree"). Every cite was re-based or re-read at `85ac50c8`, moved by a line map to this branch's phase-2 tree, then moved or re-read at `8dbbbf0d`, then moved by line maps, through the scaffold's first base on batch 64, to its phase-2 part-2 tree (`34f315c3`), where the 18 cites P5's delegation flagged were re-read, then to its merge of batch 67 (`fd132f97`), where the 11 cites at batch 67's wired readers were re-read, then to its merge of batch 69 (`a444b359`), where the 41 cites at S2's readers, d9-accept's arm and the code it moved were re-read. Later batches aren't covered.
14. **S8's staged step** has two designs. `c4-evidence:344` passes `work --suffix-attempt` and `--suffix-fence` from the stage line. Decision 41's W6 runs `work --suffix-request <n>` instead, exclusive of those flags (`d9-values:21`, `:38-42`; `scope:1285`). `src/server/` has no `--suffix-request` (WK-35). Under decision 41's amendment 1 the request carries the successor route as `values.successor_route`, and `--suffix-request` excludes `--successor-route-file` (`d9-values:256-257`; `scope:1413`; WK-49).
15. **WK-44** guards only the seam: with B's real `verify_stage`, B-11 refuses a stage that isn't suffix-live first (`tp/no_reader_sources.rs:1751-1761`). This was read from code; no test drives the real B into `stage_claim`'s refusal.

## 5. Phase-2 selectors (design §7 steps 3 and 4)

Phase 2 part 2 ran these on its tree, `34f315c3`, with `--locked`, in a task-specific target directory (§9.5). The counts are from each test binary's `--list` there; §8.5 has phase 2 part 1's.

1. **The E7 selectors, under each feature set.**

   ```text
   cargo test --locked --features server --lib -- server::failover::operations::phase_two::lifecycle::suffix server::tenant_provisioning server::reader_apply server::image_quarantine server::control_state server::writer_authority::image server::writer_fence::admission_record
   cargo test --locked --features "server ha-fault-barriers" --lib -- <the same seven selectors>
   ```

   Their union lists the same 1875 tests under each feature set, 7 of them ignored. Each selector lists the same under both: the suffix 120 (1 ignored), `tenant_provisioning` 1265 (4), `reader_apply` 192 (1), `image_quarantine` 68 (1), `control_state` 55, `writer_authority::image` 153 and `writer_fence::admission_record` 22. Those 7 ignored tests are step 2's emulator D2 tests, which run only with `--ignored`. The suffix filter is the actual module path, never `server::failover_suffix`.

2. **The emulator D2 row, as ha-azurite's lib row runs it.**

   ```text
   VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:10000/devstoreaccount1 VLITE_AZURITE_E7_CONTAINER=<fresh disposable container> cargo test --locked --color never --features server,ha-fault-barriers --lib -- --ignored --exact --test-threads=1 <the 7 names in HA_AZURITE_LIB_TESTS>
   ```

   Expect 7 passed, 0 failed, 0 ignored, everything else filtered. Lane V's test provisions its own container.

3. **Library regressions, under each feature set:** `cargo test --locked --features server --lib` and `cargo test --locked --features "server ha-fault-barriers" --lib`. The library lists 4428 tests under `server` and 4432 under `server ha-fault-barriers`, 17 ignored in each.

4. **Transfer CLI, control-state, reader and writer guard regressions (design §7 step 4).**

   ```text
   cargo test --locked --features server --test server_guard_differential --test server_failover_cli --test server_reader_apply_cli --test server_writer_authority_cli --test server_admin
   ```

   The targets list 23, 1, 19, 8 and 9 tests: 60 in all, none ignored.

5. **The ha-azurite job's nine targets, as CI runs them.** Each runs with `--ignored --test-threads=1`. Decision 41's S7 required set is 121 cases since this branch's phase 1 (§1). Since batch 57 the job ends by recording S7 (`s8-required-cases.py --kind s7`): every W1b S7 case, step 2's 7 included, must be `ok` in its target's log (§7.6).

6. **Repository checks:**
   - `cargo fmt --all -- --check`;
   - `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` on 1.100;
   - the MSRV check `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --profile test`;
   - `python tests/ci_workflows.py`.

**Added in phase 2 part 1.** These are in step 1's selectors and in step 3's library, and none is ignored:
- the hooks' three killing tests (§2.1): `ledger_r1_hook` in `server::reader_apply`, and `journal_r1_hook` and `guard_r1_hook` in `server::tenant_provisioning`;
- BK-G3 (§3.3.1), in the suffix selector;
- KV-G1 (§3.4), in `server::tenant_provisioning`.

**Added in phase 2 part 2.** KV-G4's two tests (§3.5) and SA-R2's two (§3.6), in `server::tenant_provisioning`, so in step 1's selectors and step 3's library; none is ignored. I+E6 is a residual (§3.7).

BK-G1 and BK-G2 (§3.3) are in step 1's `server::tenant_provisioning` selector and in step 3's library.

## 6. Hooks and rulings

The coordinator ruled on these on 2026-12-04, after reading this section.

1. **A seam for R1-class mutants at K3's ledger, the journal and the guard release. Ruled: yes, a `#[cfg(test)]` hook only. Done in phase 2 part 1 (§2.1).** Each of these checks and captures the version in one read:
   - `Backend::update` (`reader_apply/closure/production.rs:277-292`);
   - `update_journal_at` (`tenant_provisioning.rs:1204-1225`);
   - `move_to`, which calls `write` (`tenant_provisioning/guard.rs:467-516`).

   So a mutant that re-reads the version after the check survives every write-time pause (§2). The hook is a `#[cfg(test)]` step after each final check and before its write, like `control_state::on_prepared_for_test`. It adds no production surface. No process test needs it, so it has no `ha-fault-barriers` variant. S7a wrote the hooks and their killing tests, and S5 reviewed the three product-file hunks and accepted them on 2026-12-05. The ranges above include each hook's call.
2. **BK-G1 and BK-G2 placement. Ruled: a child test module of `no_reader_sources_tests.rs`**, test-only, with no shared fixture extraction. The file isn't frozen for test-only additions: batch 51's freeze covered B's production seam (`no_readers_seam.rs`), not its tests. BK-G1 and BK-G2 are written that way, in the second commit (§3.3): one mount, and no product file changes.
3. **BK-G3 visibility. Ruled: no production visibility is widened for a test.** BK-G3 uses a `#[cfg(test)] pub(in crate::server) use …` re-export, or a `#[cfg(test)]` fixture shared with the `suffix` tree. Only if a private type in a signature makes that impossible may `ClosureAdapter` be widened to `pub(in crate::server)`, as a last resort recorded here. Either way BK-G3 needs `#[cfg(test)]` hunks in product files, so it is written in phase 2 with item 1's hooks, for S5's review.
   - **Done (§3.3.1), by the re-export.** `SuffixComposition` is declared `pub(in crate::server)` in BK's test module, and one `#[cfg(test)]` line re-exports it from `no_reader_sources.rs` (`tenant_provisioning/no_reader_sources.rs:1861`). That line is BK-G3's only product-file hunk.
   - Nothing was widened, and `ClosureAdapter` is untouched. S5's review of that line goes with this commit range.
4. **KV-G2. Ruled: custody keeps the duty.** The comparison of `lifecycle.reader` with K3's readers lives in V's custody view, which batch 57's PC maps through `ResolvedClosure::digest()` (`tenant_provisioning/suffix_custody.rs:216`). `assess` (`image_quarantine/production.rs:271-281`) doesn't duplicate it, and KV-G2 is resolved that way.
5. **KV-G1, item 8 (lane I). Stands as written.** Lane I's mapping from K3's kind and Closed digest to `ReaderRequirement` must use `ResolvedClosure::digest()`, not `prepared_checkpoint()` or `plan_digest()`.
   - Batch 57's PC custody view does (`tenant_provisioning/suffix_custody.rs:216`), and PC's tests expect it (`tenant_provisioning/suffix_custody_tests.rs:333`), since batch 58 through `suffix_custody()` (`:279-283`).
   - Batch 58's wiring didn't change that, so nothing is asked.
   - KV-G3 is the mapping's oracle. KV-G1 runs it through PC's wired `suffix_custody()`, with real K3 closures and V's real readback, and kills the `prepared_checkpoint()`, `plan_digest()` and kind-swap mappings (§3.4).
   - KV-G4 composes it through `production::run`, under E5 (§3.5).
6. **Defense in depth for B6-class histories. Ruled: deferred to post-S8 hardening, as a residual.** Only R's accessor compares `RouteHistory.current` and the last link's slot receipt with the live slot; B and WP-B3 don't. R's accessor and the RB-G1 to RB-G3 oracles already kill B6, and a change to B's product code now would add risk on the critical path.
7. **W1b (decision 41; settled).** W1b's draft landed in batch 55 with S7's 117 cases. By the coordinator's ruling, the first commit regenerates it to 121 (`d54c85a3…`), with the CI child's steps (§7.6). It stacks on the CI child's s2-c slice (`2c9f7a16`), so one regeneration carries both S7's 121 cases and s2-c's 131. Nothing is open.
8. **I+E6 (phase 2 part 2). Ruled: a residual.** No `production::run` reaches E6, because V's production `assess` is Pending for every member (producer 4) and E5 resolves no completion (§3.7). The coordinator accepted S7a's proposal on 2026-12-05: producer 4 is deferred until after S8 (decision 38), so I+E6 is written when it lands, and no test-only V seam is added for it.

## 7. Evidence ledger

Every row is **EXECUTED** unless it is labelled otherwise. §7 is phase 1's ledger, and §8 is phase 2 part 1's. This branch's own CI ran where phase 1 landed, in batch 58 (§7.7).

### 7.1 Environment and method

- **Linux.** WSL2 Ubuntu 24.04 (kernel 6.18.58.1-microsoft-standard-WSL2), 16 cores, ext4 target directories, `CARGO_BUILD_JOBS=4`. Builds and tests used rustc and cargo 1.99.1 (stable), lints used clippy and rustfmt 1.100.1, and the MSRV check used 1.89.0. Python 3.12.3.
- **Azurite 3.38.0.** The `mcr.microsoft.com/azure-storage/azurite:3.38.0` image (digest `sha256:c26024d62bf4a5b88a40968afd217234c00e1fc9a4790dc6105d1ca7979f6eec`), on the host network, run as `azurite-blob --blobHost 127.0.0.1 --blobPort 10117 --skipApiVersionCheck`. It listened on loopback only, with the development account, no account key and no cloud credential.
- **Windows.** `cargo check --locked --features server,ha-fault-barriers --tests`.
- **The mutant runner** is session tooling, not committed. For each id it does the following:
  1. **Copy.** It copies this branch's worktree, without `.git` or `target`, into the id's own directory. The snapshot digest is the SHA-256 of `Cargo.toml`, `Cargo.lock`, `src/`, `tests/` and the C4 vectors directory, as sorted (path, LF-normalized bytes) pairs.
  2. **Edit.** An edit is an exact-text replacement whose anchor must occur exactly once, and its unified diff is kept.
  3. **Build.** Each id has its own target directory: a copy of P0's, except P0M4's, a copy of P0M3's. The build runs with `CARGO_INCREMENTAL=0` and no debug info, and its log must show `Compiling vlite … (<the id's copy>)`. So no stale build is reused.
  4. **Named run.** The 11 tests of §2 and §3 (7 emulator D2 tests and 4 pair tests) run by exact name, with `--include-ignored --exact --test-threads=1`. They use a fresh disposable container, `ha-lib-<16 hex>`, created (201) before the run and deleted (202) after it.
  5. **Lane run.** Each of the mutant's lane selectors runs with `--skip rb_composition --skip kv_binding` and without `--ignored`. So neither this phase's tests nor any emulator test runs, and the lane run says whether the lane's own suite also kills the mutant.
  6. **Verdict.** KILLED when an expected test fails in the named run, and "(lane also kills)" when a lane selector failed too.

### 7.2 The campaign

| Id | Edit | Named run p/f/i (11 tests) | Lane selectors without this phase's tests, p/f/i | Verdict | Build s |
|---|---|---|---|---|---|
| P0 | none (pristine control) | 11/0/0; failed: none | `control_state` 55/0/0; `closure_adapter` 5/0/0; `route_adapter` 12/0/1; `image_quarantine` 66/0/1; `reader_apply::closure` 95/0/1; `tenant_provisioning` 985/0/4; `guard` 25/0/1; `no_reader_sources` 38/0/0 | **PRISTINE OK** | 425 |
| M-K3 | `reader_apply/closure/production.rs` `commit`: a lost ledger CAS re-reads the ETag and commits anyway | 10/1/0; failed: `k3_azurite_paused_after_final_owner_check` | `reader_apply::closure` 94/1/1: `reader_apply::closure::production::tests::takeover_rejects_paused_absent_append_at_store_cas`; `closure_adapter` 5/0/0 | **KILLED (lane also kills)** | 583 |
| M-E6S | `tenant_provisioning.rs` `update_journal_at`: a lost journal CAS re-reads the ETag and commits anyway | 10/1/0; failed: `e6_seal_azurite_paused_after_final_owner_check` | `tenant_provisioning` 979/6/4: `suffix_journal::tests::two_concurrent_resumers_have_one_acting_winner`, `suffix_seal::tests::dd009_e7_single_flight_the_seal_adopts_only_its_validated_tails_successor`, `tests::an_action_recorded_while_sealing_blocks_the_seal` and 3 more | **KILLED (lane also kills)** | 541 |
| M-GR | `tenant_provisioning/guard.rs` `write`: a lost guard CAS re-reads the ETag and commits anyway | 9/2/0; failed: `e6_guard_release_azurite_paused_after_final_owner_check`, `guard_azurite_paused_after_final_owner_check` | `guard` 20/5/1: `guard::suffix::tests::guard_takeover_after_final_check_rejects_old_cas`, `guard::suffix::tests::guard_takeover_at_store_commit_rejects_old_cas_without_retry`, `guard::tests::a_bound_hold_never_acquires_a_later_version_and_its_fence_proves_it` and 2 more | **KILLED (lane also kills)** | 783 |
| M-SR | `control_state.rs` `update_guarded`: a lost control-state CAS re-reads the ETag and commits anyway | 10/1/0; failed: `e6_slot_release_azurite_paused_after_final_owner_check` | `control_state` 50/5/0: `control_state::tests::a_lost_race_reapplies_the_edit_to_the_winner`, `control_state::tests::dd009_cas_retry_rechecks_the_winners_epoch_floor`, `control_state::tests::dd009_e4_a_retried_route_cas_never_publishes_at_an_unplanned_generation` and 2 more; `tenant_provisioning` 973/12/4: `admin::tests::transfer_verbs::dd009_a_transfer_competes_for_the_slot_with_a_reader_change_and_a_retirement`, `admin::tests::transfer_verbs::dd009_a_transferred_release_reads_t_again_on_every_attempt`, `tests::activation_wins_the_cas_race_and_cancel_requires_retirement` and 9 more | **KILLED (lane also kills)** | 587 |
| M-SR1 | `control_state.rs` `update_guarded`: the version is read again after the final check (R1 class) | 10/1/0; failed: `e6_slot_release_azurite_paused_after_final_owner_check` | `control_state` 52/3/0: `control_state::tests::dd009_e4_a_retried_route_cas_never_publishes_at_an_unplanned_generation`, `control_state::tests::update_reports_unknown_outcomes_and_exhausted_contention`, `control_state::tests::update_retries_a_lost_race_against_the_new_state`; `tenant_provisioning` 984/1/4: `admin::tests::transfer_verbs::dd009_a_transfer_competes_for_the_slot_with_a_reader_change_and_a_retirement` | **KILLED (lane also kills)** | 547 |
| R2-ROUTE | `control_state_suffix.rs` `publish_suffix_route`: the version is read again after `check_owner` (R1 class) | 10/1/0; failed: `route_azurite_paused_after_final_owner_check` | `route_adapter` 10/2/1: `route_adapter::tests::route_a_cas_race_requests_supersession_without_moving_a`, `route_adapter::tests::route_takeover_after_final_check_rejects_old_cas` | **KILLED (lane also kills)** | 763 |
| VM2-AZ | `image_quarantine/records.rs` `append`: a lost head CAS re-reads the ETag and commits anyway | 10/1/0; failed: `azurite_old_owner_append_rejected_at_actual_store_request` | `image_quarantine` 64/2/1: `image_quarantine::contract_tests::match_append_faults_and_stale_owner_before_commit`, `image_quarantine::production::tests::takeover_retires_old_owner_at_store_request_not_callback` | **KILLED (lane also kills)** | 708 |
| B6 | `tenant_provisioning/no_reader_sources.rs` `route_history`: lane B's custody-derived no-links literal | 8/3/0; failed: `rb_g1_published_e4_link_reaches_b_exactly_as_r_retains_it`, `rb_g2_current_writer_only_route_without_genesis_is_unsupported_through_b`, `rb_g3_orphan_e4_link_stays_invisible_through_b` | `no_reader_sources` 36/2/0: `no_reader_sources::tests::authentic_transfer_constructs_sources_but_missing_identity_is_pending`, `no_reader_sources::tests::published_route_history_refuses_integrated_no_readers_authorization` | **KILLED (lane also kills)** | 707 |
| R6 | `control_state_suffix.rs` `no_reader_route_history`: lane R's R6, a one-link history synthesized from the current route | 10/1/0; failed: `rb_g2_current_writer_only_route_without_genesis_is_unsupported_through_b` | `route_adapter` 11/1/1: `route_adapter::tests::route_current_writer_only_without_genesis_and_orphan_links_confer_nothing` | **KILLED (lane also kills)** | 666 |
| R7 | `control_state_suffix.rs` `no_reader_route_history`: lane R's R7, any retained link becomes the head and the live bounds are dropped (two sites) | 9/2/0; failed: `rb_g3_orphan_e4_link_stays_invisible_through_b`, `route_azurite_paused_after_final_owner_check` | `route_adapter` 11/1/1: `route_adapter::tests::route_current_writer_only_without_genesis_and_orphan_links_confer_nothing` | **KILLED (lane also kills)** | 658 |
| KV-V | `image_quarantine/records.rs:154` `read_exact`: only the round binds the committed lifecycle | 10/1/0; failed: `kv_g3_v_readback_binds_the_exact_k3_closed_digest` | `image_quarantine` 65/1/1: `image_quarantine::production::tests::exact_readback_requires_index_full_lifecycle_and_current_boundary` | **KILLED (lane also kills)** | 587 |
| KV-K | `reader_apply/closure.rs:688` `reresolve`: the Prepared checkpoint is reported as the Closed digest | 10/1/0; failed: `kv_g3_v_readback_binds_the_exact_k3_closed_digest` | `reader_apply::closure` 87/8/1: `reader_apply::closure::authority_tests::absent_closes_resolves_and_restarts_without_holds_or_k2b`, `reader_apply::closure::authority_tests::changed_absent_authorization_refuses_on_every_reentry`, `reader_apply::closure::authority_tests::live_v1_resolved_digest_matches_the_legacy_wire` and 5 more; `closure_adapter` 5/0/0 | **KILLED (lane also kills)** | 556 |
| P0M | none (pristine control, on HA 21e9a23b) | 11/0/0; failed: none | `control_state` 55/0/0; `closure_adapter` 5/0/0; `route_adapter` 12/0/1; `image_quarantine` 66/0/1; `reader_apply::closure` 95/0/1; `tenant_provisioning` 985/0/4; `guard` 25/0/1; `no_reader_sources` 38/0/0 | **PRISTINE OK** | 838 |
| P0M2 | none (pristine control, on batch 55 291888f4) | 11/0/0; failed: none | `control_state` 55/0/0; `closure_adapter` 5/0/0; `route_adapter` 12/0/1; `image_quarantine` 66/0/1; `reader_apply::closure` 95/0/1; `tenant_provisioning` 1054/0/4; `guard` 25/0/1; `no_reader_sources` 38/0/0 | **PRISTINE OK** | 1078 |
| P0M3 | none (pristine control, on batch 56 df0061aa) | 11/0/0; failed: none | `control_state` 55/0/0; `closure_adapter` 5/0/0; `route_adapter` 12/0/1; `image_quarantine` 66/0/1; `reader_apply::closure` 95/0/1; `tenant_provisioning` 1070/0/4; `guard` 25/0/1; `no_reader_sources` 38/0/0 | **PRISTINE OK** | 1010 |
| P0M4 | none (pristine control, on batch 57 20a7b268) | 11/0/0; failed: none | `control_state` 55/0/0; `closure_adapter` 5/0/0; `route_adapter` 12/0/1; `image_quarantine` 66/0/1; `reader_apply::closure` 95/0/1; `tenant_provisioning` 1127/0/4; `guard` 25/0/1; `no_reader_sources` 38/0/0 | **PRISTINE OK** | 768 |

- **Every mutant was killed** by its expected emulator or pair test, on its first run. In this campaign no kill is unique to this phase's tests: each lane's own suite also kills its mutant (the lane column). BK's campaign, below, has one. What this phase adds is each kill at its resource boundary on the real emulator (§2), and at the composition (§3).
- **The pristine controls.** P0 is the control on the measured source. P0M, P0M2, P0M3 and P0M4 are the same control on HA `21e9a23b` and on batches 55 (`291888f4`), 56 (`df0061aa`) and 57 (`20a7b268`). Each passed every named test and every lane selector, with no failure.
  - **Snapshots.** Every mutant ran on P0's snapshot, `95b6e61ec66d262d9d71955c18f63a1606684d4e03dcc3ac0842729e34ada89c`. The controls' snapshots are:
    - P0M: `363c1c2eb36123c36ca70e8500a116d0232412314309645a689a7e6a6c23da73`;
    - P0M2: `255abdb40ac197d5d71da30831d8a42b805086d43b721496f309c1948672605e`;
    - P0M3: `96f8cb84b9b05c22709c54db3b0f178a085ec2dd8fe4bafcfeaf5bc8d764901c`;
    - P0M4: `48f918afaf407ecc4f5002ae82dbce0bf8cdaa8aef8aae850dfd0eefd8edcb28`.
  - **What moved.** Of the files a mutant edits, only `tenant_provisioning.rs` changed by batch 57. Batches 55 and 57 add five `mod` declarations to it, none inside a mutated function, and every mutant's anchor still occurs exactly once at batch 57. Batch 58 adds a sixth (`d9_accept`), and the `CR_S4_1_PROTOCOL` constant to `reader_apply/closure/production.rs`, neither inside a mutated function. At batch 59 (`85ac50c8`), a text check finds every anchor of these 12 mutants and BK's 4 exactly once, 21 edits in all; no control ran there. Phase 2 part 1's hooks then insert lines into `reader_apply/closure/production.rs`, `tenant_provisioning.rs` and `tenant_provisioning/guard.rs`. Of the mutated functions, only `update_journal_at` (M-E6S) gains one: its hook call sits just above the `put` whose result arms M-E6S edits (`tenant_provisioning.rs:1223-1234`), and runs only when a test arms it. The same check finds all 21 edits exactly once at this branch's phase-2 tree (§8.6).
  - **Lane counts.** Batch 52 changed no lib test. Batches 55 to 57 add lib tests, so the `tenant_provisioning` lane runs 985, 1054, 1070 and 1127 under P0M, P0M2, P0M3 and P0M4 (§7.4).
- **Edits.** The exact diffs are the runner's, one per id. Each edit is the one named in §2 or §3, and the pair mutants' anchors are lane R's R6 and R7, lane B's B6, `records.rs:154` (KV-V) and `reader_apply/closure.rs:688` (KV-K).

**BK's campaign (the second commit).** The runner is §7.1's, adapted as `bk_mutants.py`, also session tooling:
- **Snapshot.** The campaign measured the first commit as first built (`cdd01464`, on `7009b00d`) plus BK's two files: snapshot `6bc1fef6012d93d96bb83e5cab23cd4c399f328675a3371acf19417c003ae312`, which a `git archive` of that BK commit reproduces. Its Rust sources equal the second commit's, except W1b's draft, which no BK test or lane reads.
- **Builds.** P0-BK's target is a copy of P0M4's, and each mutant's is a copy of P0-BK's. Every build showed `Compiling vlite … (<the id's copy>)`. Mutants built two at a time, partly alongside clippy, so their build times are inflated.
- **Named run.** BK's three tests run by exact name, in memory: no container, and no `--include-ignored`.
- **Lane run.** The mutant's lane selector runs with `--skip bk_composition`.

| Id | Edit | Named run p/f/i (3 tests) | Lane selector without BK's tests, p/f/i | Verdict | Build s |
|---|---|---|---|---|---|
| P0-BK | none (pristine control) | 3/0/0; failed: none | `reader_apply::closure` 95/0/1; `no_reader_sources` 38/0/0 | **PRISTINE OK** | 515 |
| M-BK-K10 | `reader_apply/closure/production.rs` `verify_no_readers_authorization`: K10's round-3 form, a fabricated `AuthorizedAbsent` in place of `self.fresh()?` and B's `authorize` | 1/2/0; failed: `bk_g1_real_b_authorizes_k_production_absent_from_prepared_to_closed` (0 C4 records, not 1), `bk_g1_lost_c4_after_prepared_is_b_changed_at_k_finish` (K closed without B's live C4) | `reader_apply::closure` 89/6/1: `reader_apply::closure::production::tests::no_readers_seam_absent_finishes_through_authorizer_without_reader_records`, `…::no_readers_seam_passes_each_authorizer_error_through_unchanged`, `…::one_grant_adopts_repeated_authorizations_and_restart_but_never_another_grant_or_stale_packet` and 3 more | **KILLED (lane also kills)** | 555 |
| M-BK-B10 | `tenant_provisioning/no_reader_sources.rs` `authorize`: lane B's B10, the ABSENT authorizer calls K2b | 0/3/0; all at `begin`, `Invalid("K2b on ABSENT")` | `no_reader_sources` 33/5/0: `no_reader_sources::tests::approved_empty_authorizer_composition_reaches_verified_no_readers`, `…::approved_empty_composition_reaches_real_suffix_c4_and_r_history`, `…::integrated_manifest_readback_tamper_refuses_no_readers_authorization` and 2 more | **KILLED (lane also kills)** | 451 |
| M-BK-CACHE | `tenant_provisioning/no_reader_sources.rs`: B's authorizer caches its first proof and returns a copy before any check (five edits, lane B's) | 2/1/0; failed: `bk_g1_lost_c4_after_prepared_is_b_changed_at_k_finish` (K closed without B's live C4) | `no_reader_sources` 37/1/0: `no_reader_sources::tests::approved_empty_composition_reaches_real_suffix_c4_and_r_history` | **KILLED (lane also kills)** | 566 |
| M-BK-ROSTER | `tenant_provisioning/no_reader_sources.rs` `no_reader_roster`: the roster names its revision as its configuration | 0/3/0; `bk_g2_…` on the configuration digest; both BK-G1 tests at `begin`, `Invalid("seed authorization refused: Configuration")` | `no_reader_sources` 38/0/0 | **KILLED (no lane kills it)** | 458 |

- **Every mutant was killed** by its expected BK test, and the pristine control passed.
- **M-BK-ROSTER against the whole library.** It was rebuilt the same way on the second commit's own sources: its own copy, and a target copied from P0-BK's (749 s).
  - BK's three tests fail (0/3/0).
  - The whole library without them: 4273 passed, 0 failed, 17 ignored, with BK's 3 filtered out, in 330 s.
  - The pristine library, under the same features: 4276 passed, 0 failed, 17 ignored, in 358 s (§7.3). So BK-G1 and BK-G2 are the only lib tests that kill it.

### 7.3 Builds, lints and repository checks

Each ran with this branch's changes on batch 57 (`20a7b268`). The last column keeps the earlier bases' results. None of these ran again at batch 58 or 59: phase 2 part 1's checks, on its own tree, are in §8.5.

The first commit lands on the CI child's `2c9f7a16`, which adds to batch 57 only CI, its scripts and documents, and W1b's draft. On it, after the one regeneration, these ran again:
- the `d9_readers` tests over the regenerated draft: 70 passed, 0 failed;
- `python tests/ci_workflows.py`: 75 tests, OK;
- CI's ha Python tests on Linux: 4 files, OK;
- the W1b suite: 76 checks on pwsh and on Windows PowerShell 5.1, and the generator's print, `121 d54c85a3…`, on both;
- `git diff --check`: clean.

Clippy, fmt, MSRV and the Windows check didn't run again: the parent changes no Rust source.

The second commit (BK-G1 and BK-G2) was checked on its own tree:
- `cargo +1.100.1 fmt --all -- --check`: clean;
- `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings`: exit 0, no warning, 734 s;
- the MSRV check: exit 0, no warning, 202 s;
- the Windows check: exit 0, no warning, 81 s;
- BK's three tests and their two lanes under `server`: 136 passed (BK's 3, lane B's 38 and `reader_apply::closure`'s 95), 0 failed, 1 ignored;
- the whole library under `server,ha-fault-barriers`: 4276 passed, 0 failed, 17 ignored, in 358 s, the pristine baseline for M-BK-ROSTER (§7.2);
- W1b's draft is unchanged: the suite passes 76 checks on each shell, and the generator prints `121 d54c85a3…`;
- `python tests/ci_workflows.py`: 75 tests, OK;
- `git diff --check`: clean.

| Check | Batch 57 | HA `21e9a23b`, batch 55 and batch 56 |
|---|---|---|
| `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings` | Exit 0, no warning, 450 s | Exit 0, no warning, on each: 325 s (475 s on the measured base), 576 s and 346 s |
| `cargo +1.100.1 fmt --all -- --check` | Clean | Clean on each |
| `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --profile test` | Exit 0, no warning, 590 s | Exit 0, no warning, on each: 612 s, 469 s and 327 s |
| Windows `cargo check --locked --features server,ha-fault-barriers --tests` | Exit 0, no warning, 258 s | Exit 0, no warning, on each: 75 s, 249 s and 213 s |
| `cargo test --locked --features server --lib -- server::tenant_provisioning::d9_readers`: W1b's Rust readers, including its canonical-bytes test, over the regenerated draft | 70 passed, 0 failed | Not run on its own. P0M2 to P0M4's `tenant_provisioning` lanes include these tests. |
| `python tests/ci_workflows.py` | 75 tests, OK | 73 tests, OK, on each |
| CI's ha Python tests (`test_*.py` and `*.test.py` under `deploy/azure-container-apps/ha`), on Linux | 4 files, OK | Not run |
| `s8-acceptor-policy.test.ps1`, on pwsh and Windows PowerShell 5.1 | 66 checks each (§7.6) | 66 checks each on batches 55 and 56. W1b isn't on HA `21e9a23b`. |
| `git diff --check` | Clean | Clean on each |

### 7.4 Test lists and counts

Counted from each test binary's `--list` at batch 57. The phase-2 tree's lists are in §8.5.
- **At HA `21e9a23b`** the lists were identical to the measured base's: 4098 and 4102.
- **Batch 55** adds 78 lib tests and removes none. Most are the D9 readers' (`d9_readers`, 43) and `drv_request`'s (19).
- **Batch 56** adds 16 and removes none: `d9_readers::s7` 9, `trusted_invocation` 5, and one each in `suffix_journal` and `transfer_verbs`.
- **Batch 57** adds 94 and removes none. They are `writer_authority::image` 34 (29 of them the capacity generator's), lane I's `successor_route` 23 and `suffix_custody` 13, `d9_readers` 18, and `campaign_binding` and `writer_authority::disposable` 3 each.
- **This branch's second commit** adds BK's 3 tests under both feature sets, and removes none (§3.3). Before it, the lists were 4286 and 4290, and the union 1735.
- **Batch 58** adds 90 lib tests and removes 2, the deleted `Unwired` pins: `drv_request` 29, `d9_accept` 18, `absent_inputs` 13, `d9_readers` 24 and `trusted_invocation` 6.
- **Batch 59** adds 9: `trusted_invocation`'s connect tests 3, `writer_authority::image::journal` 3 and `d9_readers` 3.
- Batches 58 and 59 are counted by name, from `#[test]` functions. §8.5's `--list` at the phase-2 tree agrees: the table's 4289, plus these 97, plus phase 2 part 1's 5, is 4391.

| Build | Lib tests | Ignored | The E7 selectors' union (§5) | Ignored in the union |
|---|---:|---:|---:|---:|
| `--features server` | 4289 | 17 | 1738 | 7 |
| `--features server,ha-fault-barriers` | 4293 | 17 | 1738 | 7 |

- **The union's 7 ignored tests** are exactly the emulator D2 tests of §2, the 7 names in CI's lib row.
- **Feature-specific tests.** Five tests exist only with `ha-fault-barriers` and one only without it. All six are in `writer_authority::barrier` and `writer_authority::disposable`, and none is in the E7 selectors.
- **Integration targets (§5, step 4).** They list 23, 1, 19, 8 and 9 tests: 60, none ignored. These were counted at HA `21e9a23b`. Batches 53 to 59 and phase 2 part 1 change none of these targets' files and no shared test support: under `tests/`, only `tests/ci_workflows.py` changed since batch 57, by the parent's and phase 1's own changes.

### 7.5 The refusal inventory's checks

- **Mechanical, S7a's script, at batch 57.** It read every row of §4 that names a code literal or a raising function: 139 of the 210 rows. For 138 of them, the literal, its helper or the function appears within 12 lines of a cited "Raised at" line at `20a7b268`.
  - The exception is WK-29. Its raising function re-codes the connector's refusal (`unconnected`, `tenant_provisioning/trusted_invocation.rs:96-100`), so no literal stands there. Its pin asserts `invalid_input` (`tenant_provisioning/trusted_invocation_tests.rs:412`, `:422`), checked by hand.
  - At `21e9a23b`, over 192 rows, the same check passed 119 of 120, before and after the merge. Its exception then, WK-02, the CLI preamble, passes now.
- **The re-verification audit at batch 57**, by the background agent (§4's introduction). All 1750 cites resolve within their files at `20a7b268`, and each of the 305 labelled test cites lands on its `fn`. 133 of the 139 code rows pass its own 12-line check, and the other 6 were checked by hand.
- **The re-verification audit at batch 59**, by the background agent (§4's introduction).
  - All 2049 cites resolve within their files at `85ac50c8`, 1963 of them in §3's introduction and §4.
  - Of the 346 labelled cites, the 338 test cites land on their `fn`. The other 8, call sites and `for_test`, were read by hand.
  - 139 of the 145 code rows pass the 12-line check. The other 6 (WK-29, B-03, B-05, B-08, B-13 and B-14) were checked by hand.
- **The same audit at this branch's phase-2 tree** (`83136254`, §4.7.1 item 10).
  - All 2091 checked cites resolve within their files, 1964 of them in §3's introduction and §4. The 155 cites moved from `85ac50c8` name the same text.
  - 339 of the 347 labelled cites land on their `fn`. The other 8 are the hand-read ones above.
  - 139 of the 145 code rows pass the 12-line check, and the same 6 were checked by hand.
- **By hand.** K-04, K-07, V-03, V-06, E5's `outcome` and K's `pending` match their cited lines exactly (§4's introduction). Their files are unchanged from `21e9a23b` to `20a7b268`. To `85ac50c8`, only K-04's and K-07's `reader_apply/closure/production.rs` changed: batch 58's 6-line `CR_S4_1_PROTOCOL` sits above both, so their cites moved by 6 and name identical text. Phase 2 part 1's ledger hook moves them again (§4's introduction).
- **Re-basing.**
  - Batch 51's cites were moved with a line map, and batch 52's 28 `readiness` cites were re-based with a check that each still names identical text.
  - Batches 55 to 57's were re-based with `git diff` line maps, and each cite in a changed hunk was re-read (§4's introduction).
  - Outside §3's introduction and §4, only three cites moved: §2 row 8's two `journal.rs` lines and §3.2's `trusted_invocation.rs` line. A check of every cite there against the files changed since `21e9a23b` found no other.
  - Batches 58 and 59's were re-based in one map, from `9858a2fd` to `85ac50c8`: 577 cites moved, and 43 in changed hunks were re-read (§4.7.1 item 9). Outside §3's introduction and §4, 16 moved and 4 were re-read, in §2, §3.2, §3.3, §3.5, §6 and this section.
  - Phase 2 part 1's were moved in one map, from `85ac50c8` to this branch's phase-2 tree: 155 cites in the three hooked files, each to identical text. Three were flagged and re-read (§4.7.1 item 10).

### 7.6 Decision 41's S7 required set

Built from this branch's sources, as the JCS of the sorted `[{target, case}]` list (keys `case` and `target`):
- At HA `21e9a23b`, 117 cases: `ha_disposable_writer_azurite` 97 (its `EXPECTED_TESTS`), `ha_disposable_writer_admission` 15 (its `EXPECTED_TESTS`), `authority_bootstrap_azurite` 2 (its two `#[test]` functions, since it has no registry) and `lib` 3 (`HA_AZURITE_LIB_TESTS`). SHA-256 `b3bf02db7e5b20cfc7d172a67c56e9c5691c271966b5c30b89ed68b6c2907278`, 12,071 bytes. It equals Task B's list.
- With this branch, 121 cases: `lib` gains the four D2 tests of §2. SHA-256 `d54c85a308179466a2b638e0134db26c55647cd53b459bd2ff16793db33d3035`.
- Both were sent to the CI child, who drafts W1b, on 2026-12-04.
- **W1b, regenerated in the first commit,** with the CI child's steps:
  1. The suite's S7 pins (`s8-acceptor-policy.test.ps1`) moved to 121 cases and `d54c85a3…`. The suite asserts them before it writes anything.
  2. `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-acceptor-policy.test.ps1 -WritePolicy` rewrote the draft once, over the parent's (`2c9f7a16`), keeping its draft status and placeholders.
  3. The generator's own count and pin print `121 d54c85a3…` on pwsh and on Windows PowerShell 5.1: the same list as S7a's above.
  4. The suite, without `-WritePolicy`, passes 76 checks on each shell. It had 66 on batch 57, before the s2-c slice.
- **The draft's change.** Only `s7.required_cases` changed: it gains exactly the four D2 tests, and nothing else in the document differs. It is still printable ASCII with no BOM and no line ending: 39,254 bytes in the first commit, SHA-256 `28f841d4ce4169f7371a6db3f27f8949a1b8ba2e7bc4c65ff53634702de8dc4b` (38,720 in the parent, `2c9f7a16`, whose s2-c entry it keeps unchanged). The CI child's later s2-c regeneration, for batch 61, leaves S7 at 121; it isn't on this branch.
- **The S7 record, replayed on batch 57.** Batch 57's ha-azurite job ends with `s8-required-cases.py --kind s7`. It requires every W1b S7 case `ok` in its target's log, nothing failed or ignored, and one test executable per target. Its `lib` cases are the 7 of CI's lib row, so that row was replayed on P0M4's build exactly as ci.yml runs it:
  - ci.yml's 7 `HA_AZURITE_LIB_TESTS` names, with `--features server,ha-fault-barriers --lib -- --ignored --exact --test-threads=1`, libtest's stdout and cargo's stderr in separate files, and a fresh disposable container (201, then 202);
  - 7 passed, 0 failed, 0 ignored, 4283 filtered out, in 5.68 s;
  - the script's own `s7_cases` and `check` (S7 mode) over the regenerated draft and those logs: 121 cases, `lib` 7, all 7 `ok`, one executable, no problem;
  - `--tested-executable lib` printed the executable's SHA-256.

  That replay's cargo had no colour setting. Two more used CI's, `CARGO_TERM_COLOR=always`, which `dtolnay/rust-toolchain` exports, and checked each with `7009b00d`'s script:
  - **Without `--color never`:** 7 passed, but cargo coloured its `Running` line, so the check found no executable (`0 test executables ran, not one`). Batch 57's first CI run (47454456182) failed this way: its S7 record found no executable for any ha-azurite target, and `ha-s3-b2` and `ha-cr-s4-1` failed the same way.
  - **With `--color never`, as ci.yml runs the row since `7009b00d`:** 7 passed, the check passed, and `--tested-executable lib` printed the same SHA-256. `7009b00d`, the CI child's fix, is an ancestor of this commit.

  CI's own S7 record then passed on batches 58 and 59, over this draft (§7.7).

### 7.7 Not run, and CI

- **Phase 2 part 2.** The integrated run (§5), KV-G4 and SA-R2 (§3.5, §3.6) waited for S5's `production::run` slice, which landed in batch 61 (`4e15010a`), and for its end-to-end tests (D3). They are §9's. I+E6 is a residual (§3.7).
- **CI.** Phase 1's two commits landed in batch 58. VLite CI passed on batch 58 (`b16c099f`, run 47471737255) and on batch 59 (`85ac50c8`, run 47475969292), 37 jobs each.
  - In each, ha-azurite's run step and its S7 record step passed. These facts were read with `gh run view --json jobs`.
  - Each run's `ha-azurite-result.json` artifact, downloaded and read, gives result `pass` and policy SHA-256 `28f841d4…` (the draft at this branch's tree). All 121 cases are `ok`: `authority_bootstrap_azurite` 2, `ha_disposable_writer_admission` 15, `ha_disposable_writer_azurite` 97 and `lib` 7.
  - Phase 2 part 1 landed in batch 63, and its CI is recorded in §9.6.
- **Gates.** No production, D9, S7/S8, production C4 or `aca-old-volume-closure` gate is claimed. Every result here is local emulator or in-process evidence.

## 8. Phase 2 part 1: evidence ledger

Every row is **EXECUTED** unless it is labelled otherwise.

### 8.1 Commits, base and method

- **Base.** Batch 59 (`85ac50c8`), plus the five commits in the header. Commit 5 (`83136254`) carries the phase-2 code tree, and this record's commit changes only this document.
- **Written on batch 58, cherry-picked unchanged.** Commits 3 to 5 were written on batch 58 (`b16c099f`), each in its own worktree, where their mutant campaigns ran. They were then cherry-picked onto this branch.
  - Each cherry-pick has its original's patch-id (`git patch-id --stable`): `ccd91d2c` and `637393af`, `e62111bf` and `2592fb3c`, `266dbc8d` and `83136254`.
  - Batch 59 changes none of their files. So every phase-2 file at `83136254` equals its measured tree's, except BK's module comment: commit 1 rewrote it (8 lines in, 6 out, comments only).
- **Environment.** As §7.1, but with no Azurite: every phase-2 test is in memory.
- **Mutant runners.** These are session tooling, not committed: `hook_mutants.py`, `bk3_mutants.py` and `kv1_mutants.py`. Each follows §7.1's method:
  - its own copy and target per id, each mutant's target a copy of its control's;
  - `CARGO_INCREMENTAL=0`, no debug info, features `server`, and every build log showing `Compiling vlite v0.7.12 (<the id's copy>)`;
  - each anchor occurring exactly once;
  - a named run by exact name, and lane runs that `--skip` the new module, so no new test runs in a lane.

### 8.2 The hooks' campaign

The runner is `hook_mutants.py`, on batch 58 plus `ccd91d2c`. P0-H's snapshot is `d991f12e562a7e2a69ec379a4fa8bd5f767c0d16512013bec52ed1cd6d8807c4`, which the runner's digest of `git archive ccd91d2c` reproduces.

Each mutant reads the version again, right after the hook and before the write, and uses it as the write's If-Match. If that read fails or finds nothing, the mutant keeps the original condition.

| Id | Edit | Named run p/f/i (3 tests) | Lane selectors without the hook tests, p/f/i | Verdict | Build s |
|---|---|---|---|---|---|
| P0-H | none (pristine control) | 3/0/0; failed: none | `reader_apply::closure` 95/0/1; `tenant_provisioning` 1218/0/4; `tenant_provisioning::guard` 25/0/1 | **PRISTINE OK** | 690 |
| M-K3-R1 | `reader_apply/closure/production.rs` `update`: the head's fresh ETag before `commit` | 2/1/0; failed: `k3_takeover_after_the_final_owner_check_refuses_the_stale_commit`. The stale index append committed: `Ok(())`, not `Changed("closure resource CAS")`. | `reader_apply::closure` 95/0/1 | **KILLED (no lane selector kills it)** | 464 |
| M-J-R1 | `tenant_provisioning.rs` `update_journal_at`: the journal's fresh ETag as the `put`'s If-Match | 2/1/0; failed: `journal_takeover_after_the_final_fence_check_refuses_the_stale_mutation`. The stale `record_fenced` succeeded. | `tenant_provisioning` 1217/1/4: `suffix_seal::tests::dd009_e7_single_flight_the_seal_adopts_only_its_validated_tails_successor`, which finds 2 events, not 3 | **KILLED (lane also kills)** | 602 |
| M-G-R1 | `tenant_provisioning/guard.rs` `move_to`: the guard's fresh ETag as the `write`'s If-Match | 2/1/0; failed: `guard_suffix_handoff_after_the_final_check_refuses_the_stale_transition`. The stale `enable_writes` succeeded, and erased B's suffix owner. | `tenant_provisioning::guard` 25/0/1 | **KILLED (no lane selector kills it)** | 582 |

- **Specificity.** In each mutant's named run, the other two hook tests passed.
- **First case only.** Each test stops at its first failing case, so each failure names the first: the index append, `record_fenced` and `enable_writes`.

### 8.3 BK-G3's campaign

The runner is `bk3_mutants.py`, on batch 58 plus `e62111bf`. P0-BK3's snapshot is `8710284ebed07c8cc85a4904fec76f64701cddd1df8a583f159d33abcca3ae5e`, which a `git archive` of `e62111bf` reproduces. The lanes are the suffix selector, with `--skip bk_e5`, and `tenant_provisioning::no_reader_sources`.

| Id | Edit | Named run p/f/i (BK-G3) | Lane selectors without BK-G3, p/f/i | Verdict | Build s |
|---|---|---|---|---|---|
| P0-BK3 | none (pristine control) | 1/0/0; failed: none | suffix 117/0/1; `no_reader_sources` 41/0/0 | **PRISTINE OK** | 616 |
| M-BK3-NR | `failover_suffix/closure_adapter.rs:126`: the adapter no longer hands B's authorizer to K | 0/1/0. K's `begin` was Pending `Unreadable`, not Prepared. | suffix 115/2/1: `closure_adapter::tests::absent_binding_carries_exact_startup_into_every_backend_and_supersedes_a` and `closure_adapter::tests::held_owner_not_last_installed_owner_controls_finish_and_supersede`; `no_reader_sources` 41/0/0 | **KILLED (lane also kills)** | 490 |
| M-BK3-STARTUP | `failover_suffix/closure_adapter.rs:134`: K gets the startup at `epoch + 1` | 0/1/0. E5 stopped after `begin: Prepared`. | suffix 117/0/1; `no_reader_sources` 41/0/0 | **KILLED (no lane selector kills it)** | 623 |

- **Where E5 stops.** The reason E5 stops under M-BK3-STARTUP, its route-plan check (§3.3.1), is read from `driver.rs`. E5 logs Pending reasons only at debug level, so the test observes only that E5 made no further adapter call.

### 8.4 KV-G1's campaign

The runner is `kv1_mutants.py`, on batch 58 plus `266dbc8d`. P0-KV1's snapshot is `04bdacbb469359695e5d63fbd497a3621fa7e5bb4fee2d3a33f011100df13cc9`, which a `git archive` of `266dbc8d` reproduces. The named run is KV-G1 and KV-G3. The lanes are `tenant_provisioning::suffix_custody`, `tenant_provisioning::trusted_invocation` and `image_quarantine`, each with `--skip kv_custody`.

| Id | Edit | Named run p/f/i (KV-G1, KV-G3) | Lane selectors without KV-G1, p/f/i | Verdict | Build s |
|---|---|---|---|---|---|
| P0-KV1 | none (pristine control) | 2/0/0; failed: none | `suffix_custody` 13/0/0; `trusted_invocation` 25/0/0; `image_quarantine` 67/0/1 | **PRISTINE OK** | 643 |
| M-KV1-PREP | `tenant_provisioning/suffix_custody.rs:216`: `readers.prepared_checkpoint()` in place of `readers.digest()` | 1/1/0; failed: KV-G1, "custody's lifecycle carries R1's requirement: its exact Closed digest" | `suffix_custody` 12/1/0: `lifecycle_uses_every_named_source_and_records_all_rounds`; the others clean | **KILLED (lane also kills)** | 466 |
| M-KV1-PLAN | `tenant_provisioning/suffix_custody.rs:216`: `readers.plan_digest()` | 1/1/0; failed: KV-G1, the same assertion | `suffix_custody` 12/1/0, the same test; the others clean | **KILLED (lane also kills)** | 590 |
| M-KV1-KIND | `tenant_provisioning/suffix_custody.rs:181`: `NoReadersRequired` maps to `Handoff` | 1/1/0; failed: KV-G1, the same assertion | `suffix_custody` 11/2/0, adding `both_reader_requirements_keep_the_exact_closure_digest`; the others clean | **KILLED (lane also kills)** | 590 |
| M-KV1-V154 | `image_quarantine/records.rs:154`: KV-V's edit, only the round binds the committed lifecycle | 0/2/0; failed: KV-G1, "R2's lifecycle must not read back the round committed for R1's", and KV-G3 | `image_quarantine` 65/2/1: `production::tests::exact_readback_requires_index_full_lifecycle_and_current_boundary` and KV-G3; the others clean | **KILLED (lane also kills)** | 494 |

- **Digests.** K3's digests differ from run to run, because the fixture isn't deterministic. Every assertion compares within one run.

### 8.5 Checks on the phase-2 tree

Every check here ran on commit 5's tree (`83136254`) unless noted.

| Check | Result |
|---|---|
| `cargo test --locked --features server --lib` | 4374 passed, 0 failed, 17 ignored, in 213 s. The build had no warning. |
| `cargo test --locked --features server,ha-fault-barriers --lib` | 4378 passed, 0 failed, 17 ignored, in 267 s. The build had no warning. |
| Phase 2's 5 tests, and BK-G1 and BK-G2's 3, by name in those runs | All 8 ok under each feature set |
| Earlier, on batch 59 with commits 3 and 4 only: the closure, `tenant_provisioning` and suffix selectors under `server` | 1440 passed, 0 failed, 6 ignored; no warning |
| `cargo +1.100.1 fmt --all -- --check` | Clean |
| `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings` | Exit 0, no warning, 229 s |
| `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --profile test` | Exit 0, no warning, 200 s |
| Windows `cargo check --locked --features server,ha-fault-barriers --tests` | Exit 0, no warning, 127 s |
| `python tests/ci_workflows.py` | 75 tests, OK |
| `s8-acceptor-policy.test.ps1`, on pwsh and Windows PowerShell 5.1 | 76 checks each. The committed W1b equals the generator's output here, with S7 at 121 cases and `d54c85a3…`. |
| `git diff --check 85ac50c8`, over the code commits and this record | Clean |

**Lists**, from each test binary's `--list`:

| Build | Lib tests | Ignored | The E7 selectors' union (§5) | Ignored in the union |
|---|---:|---:|---:|---:|
| `--features server` | 4391 | 17 | 1840 | 7 |
| `--features server,ha-fault-barriers` | 4395 | 17 | 1840 | 7 |

- **Per selector** (§5, step 1), the same under each feature set: the suffix 119 (1 ignored), `tenant_provisioning` 1231 (4), `reader_apply` 192 (1), `image_quarantine` 68 (1), `control_state` 55, `writer_authority::image` 153 and `writer_fence::admission_record` 22. The union is the same set of 1840 names under both.
- **Against §7.4.** Batch 57's lists plus batches 58 and 59's tests, counted by name (§7.4), give 4386 lib tests and a union of 1835 under `server`, and 4390 lib tests under `server,ha-fault-barriers`. Phase 2 part 1 adds 5 tests: three in the union's `tenant_provisioning` (the journal and guard hooks, and KV-G1), one in `reader_apply` (the ledger hook) and one in the suffix (BK-G3). So 4391, 4395 and 1840 are exactly the expected counts.
- **Feature-specific tests.** The same six as §7.4: five exist only with `ha-fault-barriers` and one only without it, all in `writer_authority::barrier` and `writer_authority::disposable`.

### 8.6 Phase 1's mutants on this tree

Every anchor of §7.2's 12 mutants and BK's 4 occurs exactly once at `83136254`: 21 edits, by the same text check as at batch 59 (`anchors60.py`). No control ran here. The hooks are inert unless a test arms one, and no phase-1 test does.

### 8.7 Not run

- **No emulator run.** Every phase-2 test is in memory, and ha-azurite's lists don't change.
- **The integrated run** of §5, KV-G4 and SA-R2 are phase 2 part 2's (§9). I+E6 is a residual (§3.7).
- **Whole-library kills.** M-K3-R1, M-G-R1 and M-BK3-STARTUP ran against their lane selectors only. Unlike M-BK-ROSTER (§7.2), the whole library wasn't run against them.
- **CI.** Phase 2 part 1 landed in batch 63 (`6c311456`), and its CI passed (§9.6).

## 9. Phase 2 part 2: evidence ledger

**EXECUTED.** S7a and two background agents of this session ran everything here, in WSL Ubuntu-24.04 with local tools. None of it is CI evidence except §9.6's.

### 9.1 Commits, base and method

- **Base.** HA batch 65, `0540140b07e2544fd836b846458f185c5822f0d6`. It carries batch 63 (this branch's phase 2 part 1), batch 64's Dockerfile fix, S5's D3 (`84f555cf`) and P5 skeleton (`c26efca9`), and S2's transfer fix (`7a84ffba`). The pushed branch was at `bc4241e5`, which batch 65 contains, so this push is a fast-forward.
- **Commits.** `1277173d` (the scaffold), `7b2e6535` (KV-G4) and `34f315c3` (SA-R2), then the record (`a70870b9`), the merge of batch 67 (`fd132f97`) and its update (`054f2d88`, §9.8), and the merge of batch 69 (`a444b359`) and its update (§9.9). `git diff 0540140b 34f315c3` is part 2's four test files: three new, and the three-line mount appended to `tp/suffix_context_tests.rs`.
- **Where they were written.**
  - The scaffold first went in as `8dbbbf0d`, on S5's D3 as first merged onto batch 61 (`ba1b8212`).
  - KV-G4 (`0c4abc17`) and SA-R2 (`701e1a5e`) were written on it, each by a background agent in its own worktree, and each ran its campaign there (§9.2, §9.3). Scratch branches `mahpate-ha-s7a-e7i-p3-kv4` and `mahpate-ha-s7a-e7i-p3-sa2` keep both commits and `8dbbbf0d` reachable.
  - Both were cherry-picked onto batch 65 without a change: their blobs are the same (`73eb994a`, `219ea0ce`). The files they mutate are byte-identical at `8dbbbf0d` and `34f315c3`: `fs/driver.rs`, `fs/production.rs`, `tp/suffix_custody.rs` and `writer_admission.rs`.
- **Environment.** WSL Ubuntu-24.04 with 16 cores, shared with other sessions' builders: the load average ran from 9 to 46. Builds and tests use cargo 1.99.1, fmt and clippy 1.100.1, and the MSRV check 1.89.0, all with `CARGO_BUILD_JOBS=4`. Each worktree is the CRLF checkout of its commit (`core.autocrlf`); the repository stores LF.
- **Mutant method.** Each campaign has one `rsync` copy of its worktree and one target, with `CARGO_INCREMENTAL=0` and no debug info.
  - Each mutant is written anew from the worktree's bytes. Its anchor must occur exactly once, and the diff must be exactly one hunk.
  - Afterwards the original bytes are written anew and `cmp`-checked.
  - Every build log shows the copy compiled (`Compiling vlite v0.7.12 (<copy>)`).

### 9.2 KV-G4's campaign

The runner is `kv4_mutants.py`, at `0c4abc17`. `diff -rq` of the copy against the worktree was empty before and after the campaign. The named run is KV-G4's two tests by `--exact`. D3 is `server::tenant_provisioning::suffix_context::tests --skip item9`: D3's 11 tests, before its L5. The lanes are the driver (`server::failover::operations::phase_two::lifecycle::suffix::driver`, with BK-G3), the production lane (`…::suffix::production`) and PC's (`server::tenant_provisioning::suffix_custody`, with KV-G1). The whole library, with `--skip item9`, ran when neither D3 nor a lane killed the mutant.

| Id | Edit | KV-G4 p/f/i | D3 p/f/i | Lane p/f/i | Whole library | Verdict | Build s |
|---|---|---|---|---|---|---|---|
| P0 | none (pristine control) | 2/0/0 | 11/0/0 | driver 24/0/0; production 7/0/0; PC 14/0/0 | not run | **PRISTINE OK** | 1025 |
| M-KV4-PEND | `failover_suffix/driver.rs:715`: V's verdict at K3's Prepared checkpoint | 0/2/0; both: "V's verdict is at K3's Closed checkpoint as stored" | 11/0/0 | driver 24/0/0 | 4399/0/17 | **KILLED (only by KV-G4)** | 1690 |
| M-KV4-CLOSED | `failover_suffix/driver.rs:669`: ReaderClosed at the Prepared checkpoint | 0/2/0; both: "E5 journals K3's Closed checkpoint, as stored" | 11/0/0 | driver 7/17/0, BK-G3 and 16 fake-driver tests | not run | **KILLED (lane also kills)** | 951 |
| M-KV4-RPREP | `failover_suffix/driver.rs:650`: the resumed arm's plan at the Closed digest | 1/1/0; the takeover test: "E5 journals K3's Prepared checkpoint, as stored, as its plan" | 11/0/0 | driver 19/5/0 | not run | **KILLED (lane also kills)** | 734 |
| M-KV4-REV | `failover_suffix/driver.rs:241`: a receipt's revision is the lifecycle generation | 0/2/0; both at the plan assertion | 11/0/0 | driver 23/1/0, BK-G3 only | not run | **KILLED (lane also kills, only through BK-G3)** | 386 |
| M-KV4-OBSERVED | `failover_suffix/production.rs:392`: V's startup loses its first head | 0/2/0; both at the verdict: V's reason is a changed round boundary | 10/1/0 | production 7/0/0 | not run | **KILLED (D3 also kills)** | 302 |
| M-KV4-VEPOCH | `failover_suffix/production.rs:466`: V reads the successor's epoch as E's | 0/2/0; the journal stops at ReaderClosed | 7/4/0 | production 7/0/0 | not run | **KILLED (D3 also kills)** | 248 |
| M-KV4-VREADER | `tenant_provisioning/suffix_custody.rs:216`: V's lifecycle names the Prepared checkpoint | 2/0/0 | 11/0/0 | PC 12/2/0, with KV-G1 | not run | **SURVIVES KV-G4 (lane kills)** | 249 |
| P0-END | none | 2/0/0 | 11/0/0 | driver 24/0/0; production 7/0/0; PC 14/0/0 | not run | **PRISTINE OK** | 413 |

- **K3's digests differ between `World::new()` instances**, so every expected value is read from storage in its own world.
- **Worktree checks at `0c4abc17`.** KV-G4 passed 2/0/0 under each feature set, and D3's whole module 13/0/0. fmt and clippy 1.100.1 exited 0 with no warning, and the MSRV check passed.

### 9.3 SA-R2's campaign

The runner is `sa2_mutants.py`, at `701e1a5e`. The named run is SA-R2's two tests by `--exact`, and D3 is as in §9.2. The lanes are `…::suffix::production`, `…::suffix::startup_adapter`, `…::suffix::admission_adapter` and A's `server::writer_fence::admission_record` (`writer_admission.rs`). The whole library never ran: D3 or a lane killed every mutant. D3's failing 8 are the same for every construction mutant: each of its tests that expects the run to pass S and A.

| Id | Edit | SA-R2 p/f/i | D3 p/f/i | Lanes p/f/i (production, startup, admission adapter, admission record) | Verdict | Build s |
|---|---|---|---|---|---|---|
| M-SA2-SETS-X | `failover_suffix/production.rs:214`: S's sets read the archive's store as coordination | 0/2/0 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 392 |
| M-SA2-ARCHIVE | `failover_suffix/production.rs:215`: another data container | 0/2/0 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 713 |
| M-SA2-STOREID | `failover_suffix/production.rs:216`: another store ID | 0/2/0 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 950 |
| M-SA2-CTX | `failover_suffix/production.rs:217`: another measurement profile | 0/2/0 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 448 |
| M-SA2-HISTEPOCH-M1 | `failover_suffix/production.rs:218`: the history at E's epoch | 0/2/0 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 314 |
| M-SA2-HISTEPOCH-P1 | `failover_suffix/production.rs:218`: the history at E+2's | 0/2/0 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 253 |
| M-SA2-ATARGET | `failover_suffix/production.rs:222`: A's archive target with another container | 1/1/0; test 1, "A: S's claim with the first head as stored" | 3/8/0 | no kill | **KILLED (D3 also kills)** | 594 |
| M-SA2-RECORD | `failover_suffix/production.rs:223`: T's record at another revision | 1/1/0; test 1 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 297 |
| M-SA2-BINDGEN | `failover_suffix/production.rs:224`: the binding generation + 1 | 1/1/0; test 1 | 3/8/0 | no kill | **KILLED (D3 also kills)** | 246 |
| M-SA2-A-CLAIMREV | `writer_admission.rs:300` deleted: A doesn't hold the claim to S's revision | 1/1/0; test 2, "A refused the claim's new revision" | 11/0/0 | 7/0/0, 29/0/0, 7/0/0, 21/1/0: `the_adapter_observes_matching_changed_and_superseded_first_heads` | **KILLED (lane also kills)** | 429 |
| P0-FINAL | none (pristine control, after the campaign) | 2/0/0 | 11/0/0 | 7/0/0, 29/0/0, 7/0/0, 22/0/0 | **PRISTINE OK** | 599 |

- **Red-first.** Test 1 fails under all nine construction mutants, and test 2 under S's six and M-SA2-A-CLAIMREV. Both pass on the pristine tree.
- **No kill** means all four lanes passed in full: 7/0/0, 29/0/0, 7/0/0 and 22/0/0.
- **A first campaign** ran before clippy's two `cloned_ref_to_slice_refs` fixes; its control and M-SA2-STOREID matched these. It was stopped, its PIDs only, and every mutant was run again on the committed file.
- **Worktree checks at `701e1a5e`.** SA-R2 2/0/0, D3's whole module 13/0/0 and the four lanes passed under each feature set. fmt and clippy 1.100.1 exited 0 with no warning.

### 9.4 The final-tree re-check

The runner is `recheck_final.py`, at `34f315c3`. Its copy is an `rsync` of the worktree; `diff -rq` of `src/` and `tests/` and `cmp` of `Cargo.toml` and `Cargo.lock` against the worktree were clean before the campaign.
- **Each run.** All four part-2 tests by `--exact`, so KV-G4's under SA-R2's mutants and SA-R2's under KV-G4's, and D3 with `--skip item9`, now 12 tests with its L5. The whole library with `--skip item9` ran for P0, M-KV4-PEND and M-SA2-A-CLAIMREV.
- **The anchors** are the campaigns' own; SA-R2's multi-line ones follow the worktree's CRLF.
- **The selection.** D3 gained its L5 test, which can only add kills. So KV-G4's five mutants that D3 didn't kill run again here, to see whether L5 kills one; M-KV4-OBSERVED and M-KV4-VEPOCH, which D3 already killed, can't change. Of SA-R2's, M-SA2-A-CLAIMREV runs because D3 survived it, plus one construction mutant each of S's and A's.

| Id | Edit | KV-G4 p/f/i (two runs) | SA-R2 p/f/i (two runs) | D3 p/f/i | Whole library | Verdict | Build s |
|---|---|---|---|---|---|---|---|
| P0 | none (pristine control) | 2/0/0 | 2/0/0 | 12/0/0 | 4407/0/17 | **PRISTINE OK** | 725 |
| M-KV4-PEND | `failover_suffix/driver.rs:715` | 0/2/0; both at the verdict's checkpoint | 2/0/0 | 12/0/0 | 4407/0/17 | **KILLED (only by KV-G4)** | 530 |
| M-KV4-CLOSED | `failover_suffix/driver.rs:669` | 0/2/0; both at ReaderClosed | 2/0/0 | 12/0/0 | not run | **KILLED (lane also kills)** | 519 |
| M-KV4-RPREP | `failover_suffix/driver.rs:650` | 1/1/0; the takeover test, at the plan | 2/0/0 | 12/0/0 | not run | **KILLED (lane also kills)** | 388 |
| M-KV4-REV | `failover_suffix/driver.rs:241` | 0/2/0; both at the plan | 2/0/0 | 12/0/0 | not run | **KILLED (lane also kills)** | 475 |
| M-KV4-VREADER | `tenant_provisioning/suffix_custody.rs:216` | 2/0/0 | 2/0/0 | 12/0/0 | not run | **SURVIVES KV-G4 and D3 (lane kills)** | 423 |
| M-SA2-A-CLAIMREV | `writer_admission.rs:300` deleted | 2/0/0 | 1/1/0; test 2, "A refused the claim's new revision" | 12/0/0 | 4406/1/17: only `the_adapter_observes_matching_changed_and_superseded_first_heads` | **KILLED (lane also kills)** | 511 |
| M-SA2-STOREID | `failover_suffix/production.rs:216` | 0/2/0; the run never reaches K | 0/2/0; both at S's claim | 3/9/0 | not run | **KILLED (D3 also kills)** | 751 |
| M-SA2-BINDGEN | `failover_suffix/production.rs:224` | 0/2/0; the run never reaches K | 1/1/0; test 1, "A: S's claim with the first head as stored" | 3/9/0 | not run | **KILLED (D3 also kills)** | 338 |

- **Every result matches the original campaigns** (§9.2, §9.3). Each kill lands on the same assertion: KV-G4's `tp/suffix_context_item9_kv_tests.rs:163` (PEND), `:158` (CLOSED) and `:153` (RPREP and REV), and SA-R2's `tp/suffix_context_item9_sa_tests.rs:127` and `:222` (STOREID), `:132` (BINDGEN) and `:227` (A-CLAIMREV). No build had a warning.
- **D3's L5 test** kills none of KV-G4's mutants or M-SA2-A-CLAIMREV. Under the two construction mutants it fails with D3's other 8: it also expects the run to pass S and A.
- **The whole library** at the final tree confirms the two single-killer claims: under M-KV4-PEND nothing outside part 2 fails, and under M-SA2-A-CLAIMREV only A's lane test fails.
- **A first attempt, at the scaffold's first base on batch 64** (see Base), was stopped after its control, by its own PIDs, when batch 65 landed. That control's whole library failed one test, `group_commit::tests::expiry_put_and_metadata_patch_share_a_durable_group`: 2 durable groups, not 1, under a load average of 28. The test waits on a 100 ms group window (`group_commit.rs:742-745`), and it passed in every later run here: P0's, the two mutants' and §9.5's two full libraries.

### 9.5 Checks on the part-2 tree

The serialized final-source run (`e7i-p3-final.sh`) ran §5's steps one after another on `34f315c3`'s worktree, in one target directory, from 10:54Z to 12:31Z. Its sources stayed `34f315c3` throughout: after the run, `git diff 34f315c3` over `src/`, `tests/`, `Cargo.toml`, `Cargo.lock`, `.github/` and `deploy/` was empty, and only this record had changed.

| Check | Result |
|---|---|
| `cargo test --locked --features server --lib` | 4411 passed, 0 failed, 17 ignored, in 270 s. The build (963 s) had no warning. |
| `cargo test --locked --features server,ha-fault-barriers --lib` | 4415 passed, 0 failed, 17 ignored, in 344 s. The build (431 s) had no warning. |
| §5 step 1, the E7 selectors | 1868 passed, 0 failed, 7 ignored, under each feature set |
| Part 2's 4 tests and D3's 12, by name in the two library runs | All ok under each feature set |
| §5 steps 2 and 5: the ha-azurite job, replayed (below) | Its 9 targets and the lib row pass; the S7 record passes, 121 of 121 |
| §5 step 4 | 60 passed, 0 failed, in 112 s: `server_guard_differential` 23, `server_failover_cli` 1, `server_reader_apply_cli` 19, `server_writer_authority_cli` 8 and `server_admin` 9 |
| `cargo +1.100.1 fmt --all -- --check` | Clean |
| `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings` | Exit 0, no warning, 653 s |
| `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --profile test` | Exit 0, no warning, 163 s |
| Windows `cargo check --locked --features server,ha-fault-barriers --tests` | Exit 0, no warning, 252 s |
| `python tests/ci_workflows.py` | 75 tests, OK |
| `s8-acceptor-policy.test.ps1`, on pwsh and Windows PowerShell 5.1 | 78 checks each. The committed W1b keeps S7 at 121 cases, `d54c85a3…`. |
| `git diff --check 0540140b`, over the code commits and this record | Clean |

**The ha-azurite replay.** `e7i-p2-azurite.sh` runs ci.yml's ha-azurite build step, its run step with the job's environment, and its S7 record step. Its one deviation from CI is the emulator: S7a's Azurite 3.38.0 container on 127.0.0.1:10117, not npm's on 10000. The build took 782 s, with no warning.

| Target | Result | Passed | Failed | s |
|---|---|---:|---:|---:|
| `cloud_backup_azurite` | pass | 1 | 0 | 63 |
| `gateway_azurite` | pass | 1 | 0 | 29 |
| `reader_apply_azurite` | pass | 2 | 0 | 73 |
| `writer_authority_azurite` | pass | 5 | 0 | 254 |
| `ha_chaos_azurite` | pass | 8 | 0 | 444 |
| `ha_disposable_writer_azurite` | pass | 97 | 0 | 303 |
| `ha_disposable_writer_admission` | pass | 15 | 0 | 151 |
| `authority_bootstrap_azurite` | pass | 2 | 0 | 16 |
| `writer_membership_azurite` | pass | 1 | 0 | 4 |
| lib (7 named tests) | pass | 7 | 0 | 50 |

- **The lib row** ran in one fresh disposable container, created 201 and deleted 202.
- **The S7 record step** exited 0: "All 121 s7 required cases passed in 4 targets". Its `ha-azurite-result.json` gives result `pass`, policy SHA-256 `a61e985a…` (the draft W1b as committed at `e0687abe`, so not evidence about an approved W1b), and `authority_bootstrap_azurite` 2, `ha_disposable_writer_admission` 15, `ha_disposable_writer_azurite` 97 and `lib` 7, every case `ok`.

**Lists**, from each test binary's `--list`:

| Build | Lib tests | Ignored | The E7 selectors' union (§5) | Ignored in the union |
|---|---:|---:|---:|---:|
| `--features server` | 4428 | 17 | 1875 | 7 |
| `--features server,ha-fault-barriers` | 4432 | 17 | 1875 | 7 |

- **Per selector** (§5, step 1), the same under each feature set: the suffix 120 (1 ignored), `tenant_provisioning` 1265 (4), `reader_apply` 192 (1), `image_quarantine` 68 (1), `control_state` 55, `writer_authority::image` 153 and `writer_fence::admission_record` 22. The union is the same set of names under both.
- **Against §8.5.** `git diff bc4241e5 34f315c3` adds 37 `#[test]` and `#[tokio::test]` attributes in `src/` and removes none.
  - `tenant_provisioning` gains 34: D3's 12, S2's world's 8, item 8's and P5's 7 in `tp/trusted_invocation_tests.rs`, KV-G4's 2, SA-R2's 2, the D9 candidate's 2 and `drv_request`'s 1.
  - The suffix's production lane gains 1, and `writer_authority` 2, outside the union.
  - So 4391 + 37, 4395 + 37 and 1840 + 35 are exactly the listed counts.
- **Feature-specific tests.** The same six as §8.5: five exist only with `ha-fault-barriers` and one only without it, all in `writer_authority::barrier` and `writer_authority::disposable`.

### 9.6 CI

- **Phase 2 part 1** landed in batch 63 (`6c311456`). S7a read its CI on that commit:
  - VLite CI run 47493445718: 37 of 37 jobs succeeded, including ha-azurite's run step and its S7 record step;
  - Dashboard UI run 47493456191: 2 of 2;
  - ha-azurite's `ha-azurite-result.json` artifact: result `pass`, policy SHA-256 `a61e985a…` (W1b at batch 62: the same draft, `e0687abe`), and all 121 S7 cases `ok`: `authority_bootstrap_azurite` 2, `ha_disposable_writer_admission` 15, `ha_disposable_writer_azurite` 97 and `lib` 7.
- **Phase 2 part 2** landed in batch 68 (`ad5265a6`): commits 1 to 4. S7a read its CI on that commit:
  - VLite CI run 47520598612: 37 of 37 jobs succeeded, including ha-azurite's run step and its S7 record step;
  - Dashboard UI run 47520601650: 2 of 2;
  - ha-azurite's `ha-azurite-result.json` artifact: result `pass`, policy SHA-256 `a61e985a…` (the same draft), and all 121 S7 cases `ok`, in the same four targets with the same counts as batch 63's.
- **Batch 69** (`23f58f40`), which this branch merged as `a444b359`, carries no code of this branch's beyond batch 68's: `git diff 23f58f40 a444b359` is this document only. S7a read its CI:
  - VLite CI run 47524982941: 37 of 37;
  - Dashboard UI run 47524986091: 2 of 2;
  - ha-azurite's artifact: result `pass`, policy `a61e985a…` (the same draft), and all 121 S7 cases `ok` (2, 15, 97 and 7).

### 9.7 Not run

- **I+E6** is a residual (§3.7, §6 ruling 8).
- **At the final tree, seven of SA-R2's nine construction mutants weren't re-run.** §9.4 re-ran two, one each of S's and A's. The seven's files and tests are byte-identical, and D3 kills each. Nor were KV-G4's M-KV4-OBSERVED and M-KV4-VEPOCH, which D3 killed at `ba1b8212`: a new D3 test can only add kills.
- **Whole-library kills.** The whole library ran only for the pristine controls, M-KV4-PEND and, at the final tree, M-SA2-A-CLAIMREV.
- **No Azure, and no emulator change.** ha-azurite's lists don't change, and §9.5's emulator replay is local evidence.

### 9.8 The batch-67 update

- **Commits.** `fd132f97` merges HA batch 67 (`4d4016398097f2512db99d87fde8710a0429f482`) into `a70870b9` without a conflict: batches 66 and 67 touch none of part 2's files. `git diff 4d401639 fd132f97` is part 2's four test files and this document. The update that follows changes only this document.
- **The document.** §4 was re-based from `34f315c3` to `fd132f97` and re-verified there, read-only (§4's introduction; §4.7.1 item 11).
  - G-09 and G-10 were rewritten, and G-11 to G-13 added.
  - WK-45, the D9 gate row, 4.1's fact on G, 4.3.11's introduction and 4.7's notes on decision 41's readers were updated.
  - Every other section's evidence stays at `34f315c3`: §3's pairs and the runs and campaigns of §5 to §9.7 ran there.
- **A check of the merged tree.** S7a ran it in WSL Ubuntu-24.04, with cargo 1.99.1 and `CARGO_BUILD_JOBS=4`, under `server` only, on 2026-12-05 from 12:49Z to 12:56Z.
  - The lib built at `fd132f97` without a warning (`Compiling vlite v0.7.12 (/mnt/q/Temp/s7a-e7i)`, 229 s).
  - `server::tenant_provisioning::suffix_context`, `…::trusted_invocation` and `…::d9_readers`: 174 passed, 0 failed, 0 ignored, part 2's four tests among them.
  - The whole lib: 4428 passed, 0 failed, 17 ignored. Against `34f315c3`'s list it adds 17 tests and removes none: batch 67's 16 (S3's 7, S7's 7 and lane I's two `authorize` tests) and batch 66's barrier control test.
- **Re-checks.** The audit (§4's introduction) and the dashboard scan (85 codes, every one covered) were re-run at `fd132f97`, and `git diff --check` is clean.
- **Not run for this update:** the `server,ha-fault-barriers` lib, the Azurite targets, fmt, clippy, the MSRV check and any mutant. No code of this branch changed, and the files part 2's mutants patch are byte-identical at `34f315c3` and `fd132f97`.

### 9.9 The batch-69 update

- **Commits.** `a444b359` merges HA batch 69 (`23f58f40f3924156fb1dea757dc5f4829c0cc87d`), which carries batch 68, into `054f2d88` without a conflict. Batch 68 carries part 2 (`a70870b9`), so `git diff 23f58f40 a444b359` is this document only: §9.8's update, which HA doesn't carry yet. The update that follows changes only this document.
- **The document.** §4 was re-based from `fd132f97` to `a444b359` and re-verified there, read-only (§4's introduction; §4.7.1 item 11).
  - G-09 was rewritten for S2's readers over P2's, and the `TI2::` and `D9A::` prefixes added. G-01 gains `acceptance_object` and its pin, and G-10 S2's reads.
  - TS-01, TS-06, TS-07, WK-02, WK-26, WK-28, WK-29, WK-34, WK-42 and I-02 were re-cited for the code batch 69 moved.
  - 4.1's facts on G, 4.3.11's introduction and production path, §4.6's scan and tables, 4.7.2's notes on decision 41's readers, `drv_request`, d9-accept, `managed_identity_claims` and P2a, and 4.7.3's items 6, 10 and 13 were updated.
  - §9.1, §9.6 and §9.7 record the commits and part 2's CI. Every other section's evidence stays at `34f315c3`.
- **A check of the merged tree.** S7a ran it in WSL Ubuntu-24.04, with cargo 1.99.1 and `CARGO_BUILD_JOBS=4`, under `server` only, on 2026-12-05 from 14:23Z to 14:46Z. It ran over the worktree at `a444b359`, with this document's edits uncommitted; no test reads this document.
  - The lib built without a warning (`Compiling vlite v0.7.12 (/mnt/q/Temp/s7a-e7i)`, 969 s from a cold cache).
  - `server::tenant_provisioning::suffix_context` (25), `…::trusted_invocation` (60), `…::d9_readers` (99), `…::d9_accept` (22) and `server::failover::operations::phase_two::lifecycle::suffix::qualification` (27): 233 passed, 0 failed, 0 ignored, part 2's four tests among them.
  - The whole lib: 4443 passed, 0 failed, 17 ignored. Against `fd132f97`'s list it adds 15 tests and removes none: batch 68's 9 (S2's eight `live_s2` tests and FU-D3-1's suffix-world test) and batch 69's 6 (four of d9-accept's, its admin route test and lane I's `p5_d9_connects_from_its_target_files_and_assembles_at_publication`).
- **CI.** Batch 68's and batch 69's runs passed (§9.6).
- **Re-checks.** The audit (§4's introduction: 0 problems) and the dashboard scan (88 codes, every one covered) were re-run at `a444b359`, and `git diff --check` is clean.
- **Not run for this update:** the `server,ha-fault-barriers` lib, the Azurite targets, fmt, clippy, the MSRV check and any mutant. No code of this branch changed, and the files part 2's mutants patch are byte-identical at `34f315c3` and `a444b359`.
