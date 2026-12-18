# DD-009 S5 prefix: lifecycle and reservation integration for steps 1-6 (offline evidence)

- **Authority.** Coordinator decision 4, made under the user's delegation ("Don't stop untill HA is delivered, take your best judement in my absens for any approval."), assigned this slice. It is an agent implementation record, not an owner confirmation, a qualification or a gate change. The owner session folds it into the PRDs; this file does not edit them.
- **Scope.** The S5 prefix: frozen steps 1-6 of the DD-009 identity and ordering contract (`design-tenant-provisioning.prd.md`, "DD-009 frozen identity and ordering contract") plus the managed-entry exclusions. Gap and test IDs (G1-G10, T1-T14) are those of the reviewed S5 gap report, `655067af:reports/a4554bacddcf49b3a1b470781ceb9852/7a15be1378fc406abb1900538535410a.md`. Steps 7-10 (S2/S3/S4/S6) are out of scope; only typed ports needed to compile are added.
- **Base.** Branch `mahpate-ha-s5-prefix`, created from `origin/mahpate-ha-ci-green` at `dd61a55e3a07da6063659b578e1622e052393356`.
- **Write scope.** `src/server/failover.rs`, `failover_operations.rs`, `failover_phase_two.rs`, `failover_phase_two_tests.rs`, `auto_failover.rs`, `tenant_provisioning/guard.rs`, the new `failover_lifecycle.rs` and `failover_lifecycle_tests.rs`, and this file. No integrator, S2, S3, reader or production-constructor file is edited.
- **Method.** Each test is written first and run against the code before its fix. Where a test needs an API that did not exist, a compiling scaffold that keeps the old behaviour is added first, so the red is behavioural, not a compile error; the scaffold is recorded with its red. After the fix, at least one mutation that reverts each guard is applied with `mutate.ps1` (one exact, unique text replacement; the file is restored and its SHA-256 re-checked), and the failing tests are listed. Cargo decides what to rebuild from file modification times, so every swap of a scaffold, mutation or restore writes the file anew (`WriteAllBytes`, a fresh mtime). In one coordinator run a `Copy-Item` restore kept the older mtime and cargo reused the scaffold build; that run was discarded and repeated.
- **Mutation selector** (unless a row says otherwise): `cargo test --locked --features server --lib -j 6 --no-fail-fast -- server::failover server::auto_failover server::tenant_provisioning::guard`. Baseline at `dd61a55e`: 162 passed, 0 failed (2980 lib tests in total).
- **Slices** (branch `mahpate-ha-s5-prefix`, in order; each section below is one slice):

  | Commit | Slice |
  |---|---|
  | `4c205916` | G3/T4 |
  | `56c19c9a` | G5/T5 |
  | `f61e382f` | G2/T3 |
  | `61f2c6ab` | G1/T1, the shortcut part, with CR-S5-1 and CR-S5-2 |
  | `131bd743` | G2 test hardening (MX1, MX5) |
  | `f16d22b4` | G4/T7 |
  | `9a3d1cbb` | The coordinator (`failover_lifecycle.rs`) for steps 1-6, with CR-S5-L1 to L6 |
  | `b826b422` | Review CR-S5-3 and CR-S5-4, and the F3 note |
  | `7698df86` | The G9 route-rollback row |
  | `62b75fbe` | Review CR-S5-5 to CR-S5-7 |
  | `cb3caa4e` | Decision 17: CR-S5-1 (1/2), the authority-record marker |
  | `9677e133` | Decision 17: CR-S5-1 (2/2), the production classifier |
  | `c7b12138` | Decision 17: CR-S5-L3, the `Journal.fence` wording |
  | `32b5a959` | Decision 23 design note (no code) |
  | `20c37eff` | Decision 17: CR-S5-L5, managed tenants refuse legacy control edits and admin deletion |
  | `dcfc57b1` | L5 validated at the HA `354a7bb4` merge; decision 23 approval and conditions recorded |
  | `c310caac` | Decision 17: CR-S5-L1, the production lifecycle slot port and the target-binding record |
  | `220ac92d` | Decision 23 slice 1 (23(a)): the `transfer` operation kind |
  | `78cd0fe3` | Decision 23 slice 1: its evidence (red, mutants, validation) |
  | `34e18101` | Decision 23 slice 2 (23(b)): the production phase-two adapter and the managed step 4 |
  | `35c7c523` | REG-008: the served phase enum names `retired` |
  | `69f31080` | Decision 23 slice 3 (23(a)): the guard handoff and the custody grant |
  | `f3a1b2f1` | Decision 23 slice 3: its mutant results |
  | `3850c547` | Decision 23 verbs slice (23(a)): `transfer-report`, `transfer`, and the work and cancel of a transfer |
  | `11e07e4a` | Decision 28: a headless transfer ends at T (review 69104bc4 F1) |
  | `473c97ff` | Review 69104bc4 F2 (the work's outcome) and F3 (one-path store IDs), with the runbook |
  | `f1ded332` | Review 69104bc4 F4 (ac151bd1 F2): an unknown T read back unchanged is unresolved |
  | `908e7f3f` | Review ac151bd1 tests 1, 2, 4, 5 and 6 |
  | `f4ac40fb` | Slice E ruling D5 on the headless path |
  | `82cf6ccb` | Decision 28: the node parity test lists `transferred` as an outcome |
  | `324fb40c` | The verbs slice, decision 28 and the review fixes: their evidence (red, mutants, validation) |
  | `5ceaf8a4` | CI (batch 24): the name-lookup scan reads modules declared inside inline test modules |
  | `a813042f` | Seed-publish integration: the runbook rows and test 6's transfer end to end |
  | `80565cb5` | Slice E0: the suffix facade and suffix-only ownership |
  | `4716f71c` | Seed-publish integration, the scan fix and slice E0: their evidence (red, mutants, validation) and E0's published signatures |
  | `4c19b287` | Slice E2: the exact landed gate |
  | `9b075959` | Slice E2: its evidence (red, mutants, validation) |
  | `5c2e2672` | Slice E4: the transfer route |
  | (this commit) | Slice E4: its evidence (red, mutants, validation), and the freeze of E5's signatures |

  Merges of `mahpate-vlite-ha-continue`: `d4efbe87` (`68a4d5fc`), `4551afc2` (`23ff83a8`), `f15523ea` (`24200a3b`), `2332dd3e` (`6005c9df`), `6808e377` (`a26961bd`), `7d6fe2eb` (`354a7bb4`), `f0145500` (`83e06f1b`), `eb159738` (`63197e0f`), `a9bb9456` (`2fe62062`), `a7829c53` (`f99c4ad3`), `e5119a01` (`617be8f1`), `11f15d17` (`d386fc1b`), `185c102f` (`700a5a96`) and `8c6f9b9e` (`ab294867`). Merges of `mahpate-ha-docs`: `a76efb14` (`a20c0b0b`), `70042e58` (`eaebb98e`), `827d4d13` (`d9632aa0`) and `f8e56920` (`c59b627c`). Only `7d6fe2eb` changed a file in this write scope: it brought the pool's four G4 survivor tests (`dd733003`, peer task `0f651f0c`) into `failover_phase_two_tests.rs`, unedited here, and they pass in the merged head's full lib. `a7829c53` changed only two shared files this file's later slices also edit: `docs/HA-ACA.md`, and `tests/graph_surface_parity.rs`, where S6 slice B's two `APPROVED_OPENAPI_ADDITION_EDITS` entries were merged beside the `retired` entry. `e5119a01` brought one line of `docs/HA-ACA.md`, eleven of `tests/graph_surface_parity.rs` and four of `src/openapi.json` (S3 and S4 work), and `11f15d17` four lines of `docs/HA-ACA.md`; none touched a code file the slices below edit, and each merged cleanly. `185c102f` brought one row of `docs/HA-ACA.md` (S2's `writer_image_attempt_exists`) and the UI's `tests/admin_tools.test.cjs` change (`d7b37d6a`), beside which E0's `operation_suffix_only` lines merged unchanged, as checked at E0; it touched no code file these slices edit. `8c6f9b9e` (batch 26b: S6 C1's capacity module, E3′'s K3 replay tests, S8 harness inputs and a D7 deflake) touched no file in this scope. Other merges: `481948b2` merges the pool's seed-publish facade `9d105054`, which is built on HA `b417e420` (batch 21) and so brings it too; `61dfa9b2` merges `5ceaf8a4`, pushed alone on `324fb40c` for batch 24; and `a74c85da` merges the pool's E1 `e881bc10` (built on `4716f71c`; it adds only `failover_suffix*` files and its own `dd009-e1-suffix-journal.md`). All three merged cleanly.

## G3/T4: every acting phase-two transition re-reads the reservation claim

- **Finding (gap report G3).** `acknowledge` and `cancel` checked only the journal owner and operation generation (`owned`) and persisted without `check_claim`. With the claim removed, superseded by a newer generation, corrupt or unreadable, both transitions still wrote the journal. F2 covered report, prepare, dispatch and reconcile only.
- **Decision.** `acknowledge` and `cancel` call `check_claim` right after their phase check and before building the next record, like every other acting step. A refusal writes nothing, so an uncertain claim leaves the operation (and so its slot) where it was. The refusal codes are `check_claim`'s, unchanged.
- **Patch (`src/server/failover_phase_two.rs`).**

  ```diff
  -    /// Every report/prepare/dispatch/reconcile step re-reads the claim. The
  -    /// authenticated binding must equal it, at a generation nothing supersedes.
  +    /// Every report/acknowledge/prepare/cancel/dispatch/reconcile step
  +    /// re-reads the claim (F2, and S5 G3 for acknowledge and cancel). The
  +    /// authenticated binding must equal it, at a generation nothing
  +    /// supersedes.
       fn check_claim(&self, expected: &Reservation) -> Result<(), Error> {
  @@ fn acknowledge
               return Err(Error::Acknowledgement);
           }
  +        // DD-009 S5 G3: an acknowledgement is a transition of this
  +        // reservation; it is never recorded once the claim stops proving it.
  +        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
  +        self.check_claim(&execution.reservation)?;
           let mut next = current.record.clone();
           Self::advance(&mut next, OperationPhase::Acknowledged)?;
  @@ fn cancel
               return Err(Error::Indeterminate);
           }
  +        // DD-009 S5 G3: cancelling seals this reservation's journal, so it
  +        // re-reads the claim like every other step. A missing, superseded,
  +        // corrupt or unreadable claim refuses and the operation stays where
  +        // it was (an uncertain claim never releases anything).
  +        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
  +        self.check_claim(&execution.reservation)?;
           let mut next = current.record.clone();
           Self::advance(&mut next, OperationPhase::Cancelled)?;
  ```

- **Test (`failover_phase_two_tests.rs`), T4.** `phase_two_every_acting_transition_rechecks_the_reservation_claim`. Selector: `cargo test --locked --features server --lib -- phase_two_every_acting_transition_rechecks_the_reservation_claim`. Thirteen (phase, transition) pairs, each crossed with seven claim tamperings (`claim_tampers`): removed (`MissingProof`), superseded by generation 9 (`Stale`), corrupt bytes (`Invalid`), List unknown (`Indeterminate`), List refused (`Journal(Unavailable)`), Get unknown (`Indeterminate`), Get refused (`Journal(Unavailable)`). The pairs are Reserved: report, cancel; ReportReady: report, acknowledge, cancel; Acknowledged: report, prepare, cancel; TransferPending: report, dispatch, cancel; Reconciling: reconcile; TransferPrepared: reconcile. Every one of the 91 cases must return exactly the tamper's refusal with the journal bytes, the authority bytes and the dispatch count unchanged. New test helpers: `At` and `World::at` (drive a fresh world to a phase), `claim_tampers`.
- **Red (before the fix).** `test result: FAILED. 0 passed; 1 failed`. Exactly 35 cases were admitted, and no others: `ReportReady Acknowledge` under all 7 tamperings returned `Ok(Acknowledged)`, and `Cancel` from Reserved, ReportReady, Acknowledged and TransferPending under all 7 returned `Ok(Cancelled)`. Report, prepare, dispatch and reconcile already refused every case (F2).
- **Green.** `cargo test --locked --features server --lib -- server::failover::operations`: 58 passed, 0 failed.
- **Mutations.**

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-G3a | In `acknowledge`, `self.check_claim(&execution.reservation)?;` replaced by `let _ = execution;` | 162 passed, 1 failed | `phase_two_every_acting_transition_rechecks_the_reservation_claim` (7 cases admitted: ReportReady Acknowledge x 7) |
  | M-G3b | In `cancel`, the same replacement | 162 passed, 1 failed | `phase_two_every_acting_transition_rechecks_the_reservation_claim` (28 cases admitted: Cancel x 4 phases x 7) |

- **What this does not do.** A claim re-read is a point-in-time read of the coordination store, ordered against the authority only by the F1 barrier. It does not exclude the old writer or fence ARM. A superseded operation can no longer cancel itself; its history is settled read-only (G4 below), never by sealing it.

## G5/T5: one observation for the report and the snapshot the transfer CAS uses

- **Finding (gap report G5).** The phase-two adapter returned `(LossReport, Snapshot)` from two authority reads: `failover::build_report` read once, then `authority()` read again for the snapshot. `report_matches` compared their semantic fields only, and the ETag is not one of them. A barrier landing between the two reads therefore produced a report built from the pre-barrier version and an expected snapshot (the version the transfer CAS is later conditioned on) from the post-barrier version.
- **Decision.**
  - `failover::report_from(&Observed, status, observation)` builds the loss report from one validated observation and reads nothing. `build_report` is now one read plus `report_from`; its body moved unchanged and it still logs refusals.
  - The phase-two adapter trait loses `report()`. `publish_report` makes one `authority()` observation, builds the report from it with `report_from` and stores that same observation as the expected snapshot. The second `authority()` read only validates: any change since, a barrier included, refuses `Stale` without writing, and a retry observes again.
  - Caller-supplied `intent.diagnostics` were refused by the test fixture's `report()`; the driver now refuses them itself (`MissingProof`), since no verified archive-status or writer-observation source exists.
  - Dispatch is unchanged: its CAS is conditioned on the retained expected snapshot, never on a later read. The legacy CLI `execute` is unchanged: it validates a fresh observation against the report, checks the guard and conditions the CAS on that same observation. The report has no ETag, so a barrier-only change keeps a legacy report acknowledgeable (`a_hold_defeats_an_in_flight_transfer_and_keeps_the_report_valid`, unchanged and passing).
  - Phase two keeps strict snapshot equality after the report: a barrier between the report and prepare or dispatch refuses `Stale` and needs a new report and acknowledgement, as before. This slice does not let phase two adopt a newer ETag after the operator acknowledged, because the frozen rule conditions the CAS on the observation the report came from.
- **Patch (`src/server/failover_phase_two.rs`).**

  ```diff
       failover::{
  -        LossReport,
  +        self, LossReport,
  @@
  +impl Snapshot {
  +    fn observed(&self) -> Observed {
  +        Observed {
  +            record: self.record.clone(),
  +            etag: self.etag.clone(),
  +        }
  +    }
  +}
  @@ trait OfflineAdapter
       fn safety(&mut self, reservation: &Reservation) -> Result<Safety, Error>;
  -    fn report(&mut self, operation: &OperationIntent) -> Result<(LossReport, Snapshot), Error>;
  +    /// One validated read of the exact authority record. The driver builds
  +    /// a loss report and the snapshot its transfer CAS is conditioned on
  +    /// from a single such read (DD-009 S5 G5), never from two.
       fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error>;
  @@ fn publish_report
           self.check_safety(current.record.execution.as_ref().ok_or(Error::Invalid)?)?;
  -        let (report, authority) = self.adapter.report(&current.record.intent)?;
  -        if !report_matches(&report, &authority, &current.record.intent.intent.target)
  -            || self
  -                .adapter
  -                .authority(&current.record.intent.intent.target)?
  -                != authority
  +        let target = &current.record.intent.intent.target;
  +        // Caller-supplied diagnostics are not evidence: no verified
  +        // archive-status or writer-observation source exists, so the report
  +        // is the authority observation's alone.
  +        if current.record.intent.intent.diagnostics.is_some() {
  +            return Err(Error::MissingProof);
  +        }
  +        // DD-009 S5 G5: the report and the expected snapshot come from this
  +        // one observation, so the transfer CAS is conditioned on exactly the
  +        // version the report describes. The second read only validates: any
  +        // change since (a barrier included) refuses, and a retry observes
  +        // again.
  +        let observed = self.adapter.authority(target)?;
  +        let report =
  +            failover::report_from(&observed.observed(), None, None).map_err(|_| Error::Invalid)?;
  +        if !report_matches(&report, &observed, target)
  +            || self.adapter.authority(target)? != observed
           {
  @@
  -        execution.expected = Some(authority);
  +        execution.expected = Some(observed);
  ```

  The test fixture's `report()` (which called `build_report` and then `authority()`) is removed from `failover_phase_two_tests.rs`.
- **Patch (`src/server/failover.rs`).** `build_report`'s closure body moves verbatim into the new function; the only edits are its signature, `current.record.validate()?` on the borrowed observation and `let record = current.record.clone();`.

  ```diff
   ) -> Result<LossReport, FailoverError> {
  -    (|| {
  -        let current = store.read()?;
  -        current.record.validate()?;
  -        let record = current.record;
  -        ...  (body unchanged)
  -        report.report_id = report.digest()?;
  -        Ok(report)
  -    })()
  -    .inspect_err(refused)
  +    (|| report_from(&store.read()?, status, observation))().inspect_err(refused)
  +}
  +
  +/// DD-009 S5 G5: the loss report of exactly one validated authority
  +/// observation. It reads nothing, so a caller that keeps `current` as the
  +/// version its transfer CAS is conditioned on has the report and that
  +/// version from the same read. The report carries no ETag: a barrier-only
  +/// change (same record, new ETag) leaves it, and its ID, unchanged.
  +pub(super) fn report_from(
  +    current: &Observed,
  +    status: Option<&ArchiveStatus>,
  +    observation: Option<WriterObservation>,
  +) -> Result<LossReport, FailoverError> {
  +    current.record.validate()?;
  +    let record = current.record.clone();
  +    ...  (body unchanged)
  +    report.report_id = report.digest()?;
  +    Ok(report)
   }
  ```

- **Tests.**
  - `phase_two_report_and_expected_snapshot_come_from_one_observation` (T5, `failover_phase_two_tests.rs`). For each of three changes (`authority_changes`: a barrier, a head advance, a rival transfer to E+1), injected just before `publish_report`'s second authority read (`before_second_authority_read`, two nested one-shot Get hooks): the report refuses `Stale` with the journal unchanged; a retry reaches `ReportReady` with the expected snapshot equal to the current authority (record and ETag) and the report equal to `build_report` of it; after a barrier the report equals the pre-barrier one; no dispatch.
  - `phase_two_transfer_cas_is_conditioned_on_the_retained_snapshot` (pin). A barrier runs just after dispatch's last authority read (`hook_nth(0)` armed by the second read's hook). The CAS loses, dispatch returns `Conflict`, the journal stays `Reconciling` with no terminal and the authority record is unchanged.
  - `phase_two_caller_diagnostics_never_enter_the_report` (pin for the moved refusal). An intent with `diagnostics` reserves, then its report refuses `MissingProof` with the journal unchanged.
  - `failover_transfer_cas_uses_the_observation_it_validated` (pin, legacy `execute`). A barrier runs just after `execute`'s guard read: the CAS loses (`Conflict`) and nothing transfers. The report is unchanged by the barrier, and the same report and acknowledgement then transfer to E+1 with the head frozen into `base`.
  - `failover_report_from_is_the_report_of_one_observation` (refactor pin). `report_from` equals `build_report` for the same record, reads nothing (a faulted Get is not consumed), ignores the ETag and refuses an invalid record.
  - Selectors: `cargo test --locked --features server --lib -- phase_two_report_and_expected_snapshot_come_from_one_observation phase_two_transfer_cas_is_conditioned_on_the_retained_snapshot phase_two_caller_diagnostics_never_enter_the_report failover_transfer_cas_uses_the_observation_it_validated failover_report_from_is_the_report_of_one_observation`.
- **Red (before the fix).** `test result: FAILED. 1 passed; 1 failed`: `phase_two_report_and_expected_snapshot_come_from_one_observation` admitted exactly one case, `"barrier: Ok(ReportReady)"`; the head-advance and rival-transfer splits were already refused by `report_matches`. `phase_two_transfer_cas_is_conditioned_on_the_retained_snapshot` passed (existing behaviour, kept as a pin). The legacy pins need `report_from` or pin unchanged behaviour, so they have no red stage.
- **Green.** The mutation selector: 168 passed, 0 failed.
- **Mutations.**

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-G5a | `publish_report` builds the report from one `authority()` read and keeps a second read as the snapshot: `let report = failover::report_from(&self.adapter.authority(target)?.observed(), None, None).map_err(\|_\| Error::Invalid)?; let observed = self.adapter.authority(target)?;` | 167 passed, 1 failed | `phase_two_report_and_expected_snapshot_come_from_one_observation` |
  | M-G5b | Dispatch conditions its CAS on a fresh read: `let refreshed = self.adapter.authority(&retained.record.intent.intent.target)?;` and `compare_exchange(..., &refreshed, candidate)` | 166 passed, 2 failed | `phase_two_transfer_cas_is_conditioned_on_the_retained_snapshot`, `phase_two_lost_authority_read_after_applied_dispatch_resumes_by_read_only` |
  | M-G5c | Legacy `execute` re-reads after its guard check: `let current = store.read()?;` before `prepare_transfer` | 166 passed, 2 failed | `failover_transfer_cas_uses_the_observation_it_validated`, `failover_unknown_unreadable_is_indeterminate` |
  | M-G5d | The report ID binds the ETag: `report.report_id = format!("{:x}", Sha256::digest(format!("{}{}", report.digest()?, current.etag)));` | 115 passed, 53 failed | 53, including `a_hold_defeats_an_in_flight_transfer_and_keeps_the_report_valid`, `failover_transfer_cas_uses_the_observation_it_validated`, `failover_report_from_is_the_report_of_one_observation` and `phase_two_report_and_expected_snapshot_come_from_one_observation` |

- **Verification boundary (UNVERIFIED interpretation, unchanged).** Step 5's "verified archive position" is the authority-selected position, which publication verified before committing it; this slice does not download or re-verify the archive payload before T. Restore-time verification (S2, step 7) re-checks it. Requiring an eager payload verification before T is an S2/integrator decision, not made here. No listing, local status or newest-set fallback can replace the selected position: the report takes `head.or(base)` from the observation only.

## G2/T3: an owner-scoped transfer grant that never releases the guard

- **Finding (gap report G2).** `Guards::check_transfer` refuses every caller while the guard is `Held` or `WriteEnabled`, including the holding operation itself. A lifecycle failover that holds its target's guard could therefore either never transfer ("hold, then call the unchanged check") or release the guard first and open a window for any other transfer.
- **Decision.** `Guards::check_owner_transfer(&Operations, &OwnerTransfer)` admits exactly the holder, only while it holds. `OwnerTransfer { target, tenant, operation_id, fence }` names the exact target (the coordination prefix the guard lives under), the tenant and lifecycle operation holding the guard, and the full actuator `Fence` (attempt and generation). In order:
  1. `target` must be this guard's prefix, else `lifecycle_transfer_target_mismatch`.
  2. The guard must exist (`lifecycle_guard_not_held`) and be held by exactly that tenant and operation (another holder: `lifecycle_guard_held`; another operation's released guard: `lifecycle_guard_not_held`).
  3. It must be `Held`: `WriteEnabled` refuses `lifecycle_transfer_write_enabled` (a T after write enable would be a later-stage re-run), and this operation's `Released` guard refuses `operation_terminal`.
  4. `Operations::holds(operation_id, fence)` must pass: a superseded generation refuses `actuator_fence_stale`, another attempt `actuator_not_owner`, a closed journal `operation_terminal`, and a rolled-back journal `operation_journal_rolled_back` (R1).
  5. A second guard read must return the same guard and version, else `lifecycle_guard_conflict`, so the guard was held throughout the fence check.

  It only reads. The legacy `check_transfer` is unchanged and still refuses everyone while held. Like `check_transfer`, the grant is a point-in-time admission: the caller's transfer CAS stays conditioned on the authority version it read, so a hold or reservation barrier landing afterwards still makes it lose.
- **Patch (`src/server/tenant_provisioning/guard.rs`).**

  ```diff
  +/// DD-009 S5 G2: a holder asking to transfer its own target. Every field
  +/// must match: the exact target (the coordination prefix the guard lives
  +/// under), the tenant and lifecycle operation holding the guard, and the
  +/// full actuator fence (attempt and generation) that operation's journal
  +/// holds now.
  +pub(in crate::server) struct OwnerTransfer<'a> {
  +    pub(in crate::server) target: &'a str,
  +    pub(in crate::server) tenant: &'a str,
  +    pub(in crate::server) operation_id: &'a str,
  +    pub(in crate::server) fence: &'a Fence,
  +}
  @@ impl Guards
  +    pub(in crate::server) fn check_owner_transfer(
  +        &self,
  +        operations: &Operations,
  +        owner: &OwnerTransfer<'_>,
  +    ) -> Result<(), ApiError> {
  +        if self.name != format!("{}{OBJECT}", owner.target) {
  +            return Err(conflict(
  +                "lifecycle_transfer_target_mismatch",
  +                "the transfer names another target than this lifecycle guard's",
  +            ));
  +        }
  +        let held = guard(owner.tenant, owner.operation_id, State::Held)?;
  +        let (current, version) = self.read().map_err(Refusal::error)?.ok_or_else(not_held)?;
  +        if current.tenant != held.tenant || current.operation_id != held.operation_id {
  +            return Err(if current.state == State::Released {
  +                not_held()
  +            } else {
  +                conflict(
  +                    "lifecycle_guard_held",
  +                    "another operation holds this target's lifecycle guard",
  +                )
  +            });
  +        }
  +        match current.state {
  +            State::Held => {}
  +            State::WriteEnabled => {
  +                return Err(conflict(
  +                    "lifecycle_transfer_write_enabled",
  +                    "writes are enabled on this target; its holder can no longer transfer it",
  +                ));
  +            }
  +            State::Released => return Err(ended()),
  +        }
  +        operations.holds(owner.operation_id, owner.fence)?;
  +        match self.read().map_err(Refusal::error)? {
  +            Some((now, now_version)) if now == current && now_version == version => Ok(()),
  +            _ => Err(conflict(
  +                "lifecycle_guard_conflict",
  +                "the lifecycle guard changed concurrently; read it and retry",
  +            )),
  +        }
  +    }
  ```

  The function also carries a doc comment, and the module notes gain one paragraph stating that the holder's transfer goes only through this grant.
- **Scaffold for the red stage.** `check_owner_transfer` first existed as `self.check_transfer().map_err(Refusal::error)` with the same signature, so the tests compiled against the old behaviour.
- **Tests (`guard.rs`).**
  - `only_the_holder_at_its_current_fence_may_transfer_while_it_holds` (T3). Rows: no guard (`lifecycle_guard_not_held`); after the hold, the legacy check refuses the holder too (`lifecycle_reserved`); the holder A/1 is admitted; another operation and another tenant (`lifecycle_guard_held`); another target (`lifecycle_transfer_target_mismatch`); another attempt (`actuator_not_owner`); an unclaimed generation (`actuator_fence_stale`); after A/1 -> B/2 (test-only `ActuatorStopped::proven_for_test`) the retained A/1 is stale and B/2 admitted; after B/2 -> A/3, the retained A/1 and B/2 are stale and A/3 admitted; the guard bytes and version are unchanged by all the checks; write-enabled (`lifecycle_transfer_write_enabled`) and released (`operation_terminal`) grant nothing.
  - `an_owner_transfer_is_refused_if_the_guard_moves_during_its_fence_check`. The holder's guard is released (and, in a second case, then held by another operation) while `holds` reads the journal: `lifecycle_guard_conflict`.
  - Selector: `cargo test --locked --features server --lib -- only_the_holder_at_its_current_fence_may_transfer_while_it_holds an_owner_transfer_is_refused_if_the_guard_moves_during_its_fence_check`.
- **Red (scaffold).** `test result: FAILED. 0 passed; 2 failed`. Every T3 row mismatched: the holder, B/2 and A/3 were refused `lifecycle_reserved`; every foreign or stale row was refused `lifecycle_reserved` instead of its own reason; "no guard" and "released" were admitted (`Ok(())`). The re-read test got `lifecycle_reserved` instead of `lifecycle_guard_conflict`.
- **Green.** `cargo test --locked --features server --lib -- server::tenant_provisioning server::failover server::auto_failover`: 835 passed, 0 failed.
- **Mutations.**

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-G2a | Transfer by releasing: after `operations.holds(...)?;` insert `if true { return self.release(owner.tenant, owner.operation_id).map(drop); }` | 168 passed, 2 failed | `only_the_holder_at_its_current_fence_may_transfer_while_it_holds` (the holder's own check released the guard; the later `enable_writes` fails `operation_terminal`), `an_owner_transfer_is_refused_if_the_guard_moves_during_its_fence_check` |
  | M-G2b | Attempt without generation: `operations.holds(...)?;` replaced by `if operations.journal(owner.operation_id)?.attempt.as_deref() != Some(owner.fence.attempt.as_str()) { return Err(not_owner()); }` | 169 passed, 1 failed | `only_the_holder_at_its_current_fence_may_transfer_while_it_holds` (rows: an unclaimed generation `Ok`; A/1 after B/2 `actuator_not_owner`; retained A/1 after A/3 `Ok`; B/2 after A/3 `actuator_not_owner`) |
  | M-G2c | Legacy check bypassed for held guards: `Some((guard, _)) if guard.state == State::WriteEnabled => Err(Refusal::Reserved),` (selector widened to `server::tenant_provisioning`) | 823 passed, 12 failed | `a_hold_refuses_transfer_and_claim_until_released`, `a_bound_hold_never_acquires_a_later_version_and_its_fence_proves_it`, `a_bound_hold_retires_the_authority_and_again_when_retried`, `a_write_landing_between_the_guard_and_its_barrier_is_seen_by_the_holder`, `an_unproven_barrier_fails_the_hold_closed_until_retried`, `only_the_holder_at_its_current_fence_may_transfer_while_it_holds`, `arm::tests::a_misbound_readback_cannot_reconcile_an_old_stop_or_release_its_guard`, `failover::tests::a_hold_defeats_an_in_flight_transfer_and_keeps_the_report_valid`, `failover::tests::failover_refuses_a_target_held_by_a_lifecycle_operation`, `phase_two_existing_guard_refusals_are_not_bypassed`, `auto_failover::tests::drill_a_hold_established_before_the_fence_command_does_not_stop_it`, `auto_failover::tests::drill_a_hold_taken_during_the_fence_aborts_the_transfer` |
  | M-G2d | Any target: `if self.name != format!("{}{OBJECT}", owner.target) {` replaced by `if false {` | 169 passed, 1 failed | `only_the_holder_at_its_current_fence_may_transfer_while_it_holds` |
  | M-G2e | No re-read: `Some((now, now_version)) if now == current && now_version == version => Ok(()),` replaced by `Some(_) \| None if true => Ok(()),` | 169 passed, 1 failed | `an_owner_transfer_is_refused_if_the_guard_moves_during_its_fence_check` |
  | M-G2f | Write-enabled transfers: `State::Held => {}` replaced by `State::Held \| State::WriteEnabled => {}` | 169 passed, 1 failed | `only_the_holder_at_its_current_fence_may_transfer_while_it_holds` |

- **What this does not do.** It does not take or release the guard, claim a fence or decide who holds the global lifecycle slot (the integrator's port; see the change requests). `Operations::holds` is a check-then-write admission (F3 slice 4): an actuator superseded after the check is not revoked, so the transfer stays protected by the authority CAS on the version read before, and by the reservation and hold barriers. The composed "pause at the transfer boundary" test, with foreign manual, automatic and other-operation transfers attempted while the holder's CAS is in flight, is in the coordinator slice below.
- **Test hardening after independent replay.** The coordinator's adversarial replay of `d4efbe87` (pool plan `cb031d66`, report `ca13e08e:reports/cb031d6664044de8ab84bb93b5386772/e5a8a24ede6b4fd0934be54aa892396b.md`) killed MX2-MX4 but found two gaps in the G2 tests. Both are closed by test-only changes to `guard.rs`, and the code is unchanged.

  | Mutant | Exact mutation | Before | After |
  |---|---|---|---|
  | MX1 | `if current.tenant != held.tenant \|\| current.operation_id != held.operation_id {` replaced by `if current.tenant != held.tenant {` (the guard's operation binding dropped) | Killed only incidentally: the "another operation" row used `OTHER` with the holder's fence, so it failed `actuator_fence_stale` instead of `lifecycle_guard_held` (`MX1-before`, 13 passed, 1 failed in `server::tenant_provisioning::guard`) | The row now claims `OTHER`'s own fence (`ops.claim(OTHER, "worker-b", None)`), so only the operation binding refuses it. Under MX1: `another operation: got Ok(()), want Err("lifecycle_guard_held")`, 173 passed, 1 failed (`only_the_holder_at_its_current_fence_may_transfer_while_it_holds`) |
  | MX5 | `Some((now, now_version)) if now == current && now_version == version => Ok(()),` replaced by `Some((now, _now_version)) if now == current => Ok(()),` (content compared, version dropped) | Survived | New test `an_owner_transfer_refuses_a_same_content_guard_rewrite`: the guard's exact bytes are rewritten under a new version while `holds` reads the journal. Under MX5: `left: Ok(())`, `right: Err("lifecycle_guard_conflict")`, 173 passed, 1 failed |

  Green: `cargo test --locked --features server --lib -- server::tenant_provisioning::guard`, 15 passed. As the replay noted, `move_to` is idempotent and forward-only, so the same-content rewrite models any other writer of the store object; the version check stays.

## G1/T1 (shortcut part): a managed DD-009 target never takes the manual or automatic shortcut

- **Finding (gap report G1).** Manual `failover report|execute` (`run` -> `build_report` -> `execute`) and the automatic supervisor (`tick` -> `promote`: guard, external fence, report, `execute`, promotion) reach T without steps 1-4: no lifecycle ownership, no phase-two reservation or barrier, no independent proofs. Their only DD-009 protection was `Guards::check_transfer`, which passes when the guard is absent or released, so a managed target between lifecycle operations was open to both shortcuts.
- **Decision.** Whether a target is managed is the integrator's decision, made through a port: `TargetProfiles::profile(&AuthorityStore) -> Result<Profile, ProfileUnavailable>`, where `Profile` is `Legacy` or `Managed` and the argument is the exact target (the coordination store and prefix of the authority record the shortcut would transfer). Both shortcuts start with `admit_shortcut`, which returns a typed `Admitted` only for a positive `Legacy` answer. `Managed` refuses `failover_managed_target`, and an unavailable profile refuses `failover_profile_unavailable`, so uncertainty never admits. The refusal comes before the shortcut reads or writes the target, fences or promotes. The transfer primitive is now `transfer(&Admitted, &LossReport, &FailoverAck)`, so no production path reaches the authority CAS of a target it did not classify. The manual command classifies once, before its report; the supervisor classifies once per tick, before its policy read, holds (`Tick::Held(code)`) and restarts its failure count like any other hold, and carries that tick's admission into `promote`. The profile of a target is fixed at creation (DD-009 has no in-place conversion), so one classification per command or tick suffices.
  - **Production classifier.** `failover_command` and `auto_command` pass `NoManagedTargets`, which answers `Legacy` for every target: the shortcuts' behaviour before DD-009, unchanged for every target today. Change request CR-S5-1 asks the integrator to replace it with a positive, fail-closed classifier before any DD-009 creation is enabled. Target guards cannot classify: a legacy shared-SMB managed tenant holds them too, and its failover stays unchanged (PRD, "Legacy shared-SMB profile").
  - **Legacy callers.** `execute(store, report, ack)` survives as a `#[cfg(test)]` wrapper (`transfer(&admit_shortcut(&NoManagedTargets, store)?, ..)`) for the existing tests and the `backup_policy` MEAS-003 probe, which is test-only and outside this write scope. No production caller can transfer without an admission.
- **Patch (production code; test call sites pass `&NoManagedTargets` or a test adapter).**

  ```diff
  // src/server/failover.rs
  +//! DD-009 S5 G1: both are shortcuts that a managed DD-009 target never
  +//! takes. Each first asks the integrator's [`TargetProfiles`] port and
  +//! refuses anything not positively classified legacy before it reads or
  +//! writes the target, fences or promotes anything ([`admit_shortcut`]);
  +//! the transfer itself needs that admission ([`transfer`]).
  @@ failover_command
           run(
               &AuthorityStore::new(meta, prefix),
  +            &NoManagedTargets,
               Request {
  @@
               let description = match error {
  +                FailoverError::ManagedTarget => {
  +                    "this target is a managed DD-009 target; only its lifecycle operation may transfer its authority"
  +                }
  +                FailoverError::ProfileUnavailable => {
  +                    "the target's profile could not be established; nothing was read or changed"
  +                }
  -fn run(store: &AuthorityStore, request: Request) -> Result<Value, FailoverError> {
  +fn run(
  +    store: &AuthorityStore,
  +    profiles: &dyn TargetProfiles,
  +    request: Request,
  +) -> Result<Value, FailoverError> {
  +    let admitted = admit_shortcut(profiles, store)?;
       let report = build_report(store, request.status.as_ref(), request.observation)?;
       let mut output = json!({"report": report, "text": report.render()});
       if let Some(ack) = request.ack {
  -        let result = execute(store, &report, &ack)?;
  +        let result = transfer(&admitted, &report, &ack)?;
  +pub(super) enum Profile { Legacy, Managed }
  +pub(super) struct ProfileUnavailable;
  +pub(super) trait TargetProfiles {
  +    fn profile(&self, target: &AuthorityStore) -> Result<Profile, ProfileUnavailable>;
  +}
  +pub(super) struct NoManagedTargets;
  +impl TargetProfiles for NoManagedTargets {
  +    fn profile(&self, _: &AuthorityStore) -> Result<Profile, ProfileUnavailable> {
  +        Ok(Profile::Legacy)
  +    }
  +}
  +#[cfg(test)]
  +impl TargetProfiles for Result<Profile, ProfileUnavailable> {
  +    fn profile(&self, _: &AuthorityStore) -> Result<Profile, ProfileUnavailable> {
  +        *self
  +    }
  +}
  +pub(super) struct Admitted<'a> {
  +    store: &'a AuthorityStore,
  +}
  +pub(super) fn admit_shortcut<'a>(
  +    profiles: &dyn TargetProfiles,
  +    store: &'a AuthorityStore,
  +) -> Result<Admitted<'a>, FailoverError> {
  +    match profiles.profile(store) {
  +        Ok(Profile::Legacy) => Ok(Admitted { store }),
  +        Ok(Profile::Managed) => Err(FailoverError::ManagedTarget),
  +        Err(ProfileUnavailable) => Err(FailoverError::ProfileUnavailable),
  +    }
  +    .inspect_err(refused)
  +}
  @@ enum FailoverError
  +    ManagedTarget,
  +    ProfileUnavailable,
  @@ FailoverError::code
  +            Self::ManagedTarget => "failover_managed_target",
  +            Self::ProfileUnavailable => "failover_profile_unavailable",
  -pub(super) fn execute(
  -    store: &AuthorityStore,
  -    report: &LossReport,
  -    ack: &FailoverAck,
  -) -> Result<Observed, FailoverError> {
  +#[cfg(test)]
  +pub(super) fn execute(
  +    store: &AuthorityStore,
  +    report: &LossReport,
  +    ack: &FailoverAck,
  +) -> Result<Observed, FailoverError> {
  +    transfer(&admit_shortcut(&NoManagedTargets, store)?, report, ack)
  +}
  +pub(super) fn transfer(
  +    admitted: &Admitted<'_>,
  +    report: &LossReport,
  +    ack: &FailoverAck,
  +) -> Result<Observed, FailoverError> {
  +    let store = admitted.store;
       (|| {
  // src/server/auto_failover.rs
  +    profiles: Box<dyn TargetProfiles>,
  @@ Supervisor::new
  +        profiles: Box<dyn TargetProfiles>,
  @@ Supervisor::tick
       pub fn tick(&mut self) -> Tick {
  +        let admitted = match admit_shortcut(&*self.profiles, &self.authority) {
  +            Ok(admitted) => admitted,
  +            Err(error) => {
  +                self.detector.reset();
  +                return Tick::Held(error.code());
  +            }
  +        };
           match self.policy.current() {
  @@
  -                self.promote(&record)
  +                self.promote(&admitted, &record)
  -    fn promote(&self, seen: &Record) -> Tick {
  +    fn promote(&self, admitted: &Admitted<'_>, seen: &Record) -> Tick {
  @@
  -        let transferred = match execute(&self.authority, &report, &ack) {
  +        let transferred = match transfer(admitted, &report, &ack) {
  @@ auto_command
  +        Box::new(NoManagedTargets),
  ```

  Doc comments are omitted above; the source carries them. `Profile::Managed` also carries `#[cfg_attr(not(test), allow(dead_code))]`: until CR-S5-1 only test adapters construct it, and clippy 1.100 (`-D warnings`) otherwise rejects the non-test lib.
- **Scaffold for the red stage.** The whole API above existed first, with `admit_shortcut` reduced to `let _ = profiles.profile(store); Ok(Admitted { store })`, the old behaviour: every target admitted.
- **Tests.**
  - `failover::tests::dd009_manual_shortcut_refuses_a_managed_target_before_any_effect` (T1, manual). For `Ok(Managed)` and `Err(ProfileUnavailable)`, the execute verb (with a valid acknowledgement) and then the report verb each refuse with exactly their code, and a `hook_nth(0)` probe proves the command issued no store operation at all. The authority (record and ETag) is unchanged and `admit_shortcut` refuses the same way. Control: `Ok(Legacy)` through the same adapter reports, then transfers (epoch + 1, `Recovering`).
  - `auto_failover::tests::dd009_auto_shortcut_refuses_a_managed_target_before_fence_or_promotion` (T1, automatic). Policy on, threshold 1, the writer healthy on the first tick and down on the next three, fence confirming. For both answers, all four ticks are `Held(code)`, no tick touches the store (`hook_nth(0)`), the probe never runs, and fences, promotions and the authority are unchanged. Control: `Ok(Legacy)` promotes once (fence 1, promote 1, epoch + 1).
  - `auto_failover::tests::dd009_a_profile_hold_restarts_the_failure_count`. Threshold 2: after one counted failure, an unavailable profile holds, and the next legacy tick counts `Suspected(1)` again; nothing is fenced.
  - The existing manual and automatic tests now run through the production `NoManagedTargets` and are unchanged, which pins legacy behaviour (see M-G1h).
  - Selector: `cargo test --locked --features server --lib -- dd009_manual_shortcut dd009_auto_shortcut dd009_a_profile_hold`.
- **Red (scaffold).** `test result: FAILED. 0 passed; 2 failed`.
  - Manual: `run(..).unwrap_err()` panicked on an `Ok` value whose `"result"` held the transferred record (ETag `"4"`, `base` = the old head at sequence 10). The managed target was transferred by the execute verb.
  - Automatic: `(fake.fences(), fake.promotes())` was `(1, 1)` instead of `(0, 0)` for `failover_managed_target`. The managed target was fenced, transferred and promoted.
  - The count-restart test was added after the fix; M-G1s below re-applies the scaffold and shows it red too.
- **Green.** Mutation selector: 173 passed, 0 failed. `server::backup_policy::tests::meas003` still compiles against the test-only `execute` (1 passed, 1 ignored opt-in probe).
- **Mutations** (mutation selector, 173 tests).

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-G1s | The red scaffold: `admit_shortcut`'s match replaced by `let _ = profiles.profile(store); Ok(Admitted { store })` | 170 passed, 3 failed | `dd009_manual_shortcut_refuses_a_managed_target_before_any_effect`, `dd009_auto_shortcut_refuses_a_managed_target_before_fence_or_promotion`, `dd009_a_profile_hold_restarts_the_failure_count` |
  | M-G1a | `Ok(Profile::Managed) => Ok(Admitted { store }),` | 171 passed, 2 failed | `dd009_manual_shortcut_...`, `dd009_auto_shortcut_...` |
  | M-G1b | `Err(ProfileUnavailable) => Ok(Admitted { store }),` (uncertainty admits) | 170 passed, 3 failed | `dd009_manual_shortcut_...`, `dd009_auto_shortcut_...`, `dd009_a_profile_hold_...` |
  | M-G1c | `run` ignores its port: `admit_shortcut(&NoManagedTargets, store)?` | 172 passed, 1 failed | `dd009_manual_shortcut_...` |
  | M-G1d | `run` builds the report before it admits (reads the target first) | 172 passed, 1 failed | `dd009_manual_shortcut_...` (the command touched the target) |
  | M-G1e | The supervisor ignores its port: `admit_shortcut(&NoManagedTargets, &self.authority)` | 171 passed, 2 failed | `dd009_auto_shortcut_...`, `dd009_a_profile_hold_...` |
  | M-G1f | A profile hold keeps the failure count (`self.detector.reset();` removed from the admission refusal) | 172 passed, 1 failed | `dd009_a_profile_hold_restarts_the_failure_count` |
  | M-G1g | The supervisor reads its policy before it admits the target | 172 passed, 1 failed | `dd009_auto_shortcut_...` (a tick touched the target) |
  | M-G1h | Legacy refused: `Ok(Profile::Legacy) => Err(FailoverError::ManagedTarget),` | 138 passed, 35 failed | The 16 existing `failover::tests` that run a report through `run` or transfer (including `a_hold_defeats_an_in_flight_transfer_and_keeps_the_report_valid` and `failover_transfer_cas_uses_the_observation_it_validated`), all 16 `auto_failover::tests::drill_*`, and the three new tests |

- **What this does not do.** It classifies nothing in production: until CR-S5-1, `NoManagedTargets` admits every target exactly as before. It does not cover the other legacy mutation paths in PRD §3.3 item 7 (directory replacement, admin deletion); those are integrator-owned. A managed target's failover goes only through the lifecycle coordinator (below), which uses the phase-two driver and the G2 owner grant, never `transfer`.

## G4/T7: an old transfer is settled as history, never erased or re-granted

- **Finding (gap report G4).** F2 makes `reconcile` re-read the reservation claim first, so a superseded operation gets `Stale` before its authority is read. That is right for current permission, but it left no way to settle what the old operation's T did. The frozen contract requires one: "An old operation whose authority CAS won before step 3 is ordered before the new reservation and is reconciled, never erased."
- **Decision.** A read-only `Driver::history(id) -> Result<TransferHistory, Error>`. It checks no claim, owner or proof and writes nothing, so it still answers for a superseded operation. It returns the new `TransferHistory`, never a `Status`, so nothing it returns is a dispatch, start or admission ticket, and `reconcile` is unchanged (still `Stale` for superseded work). The classification:
  - `NotDispatched`: the journal never reached `Reconciling` (`Accepted`, `Reserved`, `ReportReady`, `Acknowledged`, `TransferPending`, `Cancelled`). Dispatch persists `Reconciling` before its CAS, so this operation never issued T. (As first written, the patch below kept this promise only for a `Cancelled` record that has an execution. Review CR-S5-3 below extends it to a cancel before any reservation.)
  - `Landed`: a sealed `TransferPrepared` receipt, or, in `Reconciling`, the authority record equals this operation's exact candidate under an ETag other than the expected one. The candidate's revision digests the operation, reservation, expected ETag and report, so no other operation writes that record.
  - `Lost`: in `Reconciling`, the authority is still at E, but not under the expected ETag. The CAS's version is retired and E only rises, so T did not land and never can.
  - `Overtaken`: in `Reconciling`, the authority has moved past E without being the candidate (a later transfer, or a writer claim on top of this T). T can no longer land, but whether it landed first cannot be read from the current authority.
  - Refusals: an unchanged authority (expected record and ETag) stays `Indeterminate`, because a CAS in flight could still land; a different installation, scope or lineage is `Binding`; an empty ETag, a same-ETag record mismatch or an epoch below E is `Invalid`; read errors propagate.
- **Patch (`src/server/failover_phase_two.rs`; doc comments abbreviated).**

  ```diff
  +#[derive(Clone, Copy, Debug, PartialEq, Eq)]
  +enum TransferHistory {
  +    NotDispatched,
  +    Landed,
  +    Lost,
  +    Overtaken,
  +}
  @@ impl<A: OfflineAdapter> Driver<'_, A>
  +    fn history(&mut self, id: &str) -> Result<TransferHistory, Error> {
  +        let current = self.load(id)?;
  +        let Some(execution) = current.record.execution.as_ref() else {
  +            return match current.record.status.phase {
  +                OperationPhase::Accepted => Ok(TransferHistory::NotDispatched),
  +                _ => Err(Error::Invalid),
  +            };
  +        };
  +        match current.record.status.phase {
  +            OperationPhase::TransferPrepared => return Ok(TransferHistory::Landed),
  +            OperationPhase::Reconciling => {}
  +            OperationPhase::Reserved
  +            | OperationPhase::ReportReady
  +            | OperationPhase::Acknowledged
  +            | OperationPhase::TransferPending
  +            | OperationPhase::Cancelled => return Ok(TransferHistory::NotDispatched),
  +            _ => return Err(Error::Invalid),
  +        }
  +        let expected = execution.expected.as_ref().ok_or(Error::Invalid)?;
  +        let candidate = execution.candidate.as_ref().ok_or(Error::Invalid)?;
  +        let observed = self
  +            .adapter
  +            .authority(&current.record.intent.intent.target)?;
  +        let (now, before) = (&observed.record, &expected.record);
  +        if now.installation_id != before.installation_id
  +            || now.scope_id != before.scope_id
  +            || now.lineage != before.lineage
  +        {
  +            return Err(Error::Binding);
  +        }
  +        if observed.etag.is_empty() {
  +            return Err(Error::Invalid);
  +        }
  +        if observed.etag == expected.etag {
  +            // Not retired: a CAS in flight on this version could still land.
  +            return Err(if observed == *expected {
  +                Error::Indeterminate
  +            } else {
  +                Error::Invalid
  +            });
  +        }
  +        if now == candidate {
  +            return Ok(TransferHistory::Landed);
  +        }
  +        match now.epoch.cmp(&before.epoch) {
  +            std::cmp::Ordering::Equal => Ok(TransferHistory::Lost),
  +            std::cmp::Ordering::Greater => Ok(TransferHistory::Overtaken),
  +            std::cmp::Ordering::Less => Err(Error::Invalid),
  +        }
  +    }
  ```

  The module notes gain one sentence: either way the older T is settled read-only by `history`, which writes nothing and mints no ticket.
- **Scaffold for the red stage.** `history` first existed with the same signature and body `Err(Error::Stale)`: before G4 the only settlement path was `reconcile`, which refuses a superseded operation.
- **Tests (`failover_phase_two_tests.rs`).** New helpers: `successor` (the same target one lifecycle generation later: reservation generation 9, owner `attempt-b`), `objects` (every object with its bytes and version) and `settled_as_history` (`history` returns the expected value; `reconcile` stays `Stale`; neither writes nor dispatches).
  - `phase_two_barrier_orders_both_sides_without_erasing_the_old_transfer` (T7). Side 1: the newer claim and barrier land just before the old CAS, which loses. The old dispatch returns `Stale` after exactly one CAS attempt, the journal stays `Reconciling`, the history is `Lost`, and the authority record is the initial one. Side 2, sealed and unsealed (the old reconcile loses its exclusion proof after the CAS landed): the old CAS lands first, then the newer reservation and its report. The history is `Landed`, the newer report's expected record is the old candidate (E + 1, `Recovering`, the old head frozen as `archived`), and there was one CAS in total: no rollback and no redispatch.
  - `phase_two_history_never_guesses_an_old_transfer`. A superseded `TransferPending` operation, and a cancelled one, settle `NotDispatched` with no write and no CAS. An uncertain CAS whose version is not retired stays `Indeterminate`; once a newer barrier retires it, it is `Lost`. A landed T that a writer then claimed is `Overtaken`.
  - Selector: `cargo test --locked --features server --lib -- phase_two_barrier_orders_both_sides phase_two_history_never_guesses`.
- **Red (scaffold).** `test result: FAILED. 0 passed; 2 failed`. T7: `left: Err(Stale)`, `right: Ok(Lost)` at side 1's settlement, after its setup assertions passed (dispatch `Stale`, one CAS, journal `Reconciling`). The other test: `left: Err(Stale)`, `right: Ok(NotDispatched)`.
- **Green.** Mutation selector: 176 passed, 0 failed.
- **Mutations** (mutation selector, 176 tests).

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-G4s | The red scaffold: `if true { return Err(Error::Stale); }` at the top of `history` | 174 passed, 2 failed | `phase_two_barrier_orders_both_sides_without_erasing_the_old_transfer`, `phase_two_history_never_guesses_an_old_transfer` |
  | M-G4a | `history` gated on the current claim: `self.check_claim(&execution.reservation)?;` before its phase match | 174 passed, 2 failed | both |
  | M-G4b | An unretired version settles `Lost`: the `Indeterminate`/`Invalid` return replaced by `return Ok(TransferHistory::Lost);` | 175 passed, 1 failed | `phase_two_history_never_guesses_an_old_transfer` |
  | M-G4c | Overtaken counts as landed: `Greater => Ok(TransferHistory::Landed)` | 175 passed, 1 failed | `phase_two_history_never_guesses_an_old_transfer` |
  | M-G4d | Landing inferred from the epoch: `if now.epoch == candidate.epoch {` | 175 passed, 1 failed | `phase_two_history_never_guesses_an_old_transfer` |
  | M-G4e | `history` writes: `self.adapter.retire_authority(..)?;` before returning `Landed` | First run: 176 passed, 0 failed (survived: `objects` compared bytes only, and a barrier rewrites the same bytes). `objects` now records each object's version too. Re-run: 175 passed, 1 failed | `phase_two_barrier_orders_both_sides_without_erasing_the_old_transfer` ("history or reconcile wrote") |
  | M-G4f | A journaled dispatch counts as landed: `TransferPrepared \| Reconciling => return Ok(TransferHistory::Landed)` | 174 passed, 2 failed | both |
  | M-G4g | `TransferPending` dropped from `NotDispatched` (falls to `Invalid`) | 175 passed, 1 failed | `phase_two_history_never_guesses_an_old_transfer` |
  | M-G4h | F2 weakened: `reconcile` no longer re-reads the claim | 171 passed, 5 failed | both new tests, `phase_two_every_acting_transition_rechecks_the_reservation_claim`, `phase_two_reconciling_checks_the_claim_before_reading_authority`, `phase_two_terminal_reconcile_rechecks_the_reservation_claim` |

- **What this does not do.** `history` seals nothing, so a superseded `Reconciling` journal stays `Reconciling`; the settlement is the returned value. `Overtaken` stays ambiguous by design. A later operation's own journal (its expected record equal to the old candidate, as in side 2) is evidence the lifecycle can combine, but `history` reads one journal and the current authority only. No production caller exists. For a superseded operation, the lifecycle coordinator below returns `Stale` from `transferred` (F2) and leaves the settlement to `history`.

## Coordinator: steps 1-6 of a managed target (`failover_lifecycle.rs`)

- **Finding.** This covers the rest of the gap report's G1 (step 1: "Phase two does **not** call `Operations::claim`, consume its `Fence`, or acquire the global slot"), the G2 composition (the holder must transfer without releasing exclusion), G3 for managed targets, and G6 ("Transfer settlement can be mistaken for completed lifecycle success because the existing journal ends at T"). Before this slice nothing tied the phase-two driver to a lifecycle owner: no slot check, no operation-journal fence and no guard hold. `acknowledge` and `cancel` called no adapter method, so no lifecycle state could stop them. `TransferPrepared` ended the journal, and no type separated a T receipt from lifecycle success.
- **Decision.** A new module, `src/server/failover_lifecycle.rs`, is a child of the phase-two module (registered with `#[path]`). It reuses the private driver, and like the driver it has no production constructor.
  - **The slot port (CR-S5-L1).** `LifecycleSlots::slot(tenant) -> Result<Option<Slot>, SlotUnavailable>` is read fresh at every check. `Slot` is `{ tenant, operation_id, target: TargetBinding, guard_bound, cancellation_requested }` (CR-S5-L1 later made `target` an `Option`: see "CR-S5-L1: the production slot port"). `check_slot` refuses, in this order:
    - an unreadable slot: `lifecycle_slot_unavailable`;
    - no holder: `lifecycle_slot_not_held`;
    - another tenant or another operation: `lifecycle_slot_foreign`;
    - any other target, meaning any `TargetBinding` field differs, including the store, the prefix and the lifecycle generation: `lifecycle_target_mismatch`;
    - a requested cancellation: `lifecycle_cancellation_requested`, unless the step only settles (below).
  - **Step 1, `own(slots, operations, objects, owner, prior) -> Owned`.** It checks the slot before writing anything. Next it claims the operation journal with `Operations::claim(operation, attempt, prior)`. A takeover still needs `ActuatorStopped`, so production refuses `actuator_fence_unproven`. Last it holds the guard with `Guards::hold_bound(tenant, operation, slot.guard_bound)`. The hold is bound to the guard version the slot recorded, so a guard that moved since the slot was taken refuses `lifecycle_guard_conflict`. `Owned` (the owner and the fence the claim granted) has private fields, and only `own` makes one.
  - **Steps 2-6, `Managed<A, S>`.** This `OfflineAdapter` wraps the inner phase-two adapter.
    - `reservation` runs the lifecycle check, then derives the reservation from the owner (generation = target lifecycle generation + 1). It refuses any other phase-two owner (`Ownership`) or target (`Binding`).
    - `check_guard` runs `Managed::check`. Phase two calls it in `reserve` and inside `check_safety`, so for report, prepare, dispatch (before and after the dispatch journal write) and the reconcile seal.
    - The new `check_owner`, called by acknowledge and cancel, also runs `Managed::check`. First it requires the journal's reservation to be this owner's (owner, tenant and target).
    - `Managed::check` reads the slot, then calls `Guards::check_owner_transfer` with the owner's exact target prefix, tenant, operation and full fence (G2). It only reads; nothing releases the guard.
    - Safety proofs, authority observations, the barrier and the CAS come from the inner adapter unchanged, so lifecycle ownership is never a safety proof (T14).
  - **Step 6's receipt (G6).** `Driver<Managed>::transferred(id)` reconciles read-only (it never dispatches) and checks the lifecycle owner again. It returns `TransferReceipt { operation_id, record, etag }` from the sealed `TransferPrepared` journal. The receipt is a T receipt only: it releases neither the slot nor the guard and records no lifecycle success. `after_transfer(id, &mut impl Suffix)` hands the receipt to the port for steps 7-10 (S2-S6) and returns the suffix's error unchanged. A retry reads the same receipt again; T never runs again. A superseded operation gets `Stale` (F2) from `transferred`, and `history` settles its T (G4).
- **Agent decisions, made under the delegation (reversible; for the owner to confirm).** Coordinator decision 13, also under the delegation, confirmed all four. Its reasoning: `own` checks the slot before any write; a takeover needs `ActuatorStopped`; and every acting step rechecks the slot and `check_owner_transfer` at the journal's current fence, so a takeover cannot cause a second T.
  - **The phase-two owner is the lifecycle operation, not the actuator attempt.** The frozen contract's step 1 makes the journal fence the ownership token, so the fence tells attempts apart. An attempt that takes the operation over, with proof that the former one stopped, therefore continues the same phase-two journal: it seals the T that landed and reads its receipt. A retained fence is refused at every acting step. With the attempt as owner, which the first draft of this slice used, a takeover by any other attempt could neither seal nor cancel its predecessor's journal, and only the same attempt string could resume. That is a liveness defect with no safety benefit, because every acting step is already fenced. The status `attempt_id` of a managed failover therefore holds the lifecycle operation ID.
  - **A requested cancellation refuses new effects, never settling.** It refuses reserve, report, acknowledge, prepare, dispatch (both checks) and the suffix. It does not refuse the cancel itself, the reconcile seal of a T that landed, or reading the receipt. The slot holder, the fence and the guard are required either way. This is FR-006 ("reconcile exact outcomes"). A request can land between the dispatch's last check and its CAS, and T then lands anyway; refusing the seal would leave that exact outcome unrecordable. A request that lands after the dispatch is journaled but before its last check stops T. The ticket is then consumed exactly like a lost proof: the journal stays `Reconciling`, and `history` settles the operation once a newer reservation supersedes it.
  - **Rollback, cancel and replay never go back past T (G9).** Steps 1-6 write no route. Cancel exists only before T: it seals the phase-two journal `Cancelled`, and the route and authority were never touched. After T nothing restores E. Phase two refuses cancel, replay and re-dispatch of a transferred operation. No authority API lowers E, and a CAS on the pre-transfer version loses. G9 (`079833ad`, landing with batch `24200a3b`) refuses a route write back to E once E+1 is published, with 409 `route_epoch_regression`, so a cancelled or failed lifecycle past T only moves forward (CR-S5-L4). A retry, including a takeover's, reads the same receipt. `dd009_a_post_transfer_rollback_is_refused_and_changes_nothing` pins this, including G9's route refusal (see "G9 route-rollback row" below).
  - **Fault barriers (D-S8-1).** No `reach` call site is added. The `Barrier` enum in the pool-owned `writer_authority/barrier.rs` names writer points only: restore, claim, head, admission and archive. In the S8 image, T is dispatched by S7 through the real `prepare_transfer`, not by this offline driver, so a call site here would never be reached. The interleaving with S2's startup ordering (S2 interface section 9) is carried by the receipt instead. Step 7 must bind its single authority observation to the receipt's record (E+1, revision, frozen base), not to the receipt's version, which a later barrier may retire. If S8 needs to pause on the control-host side of T, that needs new variants in barrier.rs (CR-S5-L6).
- **Patch (`src/server/failover_phase_two.rs`).**

  ```diff
  @@ enum Error {
       Conflict,
       Indeterminate,
       Invalid,
  +    /// DD-009 S5: a managed target's lifecycle owner refused (its slot,
  +    /// actuator fence or target guard), with the refusal code.
  +    Lifecycle(&'static str),
   }
  @@ trait OfflineAdapter {
       fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error>;
  -    fn check_guard(&mut self, target: &TargetBinding) -> Result<(), Error>;
  +    /// The target guard, before reserve and inside every safety check.
  +    /// `settling` marks the one such step that only settles an outcome
  +    /// that already happened (sealing a landed T): a managed target lets a
  +    /// requested cancellation through then (FR-006), never for new work.
  +    fn check_guard(&mut self, target: &TargetBinding, settling: bool) -> Result<(), Error>;
  +    /// DD-009 S5: the lifecycle owner of a managed target, for the
  +    /// transitions that call no other adapter method: acknowledge, and
  +    /// cancel, which settles (`settling` lets a requested cancellation
  +    /// through). An adapter of a target outside any lifecycle has no owner
  +    /// to check.
  +    fn check_owner(&mut self, reservation: &Reservation, settling: bool) -> Result<(), Error>;
  @@ fn reserve(
  -        self.adapter.check_guard(&next.intent.intent.target)?;
  +        self.adapter
  +            .check_guard(&next.intent.intent.target, false)?;
  @@
  -    fn check_safety(&mut self, execution: &Execution) -> Result<String, Error> {
  +    fn check_safety(&mut self, execution: &Execution, settling: bool) -> Result<String, Error> {
  @@ fn check_safety(
  -        self.adapter.check_guard(&expected.target)?;
  +        self.adapter.check_guard(&expected.target, settling)?;
  @@ fn publish_report(
  -        self.check_safety(current.record.execution.as_ref().ok_or(Error::Invalid)?)?;
  +        self.check_safety(
  +            current.record.execution.as_ref().ok_or(Error::Invalid)?,
  +            false,
  +        )?;
  @@ fn acknowledge(
           self.check_claim(&execution.reservation)?;
  +        // DD-009 S5: nor once a managed target's lifecycle owner moved.
  +        self.adapter.check_owner(&execution.reservation, false)?;
  @@ fn prepare(
  -        execution.evidence_digest = Some(self.check_safety(execution)?);
  +        execution.evidence_digest = Some(self.check_safety(execution, false)?);
  @@ fn cancel(
           self.check_claim(&execution.reservation)?;
  +        // DD-009 S5: a managed target's lifecycle owner, which may cancel
  +        // once a cancellation is requested.
  +        self.adapter.check_owner(&execution.reservation, true)?;
  @@ fn dispatch(
  -        let evidence_digest = self.check_safety(execution)?;
  +        let evidence_digest = self.check_safety(execution, false)?;
  @@
           // Restart never recreates it, even if authority still looks unchanged.
  -        self.check_safety(execution)?;
  +        self.check_safety(execution, false)?;
  @@ fn reconcile(
           // the old writer. Do not seal a new terminal record without both.
  -        self.check_safety(execution)?;
  +        // Sealing only settles a T that landed, so a requested cancellation
  +        // does not stop it (DD-009 S5, FR-006).
  +        self.check_safety(execution, true)?;
  @@
  +#[path = "failover_lifecycle.rs"]
  +mod lifecycle;
  +
   #[cfg(test)]
   #[path = "failover_phase_two_tests.rs"]
   mod tests;
  ```

  The test fixture (`failover_phase_two_tests.rs`) registers `#[path = "failover_lifecycle_tests.rs"] mod lifecycle_tests;`, ignores `settling` in `RecordingAdapter::check_guard`, and adds `RecordingAdapter::check_owner`, which returns `Ok(())` because a target outside any lifecycle has no owner to check. The phase-two module notes now say the seam has two implementations, the fixture and this wrapper, and that both the driver and the wrapper have test-only constructors.
- **New module (`src/server/failover_lifecycle.rs`, blob `34246ff335dce2f8403491c19fe545253fbc10bb`).** Its guarded bodies, verbatim:

  ```rust
  fn check_slot(slots: &impl LifecycleSlots, owner: &Owner, settling: bool) -> Result<Slot, Error> {
      let slot = slots
          .slot(&owner.tenant)
          .map_err(|SlotUnavailable| Error::Lifecycle("lifecycle_slot_unavailable"))?
          .ok_or(Error::Lifecycle("lifecycle_slot_not_held"))?;
      if slot.tenant != owner.tenant || slot.operation_id != owner.operation_id {
          return Err(Error::Lifecycle("lifecycle_slot_foreign"));
      }
      if slot.target != owner.target {
          return Err(Error::Lifecycle("lifecycle_target_mismatch"));
      }
      if slot.cancellation_requested && !settling {
          return Err(Error::Lifecycle("lifecycle_cancellation_requested"));
      }
      Ok(slot)
  }

  pub(super) fn own(
      slots: &impl LifecycleSlots,
      operations: &Operations,
      objects: Arc<dyn ObjectStore>,
      owner: Owner,
      prior: Option<&ActuatorStopped>,
  ) -> Result<Owned, Error> {
      let slot = check_slot(slots, &owner, false)?;
      let fence = operations
          .claim(&owner.operation_id, &owner.attempt, prior)
          .map_err(lifecycle)?;
      Guards::new(objects, &owner.target.authority_prefix)
          .hold_bound(
              &owner.tenant,
              &owner.operation_id,
              slot.guard_bound.as_deref(),
          )
          .map_err(lifecycle)?;
      Ok(Owned { owner, fence })
  }

  // impl<A, S: LifecycleSlots> Managed<A, S>
  fn check(&self, settling: bool) -> Result<(), Error> {
      let owner = &self.owned.owner;
      check_slot(&self.slots, owner, settling)?;
      self.guards
          .check_owner_transfer(
              &self.operations,
              &OwnerTransfer {
                  target: &owner.target.authority_prefix,
                  tenant: &owner.tenant,
                  operation_id: &owner.operation_id,
                  fence: &self.owned.fence,
              },
          )
          .map_err(lifecycle)
  }

  // impl<A: OfflineAdapter, S: LifecycleSlots> OfflineAdapter for Managed<A, S>
  fn reservation(&mut self, operation: &OperationIntent, owner: &str) -> Result<Reservation, Error> {
      self.check(false)?;
      let lifecycle = &self.owned.owner;
      if owner != lifecycle.operation_id {
          return Err(Error::Ownership);
      }
      if operation.intent.target != lifecycle.target {
          return Err(Error::Binding);
      }
      Ok(Reservation {
          operation_id: operation.operation_id.clone(),
          owner: lifecycle.operation_id.clone(),
          tenant: lifecycle.tenant.clone(),
          generation: lifecycle.target.lifecycle_generation.0.checked_add(1).ok_or(Error::Invalid)?,
          target: lifecycle.target.clone(),
      })
  }

  fn check_guard(&mut self, target: &TargetBinding, settling: bool) -> Result<(), Error> {
      if *target != self.owned.owner.target {
          return Err(Error::Binding);
      }
      self.check(settling)
  }

  fn check_owner(&mut self, reservation: &Reservation, settling: bool) -> Result<(), Error> {
      let owner = &self.owned.owner;
      if reservation.owner != owner.operation_id
          || reservation.tenant != owner.tenant
          || reservation.target != owner.target
      {
          return Err(Error::Ownership);
      }
      self.check(settling)
  }

  // impl<A: OfflineAdapter, S: LifecycleSlots> Driver<'_, Managed<A, S>>
  pub(super) fn transferred(&mut self, id: &str) -> Result<TransferReceipt, Error> {
      let owner = self.adapter.owned.owner.operation_id.clone();
      self.reconcile(id, &owner)?;
      self.adapter.check(true)?;
      let current = self.load(id)?;
      let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
      let record = execution.candidate.clone().ok_or(Error::Invalid)?;
      let Some(TerminalOutcome::TransferPrepared { etag, .. }) = &current.record.status.terminal
      else {
          return Err(Error::Invalid);
      };
      Ok(TransferReceipt {
          operation_id: id.to_owned(),
          record,
          etag: etag.clone(),
      })
  }

  pub(super) fn after_transfer(&mut self, id: &str, suffix: &mut impl Suffix) -> Result<(), Error> {
      let receipt = self.transferred(id)?;
      self.adapter.check(false)?;
      suffix.after_transfer(&receipt)
  }
  ```

  The safety, authority, barrier and CAS hooks of `Managed` only delegate to the inner adapter. `reservation` and the two driver methods are shown reflowed; the file has `rustfmt` layout.
- **Scaffold for the red stage.** The module first existed with the same API and six `RED SCAFFOLD` points that keep the pre-S5 behaviour:
  - `check_slot` let any slot, or none, through (no slot bridge, the G1 gap);
  - `own` held the guard unbound (`hold`);
  - `Managed::check` returned `Ok(())`;
  - `check_guard` released the holder's guard, then ran the inner legacy check (the G2 gap);
  - `check_owner` returned `Ok(())`;
  - `transferred` released the guard with the receipt (the G6 gap).
- **Tests (`src/server/failover_lifecycle_tests.rs`, a child of the phase-two tests, blob `1018c1886ff0f1659d3a0e1523ca5ec1e9bf7369`).** Selector: `cargo test --locked --features server --lib -- lifecycle_tests`. Fixtures:
  - `Lab`: the phase-two world, the `ops/` operations journal and a shared `Slots` port held by `LIFECYCLE`;
  - `Writer`: counting fence and promote ports for the automatic supervisor;
  - `Step`: one acting transition.

  The tests:
  - `dd009_lifecycle_owner_must_be_exact_before_any_effect` (T1, coordinator part). Eight slot cases each refuse with their own code, and step 1 writes no object (bytes and version compared): no slot, unreadable, another tenant, another operation, another target store, prefix or lifecycle generation, and cancellation requested. Past the slot, an operation journal another attempt holds refuses `actuator_fence_unproven`. A guard that moved past the slot's bound version refuses `lifecycle_guard_conflict`, with the guard, the authority and the claims unchanged.
  - `dd009_every_managed_transition_rechecks_the_lifecycle_owner` (G1/G3). Reserve, report, acknowledge, prepare, dispatch and cancel are each crossed with six tamperings: slot released, slot unreadable, slot taken by another operation, cancellation requested, operation taken over by another attempt (`actuator_fence_stale`) and guard released (`operation_terminal`). Every case refuses with its code, writes nothing and dispatches nothing, except that cancel under a cancellation request returns `Cancelled`.
  - `dd009_a_managed_adapter_drives_only_its_own_operation`. Reserving for another phase-two owner (an attempt string, or another operation) refuses `Ownership` before any write. Three foreign journals are reserved on the target: one with another owner (same tenant), one for another tenant (same owner), and one by this very operation at lifecycle generation 7 after it moved on to generation 8. For each, acknowledge and cancel refuse `Ownership` and report refuses `Binding`, with nothing written. For the third journal, the `Binding` comes from the coordinator's own target check; for the first two it comes from the inner adapter's proof binding.
  - `dd009_the_holder_transfers_while_every_other_path_is_refused` (T3, composed). A hook pauses the holder inside its own authority CAS. There, the legacy manual transfer is refused `lifecycle_reserved` and, classified managed, `failover_managed_target`. The automatic supervisor at its threshold is refused `lifecycle_reserved` with no fence and no promotion. Another lifecycle operation with its own fence is refused `lifecycle_guard_held`. The guard is still held by the holder. Then the holder's CAS lands: one CAS, and the receipt has E+1.
  - `dd009_a_retained_fence_is_refused_after_a_takeover_and_back` (T3). A/1, then B/2, then A/3: A/1 and B/2 refuse `actuator_fence_stale` with nothing written. A/3 transfers, A/1 gets no receipt, and the guard stays held. Then B/4, with proof that A/3 stopped, gets the same receipt without a second T, and A/3 is refused.
  - `dd009_a_transfer_receipt_is_not_lifecycle_success` (T8, prefix part). Two variants: sealed, and unsealed because the reconcile lost a proof after the CAS landed. In each, a suffix fails twice and then succeeds. Each call returns the suffix's result with one CAS in total and the journal `TransferPrepared`. The guard, its version, the slot and the operation fence are unchanged. The three receipts are equal: E+1, base equal to the old head, no writer.
  - `dd009_a_requested_cancellation_still_settles_a_landed_transfer` (FR-006). A cancellation requested inside the holder's CAS: the dispatch still seals `TransferPrepared` and `transferred` returns the receipt. `after_transfer` refuses `lifecycle_cancellation_requested` without calling the suffix. T ran once, and the guard and its version are unchanged. Pin: a request inside the dispatch's journal write refuses the dispatch with no T, and the journal stays `Reconciling`.
  - `dd009_a_post_transfer_rollback_is_refused_and_changes_nothing` (G9 composition, coordinator request). This is a pin and passes on the scaffold. After T, cancel (`Indeterminate`), replaying the reservation (`Conflict`), dispatching again (`Indeterminate`) and an `If-Match` authority write of the pre-transfer bytes on the pre-transfer version (`Conflict`) are all refused. Every object keeps its bytes and version, one CAS was made, and the journal stays `TransferPrepared`. The route rows came later, with G9 (see "G9 route-rollback row" below).
  - `dd009_lifecycle_ownership_is_never_a_safety_proof` (T14, prefix part). This is a pin and passes on the scaffold. With the slot, the fence and the guard all the owner's, each of seven missing, partial or expired proofs refuses the report `MissingProof` with the journal still `Reserved`. A proof lost after the dispatch is journaled refuses before T, with no CAS and the authority unchanged. `ActuatorStopped::from_evidence` refuses `actuator_fence_unproven` for a stopped status, deleted execution, pod, identity or role, and a year elapsed, and another attempt cannot take over.
- **Red (scaffold).** Run on the merged tree with the final test file: `test result: FAILED. 2 passed; 7 failed`. The passing tests are the two pins, T14 and the post-transfer rollback test. The failures:
  - T1: every slot case was admitted (`got None`) and step 1 wrote, and the moved guard was taken over (`got None`).
  - The transition table: every tampered transition was admitted, for example `Report, slot released: got Ok(ReportReady)`, and wrote.
  - Drives only its own operation: `left: [None, Some(Generation), Some(Generation)]`, `right: [Some(Ownership), Some(Ownership), Some(Binding)]`. The foreign journal was acknowledged, so the next calls carried a stale generation.
  - T3: `[("manual", None), ("manual, classified managed", Some("failover_managed_target")), ("automatic", Some("no_serving_writer")), ("another lifecycle operation", Some("lifecycle_guard_not_held")), ("guard", None)]`. The holder had released its guard, so the manual shortcut transferred, the other operation found no guard and the guard was not held.
  - Retained fence: `A/1: left: None, right: Some(Lifecycle("actuator_fence_stale"))`.
  - T8: `left: Some((Released, ..)), right: Some((Held, ..))`.
  - Cancellation: `left: Ok(()), right: Err(Lifecycle("lifecycle_cancellation_requested"))`. The suffix ran under the request.

  The cancellation test was also run first against this slice's previous draft, which checked cancellation at the seal too. It failed with `left: Err(Lifecycle("lifecycle_cancellation_requested")), right: Ok(TransferPrepared)`, the reason for the settling decision above. Its pin row passed on that draft, because the draft already refused that case.
- **Green.** Mutation selector on the merged tree (`4551afc2` plus this slice): 185 passed, 0 failed (3007 lib tests in total). On the same tree:
  - `cargo fmt --check` passes;
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes;
  - the full lib (`cargo test --locked --features server --lib --no-fail-fast`) passes: 2997 passed, 0 failed, 10 ignored;
  - `cargo test --locked --features server --test server_guard_differential` passes: 23 passed, 0 failed.
- **Mutations** (mutation selector).

  Short names in the tables:
  - owner exact (T1): `dd009_lifecycle_owner_must_be_exact_before_any_effect`
  - transition table: `dd009_every_managed_transition_rechecks_the_lifecycle_owner`
  - own operation only: `dd009_a_managed_adapter_drives_only_its_own_operation`
  - holder transfers (T3): `dd009_the_holder_transfers_while_every_other_path_is_refused`
  - retained fence (T3): `dd009_a_retained_fence_is_refused_after_a_takeover_and_back`
  - receipt (T8): `dd009_a_transfer_receipt_is_not_lifecycle_success`
  - cancellation settles: `dd009_a_requested_cancellation_still_settles_a_landed_transfer`
  - never a safety proof (T14): `dd009_lifecycle_ownership_is_never_a_safety_proof`
  - post-transfer rollback: `dd009_a_post_transfer_rollback_is_refused_and_changes_nothing`

  Batch 1 ran on the pre-merge tree (`f16d22b4` plus this slice), with the tests as they were before the hardening below (184 tests). The scripts and logs are kept outside the repository.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-L1 | The slot binds the tenant only: `if slot.tenant != owner.tenant {` | 182 passed, 2 failed | transition table, owner exact (T1) |
  | M-L2 | The slot binds the operation only: `if slot.operation_id != owner.operation_id {` | 183 passed, 1 failed | owner exact (T1) |
  | M-L3 | The slot's target is not checked (the `lifecycle_target_mismatch` block removed) | 183 passed, 1 failed | owner exact (T1) |
  | M-L4 | Only the target prefix is checked: `if slot.target.authority_prefix != owner.target.authority_prefix {` | 183 passed, 1 failed | owner exact (T1) |
  | M-L5 | A requested cancellation is ignored (the `lifecycle_cancellation_requested` block removed) | 181 passed, 3 failed | cancellation settles, transition table, owner exact (T1) |
  | M-L6 | A requested cancellation also refuses settling: `if slot.cancellation_requested {` | 182 passed, 2 failed | cancellation settles, transition table |
  | M-L7 | Step 1 claims the operation journal before checking the slot | 183 passed, 1 failed | owner exact (T1) |
  | M-L8 | Step 1 holds no guard: `let _ = (objects, slot);` | 176 passed, 8 failed | own operation only, cancellation settles, retained fence (T3), receipt (T8), transition table, owner exact (T1), never a safety proof (T14), holder transfers (T3) |
  | M-L9 | Step 1 holds the guard unbound: `.hold(&owner.tenant, &owner.operation_id)` | 183 passed, 1 failed | owner exact (T1) |
  | M-L10 | Step 1 ignores the former attempt's stop proof: `claim(.., None)` | 183 passed, 1 failed | retained fence (T3) |
  | M-L11 | The lifecycle check skips the owner grant: `if true { return Ok(()); }` before `check_owner_transfer` | 182 passed, 2 failed | retained fence (T3), transition table |
  | M-L12 | The lifecycle check skips the slot | 182 passed, 2 failed | cancellation settles, transition table |
  | M-L13 | `check_guard` falls back to the legacy check: `self.inner.check_guard(target, settling)` | 178 passed, 6 failed | cancellation settles, retained fence (T3), receipt (T8), transition table, never a safety proof (T14), holder transfers (T3) |
  | M-L14 | `check_guard` releases the holder's guard, then runs the legacy check (the G2 gap) | 178 passed, 6 failed | cancellation settles, retained fence (T3), receipt (T8), transition table, never a safety proof (T14), holder transfers (T3) |
  | M-L15 | `check_guard` checks no lifecycle owner: `Ok(())` | 182 passed, 2 failed | cancellation settles, transition table |
  | M-L27 | `check_guard` ignores `settling`: `self.check(false)` | 183 passed, 1 failed | cancellation settles |
  | M-L28 | `check_guard` always settles: `self.check(true)` | 182 passed, 2 failed | cancellation settles, transition table |
  | M-L16 | `check_owner` drops the reservation binding (owner, tenant and target) | 183 passed, 1 failed | own operation only |
  | M-L16a | `check_owner` drops the phase-two owner comparison | 183 passed, 1 failed | own operation only |
  | M-L16b | `check_owner` drops the tenant comparison | 183 passed, 1 failed | own operation only |
  | M-L16c | `check_owner` drops the target comparison | 184 passed, 0 failed | **survived** |
  | M-L17 | `check_owner` checks no lifecycle owner: `Ok(())` | 183 passed, 1 failed | transition table |
  | M-L18 | `check_owner` never settles: `self.check(false)` | 183 passed, 1 failed | transition table |
  | M-L19 | `reservation` accepts any phase-two owner | 183 passed, 1 failed | own operation only |
  | M-L20 | `reservation` does not bind the operation's target | 184 passed, 0 failed | **survived** |
  | M-L21 | `reservation` skips the lifecycle check | 184 passed, 0 failed | **survived** |
  | M-L22 | `transferred` returns a receipt without the lifecycle check | 183 passed, 1 failed | retained fence (T3) |
  | M-L32 | `transferred` refuses under a cancellation request: `self.adapter.check(false)?` | 183 passed, 1 failed | cancellation settles |
  | M-L23 | The receipt is taken as lifecycle success: `transferred` releases the guard (the G6 gap) | 180 passed, 4 failed | cancellation settles, retained fence (T3), receipt (T8), holder transfers (T3) |
  | M-L33 | `after_transfer` calls the suffix under a cancellation request (its `check(false)` removed) | 183 passed, 1 failed | cancellation settles |
  | M-L24 | A suffix failure re-runs T: `after_transfer` calls `compare_exchange` again from the journaled candidate | 183 passed, 1 failed | receipt (T8) |
  | M-L25 | Phase two: `dispatch` drops the post-persistence safety recheck (T14) | 177 passed, 7 failed | cancellation settles, receipt (T8), never a safety proof (T14), `phase_two_absent_or_unreadable_reservation_claim_refuses`, `phase_two_barrier_orders_both_sides_without_erasing_the_old_transfer`, `phase_two_history_never_guesses_an_old_transfer`, `phase_two_rechecks_proofs_after_uncertainty_is_journaled` |
  | M-L26 | Phase two: an expired stop proof is accepted: `u64::MAX` for `safety.max_age_ms` (T14) | 181 passed, 3 failed | never a safety proof (T14), `phase_two_requires_each_independent_proof_before_report_or_dispatch`, `phase_two_wall_clock_never_substitutes_for_exclusion_proof` |
  | M-L29 | Phase two: the reconcile seal does not settle: `check_safety(execution, false)` | 183 passed, 1 failed | cancellation settles |
  | M-L30 | Phase two: the dispatch's first check settles: `check_safety(execution, true)` | 183 passed, 1 failed | transition table |
  | M-L31 | Phase two: the dispatch's post-persistence check settles: `check_safety(execution, true)` | 183 passed, 1 failed | cancellation settles |
  | M-L34 | Phase two: the report settles (`true` in `publish_report`'s `check_safety`) | 183 passed, 1 failed | transition table |
  | M-L35 | Phase two: `prepare` settles: `check_safety(execution, true)` | 183 passed, 1 failed | transition table |
  | M-L36 | Phase two: `reserve`'s guard check settles: `check_guard(.., true)` | 184 passed, 0 failed | **survived** |
  | M-L37 | Phase two: `acknowledge` settles: `check_owner(.., true)` | 183 passed, 1 failed | transition table |
  | M-L38 | Phase two: `cancel` does not settle: `check_owner(.., false)` | 183 passed, 1 failed | transition table |
  | M-L39 | Phase two: `acknowledge` without `check_owner` | 182 passed, 2 failed | own operation only, transition table |
  | M-L40 | Phase two: `cancel` without `check_owner` | 182 passed, 2 failed | own operation only, transition table |
  | M-L41 | Phase two (T8): an exact journal readback mints a dispatch ticket (the `!retained.direct` refusal removed) | 183 passed, 1 failed | `phase_two_unknown_dispatch_journal_ack_never_grants_a_ticket` |

  Four mutants survived batch 1, and each was examined:
  - **M-L16c was a test gap.** A lifecycle operation that moves on to a new lifecycle generation can meet its own stale journal from the earlier one: same owner, same tenant, older target. The test now has that row ("an earlier lifecycle generation"). It includes a report attempt, which also covers `check_guard`'s own target comparison (M-L45).
  - **M-L20, M-L21 and M-L36 are equivalent.** Before any effect, `reserve` passes two lifecycle gates:
    - `Managed::reservation`: the lifecycle check, then the owner and target binding;
    - `check_guard`: the target binding, then the lifecycle check.

    Either gate alone refuses every case with the same code and no write, so dropping one of them is unobservable. The transition table now has a `Reserve` step, and the paired mutations M-L42 and M-L43 show that the two gates together are load-bearing.

  Batch 2 ran on the merged tree (`4551afc2` plus this slice) with the final tests (185 tests):

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-L16c | `check_owner` drops the target comparison | 184 passed, 1 failed | own operation only |
  | M-L20 | `reservation` does not bind the operation's target | 185 passed, 0 failed | **survived** |
  | M-L21 | `reservation` skips the lifecycle check | 185 passed, 0 failed | **survived** |
  | M-L36 | Phase two: `reserve`'s guard check settles: `check_guard(.., true)` | 185 passed, 0 failed | **survived** |
  | M-L45 | `check_guard` drops its target comparison | 184 passed, 1 failed | own operation only |
  | M-L42 | Pair: `reserve` passes no lifecycle gate (`reservation`'s `self.check(false)?` and phase two's `check_guard` call in `reserve` both removed) | 183 passed, 2 failed | retained fence (T3), transition table |
  | M-L43 | Pair: `reserve` settles (`reservation` uses `self.check(true)?` and `reserve` passes `check_guard(.., true)`) | 184 passed, 1 failed | transition table |
  | M-L44 | Phase two: `cancel` also accepts `TransferPrepared` (a cancel after T) | 184 passed, 1 failed | post-transfer rollback |

- **What this does not do.**
  - No production constructor exists for `Managed` or the driver, and there is no production `LifecycleSlots` (CR-S5-L1; `ControlSlots` later adds it, see "CR-S5-L1: the production slot port"). A production takeover still refuses `actuator_fence_unproven`.
  - The journal fence is not a storage fence. `check_owner_transfer` admits at a point in time, so an actuator superseded after the check is not revoked. T stays protected by the authority CAS on the retained version, the reservation claim and the barrier.
  - The slot and the guard are separate objects, read at each check. `guard_bound` covers only the race of acquiring the guard after the slot.
  - A retained fence calling `reconcile` on a sealed journal still gets the historical status, which is read-only and writes nothing; `transferred` adds the owner check before any receipt.
  - Nothing here releases the slot, completes the lifecycle or admits data. Those need the step 7-10 receipts (S2-S6, CR-S5-L4).

## Review CR-S5-3 and CR-S5-4: `history` settles a cancel before any reservation, and attributes `Landed` only to the exact candidate

- **Findings** (independent S5 review: pool `28db9a64`, report `a7844a7d`).
  - **CR-S5-3** (F2, low; it failed closed). An operation cancelled before any reservation had no valid history. `cancel_accepted` (`failover_operations.rs`) writes a `Cancelled` record with no execution, and `validate_record` accepts it. But `history`'s no-execution branch admitted only `Accepted` and returned `Invalid` for it, although the G4 decision above lists `Cancelled` as `NotDispatched`.
  - **CR-S5-4** (coverage). No test showed that each input of the candidate's revision digest is needed to attribute `Landed`, and `history`'s refusals were only partly pinned.
  - **F3** (a doc note): see the end of this section.
- **Decision.**
  - An execution-less record settles `NotDispatched` when its status is exactly the accepted status (`initial_status`) or exactly the status `cancel_accepted` writes (`cancelled_status`). Any other execution-less record is `Invalid`; no other invalid state becomes `NotDispatched`.
  - `load` already refuses any other execution-less record (`validate_record` admits exactly these two), so `history`'s own check is a second gate. It compares whole statuses rather than trusting the phase.
- **Patch (`src/server/failover_phase_two.rs`).**

  ```diff
   use super::{
  -    AcceptedOperation, OperationError, OperationJournal, OperationRecord, initial_status,
  -    validate_record,
  +    AcceptedOperation, OperationError, OperationJournal, OperationRecord, cancelled_status,
  +    initial_status, validate_record,
   };
  @@ fn history(&mut self, id: &str) -> Result<TransferHistory, Error>
           let current = self.load(id)?;
           let Some(execution) = current.record.execution.as_ref() else {
  -            return match current.record.status.phase {
  -                OperationPhase::Accepted => Ok(TransferHistory::NotDispatched),
  -                _ => Err(Error::Invalid),
  -            };
  +            // Never reserved, so never dispatched: the accepted record, or
  +            // the one `cancel_accepted` writes (review CR-S5-3). Exactly
  +            // those two; any other execution-less record is not history.
  +            let (status, intent) = (&current.record.status, &current.record.intent);
  +            return if *status == initial_status(intent) || *status == cancelled_status(intent) {
  +                Ok(TransferHistory::NotDispatched)
  +            } else {
  +                Err(Error::Invalid)
  +            };
           };
  ```

  The test fixture (`failover_phase_two_tests.rs`) gains one field. The fake store cannot return an empty ETag, or the expected ETag with other content, so those reads come from an override:

  ```diff
   struct RecordingAdapter {
       ...
       clock: Option<(u64, u64)>,
  +    /// A read the fake store cannot produce (an empty ETag, or the expected
  +    /// ETag with other content), returned by `authority` instead of reading.
  +    authority_override: Option<Snapshot>,
   }
  @@ fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error>
           self.check_target(target)?;
  +        if let Some(snapshot) = &self.authority_override {
  +            return Ok(snapshot.clone());
  +        }
  ```

  `World::adapter` sets it to `None`, so every other test reads the store as before.
- **Tests (`failover_phase_two_tests.rs`).** New helpers: `put_authority` (writes an authority record under a new ETag) and `retained_execution` (the journaled execution).
  - `phase_two_history_settles_an_operation_cancelled_before_any_reservation` (CR-S5-3). Accepted, and accepted then `cancel_accepted`: each settles `NotDispatched`, with every object's bytes and version unchanged and no CAS. A cancelled record whose status was rewritten (operation generation 3, no execution) is refused with `Journal(Corrupt)`, never settled.
  - Digest independence (CR-S5-4), one test per input of the candidate's revision digest: `phase_two_landed_needs_this_operation_id`, `phase_two_landed_needs_this_reservation` (the owner changed), `phase_two_landed_needs_this_expected_etag` and `phase_two_landed_needs_this_report_id`. They share `landed_only_from_the_exact_candidate`:
    - From an uncertain dispatch (`Reconciling`, one CAS that did not land), it builds the variant with the production `candidate()`, changing exactly that one input.
    - It asserts the variant differs from this operation's candidate only in the revision, and writes it as the authority.
    - `history` must return `Overtaken`, not `Landed`, and the settling `reconcile` must return `Conflict`, not seal. Nothing is written, there is still one CAS, and the journal stays `Reconciling`.
    - Because both sides call the production `candidate`, a digest that dropped the input would make the variant this operation's own candidate.
  - `phase_two_history_refuses_what_it_cannot_attribute` (CR-S5-4). Nine rows, each from an uncertain dispatch, each changing one thing; `history` must return the exact error, write nothing and make no other CAS:

    | Row | Change | Expected |
    |---|---|---|
    | foreign installation | the authority is the initial record with another `installation_id` | `Binding` |
    | foreign scope | the same with another `scope_id` | `Binding` |
    | foreign lineage | the same with another `lineage` | `Binding` |
    | empty ETag | the adapter reads this operation's candidate under an empty ETag (override) | `Invalid` |
    | the expected ETag with other content | the adapter reads this operation's candidate under the expected ETag (override) | `Invalid` |
    | a lower epoch | E is 2 (the authority is raised before the reservation), then the valid epoch-1 record is written back | `Invalid` |
    | an unparseable journal | the journal object is `{` | `Journal(Corrupt)` |
    | a journal candidate rewritten to the authority's record | the authority and the journal's candidate both get another revision | `Journal(Corrupt)` |
    | an authority read error | the store fails the authority read with an unknown result | `Indeterminate` |

    The binding rows use the expected epoch and the override rows use this operation's own candidate. That way, dropping any one check turns the refusal into a settlement (`Lost` or `Landed`) rather than into another error.
  - Selector: `cargo test --locked --features server --lib -- phase_two_history_settles_an_operation_cancelled phase_two_landed_needs_this phase_two_history_refuses_what_it_cannot_attribute`.
- **Red.**
  - CR-S5-3, against the code before the patch: `test result: FAILED. 0 passed; 1 failed`, at `cancelled: true` with `left: Err(Invalid)`, `right: Ok(NotDispatched)`.
  - The CR-S5-4 tests pin behaviour that already held, so they pass without the patch: M-R1 below restores the pre-patch branch, and only the CR-S5-3 test fails. Their failing-first evidence is the mutation table: each test or row fails against the mutation that removes its guard.
- **Green.** On the merged tree (`f15523ea`, which is HA `24200a3b` merged into `9a3d1cbb`) plus this slice, the mutation selector passes 191 and fails 0 (3041 lib tests in total). On the same tree:
  - `cargo fmt --check` passes;
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes;
  - the full lib passes: 3031 passed, 0 failed, 10 ignored.

  After the mutation batch, clippy's `type_complexity` required the refusal row's type to become the alias `HistoryRefusal`. That changes a signature only, not the test's behaviour.
- **Mutations** (mutation selector, 191 tests). Every failure is the intended assertion; the row or input named in the panic is quoted.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | M-R1 | The pre-patch branch: `match current.record.status.phase { OperationPhase::Accepted => Ok(NotDispatched), _ => Err(Invalid) }` | 190 passed, 1 failed | CR-S5-3 test (`cancelled: true`: `Err(Invalid)`, not `Ok(NotDispatched)`) |
  | M-R2 | The accepted status dropped: `if *status == cancelled_status(intent) {` | 190 passed, 1 failed | CR-S5-3 test (`cancelled: false`: `Err(Invalid)`) |
  | M-R3 | The cancelled status dropped: `if *status == initial_status(intent) {` | 190 passed, 1 failed | CR-S5-3 test (`cancelled: true`: `Err(Invalid)`) |
  | M-R4 | Any other execution-less record settles: the `else` arm returns `Ok(TransferHistory::NotDispatched)` | 191 passed, 0 failed | **survived** (equivalent, see below) |
  | M-R5 | Pair: M-R4, and `load` skips `validate_record` | 189 passed, 2 failed | CR-S5-3 test (the rewritten status: `Ok(NotDispatched)`); refusals ("a journal candidate rewritten to the authority's record": `Ok(Landed)`) |
  | M-D1 | The digest drops the operation ID (`&operation.operation_id,` removed from `candidate`) | 190 passed, 1 failed | `phase_two_landed_needs_this_operation_id` (`Ok(Landed)`, not `Ok(Overtaken)`) |
  | M-D2 | The digest drops the reservation (`&execution.reservation,`) | 190 passed, 1 failed | `phase_two_landed_needs_this_reservation` (`Ok(Landed)`) |
  | M-D3 | The digest drops the expected ETag (`&expected.etag,`) | 190 passed, 1 failed | `phase_two_landed_needs_this_expected_etag` (`Ok(Landed)`) |
  | M-D4 | The digest drops the report ID (`&report.report_id,`) | 190 passed, 1 failed | `phase_two_landed_needs_this_report_id` (`Ok(Landed)`) |
  | M-F1 | `history` drops the installation comparison | 190 passed, 1 failed | refusals ("foreign installation": `Ok(Lost)`, not `Err(Binding)`) |
  | M-F2 | `history` drops the scope comparison | 190 passed, 1 failed | refusals ("foreign scope": `Ok(Lost)`) |
  | M-F3 | `history` drops the lineage comparison | 190 passed, 1 failed | refusals ("foreign lineage": `Ok(Lost)`) |
  | M-F4 | `history` drops the empty-ETag check | 190 passed, 1 failed | refusals ("empty ETag": `Ok(Landed)`, not `Err(Invalid)`) |
  | M-F5 | `history` drops the same-ETag branch | 189 passed, 2 failed | refusals ("the expected ETag with other content": `Ok(Landed)`); `phase_two_history_never_guesses_an_old_transfer` (`Ok(Lost)`, not `Err(Indeterminate)`) |
  | M-F6 | The same-ETag branch ignores the content: `return Err(Error::Indeterminate);` | 190 passed, 1 failed | refusals ("the expected ETag with other content": `Err(Indeterminate)`, not `Err(Invalid)`) |
  | M-F7 | A lower epoch settles: `Less => Ok(TransferHistory::Lost)` | 190 passed, 1 failed | refusals ("a lower epoch": `Ok(Lost)`, not `Err(Invalid)`) |
  | M-F8 | `load` skips `validate_record` | 189 passed, 2 failed | refusals ("a journal candidate rewritten to the authority's record": `Ok(Landed)`); CR-S5-3 test (the rewritten status: `Err(Invalid)`, not `Err(Journal(Corrupt))`) |
  | M-F9 | A journal error settles: `let Ok(current) = self.load(id) else { return Ok(TransferHistory::NotDispatched); };` | 189 passed, 2 failed | refusals ("an unparseable journal": `Ok(NotDispatched)`); CR-S5-3 test (`Ok(NotDispatched)`) |
  | M-F10 | An authority read error settles: `let Ok(observed) = .. else { return Ok(TransferHistory::Lost); };` | 190 passed, 1 failed | refusals ("an authority read error": `Ok(Lost)`, not `Err(Indeterminate)`) |

  **M-R4 is equivalent.** `load` refuses every execution-less record except the exact accepted and cancelled ones, so `history`'s `else` arm cannot be reached through it; dropping either gate alone is unobservable. The pair M-R5 shows the two gates together are load-bearing. This mirrors M-L20, M-L21 and M-L36 above, which coordinator decision 13 accepted as equivalent on the same rationale: two redundant gates with the same code and no write, and a killed pair mutant.
- **F3 (doc note): two ports are not read-only by type.**
  - `OfflineAdapter::authority`, which `history` uses for its one authority read, takes `&mut self` on a trait that also has `retire_authority` and `compare_exchange`. Nothing in the type stops an implementation from writing during the read.
  - G1's classifier, `TargetProfiles::profile`, takes `&self` but receives an `&AuthorityStore`, which can write (claim, barrier and CAS).
  - Today only test code implements them:
    - `RecordingAdapter::authority` reads the store once, or returns the override.
    - `Managed::authority` forwards to its inner adapter.
    - `NoManagedTargets` and the test classifiers return fixed answers without touching the store.

    The tests check that `history` writes nothing: `objects` compares every object's bytes and version. A production adapter (CR-S5-L1) and classifier (CR-S5-1) must be read-only by construction, for example by holding only a read handle, and need the same write-nothing tests.
- **What this does not do.** `history` still returns one operation's settlement from its own journal and the current authority. It does not combine journals, and it has no production caller.

## G9 route-rollback row: after T, the route cannot return to E

- **Request (coordinator).** G9 (`079833ad`, in HA `24200a3b`) refuses a route write that lowers a tenant's published epoch, with 409 `route_epoch_regression`. Rollback, cancel and replay must be designed around it, with a test that a post-transfer rollback attempt is refused and changes nothing. The design is in the coordinator section ("Rollback, cancel and replay never go back past T"); this row adds the route to the existing pin.
- **Change (test only, `failover_lifecycle_tests.rs`).** `dd009_a_post_transfer_rollback_is_refused_and_changes_nothing` now also builds the control state in the same store (`control/state.json`), through `control_state::{Objects, Route, Snapshot}`, the `credentials::tests::issued` and `tenants::Store::for_test` fixtures, and `Route::dedicated_for_test`:
  - Before step 1, the tenant's dedicated route is published at E (its lineage set to the authority's).
  - After T, the route is published at E+1, as step 9 (S3, outside this prefix) will publish it. The "nothing changed" snapshot is taken after that.
  - With the existing refusals, restoring the route at E is attempted twice:
    - through the admin directory edit, `apply(.., &Edit::Directory, Some(&[route at E]), None)`;
    - through any other control-state writer, `update(.., |s| s.with_directory([route at E]))`.

    Each must fail with exactly `(409, "route_epoch_regression")`. Every object, the control state included, keeps its bytes and version, T ran once, and the journal stays `TransferPrepared`.

  No production file changes. Selector: `cargo test --locked --features server --lib -- lifecycle_tests::dd009_a_post_transfer_rollback`. Validation on the merged tree plus this change: `cargo fmt --check` passes, clippy 1.100 (all targets, all features, `-D warnings`) passes, and the full lib passes 3031, fails 0, ignores 10.
- **Red, and mutations of G9 itself.** The row passes on the merged tree. G9 lives in `control_state.rs`, outside this write scope, so its guard was reverted only transiently: the harness restored the file and checked its hash after each run, `git diff HEAD -- src/server/control_state.rs` was empty afterwards, and nothing in it is committed. Mutation selector, 191 tests:

  | ID | Exact transient mutation of `control_state.rs` | Result | Failure |
  |---|---|---|---|
  | M-G9a | `check_route_epochs` returns at once: `if true { return Ok(()); }` | 190 passed, 1 failed | "directory edit": `(503, "control_state_invalid")`, not `(409, "route_epoch_regression")` |
  | M-G9b | The CAS loop's check dropped: `current.check_route_epochs(self)?;` removed from `keep_route_epochs` | 190 passed, 1 failed | "update": `(503, "control_state_invalid")`, not 409 |
  | M-G9c | No floor history: `epoch_floors` returns `std::iter::empty()` | 190 passed, 1 failed | "directory edit": `(503, "control_state_invalid")`, not 409 |
  | M-G9d | The floor ignores the epoch: `route.epoch.is_some_and(\|epoch\| epoch >= self.epoch)` becomes `route.epoch.is_some()` in `RouteEpochFloor::allows` | 190 passed, 1 failed | "directory edit: a route rollback to E was published" |

  M-G9d is the behavioural red: without the floor's epoch comparison, restoring the pre-transfer route is published. M-G9a to M-G9c show that G9 has a further layer. Its publication records the E+1 floor and the parser checks every route against the stored floors, so without the 409 check the rollback still fails, with 503 `control_state_invalid`. The row requires the exact 409 code, the code the dashboard is hinted for (coordinator decision 8), so each such mutant also fails.
- **What this does not do.** No step 1-6 path writes a route, so the row models step 9's publication with a direct `update`. It does not exercise S3's admission, the route's receipt digest, or the T11 composed failover.

## Review CR-S5-5 to CR-S5-7: G1 admission test gaps

- **Finding.** The independent G1 mutation rerun (pool `3d196c56`; report `2f8b6803:reports/3d196c56f48f4e799e6efc419127cca0/d75d6f67992d40c485756da269f7c42c.md`) ran six new mutants at `24200a3b`. It killed M1, M3 and M6. Three non-equivalent mutants survived the full lib:
  - M2: the supervisor skips `detector.reset()` only for a managed-profile hold.
  - M4: `admit_shortcut` loses `.inspect_err(refused)`, so its refusals are no longer logged.
  - M5: an unavailable answer is retried within one admission, and a second legacy answer admits.

  Production stays as it is. These are test-only additions, and the mutants are the report's exact diffs.
- **Tests.**
  - `server::auto_failover::tests::dd009_a_managed_profile_hold_restarts_the_failure_count` (CR-S5-5). The `Switch` classifier, which a test changes between ticks, moves from the existing unavailable-profile test to the test module, so both tests share it. The test uses an enabled policy, threshold 2, and a fence that would confirm (`Fake::down`). It runs:
    1. Legacy, the writer seen ready, then down: `Suspected(1)`.
    2. Managed: `Held("failover_managed_target")`, with no store operation during the tick (`hook_nth(0)` stays armed).
    3. Legacy again, the writer still down: `Suspected(1)`, no fence and no promotion, and the authority observation (record and ETag) unchanged.
  - `server::failover::tests::dd009_each_admission_refusal_emits_one_warn_event` (CR-S5-6). The log buffer is process-wide, and other tests emit `failover_refused` with these codes in parallel. So the test reruns itself in a child process: `current_exe()` with `--exact <this test> --nocapture --test-threads=1` and the marker `VLITE_DD009_REFUSAL_LOG_CHILD`, the pattern `providers/tests.rs` already uses. The parent asserts the child exited successfully with "1 passed".

    In the child, after setup, it takes the buffer cursor, then refuses a managed and an unavailable answer through `admit_shortcut`, each touching nothing. Among entries after the cursor with target `failover` and event `failover_refused`, it requires exactly `[("warn", "failover_managed_target"), ("warn", "failover_profile_unavailable")]`, in order.
  - `server::failover::tests::dd009_admission_does_not_retry_an_unavailable_profile` (CR-S5-7). A classifier counts its calls and answers unavailable on the first, legacy afterwards. `admit_shortcut` returns `ProfileUnavailable` after exactly one call, touches no store, and the authority is unchanged.
  - Selector: `cargo test --locked --features server --lib -- server::failover::tests::dd009 server::auto_failover::tests::dd009`.
- **Green on base.** The three tests pass with production unchanged: the mutation selector passes 194 and fails 0. The child-process test was stable over five repeated runs of `server::failover server::auto_failover` (179 passed each time).
- **Red against each mutant** (mutation selector, 194 tests):

  | ID | Exact mutation (report diff) | Result | Failing test |
  |---|---|---|---|
  | M2 | `auto_failover.rs`, the admission hold: `if error != FailoverError::ManagedTarget { self.detector.reset(); }` | 193 passed, 1 failed | `dd009_a_managed_profile_hold_restarts_the_failure_count`: step 3 is `Promoted { old_epoch: 1, new_epoch: 2, .. }`, not `Suspected(1)` |
  | M4 | `failover.rs`, `admit_shortcut`: `.inspect_err(refused)` removed | 193 passed, 1 failed | `dd009_each_admission_refusal_emits_one_warn_event`: the child finds `[]`, not the two warn events, so the parent's child-success assertion fails |
  | M5 | `failover.rs`, `admit_shortcut`: `Err(ProfileUnavailable) if matches!(profiles.profile(store), Ok(Profile::Legacy)) => Ok(Admitted { store }),` before the unavailable arm | 193 passed, 1 failed | `dd009_admission_does_not_retry_an_unavailable_profile`: `None`, not `Some(ProfileUnavailable)` |

- **Validation.** `cargo fmt --check` passes; clippy 1.100 (all targets, all features, `-D warnings`) passes; the full lib passes 3034, fails 0, ignores 10.

## Change requests for the integrator

These need files outside this slice's write scope, so they are proposed rather than made. CR-S5-1 and CR-S5-2 came with the G1 slice. The coordinator slice's requests are numbered CR-S5-L1 to L6, apart from the coordinator's review CRs to this slice, which continue from CR-S5-3. Routing per the coordinator: CR-S5-L1 and CR-S5-L3 to L5 go to the owner, and CR-S5-L6 goes to the S7 hook-core review.

- **CR-S5-1: production target-profile classifier.** Replace `failover::NoManagedTargets` in `failover_command` and `auto_command` with a positive classifier of DD-009 targets before any DD-009 creation is enabled: `Managed` for every target created under DD-009, `Legacy` only on positive evidence, `Err(ProfileUnavailable)` on any doubt. It runs once per manual command and once per supervisor tick, so it should be cheap or cache an immutable positive answer. Target guards must not be used: legacy shared-SMB managed tenants hold them too. The S2 interface freeze (`dd009-s2-interface.md`, section 2, OPEN shape) proposes the input: a create-only `{prefix}profile.json`, schema `vlite.writer-profile/1`. An absent record is `Legacy`; an unreadable, invalid or mismatched record is `ProfileUnavailable`; `disposable-v1` is `Managed`. That maps one-to-one onto `TargetProfiles`.
- **CR-S5-2: runbook codes.** Add `failover_managed_target` and `failover_profile_unavailable` to the failover refusal codes in `docs/HA-ACA.md` (the list near "`failover_fence_unconfirmed`, mismatches with `failover_ack_mismatch`") and to the runbook-link list in `feature-aca-ha.prd.md` (EPIC-010 item 7). Both codes are unreachable until CR-S5-1 lands.
- **CR-S5-L1: the lifecycle slot and the production lifecycle adapter.** Implement `LifecycleSlots` over the control state's global lifecycle slot. The provisioning worker's held, uncancelled reservation check (`tenant_provisioning/worker.rs`) is the precedent.
  - **Fields.** Return the holder's operation ID, the exact `TargetBinding` the slot reserves (every field, including the lifecycle generation) and `cancellation_requested`. Also return `guard_bound`, the target guard version observed when the slot was taken (`Guards::version`), persisted with the slot so step 1's hold is bound to it.
  - **Failures.** Any read or parse doubt returns `SlotUnavailable`, never `Ok(None)`.
  - **Production constructor.** A production `Managed` constructor (and the driver's) must map `authority_store_id` to the coordination `ObjectStore` and give the operations journal prefix.
  - **Codes.** When a production caller exists, add the refusal codes to the runbook: `lifecycle_slot_unavailable`, `lifecycle_slot_not_held`, `lifecycle_slot_foreign`, `lifecycle_target_mismatch` and `lifecycle_cancellation_requested`.
  - **Owner confirmation.** Confirm or reverse two decisions recorded in the coordinator section above: the lifecycle operation is the phase-two owner, and a cancellation never blocks settling. Coordinator decision 13 confirmed both under the delegation; the owner can still reverse them.
- **CR-S5-L2: route-epoch monotonicity (G9, T12): addressed by the integrator.** G9 (`079833ad`, landed with batch `24200a3b`) keeps a route-epoch floor for each (tenant, lineage) through every control-state write. A route write that lowers a published epoch or drops its authority fails with 409 `route_epoch_regression` and changes nothing. Nothing more is requested. The "G9 route-rollback row" section composes it with `dd009_a_post_transfer_rollback_is_refused_and_changes_nothing`.
- **CR-S5-L3: wording of the journal fence.** `tenant_provisioning.rs:333` documents `Journal.fence` as "The resource-side fence generation". The frozen contract says the journal fence "fences journal mutations by compliant actuators only ... Neither is a storage fence" (gap report T14, low-severity wording boundary). Suggested text: "The journal fence generation (not a storage or resource-side fence): every change of owner raises it by exactly one ...".
- **CR-S5-L4: completion and release only from step 7-10 receipts (G6, G10; T8 suffix part, T9-T13).** The integrator's `Suffix` must:
  - re-check its own preconditions before each effect: the slot, the fence, cancellation, and its claim against the receipt;
  - start step 7 (S2 interface section 9) with a single authority observation whose record equals the receipt's (E+1, revision and frozen base), and refuse otherwise, because another T or a writer intervened. The receipt's version can be retired by a barrier without the record changing;
  - never re-run T. The coordinator returns the same receipt to every retry;
  - never write a route back to E (G9 refuses it with `route_epoch_regression`). A failed or cancelled lifecycle past T keeps E+1 and stays non-serving until it completes;
  - release the slot or report lifecycle success only once the startup claim (S2), the baseline and head, admission and route (S3), and reader replacement and quarantine (S4, S6) all have exact receipts. A `TransferReceipt` alone is never completion.
- **CR-S5-L5: the other legacy mutation paths (G1).** Directory replacement and admin deletion (PRD section 3.3 item 7) must also refuse a managed target, or join its lifecycle, before any effect. This slice covers only the manual and automatic failover shortcuts.
- **CR-S5-L6: control-host barriers around T (pool owner, `writer_authority/barrier.rs`).** If S8 must pause the control host's side of T, add `Barrier` variants such as `before-transfer-cas` and `after-transfer-before-seal`. Place their `reach_with` sites on the S7 path that dispatches the real `prepare_transfer`. Example interleavings: an old writer's head CAS against T, or a startup attempt against a second T. This slice adds none, because the offline phase-two driver is never S8's dispatch path.

## Decision 17: the integrator CRs move to this slice

- **Authority.** Coordinator decision 17, made under the user's delegation, moves CR-S5-1, CR-S5-L1, CR-S5-L3 and CR-S5-L5 to this slice. CR-S5-L4 waits for S2c. The write scope grows to the integrator files these CRs need, except the S2 session's files: `src/server.rs`, `src/bin/vlite-server.rs`, `writer_authority*` and the writer-image files. Changes those files need are sent to the coordinator as snippets.
- **Base.** HA `6005c9df`, merged as `2332dd3e`.
- **Approval (HA-COORD, 2026-12-02).** The coordinator approved the three designs below with these changes:
  1. The classifier keeps the legacy codes: a missing record is `failover_authority_missing`, an invalid one is `failover_authority_invalid`, and only a store or read failure is `failover_profile_unavailable`.
  2. CR-S5-1 ships as two commits. Commit 1 is the authority part only (S2 builds on it); commit 2 is the classifier.
  3. The coordinator checks these tests:
     - legacy bytes are golden;
     - every transition keeps the marker (claim, advance_head, barrier, prepare_transfer and `candidate()`);
     - an unknown profile is invalid;
     - a test-local copy of the pre-change `Record` refuses a marked record;
     - the classifier mutants Err→Legacy, DisposableV1→Legacy and a dropped `skip_serializing_if` are killed.
  4. L5's new 409s are documented in OpenAPI and the API docs. No `src/dashboard` source changes, because the tour hashes depend on them.
  5. L1 is approved, including `Slot.target: Option<TargetBinding>`. The binding record is create-only and stays after completion.
  6. `docs/HA-ACA.md` is edited only after merging `origin/mahpate-ha-docs`.

  The order is CR-S5-1 (two commits), then L5, L1 and L3.

### CR-S5-1 design: the profile marker lives in the authority record

The choice is option A, the coordinator's preferred option: evidence bound to the target's authority, so changing it takes an authority write.

- **Marker.** `authority::Record` gains `writer_profile: Option<WriterProfile>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`. `WriterProfile` has one value, `disposable-v1`.
  - Absent means legacy, so every existing record keeps its exact bytes.
  - There is no explicit `"legacy"` value, and `null` is refused (`deserialize_with`), so legacy has exactly one encoding.
  - An unknown value does not parse, so the whole record is `Invalid`.
- **No API call adds or removes it.** `Record` is `deny_unknown_fields`, and every transition clones the record it is given: `claim`, `advance_head`, `barrier` (the same bytes), `prepare_transfer` and phase two's `candidate()`. Only creation builds a record, and creation is `Cond::Create`.
  - A new `create_profiled(installation, scope, lineage, profile)` writes the marker at E=1.
  - `create` keeps its signature and behaviour (legacy, now through `create_profiled` without a profile), because S2's `authority init` calls it.
  - Changing the marker of an existing record therefore takes a raw store write, which is outside property P, like a raw authority rollback.
- **Version skew fails closed.** A binary without the field refuses a marked record (`deny_unknown_fields`). An old control host reports `failover_authority_invalid`, and an old writer cannot claim.
- **Classifier.** `failover::AuthorityProfiles` replaces the production `NoManagedTargets` in `failover_command` and `auto_command`.
  - It makes exactly one `AuthorityStore::read` per manual command and per supervisor tick.
  - No marker gives `Legacy`, and `disposable-v1` gives `Managed`.
  - From that same read, a missing record gives `Missing` and an invalid one `Invalid` (an unknown profile included). Only a store or read failure gives `Unreadable`, refused as `failover_profile_unavailable`.
  - It never writes, and it never reads a guard, because legacy shared-SMB managed tenants hold guards too.
  - `NoManagedTargets` stays, for tests only.
- **Legacy behaviour kept (approval change 1).** Every case refuses before any write, and the single read leaves no gap between the check and its use.
  - A manual report or execute against a missing or invalid record refuses with its legacy code, `failover_authority_missing` or `failover_authority_invalid`. It emits the same single `failover_refused` event, which the report step used to emit.
  - The supervisor tick keeps its legacy outcomes for a missing or invalid record: `Disabled`, `Held("policy_unavailable")` or `Held("authority_unavailable")`. It still emits no event, and it never acts on the record.
- **Creation path.** `tenant_provisioning::establish_authority` creates the authority with the tenant's profile (see L5: the control-state marker is its source), and an existing record with another profile is refused `authority_identity_mismatch`, never rewritten. The profile is part of the target's identity, like the installation, scope and lineage that code already covers, so no new code reaches the dashboard.
- **Why not `{prefix}profile.json` (S2 interface section 2).**
  - Absent means legacy, so one unconditional delete of that file silently downgrades a managed target.
  - A binary that predates the file ignores it.
  - It is a second object, so its creation is not atomic with the authority's.
- **Why not a schema tag** (for example a second `schema` string). It avoids touching the six `Record` literals, but it overloads the format version, and a copied `schema: SCHEMA` silently means legacy. A field makes every construction site choose a profile, and it follows G9's optional-field pattern.
- **S2 change requests** (sent as snippets; S2 owns the files).
  - **CR-S5-S2a.** A `disposable-v1` writer refuses, before its claim, an authority record without the `disposable-v1` marker, and a `legacy` writer refuses a marked record. Then every serving disposable attempt is on a target the classifier calls `Managed`.
  - **CR-S5-S2b.** `authority init` gains `--writer-profile legacy|disposable-v1` (default `legacy`) and calls `create_profiled`; `authority show` prints `writer_profile`.
- **CR-S4-1** (the S4 reader dispatch) can reuse `AuthorityProfiles`, or read `Record::writer_profile`, as is.

### CR-S5-L5 design: a control-state twin of the marker

- **Why a second marker.** No route names its authority store, so a control-state edit cannot read the authority marker. The control state gets its own: `Snapshot.writer_profiles`, a list of (tenant, profile), absent (and so byte-identical) until the first.
- **One decision, two stores.** The managed create sets it inside its reservation CAS (`Snapshot::mark_writer_profile`: the tenant's slot reserved by a create, and the tenant unrouted). `establish_authority` then copies it into the authority record through `create_profiled`. So the one creation-time decision lands in both stores before the tenant is ever routable.
- **Permanent.** Every control-state write carries the markers forward, like G9's floors. A write that changes one is refused.
- **Legacy edits.** `Objects::apply` covers legacy directory replacement, revoke, suspend and resume, and admin re-import (so admin deletion). It treats a marked tenant like a reserved one, permanently: only a restriction may change it. Anything else is refused 409 `lifecycle_managed_tenant`, and nothing is written.
- **Admin deletion before any effect.** On a server with tenant deployments configured, `DELETE /v1/admin/tenants/{id}` reads the control state and refuses a marked tenant with the same code before it touches the admin directory. On a server without that configuration, the local deletion still happens and only its publication is refused, as for reserved tenants today.

### CR-S5-L1 design: the production lifecycle slot adapter

- **Sources.** The control-state slot gives the holder, `cancellation_requested` and `Lifecycle.generation`. Nothing in the control state or a provisioning intent records a `TargetBinding` or a guard version. So a create-only target-binding record is added per operation in the operations store: `{tenant, operation_id, request_digest, lifecycle_generation, target, guard_bound}`.
- **Writing the record.** `bind_target` writes it at DD-009 admission, right after the reservation. It checks that the slot is reserved by that operation with that request digest and generation, uncancelled. It binds the guard version it observes, refusing a guard another operation holds, first writer wins. The record is create-only, and nothing deletes it: it stays after the operation completes, as the record of what that reservation bound.
- **Reading the slot.** The adapter requires the record's operation, request digest and generation to equal the slot's.
- **Port change.** `Slot.target` becomes `Option<TargetBinding>`. A holder without a record (any non-DD-009 operation) is reported as itself, so another operation reads as `lifecycle_slot_foreign`, not as unavailable. A record that does not match its slot, and any read or parse error, give `SlotUnavailable`.
- **Constructor and codes.** `ControlSlots::connect(&Source)` mirrors `Deployments::connect`. The five `lifecycle_*` codes go into the runbook.

### CR-S5-1 commit 1: the authority-record marker

- **Change.** In `authority.rs`:
  - `WriterProfile` (one value, `disposable-v1`);
  - `Record.writer_profile` with `#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present_profile")]`;
  - `create_profiled(installation, scope, lineage, profile)`;
  - `create` keeps its signature and behaviour, calling `create_profiled` without a profile.

  The five test-only `Record` literals gain `writer_profile: None`: `failover_harness.rs`, `failover_phase_two_tests.rs`, `tenant_provisioning/tests.rs`, `tenant_provisioning/aca/evidence/tests.rs` and the test module of `tenant_provisioning/worker/readers.rs`. No production path writes a profile yet, so production behaviour is unchanged.
- **Tests.** Selector: `cargo test --locked --features server --lib -- server::authority:: phase_two_transfer_keeps_the_writer_profile`.
  - `authority::tests::a_profile_is_written_at_creation_and_every_transition_keeps_it`:
    - `create_profiled` writes `"writer_profile":"disposable-v1"`;
    - claim, advance_head, barrier, prepare_transfer, and the claim and head at E+1 all keep it, in both the returned observation and the stored record.
  - `authority::tests::a_legacy_record_has_one_encoding`:
    - a legacy record has no key and re-encodes byte for byte;
    - `null`, `"legacy"`, `"disposable-v2"`, `"DisposableV1"` and `1` make the record `Invalid`;
    - `"disposable-v1"` reads back.
  - `authority::tests::legacy_bytes_are_golden_and_an_older_binary_refuses_a_marked_record`:
    - a golden legacy record parses and re-encodes to the same string;
    - `PreChange`, a test-local copy of the pre-change `Record` (`deny_unknown_fields`), reads legacy bytes and refuses marked ones with ``unknown field `writer_profile` ``.
  - `failover_phase_two::tests::phase_two_transfer_keeps_the_writer_profile`: `candidate()` and the landed T record keep the marker.
- **Red.** The scaffold had the field and `create_profiled`, but `create_profiled` wrote no profile. Result: 2 failed, 2 passed; the passes are the two pins, the encoding test and the phase-two test.
  - `a_profile_is_written_at_creation_and_every_transition_keeps_it` panicked at the `contains(r#""writer_profile":"disposable-v1""#)` assertion. The raw record had no key.
  - `legacy_bytes_are_golden_and_an_older_binary_refuses_a_marked_record`: ``called `Result::unwrap_err()` on an `Ok` value: PreChange { … }``. The pre-change parser accepted the record that should have been marked.
- **Green.** The selector above: 22 passed.
- **Mutants.** Selector `server::authority server::failover`, 170 tests; all nine are killed.

  | ID | Mutation | Failing tests |
  |---|---|---|
  | C1-M1 | drop `skip_serializing_if` | 111, including the golden and encoding tests: a legacy record then writes `null`, which every read refuses |
  | C1-M1b | drop `skip_serializing_if` and `deserialize_with` (`#[serde(default)]`) | `a_legacy_record_has_one_encoding`, `legacy_bytes_are_golden_and_an_older_binary_refuses_a_marked_record` |
  | C1-M2 | drop `deserialize_with` (`null` accepted) | `a_legacy_record_has_one_encoding` |
  | C1-M3 | `create_profiled` writes `writer_profile: None` | `a_profile_is_written_at_creation_and_every_transition_keeps_it`, `legacy_bytes_are_golden_and_an_older_binary_refuses_a_marked_record` |
  | C1-M4 | `claim` clears the marker | `a_profile_is_written_at_creation_and_every_transition_keeps_it` |
  | C1-M5 | `advance_head` clears it | `a_profile_is_written_at_creation_and_every_transition_keeps_it` |
  | C1-M6 | `barrier` rewrites the record without it | `a_profile_is_written_at_creation_and_every_transition_keeps_it`, `phase_two_transfer_keeps_the_writer_profile` |
  | C1-M7 | `prepare_transfer` clears it | `a_profile_is_written_at_creation_and_every_transition_keeps_it` |
  | C1-M8 | phase two's `candidate()` clears it | `phase_two_transfer_keeps_the_writer_profile` |
- **Validation.** `cargo fmt --check` passed. `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passed (the first run flagged `result_large_err` on a test closure, now fixed). The full lib (`cargo test --locked --features server --lib --no-fail-fast`): 3057 passed, 0 failed, 10 ignored.

### CR-S5-1 commit 2: the production classifier

- **Change.**
  - `failover.rs`:
    - `AuthorityProfiles::profile` makes one `AuthorityStore::read` of the target and writes nothing. That read parses and validates the record. It answers:
      - no marker: `Legacy`; `disposable-v1`: `Managed`;
      - `AuthorityError::Missing`: `ProfileUnavailable::Missing`;
      - `AuthorityError::Invalid` (unparseable, too large or failing validation, an unknown profile included): `ProfileUnavailable::Invalid`;
      - any other error: `ProfileUnavailable::Unreadable`.
    - `ProfileUnavailable` is an enum of those three. `admit_shortcut` maps them to `failover_profile_unavailable`, `failover_authority_missing` and `failover_authority_invalid`. It logs `failover_refused` only for a managed or unreadable target. For a missing or invalid record, `run` logs the one event `build_report` used to log, and the tick logs none, as before.
    - `failover_command` passes `&AuthorityProfiles`. `NoManagedTargets` is now `#[cfg(test)]`, so wiring it back into either command fails the non-test build (C2-W1, C2-W2).
    - The phase-two receipt DTO, `api::AuthorityRecord`, gains `writer_profile` with `#[serde(default, skip_serializing_if = "Option::is_none")]`, and `From<&Record>` copies it. A legacy receipt has no key, so its bytes are unchanged.
  - `auto_failover.rs`:
    - `auto_command` passes `Box::new(AuthorityProfiles)`.
    - `Supervisor::tick` does not admit a missing or invalid record (`None`) and goes on to its policy check, which decides as before: `Disabled` or `Held("policy_unavailable")`. With the policy on, it resets the failure count and holds `authority_unavailable`, what its own authority read returned before. A managed or unreadable target holds as in G1. The tick reads nothing new.
- **Behaviour changes** (both from the approved mapping; nothing else moves):
  - A marked target is refused `failover_managed_target` before any effect (G1), now in production.
  - A store or read failure on the authority record is `failover_profile_unavailable`. The manual commands used to answer `failover_authority_unavailable`. The tick used to hold `authority_unavailable` with the policy on and return `Disabled` with it off; it now holds `failover_profile_unavailable` either way, because admission comes before the policy read (G1's order).
- **Why one classification read suffices.** The classifier's read is not the read a shortcut acts on (its report, probe, fence and transfer CAS read again). That is safe because a record's profile is fixed for its life:
  - only `create_profiled` writes a profile, and creation is create-only;
  - every authority transition keeps it (commit 1's tests, C1-M4 to C1-M8);
  - no product code deletes `authority.json`: every non-test `ObjectStore::delete` call removes another object (reader pins, backup-set data, an invalid auto-failover policy).

  So every record a shortcut later reads, fences on or swaps has the profile the classifier read. A raw store writer is outside property P: it could as well rewrite a marked record as unmarked.
- **Tests.** Selector: `cargo test --locked --features server --lib -- dd009_ phase_two_transfer_keeps_the_writer_profile`.
  - `failover::tests::dd009_authority_profiles_classify_from_one_read_of_the_record`. Nine rows:
    - managed;
    - managed after a transfer;
    - legacy;
    - legacy and serving;
    - missing;
    - unreadable (`Fault::Refuse`);
    - an unknown read outcome (`Fault::Before`);
    - invalid (`{}`);
    - an unknown profile (`"disposable-v2"`).

    Each row checks the answer, that the store saw exactly one call (`get`), and that the record's bytes are unchanged.
  - `failover::tests::dd009_the_production_classifier_refuses_a_marked_target_before_any_effect`: report and execute against a marked, serving target refuse `failover_managed_target` with no put, and the record is unchanged. A legacy target still reports and transfers.
  - `failover::tests::dd009_a_missing_or_invalid_record_keeps_its_legacy_codes` (differential): for a missing, an invalid and an unknown-profile record, report and execute give the same legacy code, with no write, through `AuthorityProfiles` as through the pre-change `NoManagedTargets`.
  - `failover::tests::dd009_a_missing_or_invalid_record_keeps_its_one_manual_event`: both classifiers emit exactly `[warn failover_authority_missing, warn failover_authority_invalid]`. It runs in a child process (`VLITE_DD009_LEGACY_EVENT_CHILD`), because the log buffer is process-wide.
  - `auto_failover::tests::dd009_the_production_classifier_holds_a_marked_target`: the supervisor holds `failover_managed_target` on every tick, ready or down, with no fence, promotion or write. A legacy target is still promoted.
  - `auto_failover::tests::dd009_the_tick_keeps_its_legacy_outcomes_for_a_missing_or_invalid_record` (differential): for a missing, an invalid and an unknown-profile record, with the policy off, on and unreadable, three ticks give what `NoManagedTargets` gives: `Disabled`, `Held("authority_unavailable")` and `Held("policy_unavailable")`, with no fence, promotion or write.
  - `auto_failover::tests::dd009_the_tick_logs_no_refusal_for_a_missing_or_invalid_record`: no `failover_refused` event. It runs in a child process (`VLITE_DD009_TICK_EVENT_CHILD`).
  - `auto_failover::tests::dd009_a_missing_or_invalid_record_restarts_the_failure_count` (differential, threshold 2): a record that is missing or invalid for one tick and then comes back is not promoted on the failure counted before. Both classifiers give `[Suspected(1), Held("authority_unavailable"), Suspected(1)]`.
  - `failover_phase_two::tests::phase_two_transfer_keeps_the_writer_profile`, now for a legacy and a managed record: the T receipt names the profile, and a legacy receipt serializes with no `writer_profile` key.
- **Red.** The scaffold had the `ProfileUnavailable` enum, the admission mapping and the logging split. But `AuthorityProfiles` answered `Ok(Legacy)` without reading, both commands still passed `NoManagedTargets`, and the DTO mapped `writer_profile: None`. With the selector above: 46 passed, 4 failed.
  - `dd009_authority_profiles_classify_from_one_read_of_the_record`: row `managed`, left `Ok(Legacy)`.
  - `dd009_the_production_classifier_refuses_a_marked_target_before_any_effect`: ``called `Result::unwrap_err()` on an `Ok` value``. The marked target's report was produced.
  - `dd009_the_production_classifier_holds_a_marked_target`: left `Healthy`.
  - `phase_two_transfer_keeps_the_writer_profile`: "the receipt names the profile", left `None`.

  The four legacy pins passed on the scaffold, as pins must: the two manual legacy-code and event tests, and the two tick outcome and log tests. The restart test and the legacy-receipt check were added after the fix. Each is differential against the pre-change adapter or bytes, and each is shown failing under its mutant (C2-T2, C2-M14).
- **Green.** Selector above: 51 passed. `server::failover server::auto_failover`: 188 passed.
- **Mutants.** Selector `server::failover server::auto_failover` (188 tests). C2-W1 and C2-W2 run the non-test build instead (`cargo check --locked --features server --lib`, `mutate.ps1 -Check`), because no test can run the commands' cloud connection. 20 of 21 are killed; C2-M15 is equivalent.

  | ID | Mutation | Failing tests |
  |---|---|---|
  | C2-M1 | classifier: a read error is `Legacy` | the classify test |
  | C2-M2 | classifier: `disposable-v1` is `Legacy` | the classify test and both production-classifier tests |
  | C2-M3 | classifier: missing is `Legacy` | the classify test (the report step still refuses `failover_authority_missing`) |
  | C2-M4 | classifier: missing is `Unreadable` | 6: the classify test, the two manual legacy tests and the three tick tests (outcomes, no log, restart) |
  | C2-M5 | classifier: invalid is `Unreadable` | the same 6 |
  | C2-M6 | classifier: invalid is `Legacy` | the classify test |
  | C2-M7 | classifier: an unmarked record is `Managed` | 4: the classify test, both production-classifier tests and the restart test |
  | C2-M8 | the classifier reads twice | the classify test (`["get"]`) |
  | C2-M9 | admission: missing becomes `failover_profile_unavailable` | 5: the two manual legacy tests and the three tick tests |
  | C2-M10 | admission: invalid becomes `failover_profile_unavailable` | the same 5 |
  | C2-M11 | admission logs every refusal | the tick log test and the manual event test (two events) |
  | C2-M12 | `run` drops the legacy event | the manual event test |
  | C2-M13 | the receipt DTO drops the profile | `phase_two_transfer_keeps_the_writer_profile` |
  | C2-M14 | the receipt DTO drops `skip_serializing_if` | `phase_two_transfer_keeps_the_writer_profile`: a legacy receipt gains `"writer_profile":null` |
  | C2-M15 | the receipt DTO drops `default` | none. **Equivalent**: serde reads a missing `Option` field as `None` without `default`. The authority `Record` needs `default` only because of its `deserialize_with` (C1-M1b) |
  | C2-T1 | tick: no deferral, so a missing record holds `failover_authority_missing` | the three tick tests |
  | C2-T2 | tick: the deferred branch keeps the failure count | the restart test: the record that comes back is fenced and promoted |
  | C2-T3 | tick: the deferred branch returns `Disabled` | the three tick tests |
  | C2-T4 | tick: the deferred branch holds before the policy check | the tick outcomes test (policy off or unreadable) |
  | C2-W1 | `failover_command` passes `&NoManagedTargets` | non-test build: ``error[E0425]: cannot find value `NoManagedTargets` in this scope`` |
  | C2-W2 | `auto_command` passes `Box::new(super::failover::NoManagedTargets)` | non-test build: ``error[E0425]: cannot find value `NoManagedTargets` in module `super::failover` `` |
- **Validation.**
  - `cargo fmt --check` passed.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passed.
  - The full lib: 3065 passed, 0 failed, 10 ignored.
  - `tests/server_guard_differential.rs`: 23 passed.
  - The non-test `cargo check --locked --features server --lib` builds without warnings. The `dead_code` allows on `Profile::Managed`, `ProfileUnavailable::Missing` and `ProfileUnavailable::Invalid` are gone, because production now constructs them.

### CR-S5-L3: the journal fence wording

- **Change.** In `tenant_provisioning.rs`, the doc comment of `Journal.fence` said "The resource-side fence generation". It now says "The journal fence generation (not a storage or resource-side fence: it fences journal mutations by compliant actuators only)", which is the frozen contract's boundary (gap report T14). The rest of the comment is unchanged.
- **Evidence.** The change is to a comment only, so no test or mutant can observe it, and the compiled code is identical to `9677e133`, whose full lib and clippy results carry over. `cargo fmt --check` passed.

### CR-S5-L5: managed tenants refuse legacy control edits and admin deletion

- **Change.**
  - `control_state.rs`:
    - `Snapshot.writer_profiles` holds the control-state twin of the authority marker: a list of `ProfileMark {tenant, profile}`, `deny_unknown_fields`, left out of the bytes until the first mark exists (`skip_serializing_if = "Vec::is_empty"`). `Snapshot::writer_profile(tenant)` returns a tenant's mark.
    - `mark_writer_profile(tenant, operation, profile)` marks a tenant only for the holder of an uncancelled `Create` reservation of an unrouted tenant. Anyone else gets `lifecycle_not_reserved` (from `slot_index`) or `lifecycle_transition_unavailable`. Marking again with the same profile changes nothing; a different profile would be `lifecycle_managed_tenant`.
    - `parse` validates the list: 32-hex tenants, at most one mark per tenant.
    - `update_guarded` carries the current marks forward (`keep_writer_profiles`): the current marks come first, and a change can only add new ones. `reimport` copies them.
    - `apply` refuses, through `keep_managed_tenants`, every legacy edit of a marked tenant that is not a restriction: 409 `lifecycle_managed_tenant`, nothing written.
    - `read_published` returns `Ok(None)` when no control state was ever published, and `Objects::read` now goes through it.
  - `tenant_provisioning.rs`:
    - `establish_authority` creates the authority with the tenant's mark (`create_profiled`).
    - An existing record whose profile differs is refused `authority_identity_mismatch` and never rewritten.
  - `tenant_provisioning/admin.rs`: `refuse_managed_tenant(service, tenant)`. On a server with tenant deployments configured, it reads the published control state and refuses a marked tenant before any effect. With no control state published, behaviour is unchanged.
  - `tenants.rs`: the `DELETE /v1/admin/tenants/{id}` handler calls `refuse_managed_tenant` before it touches the admin directory.
- **The twin, for CR-S4-1's K2 (decision 26, Q1).**
  - Name and shape: `Snapshot.writer_profiles`, serialized as `"writer_profiles": [{"tenant": "<32 hex>", "profile": "disposable-v1"}]` and omitted while empty. Readers use `Snapshot::writer_profile(tenant) -> Option<WriterProfile>`.
  - It is permanent: every published write keeps it (`keep_writer_profiles`), and `parse` refuses a malformed or duplicated mark.
  - Its only writer is `mark_writer_profile`. It has no production caller yet (`cfg_attr(not(test), allow(dead_code))`), because DD-009 creation is not reachable. The managed create must call it in the same `update` closure as its `reserve`, so that the reservation and the mark are one compare-and-swap.
- **Contracts and docs.**
  - `src/openapi.json`: the DELETE route's 409 description adds `lifecycle_managed_tenant`, and its 503 adds `control_state_unavailable` or `control_state_invalid`.
  - `tests/graph_surface_parity.rs`: one `APPROVED_OPENAPI_EDITS` entry (REG-008).
  - `tests/admin_tools.test.cjs`: `lifecycle_managed_tenant` goes into `NOT_FROM_PANEL_ROUTES`, because only `Objects::apply` (the CLI) and the admin DELETE raise it, never a deployment panel route. No `src/dashboard` source changed.
  - `docs/HA-ACA.md`:
    - The manual and automatic failover paragraphs now say which path emits `failover_profile_unavailable` (the classification read failed; the tick holds it even when the switch is off) and which emits `failover_authority_unavailable` (a later read or the transfer write failed after classification).
    - A new control-state paragraph covers `lifecycle_managed_tenant`.
  - `docs/SECURITY.md`: the DELETE bullet now covers the refusal.
- **Red.**
  - The scaffold had the field and an unchecked `mark_writer_profile`: no keep, no refusal, no profile handed to the authority.
  - Result: 1 passed, 5 failed (`d17-l5-red.txt`).
    - `dd009_only_an_uncancelled_unrouted_create_marks_a_writer_profile`: the same mark was appended twice (`left: [mark, mark]`).
    - `dd009_a_writer_profile_mark_is_permanent`: an update dropped the mark (`left: None`).
    - `dd009_a_managed_tenant_takes_only_restrictions_from_control_edits`: a non-restricting edit was accepted (`refused`).
    - `epic_004::dd009_authority_takes_the_tenant_writer_profile`: the authority was created without the profile (`left: None`).
    - `admin::tests::dd009_admin_delete_refuses_a_managed_tenant_before_any_effect`: the deletion went ahead, `(200, None)` against `(409, Some("lifecycle_managed_tenant"))`.
  - The legacy pin `dd009_admin_delete_without_a_published_control_state_is_unchanged` passed.
- **Green.** 6 passed (`d17-l5-green.txt`). After the M1 row was added, the selector below passed 245/245 (`d17-l5-green2.txt`).
- **Mutants.** Selector: `cargo test --locked --features server --lib -j 6 --no-fail-fast -- server::control_state server::tenant_provisioning::tests::epic_004 server::tenant_provisioning::admin::tests server::tenants` (245 tests). Scripts: `mutations-d17-l5.ps1` (the first run) and `mutations-d17-l5b.ps1` (the rerun).
  - In the first run, M11-M13 failed with "IO failure on output stream: no space on device" on the shared Q: drive, so they are not results. The batch was stopped during M14 and rerun from a target directory on C:.
  - M8 did not compile, because its set lost its only use. M8b makes the same change in a form that compiles.

  | Mutant | Change | Result |
  |---|---|---|
  | M1 | `mark_writer_profile` ignores the slot's kind | Survived the first run. It was a test gap, not an equivalent: `retire_route` leaves its tenant unrouted with the Retire slot still held. A new row, "a retire that removed the route", kills it: `dd009_only_an_uncancelled_unrouted_create_marks_a_writer_profile` panics with "a retire that removed the route: marked". |
  | M2 | ignores `cancellation_requested` | killed: `dd009_only_an_uncancelled_unrouted_create_marks_a_writer_profile` |
  | M3 | ignores the route (a routed tenant can be marked) | killed: the same test |
  | M4 | finds the slot by tenant only (any holder can mark) | killed: the same test |
  | M5 | marking again appends a second mark | killed: the same test |
  | M6 | a different profile is accepted (`Ok`) instead of `lifecycle_managed_tenant` | survived: equivalent. `WriterProfile` has one value, so no tenant can be marked with a different one. |
  | M7 | `parse` accepts a non-hex tenant | killed: `dd009_a_writer_profile_mark_is_permanent` |
  | M8b | `parse` accepts two marks for one tenant (`insert(..) \|\| true`) | killed: `dd009_a_writer_profile_mark_is_permanent` |
  | M9 | `parse` skips `valid_writer_profiles` | killed: `dd009_a_writer_profile_mark_is_permanent` |
  | M10 | `update_guarded` does not keep the current marks | killed: `dd009_a_writer_profile_mark_is_permanent` |
  | M11 | `keep_writer_profiles` drops the marks a change adds | killed: `dd009_a_managed_tenant_takes_only_restrictions_from_control_edits`, `dd009_a_writer_profile_mark_is_permanent`, `admin::tests::dd009_admin_delete_refuses_a_managed_tenant_before_any_effect`, `epic_004::dd009_authority_takes_the_tenant_writer_profile` |
  | M12 | `reimport` drops the marks | killed: `dd009_a_writer_profile_mark_is_permanent` |
  | M13 | `apply` skips `keep_managed_tenants` | killed: `dd009_a_managed_tenant_takes_only_restrictions_from_control_edits` |
  | M14 | `keep_managed_tenants` ignores a route change | killed: the same test |
  | M15 | `keep_managed_tenants` ignores a lifecycle change | survived: equivalent. No `apply` edit changes the lifecycle. Revoke, Suspend and Directory never write it (`with_revoked`, `with_suspended`, `with_directory`), and Reimport copies it unchanged (`next.lifecycle = self.lifecycle.clone()` in `reimport`). Only the lifecycle transitions write it, and `apply` calls none of them. The clause stays, like the same clause in `keep_reservations`. |
  | M16 | `keep_managed_tenants` ignores a non-restricting credential or tenant edit | killed: `dd009_a_managed_tenant_takes_only_restrictions_from_control_edits` |
  | M17 | checks managed tenants before reservations, which changes which code wins | killed: the same test |
  | M18 | `refuse_managed` admits a marked tenant | killed: `admin::tests::dd009_admin_delete_refuses_a_managed_tenant_before_any_effect` |
  | M19 | `read_published` treats an absent control state as invalid | killed: `poller_fails_closed_without_a_snapshot_and_after_s_ctl`, `admin::tests::dd009_admin_delete_without_a_published_control_state_is_unchanged` |
  | E1 | `establish_authority` creates the authority without the profile | killed: `epic_004::dd009_authority_takes_the_tenant_writer_profile` |
  | E2 | `establish_authority` does not compare an existing record's profile | killed: the same test |
  | E3 | `establish_authority` ignores the control state's mark | killed: the same test |
  | D1 | the DELETE handler skips `refuse_managed_tenant` | killed: `admin::tests::dd009_admin_delete_refuses_a_managed_tenant_before_any_effect` |
  | D2 | `refuse_managed_tenant` refuses when no control state is published | killed: `admin::tests::dd009_admin_delete_without_a_published_control_state_is_unchanged` |
  | D3 | `refuse_managed_tenant` treats a read error as no control state (fails open) | killed: `admin::tests::dd009_admin_delete_refuses_a_managed_tenant_before_any_effect` |
  | N1 | `tests/admin_tools.test.cjs` without the `lifecycle_managed_tenant` exemption | killed: the DEPLOY_HINTS completeness assertion lists `['lifecycle_managed_tenant']` (`d17-l5-n1.txt`) |
  | O1 | `src/openapi.json` without the DELETE 409/503 edit | killed: `reg008_served_openapi_matches_baseline_except_approved_additions` (6 passed, 1 failed; `d17-l5-o1.txt`) |

- **Contract checks.**
  - `node --test tests/admin_tools.test.cjs` passed.
  - `tests/admin_route_coverage.py`, `tests/api_reference.py` (952 items) and `tests/openapi_contract.py` passed.
  - `cargo test --locked --features server,mcp --test graph_surface_parity` passed 7/7.
  - The site checks on a scratch build passed: `site_links`, `release_docs`, `agent_docs`, `content_budget` and `api_route_inventory`.
- **Validation.** At the merge head `827d4d13` (this commit's parent: L5 `20c37eff`, HA `354a7bb4` and ha-docs `d9632aa0`):
  - `cargo fmt --check` passed.
  - `cargo test --locked --features server --lib -j 6 --no-fail-fast`: 3130 passed, 0 failed, 10 ignored.
  - `cargo test --locked --features server --test server_guard_differential`: 23 passed.
  - `cargo test --locked --features server,mcp --test graph_surface_parity`: 7 passed.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
  - `node --test tests/admin_tools.test.cjs`, `tests/admin_route_coverage.py`, `tests/api_reference.py` (952 items) and `tests/openapi_contract.py` passed.

### CR-S5-L1: the production slot port

- **Approval.** Decision 17 ruling 5 approved the design above, including `Slot.target: Option<TargetBinding>`. The coordinator then approved two changes (HA-COORD 2026-12-02):
  - (a) The production constructor is `Deployments::slots()`, not the design's `ControlSlots::connect(&Source)`.
  - (b) The five step-1 codes get their runbook rows with the decision-23 verbs, the first production caller.
- **Change.**
  - `tenant_provisioning/binding.rs` (new): the target-binding record.
    - `Binding` is schema `vlite.lifecycle-target-binding/1`, with `deny_unknown_fields`: `{schema, tenant, operation_id, request_digest, lifecycle_generation, target, guard_bound}`. It is stored at `{operations prefix}/operations/{operation_id}/binding.json`.
    - `Operations::bind_target(objects, guards, tenant, operation_id, target)` checks, in order, and writes nothing unless every check passes:
      1. The published control state is read (`objects.read()`): absent gives `control_state_missing`, a read failure `control_state_unavailable`.
      2. The tenant's slot must be `Reserved` by `operation_id` (else `lifecycle_not_reserved`) and uncancelled (else `lifecycle_cancellation_requested`).
      3. `target.lifecycle_generation` must equal the slot's generation (else `lifecycle_target_mismatch`).
      4. A recorded binding of the same reservation is returned unchanged, whatever guard version it holds, so a retry after step 1 succeeds. A recorded binding of another target or generation is refused `lifecycle_target_mismatch`.
      5. The guard must be absent (bound as `None`) or released (bound at its version). A held or write-enabled guard is refused `lifecycle_guard_held`, even this operation's own, because binding comes before step 1.
      6. The record is written create-only. On a conflict, the record that won is read back. If it binds the same reservation, it is returned with its own guard version; otherwise the call is refused `lifecycle_target_mismatch`.
    - `Operations::binding(operation_id)` reads the record and returns `Ok(None)` when there is none. Any of these is `operation_state_invalid`: a corrupt record, an unknown field, another schema, an invalid field, a target generation that differs from the record's, an empty guard version, or an operation ID other than its path's.
    - Nothing rewrites or deletes a binding. It stays after the slot is released, as the record of what that reservation bound (decision 17 ruling 5).
    - `bind_target` has no production caller yet (`cfg_attr(not(test), allow(dead_code))`). The decision-23 `transfer` verb will be the first. `Binding` is re-exported for tests only.
    - The write-side `!wanted.valid()` refusal (`operation_request_invalid`) is a defensive gate: it never writes a record that `binding` would refuse. It is unreachable today, because every field comes from a parsed control state (lowercase hex IDs and digest, a positive generation) or has just been checked (the target generation).
  - `failover_lifecycle.rs`:
    - `Slot.target` is now `Option<TargetBinding>`. `check_slot` requires `Some` of exactly the owner's target, so a holder that bound nothing is refused `lifecycle_target_mismatch`. Another operation is still `lifecycle_slot_foreign`.
    - The new `ControlSlots<'a>` implements `LifecycleSlots` over the published control state and the holder's binding. It writes nothing:
      - No control state, no entry for the tenant, or a released slot: `Ok(None)` (no holder).
      - A reserved slot with no binding: the holder, with `target: None` and `guard_bound: None`.
      - A binding whose tenant, request digest and generation equal the slot's: `target: Some(binding.target)`, with `guard_bound` from the record.
      - Any read or parse failure, or a binding that disagrees with its slot: `SlotUnavailable`.
      - `cancellation_requested` is the slot's own.
  - `tenant_provisioning/admin.rs`: `Deployments::slots() -> ControlSlots<'_>` borrows the deployment surface's own `Objects` and `Operations`. The port therefore reads exactly the control state and operation records that the surface reserves slots in and binds targets to, with no second name format, and tests can build it on the memory store. `Source::coordination` is Azure-only, so a `connect` constructor could not be tested offline.
  - Module visibility: `failover::operations::phase_two` and `phase_two::lifecycle` are now `pub(in crate::server)`, so that `admin.rs` can name `ControlSlots`.
- **Codes.** No new code. The step-1 codes and `bind_target`'s codes become operator-reachable only with the decision-23 verbs, and their runbook rows come with them.
- **Tests** (`failover_lifecycle_tests.rs`). The tests publish a real control state (`Snapshot::reserve`), then move the tenant's slot to the fixture target's lifecycle generation, 7, by editing the stored JSON. `Snapshot.lifecycle` is private to `control_state`, and `parse` accepts any positive generation.
  - `dd009_lifecycle_owner_must_be_exact_before_any_effect` gets a new fake-slot row: "no target bound" gives `lifecycle_target_mismatch` and writes nothing.
  - `dd009_control_slots_report_the_holder_and_the_target_it_bound`:
    - No control state, another tenant's slot and a released slot report no holder.
    - An unbound holder is reported with no target; a bound one with its exact target and guard version.
    - A requested cancellation is reported, and the target is kept.
    - The binding stays after its slot is released.
    - The next holder is reported unbound, and the former holder's step 1 is `lifecycle_slot_foreign`.
  - `dd009_control_slots_refuse_every_doubt_as_unavailable`: 12 rows, each `SlotUnavailable` with step 1 refused `lifecycle_slot_unavailable` and nothing written:
    - unreadable control state; unreadable binding;
    - corrupt control state; corrupt binding;
    - a binding with an unknown field, another schema, another operation, another tenant, another request, another generation, a target of another generation, or an empty guard version.
  - `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, end to end over `Deployments::slots()`:
    - An unbound holder's step 1 is refused and writes nothing.
    - Once bound, step 1 holds the guard. A retry of the binding returns the recorded one, and a binding of another target is refused and writes nothing.
    - Steps 2-6 run to T.
    - A cancellation requested after T refuses the suffix, the receipt still settles, and T runs once.
  - `dd009_only_an_uncancelled_holder_binds_a_target_before_any_guard`: 12 rows, each with its code and nothing written:
    - no control state; no slot; another holder; a released slot; cancellation requested; another lifecycle generation;
    - a guard that another operation holds or write-enabled, and a guard this operation holds;
    - unreadable control state, binding record or guard.
  - `dd009_a_binding_records_its_guard_version_and_the_first_writer_wins`:
    - A guard another operation released is bound at its version: a retry returns it, the port reports it, and step 1 holds over exactly it.
    - A racing binder that lands first (store hook before this call's create) decides. This call returns the racer's record of the same reservation, with the racer's guard version, and refuses one of another target, which stays.
- **Red.**
  - Scaffold A: `Slot.target` is an `Option` but `check_slot` lets `None` pass; `ControlSlots::slot` returns `Ok(None)` (no production holder, as before); `bind_target` refuses `lifecycle_not_reserved` and `binding` returns `Ok(None)` (no binding can exist). Result: 206 passed, 6 failed (`d17-l1-red.txt`):
    - `dd009_lifecycle_owner_must_be_exact_before_any_effect`: "no target bound: got None, want lifecycle_target_mismatch" and "no target bound: step 1 wrote".
    - `dd009_control_slots_report_the_holder_and_the_target_it_bound`: the port read `Ok(None)` for a reserved slot.
    - `dd009_control_slots_refuse_every_doubt_as_unavailable`: the setup could not bind (`lifecycle_not_reserved`).
    - `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`: an unbound holder's step 1 got `lifecycle_slot_not_held` (the port saw no holder), not `lifecycle_target_mismatch`.
    - `dd009_only_an_uncancelled_holder_binds_a_target_before_any_guard`: 9 of 12 rows got `lifecycle_not_reserved`. The three rows that expect it are pins.
    - `dd009_a_binding_records_its_guard_version_and_the_first_writer_wins`: the first binding was refused `lifecycle_not_reserved`.
  - Scaffold B: the real `binding.rs` with scaffold A's port, which shows the port tests fail on the port itself. Result: 207 passed, 5 failed (`d17-l1-red-port.txt`). The binding test now passes. The other five fail:
    - the owner test, the report test and the end-to-end test fail as with scaffold A;
    - in the refusal test, all 12 rows got "step 1 got `lifecycle_slot_not_held`, the port read `Ok(None)`";
    - the guard-version test found no holder in the port.
- **Green.** 212 passed, 0 failed (`d17-l1-green.txt`).
- **Mutants** (`mutations-d17-l1.ps1`, the default selector, 212 tests). 21 of 22 were killed; LBE survived and is equivalent. Each mutant restored its file to the pre-batch hash (`failover_lifecycle.rs` `79B2F2E7…`, `binding.rs` `EEB67D3B…`).

  | Mutant | Change | Result |
  |---|---|---|
  | LM1 | the port accepts a binding of another tenant (drops `binding.tenant == tenant`) | killed: `dd009_control_slots_refuse_every_doubt_as_unavailable` |
  | LM2 | the port accepts a binding of another request (drops the request-digest equality) | killed: the same test |
  | LM3 | the port accepts a binding of another generation (drops the generation equality) | killed: the same test |
  | LM4 | a control-state read error reads as no holder (`unwrap_or(None)`) | killed: the same test |
  | LM5 | a binding read error reads as an unbound holder (`unwrap_or(None)`) | killed: the same test |
  | LM6 | the port reports every holder uncancelled | killed: `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, `dd009_control_slots_report_the_holder_and_the_target_it_bound` |
  | LM7 | a binding that disagrees with its slot reads as an unbound holder (`(None, None)`) | killed: `dd009_control_slots_refuse_every_doubt_as_unavailable` |
  | LM8 | the port drops the recorded guard version | killed: `dd009_a_binding_records_its_guard_version_and_the_first_writer_wins` |
  | LM9 | an unbound holder is `SlotUnavailable` instead of reported | killed: `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, `dd009_control_slots_report_the_holder_and_the_target_it_bound` |
  | LC1 | `check_slot` lets a holder that bound nothing pass (`is_some_and`) | killed: `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, `dd009_lifecycle_owner_must_be_exact_before_any_effect` |
  | LB1 | `bind_target` lets another holder bind | killed: `dd009_only_an_uncancelled_holder_binds_a_target_before_any_guard` |
  | LB2 | `bind_target` ignores a requested cancellation | killed: the same test |
  | LB3 | `bind_target` accepts a target of another lifecycle generation | killed: the same test |
  | LB4 | `binding` accepts a record whose target generation differs from its own | killed: `dd009_control_slots_refuse_every_doubt_as_unavailable` |
  | LB5 | `bind_target` binds over a held or write-enabled guard | killed: `dd009_only_an_uncancelled_holder_binds_a_target_before_any_guard` |
  | LB6 | `recorded_or_mismatch` compares the whole record, guard version included | killed: `dd009_a_binding_records_its_guard_version_and_the_first_writer_wins` (the racer's record carries its own guard version) |
  | LB7 | `bind_target` returns its own record after losing the create race | killed: the same test |
  | LB8 | `bind_target` skips the recorded-binding read, so a retry after step 1 meets its own held guard | killed: `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, `dd009_only_an_uncancelled_holder_binds_a_target_before_any_guard` |
  | LB9 | `binding` accepts a record of another operation | killed: `dd009_control_slots_refuse_every_doubt_as_unavailable` |
  | LB10 | `binding` accepts an empty guard version | killed: the same test |
  | LB11 | `binding` accepts another schema | killed: the same test |
  | LBE | `bind_target` drops the write-side `!wanted.valid()` gate | survived: equivalent. `objects.read()` parses the control state and refuses any lifecycle entry that fails `valid_lifecycle` (`control_state.rs:791`). The slot is found by `tenant`, so `wanted.tenant` is the entry's 32-hex tenant (`:1089`) and its generation is positive (`:1090`). `operation_id` equals the holder, which is 32 hex (`:1110`), and the request digest is 64 hex (`:1111`). Both checks are lowercase-only (`hex_id`, `is_hex`). The target's generation was compared just before the gate, and `wanted` has no guard version yet. So no input reaches the gate. It stays as the write-side mirror of `binding`'s read-side check. |

- **Validation.** At this commit (its parent is `dcfc57b1`):
  - `cargo fmt --check` passed.
  - `cargo test --locked --features server --lib -j 6 --no-fail-fast`: 3135 passed, 0 failed, 10 ignored (`d17-l1-fulllib.txt`).
  - `cargo test --locked --features server --test server_guard_differential`: 23 passed.
  - `cargo test --locked --features server,mcp --test graph_surface_parity`: 7 passed.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean (`d17-l1-clippy.txt`).
  - `node --test tests/admin_tools.test.cjs`, `tests/admin_route_coverage.py`, `tests/api_reference.py` (952 items) and `tests/openapi_contract.py` passed. L1 adds no route, code or public item.

## Decision 23 design note: a production managed transfer and the seeded-install bootstrap

- **Status.** This is the design for coordinator decision 23, written under the user's delegation ("Don't stop untill HA is delivered, take your best judement in my absens for any approval."). The coordinator approved it (HA-COORD 2026-12-02, rulings (a)-(f)); the design PRD records the decision ("Decision 23", `mahpate-ha-docs` `2519cc54`). The note below stays as written at `32b5a959`. Implementation lands in later slices of this file, each with its own red-first evidence; no gate changes. Line numbers are at `a76efb14` unless a citation says otherwise.
- **Conditions the ruling added.**
  - Landing condition (b): the managed step-4 path never reaches HA in a batch without CR-S5-S2a (`writer_profile_mismatch`, both directions). This slice's suite includes a test that a legacy writer refuses a marked record. While S2a is not on HA, that code stays on this branch.
  - The 23(a) addendum: for the transfer-kind slice, `tests/admin_tools.test.cjs` gets an explicit, named exemption, `CLI_ONLY_KINDS = {"transfer"}`, citing decision 23(a), with no `src/dashboard` edit and no recapture. The parity check still fails for any other unlisted kind, and fails if "transfer" is in both `DEPLOY_KINDS` and `CLI_ONLY_KINDS`. Before HA delivery, a separate final UI task (scheduled by the coordinator, not this slice) adds a plain label, removes the exemption and does a real tour recapture. No new rendered phase. Decision 28 (HA-COORD 2026-12-02, recorded in docs `02d7f14f`) amended "no new `TerminalOutcome`": `TerminalOutcome::Transferred { transfer_receipt }` is the one new outcome, for the headless transfer only, and it renders as the existing phase `succeeded`.
  - 23(e): slice E's red-first tests cover two concurrent resumers, a paused old attempt's late effect refused at the resource, an unresolved Reconciling refused, and T never re-run.
- **Inputs.**
  - The coordinator's request (HA-COORD 2026-12-02).
  - The frozen identity and ordering contract (design PRD).
  - `dd009-s2-interface.md`, sections 3, 9 and 11.
  - The S8 readiness report `69ad042a` (gaps G4 and G5).
  - The S8 protocol `94d8a25a:reports/dc400879937541a8a88bfce144083391/196991b7946a4608a816ec21d926151a.md`, section 5.
  - The S6 wiring plan, pool report `1a63162b:reports/f9e4b526cde645e2bc1541ba6f257b32/f84b598b645a4328a5b7bb2c24d426d6.md`, preserved as `dd009-s6-wiring.md` on `mahpate-ha-docs` (`eaebb98e`). It provides section 5.1 (the integrated call order) and section 6 (slice E). Decision 24(m) assigns slice E to this slice, after decision 23 and L1.
- **Constraints kept.** These come from section 5.1 and decisions 24(k)-(m).
  - The entry point ends at T with a sealed receipt.
  - The suffix (slice E) later binds the S2c, S3, S4 and S6 receipts.
  - While the suffix is pending, the slot stays held.
  - The operation is sealed, then released, by exact generation.
  - There is no new transfer shortcut, and production `NoManagedTargets` stays test-only.
  - The production suffix stays blocked until a trusted reader-closure producer exists (CR-S4-1).
  - Safety beats availability.

### 23.1 Findings

- **F1. No production verb reaches T on a managed target.**
  - `failover report|execute` and the supervisor refuse a managed target before any effect, through `admit_shortcut` (`failover.rs:301`, code `failover_managed_target` at `:455`). That is G1, by design.
  - The managed path has only a test constructor: `own` (`failover_lifecycle.rs:134`), then `Managed` and the phase-two driver (`:164`).
  - The S7 control host's real `prepare_transfer` dispatch (`writer_authority/barrier/control.rs:468-511`) compiles only under `any(test, feature = "ha-fault-barriers")` (`barrier.rs:15-16`). Decision 20(b) keeps that build out of live images.
- **F2. A production constructor alone would still refuse at step 4.**
  - `check_safety` (`failover_phase_two.rs:686`) requires three proofs: `no_new_mutations`, that the platform cannot reactivate the old writer (`:696`); `stopped` (`:705`); and `prior_operations`, every earlier admission terminal (`:714`).
  - `stopped` is a `WriterFenceProof`, an ARM inventory of the old writer's revisions. Only a test can build one (`failover_proof.rs:308-309`). Its port says "intentionally no production implementation, credentials, or network client" (`:61-62`). Even a real one is "necessary, never proof against reactivation" (`:81`).
  - None of the three proofs has a production source. A transfer while the old writer runs (decision 20(b); S8-06 and S8-08) can never show a stopped inventory, by construction.
  - So decision 23 must also say what step 4 requires of a managed target (23.2).
- **F3. The legacy stop evidence is an operator assertion.** The legacy `transfer` accepts `--old-replicas 0` as its stop evidence (`failover.rs:579`). The request rules that out for the managed path, and this design keeps it out.
- **F4. Decisions 20(a) and 20(h) cannot both hold.**
  - 20(h) writes the `disposable-v1` marker at `authority init` (CR-S5-S2b).
  - A legacy writer then refuses the record (CR-S5-S2a, `writer_profile_mismatch`). A binary that predates the marker refuses it as an unknown field, which the CR-S5-1 commit 1 test pins.
  - A disposable writer refuses a record with no base (`writer_image_base_missing`, `dd009-s2-interface.md:31`).
  - So nothing can publish the E=1 base of a marked record, and 20(a)'s "a legacy writer publishes the E=1 HA base" cannot happen.
- **F5. Production provisioning cannot create the S8 tenant.**
  - `preflight` needs `Qualification`, `QuotaProof` and `BudgetApproval`. Only tests construct them (`tenant_provisioning/aca.rs:1555-1584`), and production runs with none and refuses (`tenant_provisioning/worker.rs:65-74`).
  - The seed engine has no production caller (`seed.rs:24-25`).
  - So S8-03 cannot use `tenant-deployment create`. S8 is itself the evidence those gates wait for.
- **F6. In production, only the invocation that claimed an operation can finish it.**
  - Every `work` invocation mints a fresh attempt (`worker.rs:140-160`, called at `admin.rs:1643`).
  - `Operations::claim` (`tenant_provisioning.rs:1140`) lets the same attempt resume. Any other attempt needs `ActuatorStopped`, whose only production constructor always refuses `actuator_fence_unproven` (`:428-432`). Decision 13 kept that.
  - So a lifecycle operation cannot wait for a human between two `work` invocations. A crash after the claim leaves its slot held, failing closed.
  - No production operation has ever claimed, because `preflight` refuses before the claim. This also binds slice E (23.5).

### 23.2 (a) The production entry point: a `transfer` lifecycle operation

- **Recommendation.** Add a new lifecycle kind, `OperationKind::Transfer` (`"transfer"`), to the existing `tenant-deployment` CLI. It reuses the operation journal, the global slot, `status` and `cancel` that exist today, plus L1 and the coordinator for steps 1-6 (`failover_lifecycle.rs`).
- **Who invokes it, and how it authenticates.** An operator, or a run-owned job such as the S8 driver. It uses the existing flags `--target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>]` (or a managed identity), plus the writer's authority flags `--authority-target-file <json> [--authority-shared-key-file <path>]`. Those must name the bound store and prefix.
  - There is no new authentication mechanism, and no HTTPS accept route in this slice (23.4).
  - The caller needs write access to the control-state object (the slot), the operations objects (the journals and the binding record) and the tenant's authority prefix (the barrier and the T compare-and-swap). It needs no ARM, archive or data rights.
- **Verbs.**

  | Step | Verb | Effect |
  |---|---|---|
  | 0 | `tenant-deployment transfer-report --tenant <id>` | Read-only. One `AuthorityStore::read`, then `failover::report_from(&observed, None, None)`, the same report phase two builds (`failover_phase_two.rs:781`; it refuses caller diagnostics, `:768`). The report gives the archived position, E, the revision, the phase and the writer prefix, and its loss is always `Unknown` (`failover.rs:523-535`). It has no profile field (`:345-361`), so the verb prints the same observation's writer profile beside the report, outside it and its digest. Prints `report_id` and writes nothing. |
  | 1 | `tenant-deployment transfer --tenant <id> --request-file <file>` | Accepts the operation. The request is `{tenant, target: TargetBinding, acknowledgement: {report_id, expected_epoch, expected_revision}}`; its digest is the slot's `request_digest`. Reserves the slot through the control-state compare-and-swap, `reserve(.., Transfer, ..)`, then writes L1's create-only binding record (`bind_target`). The authority is not touched. |
  | 2 | `tenant-deployment work --operation <id>` | One invocation runs steps 1-6 to T. First `own`: the slot check, `Operations::claim` and `Guards::hold_bound`. Then, in phase two: reserve, the barrier, the managed safety check (below), the report from one observation (G5), the acknowledgement taken from the request, prepare, dispatch (`Reconciling` is journaled before the CAS), the CAS, and the reconcile seal `TransferPrepared`. `transferred(id)` (`failover_lifecycle.rs:323`) returns the `TransferReceipt`. The invocation then hands the target to its successor and waits (below). |
  | - | `tenant-deployment status --operation <id>` | Shows the report, the acknowledgement, the receipt and the reason the operation is Pending. |
  | - | `tenant-deployment cancel --operation <id> --request-file <file>` | Uses the existing path (`admin.rs:916-928`): it requests cancellation, then seals and releases (`Operations::release`, `tenant_provisioning.rs:1500-1523`). For a transfer, the seal reads phase two's `history` (G4) first. Only `NotDispatched`, or a phase-two journal already `Cancelled`, may seal `Cancelled`. A dispatched or landed T never seals `Cancelled` and never releases through cancel (decision 13: nothing goes back past T). |

- **Binding.**
  - **Target.** The request's exact `TargetBinding`. `bind_target` checks it against the slot (operation, request digest and generation) and against the observation (installation, scope, lineage, store and prefix). Every acting step checks it again through `check_slot` (`lifecycle_target_mismatch`).
  - **Observation.** Phase two's single `Observed`, read after the operation's own barrier (G5).
  - **Acknowledgement.** Its `report_id` must equal the digest phase two computes from that observation. A barrier changes only the ETag, so it does not invalidate the acknowledgement. The controller fills in the acknowledgement's generation fields (`failover.rs:858-866`) from its own journal: they are bindings, not knowledge the operator supplies.
- **Stale reports.** If the head moved between `transfer-report` and `work`, phase two refuses the acknowledgement before any dispatch. Because nothing was dispatched, `cancel` finishes; the operator then reruns `transfer-report` and accepts a new operation. There is no second acknowledgement round within one operation (F6).
- **The managed step-4 evidence (decision item 23(b)).**
  - **What it requires.** For a target the production classifier reads as `Managed` from that same single observation, step 4 requires all of the following, and not `stopped`, `no_new_mutations` or `prior_operations`.
    1. Lifecycle ownership, read again at every acting step: the slot, the full journal fence and the guard, through `check_owner_transfer`. This exists already.
    2. The phase-two reservation claim, read again (G3), and the barrier taken after it (step 3).
    3. The `disposable-v1` marker in the very record the report describes and the transfer CAS is conditioned on. This evidence is typed, has no `Deserialize`, and is minted only from an `Observed`, never from the request.
    4. The report's archived position is that observation's head, or its base when there is no head (property P, outcome 3).
  - **Why the marker is enough.** It makes P apply:
    - every process that can claim or publish under the record runs the DD-009 protocol (CR-S5-S2a, the unknown-field refusal and the S3 latch);
    - after T, the old writer is fenced by E+1, whether it is running, paused or crashed (S1 tests (a)-(d));
    - the successor derives only from the frozen base (S2 section 9).
  - **Why each dropped proof is not needed for a managed target.**

    | Proof | The hazard it guards on a legacy shared-file target | Why P covers that hazard on a managed target |
    |---|---|---|
    | `stopped` | Two writers on one database file. | Each attempt has a private image (S2 section 4). A running old writer cannot change the successor's image (P outcome 2), and its next head CAS or commit check refuses it (P outcome 1). |
    | `no_new_mutations` | The platform reactivates the old revision on the shared file. | A reactivated revision starts a fresh attempt. It restores the frozen base and contends for the E+1 claim through its compare-and-swap, so at most one attempt claims; the rest refuse. It never reopens an old image. |
    | `prior_operations` | A delayed ARM effect later starts an old-configuration writer. | The same as reactivation: any later start binds to the E it then observes. |

  - **Residuals the decision accepts.** All are disclosed, none hidden.
    - r1: acknowledged writes not yet archived when T lands are lost, up to the old writer's S3 budget (`archive_admission.rs:20-27`). The report states this suffix as Unknown, as S8-12 requires.
    - r2: the old writer may acknowledge a write whose final authority check passed before T (S8-08).
    - r3: the old writer serves stale reads until its recheck observes E+1.
    - r4: principals with raw or retained credentials remain outside P (decision 2a).
  - **Prerequisite.** CR-S5-S2a must be in the binary first. Today's legacy writer parses the marker (CR-S5-1 commit 1) but does not refuse it yet, so until S2a lands a current legacy writer could claim a marked record.
  - **Legacy targets are unchanged.** `transfer` refuses them before any effect with a new code, `transfer_target_not_managed`. Legacy `failover execute` keeps `--old-replicas 0` and its own gates.
  - **Unchanged gates.** Takeover still refuses `actuator_fence_unproven`. GATE-005 still covers automatic failover. T14's rule ("a nonce, fence, stop status or elapsed time is never a proof") still holds.
  - **This is a gate-semantics change.** It narrows the frozen contract's sentence "Step 4 still refuses in production (`actuator_fence_unproven` and the phase-two proofs)" to legacy targets. That decision belongs to the coordinator and the owner; this slice does not make it.
- **The operation ends at T, hands the target over, then waits.**
  - **The guard handoff.** Writer startup refuses a claim while the guard is `Held` (`check_write_enable`, `guard.rs:162-168`, called just before the claim at `writer_authority.rs:424-429`). Without a handoff, no successor could ever claim.
    - So after `transferred` returns the receipt, the same invocation runs `Managed::check` once more, then moves the guard from `Held` to `WriteEnabled` (`Guards::enable_writes`, `guard.rs:271-277`).
    - `WriteEnabled` keeps custody. The guard only moves forward and can never return to `Held` (`lifecycle_guard_backwards`). Only its holder can advance or release it (`move_to`, `guard.rs:375-414`). `check_transfer` still refuses every other transfer (`:153-160`).
    - It admits only claims. At E+1 every claimant must restore the frozen base and win the one claim compare-and-swap, so at most one attempt succeeds.
    - It must be part of this entry point, not the suffix, because 24(k) blocks the suffix and the successor must be able to claim before then.
  - **A post-transfer owner check.** `check_owner_transfer` refuses `WriteEnabled` (`lifecycle_transfer_write_enabled`, `guard.rs:207-214`), and `transferred` and `after_transfer` call it through `Managed::check` (`failover_lifecycle.rs:188-202,326,352`).
    - So the steps after T use a new read-only grant in `guard.rs`. It admits the guard only when `Held` or `WriteEnabled` by exactly this operation, under its target, at its current fence, with the same double read of the guard version.
    - Every step up to and including T keeps `check_owner_transfer`, so T can never run once writes are enabled.
  - **Then the invocation exits.** It records the receipt digest in its operation journal (a fenced step) and exits. The slot, the guard's custody and the reservation stay held (section 5.1, step 8).
  - **The successor.** It restores the frozen base and claims at E+1 on its own (S2c).
  - **A crash between T and `enable_writes`** leaves the guard `Held`, so the successor cannot claim. That fails closed (F6).
  - **The suffix is slice E:** steps 7-10, then seal and release by exact generation (section 5.1, step 10). Under 24(k) it stays blocked until CR-S4-1. Until then, production holds the slot after T, which is safe, and the route stays at E (G9 floor).
  - **A retry never runs T again:** `transferred` reads the sealed receipt.
- **Alternatives considered.**
  - A2, `failover managed report|execute`. Rejected: it duplicates the slot, journal and status machinery outside the lifecycle surface.
  - A3, an HTTPS accept route now. Deferred: it needs OpenAPI, REG-008, an `api.html` row and dashboard hints, and S8 drives a CLI.
  - A4, an automatic supervisor. Out of scope: GATE-005, and 24(l).

### 23.3 (b) The seeded-install bootstrap for a `disposable-v1` authority

- **B1 (recommended): a one-shot `seed-publish`, then a bootstrap `transfer`.** This is the owner's leaning (`dd009-s2-interface.md:136`), split the way the request names.
  1. `authority seed-publish` is a new verb. Its logic lives in a facade I own (`tenant_provisioning/seed/bootstrap.rs`); S2 adds only the flag parsing.
     - **Inputs.** The writer's existing authority and archive target flags, the installation and scope, a staging directory, a 32-hex seed ID (the `operation_id` of `seed::seed`) and the seed configuration (dimensions; an encrypted seed is refused `seed_configuration_unsupported` before any write, ruling R2).
     - **Ruling R1 (HA-COORD 2026-12-02): there is no writer-ID input.** `AuthorityStore::claim` is unchanged and generates the writer ID, and the receipt records the `writer_id` that claim generated. The lineage is an output too (step 2).
     - **Behaviour.** It is idempotent and create-only, and runs in this order:
       1. **The seed comes first.** It runs the offline seed, or verifies an existing one (`seed::seed`, which verifies when an artifact exists, `seed.rs:326-327`), with the create-only receipt `vlite.tenant-seed-receipt/1`. The seed's lineage is random (`format::new_lineage`, `lib.rs:1456`), so the authority record must be created from it, not before it.
       2. **The record.** It creates the record with the seed's lineage and the `disposable-v1` marker (`create_profiled`, create-only). An existing record must match the installation, scope, lineage and marker, or it is refused `authority_identity_mismatch`. A matching record that is `Serving` with a head and no base goes straight to the receipt recovery (the last row of the crash table). Otherwise it must be `Recovering` with no writer, no base and no head, at any E. A base is refused `seed_publish_base_present` first, even under a writer, because a writer claimed over a recovery base is a transfer's successor (the seed review's B1, `2e81f7e5`). Then a writer is refused `seed_publish_claimed` (a claimed, headless, base-free publication), a head `seed_publish_base_present`, and any other phase `seed_publish_receipt_mismatch` (`seed/bootstrap.rs:108-125`). Before B1, a writer was refused `seed_publish_claimed` whatever its base.
          - This mirrors the existing create's `establish_authority` (`tenant_provisioning.rs:1965-2022`). That function creates the record from the seed's lineage (`:2004`), refuses `authority_identity_mismatch`, and enables writes on its guard before the writer claims (`:2020`).
          - So a later DD-009 `create` can run this facade under its own guard, enabling writes first just as the existing create does.
       3. **The claim.** It checks `Guards::check_write_enable` exactly as writer startup does, then makes one `AuthorityStore::claim` (`authority.rs:329`). An unknown outcome counts only on an exact-bytes readback, and an unconfirmed one is refused `seed_publish_claimed`. Only `Lost` maps to `seed_publish_claimed`; every other authority error propagates (R1).
       4. **The first head.** It publishes the verified bytes as the first HA baseline through the writer's own path, `Sets::publish_ha` (`cloud_backup.rs:1312`; its production caller is `backup_policy.rs:1932-1942`). That moves the record from `Recovering` to `Serving` (`cloud_backup.rs:3065`).
       5. **The receipt.** It writes a create-only receipt `{seed receipt digest, writer_id, epoch, head tuple}`, whose `writer_id` is the one its claim generated (R1), and exits. It never binds a listener and never serves. The receipt has no claim revision: `advance_head` replaces the revision (`authority.rs:400`) and the HA manifest does not keep it (`cloud_backup.rs:651-656`), so a receipt written after a crash could not carry it.
  2. `transfer-report`, `transfer` and `work` then move E to E+1 with the seed set as the base. This is an ordinary transfer on an unrouted tenant, admitted by the same managed step-4 evidence (23.2). It needs no bootstrap-specific admission.
  3. After the guard handoff, the disposable writer restores the seed base at E+1 and claims it (S2c). A true fresh install, with no seed, still refuses `writer_image_base_missing` (decision 16c).
- **Implemented** (the seed-publish integration, below). The facade is pool commit `9d105054` (`seed/bootstrap.rs`), merged at `481948b2`. Item 2 is pinned end to end by `dd009_a_published_seed_is_the_base_of_its_first_transfer`, and the crash after the claim by `dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`. Item 3, the disposable writer's restore and claim, is S2c's.
- **The loss report stays `Unknown`.** `report_from(.., None, None)` never states zero loss (`failover.rs:523-535`), and changing the bootstrap report alone would change its digest, so the acknowledgement would no longer match. In fact nothing can have been acknowledged at that E. The only possible claimant of a marked record without a base is the non-serving seed-publisher:
  - a disposable writer refuses a record without a base before it claims (`dd009-s2-interface.md:31`);
  - a legacy writer refuses the marker (CR-S5-S2a);
  - an older binary refuses the unknown field.

  `status` may say so, but the acknowledgement never relies on it.
- **Crash recovery, by the point of interruption.**

  | Interrupted | State left | Recovery |
  |---|---|---|
  | During the seed | A partial database, or a database without its receipt. A rerun refuses `seed_artifact_unverified` and keeps both (`seed.rs:326-327,337`). | Seed again under a fresh staging directory or seed ID, which gives a new lineage. Nothing else exists yet, because the record is created from the seed. |
  | After the seed, around the record's creation | A verified seed, and the record either absent or created. | Run again: the seed verifies, and the record is created, or verified if it exists. |
  | After the record, before the claim | An unclaimed record. | Run again. |
  | After the claim, before the head | A record with a writer but no head and no base. A rerun refuses `seed_publish_claimed`, because only T clears a claim. | A headless transfer (below), then seed-publish again at E+1. |
  | After the head, before the receipt | The seed head, published: the record is `Serving` with a writer and a head, and no base. | Run again. The rerun reads the head set's HA manifest. It checks that the manifest's identity names the record's writer and E and the seed's scope and lineage, and that its database summary has the seed's format and dimensions and no records (`cloud_backup.rs:572-581,651-656`). It then writes the missing receipt from the record, and makes no claim. It also checks that the record has not changed since the facade observed it and, since the seed review's B2 (`2e81f7e5`), that the manifest's one database object is the verified seed's (`seed.database_digest`) and the head has no index; for an unindexed head the archive binds the head's chain digest and sequence to that object and its commit count (`seed/bootstrap.rs:257-276`). Before B2 this row compared no bytes, reasoning that the seed's random lineage binds it, so another empty baseline under the same lineage could be accepted. |

- **The headless transfer completes at T.**
  - **When it applies.** A `transfer` whose single observation has a writer, no head and no base, on a tenant that was never activated (no route and no receipt). The marker is required, as for every managed transfer.
  - **Why it is valid.** T moves E to E+1 with no base, and `Record::validate` accepts that: a claimed record without a head is `Recovering` (`authority.rs:120-121`), and `prepare_transfer` keeps `base = None` (`:457`).
  - **Why it can complete at once.** There is no image to restore, no route, no reader and no acknowledged write, because the only possible claimant was the non-serving seed-publisher. So the operation seals, reads the seal back and then releases the guard and the slot by exact generation, all in the same invocation (section 5.1, step 10's order).
  - **Why S6 has nothing to classify (decision 24(f)).** No attempt root can exist for the tenant.
    - A disposable writer refuses a record without a base when it observes it, before it allocates (`dd009-s2-interface.md:31`; the startup order of decision 24(e)).
    - A disposable writer also refuses an already-claimed record before allocating (decision 24(f), R02).
    - The seed-publisher works in its own staging directory, not in an attempt root.
  - **Why this matters.** A headless operation that held the slot after T would deadlock the bootstrap. The next seed-publish needs the guard released, and the bootstrap transfer that follows needs the slot.
  - **A crash before the release** leaves the slot and the guard held, and seed-publish refuses on the held guard. That fails closed (F6) until the 23(e) resume exists.
  - **Its place in slice E.** It is the first use of slice E's seal-then-release. It needs no S2c, S3, S4 or S6 receipt, so 24(k) does not block it.
- **B2: init with a base (rejected).** `authority init --seed ...` would upload a seed set first and then create the first record with that set as `base`.
  - `Record::validate` refuses any base on an E=1 record (`authority.rs:113-116`). So the record would have to be created at E=2 or later, claiming a T that never happened.
  - It needs a new authority create path that writes a base, and a set publication with no claim, which is a new `cloud_backup` mode. Both are outside the transitions S1 tested, and the base would come from neither a claim nor a T.
  - The first lifecycle would have no T receipt. Slice E and S6 would then need a first-install special case (an "init receipt" instead of a `TransferReceipt`).
  - The upload and the create are not atomic, so a failure leaves an orphan set. Collection on disposable targets is refused (S6 slice B), so that set would stay.
- **Also rejected.**
  - B0: a legacy writer publishes first and the marker is added afterwards. That breaks create-only profiles and the no-migration rule.
  - B3: seed-publish performs the T itself. That is a new transfer shortcut.
- **The fix for 20(a) and 20(h).** No legacy writer ever runs on a marked record.
  - **Amend 20(a) to:** "The seed-publish verb (a one-shot, non-serving claimant bound to the seed receipt) creates the record with the seed's lineage and publishes the E=1 HA base. A bootstrap `transfer` moves it to E=2, and a disposable-v1 writer restores and claims."
  - **Amend 20(h) to:** "The writer profile comes from the authority-record marker (CR-S5-1), written once at creation by `create_profiled`. `authority seed-publish` writes it for a seeded install. `authority init --writer-profile disposable-v1` writes it otherwise, and that install then refuses `writer_image_base_missing`, the fresh-install boundary."
- **The target binding of a never-activated tenant.** `TargetBinding.route_receipt_digest` is a required string (`failover.rs:670-681`), and a tenant that was never activated has no activation receipt.
  - For a bootstrap or a headless transfer, the field carries the SHA-256 of `"vlite.not-activated/1\n"` followed by the seed receipt's digest. The seed receipt exists in every state after the seed.
  - *Clarified by the coordinator's ruling (2026-12-05):* its byte form is the lowercase hex SHA-256 over the ASCII bytes `vlite.not-activated/1`, one LF (0x0A), then decision 23(d)'s seed receipt digest as its 64-character lowercase hex text: SHA-256 over `seed-receipt.json`'s exact bytes, LF included, which `no_readers_authorization.rs` :767-772 requires the /2 publish receipt to carry as its `seed_receipt_digest`. (`seed-receipt.json`, the engine's `vlite.tenant-seed-receipt/1` receipt, has no such member itself: batch 78, after run B `2ab6c08d5013`.)
    - At transfer, the product checks the field's form (64 lowercase hex) and binds it through the phase-two ID and the reservation's binding. It does not recompute it before moving the epoch.
    - For a staged suffix with no predecessor in the original reservation, the WP-B1 reader recomputes the digest from the verified seed receipt before claim, even if the successor route is already published. A mismatch refuses `qualification_missing`; it does not undo the transfer (R-AUDIT-F5).
  - That domain-separated digest can never equal an activation receipt digest, and the journal shape is unchanged.

### 23.4 (c) Owner split, tests, mutants and surfaces

- **Split.**
  - **This slice (S5 child), after decision 23.**
    - L1: `ControlSlots` and the binding record.
    - `OperationKind::Transfer` (`control_state.rs:133`). `reserve`'s routing rule (`:1227`) admits it whether or not the tenant is routed.
    - The production phase-two adapter over `AuthorityStore` (authority read, barrier, CAS, managed safety) and its constructor.
    - The guard handoff: the post-transfer owner grant in `guard.rs`, and `enable_writes` after the receipt in `failover_lifecycle.rs`.
    - `transfer-report`, `transfer` and the `work` dispatch in `tenant_provisioning`, including the transfer seal reading `history` and the headless completion.
    - The seed-publish facade (`tenant_provisioning/seed/bootstrap.rs`) and its receipts.
    - The runbook (`docs/HA-ACA.md`) and this file.
  - **S2 session (snippets from me).**
    - `authority_command` in `writer_authority.rs` gains `seed-publish`: flag parsing plus a call to the facade.
    - `AUTHORITY_USAGE` (`writer_authority.rs:20`), the `vlite-server.rs` usage line and `tests/server_cli.rs`.
    - CR-S5-S2a and S2b stay with S2.
    - S2c needs nothing new: the seed set is an ordinary HA set.
  - **S3 or slice B owner.** A `pub(super)` extraction of the manifest builder at `backup_policy.rs:1932`, only if seed-publish cannot reach it through an existing helper.
  - **S8 harness owner.**
    - Driver steps for S8-03, S8-05, S8-06 and S8-12 on these verbs.
    - The driver identity's grants: control state, operations and authority, plus archive data for seed-publish.
    - Never fault the controller job (F6).

- **Red-first tests.** Each is behavioural, on the fake store.
  1. `reserve` admits `Transfer` whether or not the tenant is routed. It refuses while the slot is held, and refuses an operation that already released the slot.
  2. **Managed step 4.**
     - A marked observation passes without any ARM proof.
     - A legacy observation refuses `transfer_target_not_managed`, with zero writes.
     - If a raw rewrite removes the marker between the report and dispatch, the operation refuses and nothing lands.
  3. **End to end.**
     - The operation reaches `TransferPrepared` with a receipt.
     - The slot and the reservation stay held, and the guard is `WriteEnabled` by this operation.
     - A writer claim at E+1 passes `check_write_enable`, and another transfer still refuses through `check_transfer`.
     - `transferred` still returns the receipt, through the post-transfer grant.
     - A second `work` invocation refuses `actuator_fence_unproven`.
     - The claiming attempt's retry returns the same receipt, and no second T happens.
     - A failure injected between T and `enable_writes` leaves the guard `Held`, and a writer claim refuses.
  4. **Head advance.**
     - A head advance after `transfer-report` refuses the acknowledgement, and no dispatch is journaled.
     - `cancel` then seals and releases by exact generation.
     - `cancel` after a dispatch refuses to seal or release.
  5. **Old writer.** A running old writer's head CAS after T is fenced, and the base equals the acknowledged archived position.
  6. **Bootstrap.**
     - `seed-publish` then `transfer` end at E=2 with the seed set as base, and the record's lineage is the seed's.
     - The seed-publish receipt binds the seed receipt and the lineage.
     - Each of the five interruption points in 23.3 recovers as its row says.
     - The headless transfer seals and releases at T. Seed-publish at the new E and a second transfer then end with the seed as base.
     - The headless rule refuses an observation that has a head, and refuses a routed tenant.
  7. **Unchanged paths.** Legacy `failover report|execute` and the tick behave as before (the G1 tests stay green), and production `NoManagedTargets` stays `cfg(test)`.
- **Mutants to run.** Each should die:
  - a legacy record accepted as managed;
  - the managed evidence minted from the request;
  - no check of the acknowledgement's `report_id`;
  - no barrier;
  - a second dispatch after `TransferPrepared`;
  - the slot released at the receipt;
  - a transfer seal that ignores `history`;
  - `reserve` ignoring a held slot;
  - seed-publish accepting another lineage or a record that has a base;
  - seed-publish creating the record before the seed, or skipping `check_write_enable`;
  - the receipt recovery accepting a head set whose identity names another writer, E or lineage;
  - `enable_writes` before T (T must then refuse);
  - the post-transfer grant accepting another operation's `WriteEnabled` guard, or a stale fence;
  - the headless completion admitted with a head present, or on a routed tenant;
  - `NoManagedTargets` in production (a non-test build check, as C2-W1).
- **Surfaces.**
  - **CLI.** `tenant-deployment transfer-report|transfer` (the usage line, `admin.rs:1295`) and `authority seed-publish` (S2). No CLI family has rows in `site/api.html`, and REG-008 pins only the served OpenAPI and MCP surfaces, so neither needs approval.
  - **REST.** No new route, but one approved OpenAPI edit is needed. The HTTPS status and list routes are generic, and the served OpenAPI lists the operation kinds as `"enum":["create","set_readers","migrate","retire"]`. A transfer visible through them therefore needs `transfer` added to that enum: one `APPROVED_OPENAPI_EDITS` entry (REG-008), plus the OpenAPI contract test. Before any `src/dashboard` change, check whether the panel's kind rendering has a fallback (tour hashes).
  - **New codes.** They go into the runbook and into `NOT_FROM_PANEL_ROUTES`, because no panel route raises them: `transfer_target_not_managed`, `seed_publish_claimed`, `seed_publish_base_present` and `seed_publish_receipt_mismatch`. A record whose identity or profile differs reuses `authority_identity_mismatch`.

### 23.5 (d) Effect on S8 and S7

- **What every row needs first.** CR-S5-S2a and S2b in the binary, and the decision-23 implementation: L1, the entry point, the guard handoff and seed-publish.
- **Until slice E, one managed transfer with a head per tenant.**
  - The lifecycle slot is per tenant (`control_state.rs:140-148`). After a T whose observation had a head, the slot stays held until slice E seals and releases it, and slice E is blocked until CR-S4-1 (24(k)).
  - A headless transfer releases at T (23.3), so it does not count.
  - A serving writer exists only after the bootstrap transfer. Every row that needs a serving writer and then a transfer therefore needs a second transfer of the same tenant. In production that waits for slice E; until then the row runs in S7.
  - The protocol's "one fresh synthetic tenant/incarnation per destructive case" does not avoid this. The bootstrap transfer and the scenario's transfer are on the same tenant.

| Row | With decision 23 | A production run also needs |
|---|---|---|
| S8-03 | A seeded install. `seed-publish` runs the seed, creates the record with the seed's lineage and the marker, claims and publishes the first head. Then `transfer-report`, `transfer` and `work` move E=1 to E=2, with a receipt. After the guard handoff, the disposable writer restores and claims (S2c). The protocol's interruption points are rows of the crash table in 23.3: before the seed receipt, after the seed but before the claim, and after the claim but before the first head (the headless transfer). A true fresh install still refuses. | S2c, for the successor's restore and claim. Slice E, for the route activation that ends "one exact approved first install". The refusals, the interruption points, seed-publish, the headless transfer and the bootstrap T need neither. |
| S8-05 | Crash only the writer, then run `transfer-report`, `transfer` and `work`. There is no stop assertion: the lifecycle owner is the slot, the journal and the guard. | S2c, and slice E, because this is the tenant's second transfer. |
| S8-06 | Case A runs live, with w0 alive. Case B, and "transfer or hold between restore and claim", need barriers, so they run only in the S7 harness (20(b)). | Case A: S2c and slice E (the second transfer). |
| S8-08 | The residual of a paused acknowledgement needs barriers, so it runs in S7. The live part uses the production verb: partition the authority and watch the recheck observe E+1. | The live part: S2c and slice E (the second transfer). |
| S8-10 | An unknown T outcome is settled by phase two's exact readback within the same invocation. A controller crash between T and the guard handoff leaves the guard `Held` and the slot held, failing closed (F6). | Suppressing a real response needs the S7 fault transport, so the row runs in S7. |
| S8-12 | The loss report is the output of `transfer-report`: authority-only, with the unarchived suffix Unknown. The `transfer` request acknowledges it, and T requires that exact acknowledgement. | S2c and slice E. A nonempty acknowledged suffix needs a serving writer, so this is the second transfer. |

- **Routing during S8.** After T the slot stays held until slice E, so legacy control-state edits cannot move the tenant's route (`lifecycle_reserved`, `keep_reservations`, `control_state.rs:1933-1951`). CR-S5-L5, now in validation, also refuses them for every managed tenant (`lifecycle_managed_tenant`). Until slice E lands, S8 observes the successor directly, through its witnesses and internal endpoint, not through a re-routed gateway.
- **S7.**
  - The harness keeps its test-only control-host T. It calls `prepare_transfer` directly after an exact epoch, revision and ETag match (`control.rs:467-511`), with no slot and no guard, so the per-tenant slot does not limit it.
  - It covers the barrier-precise cases, and every row above that needs a second transfer before slice E.
  - One two-process Azurite test should also drive the production verbs end to end, without barriers, so CI exercises the live path: seed-publish, the bootstrap transfer, the guard handoff and, once S2c lands, the successor's claim.
- **What F6 means for slice E (decision item 23(e)).**
  - **The problem.** The entry point exits after the guard handoff, because 24(k) blocks the suffix. Under F6, no later invocation can take the operation over: `Operations::claim` needs `ActuatorStopped` (`tenant_provisioning.rs:1140`), which always refuses.
    - So without a decision here, every interim transfer keeps its tenant's slot held for good, even after slice E lands. That is safe (24(l)), but it strands the tenant.
    - Only S8's synthetic tenants transfer before slice E, so stranding them is acceptable now. Slice E must not inherit it. Section 5.1 step 8 ("retry classification") also assumes that a later invocation can resume.
  - **Option (i): one long-running invocation.** Slice E keeps the claiming invocation alive until the suffix completes. A crash strands the tenant. While 24(k) holds, no invocation can wait that long.
  - **Option (ii), recommended: a narrow resume after T.**
    - A new attempt may take over a transfer operation only when the operation's journal holds the sealed `TransferPrepared` receipt, read back.
    - The evidence is a typed `TransferLanded`, read from the journal, not `ActuatorStopped`.
    - It grants the suffix steps only, never steps 1-6. T can never run again: `transferred` returns the sealed receipt, and the guard cannot return to `Held`.
    - It recovers a crash after the receipt is sealed, including one before the handoff: the resuming attempt finds the receipt and makes the handoff.
    - A crash between the T compare-and-swap and the seal leaves the journal `Reconciling`: the CAS is dispatched first and sealed later by `reconcile` (`failover_phase_two.rs:915-923,963-973`). This gate refuses that state. Covering it needs the resume to settle first through G4's read-only `history`, and to mint `TransferLanded` only from an exact `Landed`. That extension is part of this decision.
  - **The condition for (ii).** Each suffix effect must be fenced at the resource, not only in the journal. The effect must be one of:
    - a create-only write;
    - a compare-and-swap conditioned on state that the takeover changes;
    - an exactly idempotent effect whose late arrival equals the current attempt's.

    A fenced journal entry alone does not stop an attempt that passed it and then paused. A fence read "admits a write that follows it" (`tenant_provisioning.rs:1175-1181`). A suffix step that acts through ARM (for example an S4 reader replacement, if it does) still needs `ActuatorStopped` after a takeover, so that step would keep failing closed.
  - **When to decide.** Before slice E. The decision-23 implementation does not depend on it.

### 23.6 Decisions requested

1. **23(a): the entry point.**
   - It is `OperationKind::Transfer` on the `tenant-deployment` CLI. The loss is acknowledged in the request, and one `work` invocation runs to T. There is no HTTPS accept route.
   - It ends with the guard handoff: `Held` to `WriteEnabled` by the same operation, plus a post-transfer owner grant for the steps after T.
   - In section 5.1 step 8, "keep the guard held" then means custody: only this operation can advance or release the guard, and no other transfer passes it. It does not mean the `Held` state, which would refuse the successor's claim.
2. **23(b): managed step 4.** Adopt the managed step-4 evidence of 23.2, accepting residuals r1-r4. This narrows "step 4 refuses in production" to legacy targets, and needs CR-S5-S2a first.
3. **23(c): the bootstrap.** Adopt B1: seed first, then seed-publish creates the record and publishes the E=1 head, then a bootstrap transfer. Amend 20(a) and 20(h) as 23.3 says. The headless transfer seals and releases at T.
4. **23(d): never-activated targets.** Use the domain-separated `route_receipt_digest` for targets that were never activated.
5. **23(e): resuming after T.** Before slice E, choose between a narrow resume after T, gated on the sealed receipt (recommended), and one long-running invocation.

## Decision 23 implementation

- **Basis.** The approved rulings (a)-(f) of decision 23, the 23(a) addendum and decision 28 (all HA-COORD 2026-12-02, under the user's delegation). Each slice is test-first with a behavioural red, then mutants (`mutate2.ps1` in a side worktree, `Q:\...\VLite\s5-mutants`, detached at the slice's commit, target `C:\cargo-target\s5-mutants`, `-j 4`), then the full lib and clippy 1.100. The decision extends this file's write scope to the files each slice names.
- **Landing condition (b).** CR-S5-S2a is on HA since the `63197e0f` merge (`eb159738`), in both directions: `writer_authority::tests::legacy_writer_refuses_a_disposable_profile_record_before_any_effect` and `writer_authority::disposable::tests::flow::refusals_of_the_observation_register_nothing_and_write_nothing` (its `writer_profile_mismatch` row). The managed step 4 (slice 2) is validated with both.

### Slice 1 (23(a)): the `transfer` operation kind (`220ac92d`)

- **Change.**
  - `control_state.rs`: `OperationKind::Transfer` (`"transfer"`). `reserve` admits a transfer whether or not the tenant is routed: the bootstrap transfer moves a tenant that was never activated, a later one a routed tenant. Every other kind keeps its rule (`create` needs an unrouted tenant, the rest a routed one), and every other refusal applies to a transfer unchanged: a held slot, the operation's own released slot and a withdrawal.
  - `tenant_provisioning.rs`: `Payload::Transfer { tenant_id, target, acknowledgement }`, where `target` is a `TargetBinding` and `acknowledgement` is `TransferAcknowledgement { report_id, expected_epoch, expected_revision }`. The request, the target and the acknowledgement refuse unknown fields. It references no content. `validate` checks the target's form, a 64-hex report ID, a nonzero epoch and a 32-hex revision, before anything is persisted.
  - `failover.rs`: `TargetBinding::valid`, the target's form. Target, installation and scope IDs are 1-128 of `[A-Za-z0-9._-]`. The app and environment are ARM IDs: graphic ASCII, at most 1024 bytes, starting `/subscriptions/`. The lineage is 16 lowercase hex. The authority store ID is graphic ASCII, at most 512 bytes. The prefix follows `failover_operations::valid_prefix` (now `pub(super)`). The route receipt digest is 64 lowercase hex, and the lifecycle generation is above 0.
  - The served OpenAPI: the `TenantDeploymentOperation.kind` enum gains `transfer`, because the list and status routes can return a transfer. This is the one REG-008 edit the ruling approved. It is recorded in `APPROVED_OPENAPI_ADDITION_EDITS` (`tests/graph_surface_parity.rs`), not `APPROVED_OPENAPI_EDITS`: the schema is itself an approved addition, absent from the baseline capture, and the parity test applies reviewed edits of additions from that list.
  - The 23(a) addendum, option (A): `tests/admin_tools.test.cjs` names the exemption `CLI_ONLY_KINDS = new Set(["transfer"])`. The kind parity now compares the panel's labels plus `CLI_ONLY_KINDS` with the Rust variants, and fails if a kind is in both. There is no `src/dashboard` edit and no recapture.
  - No HTTPS route accepts a transfer (A3 is deferred), and no verb creates one yet: `transfer-report`, `transfer` and `work` land in a later slice.
- **Tests.**
  - `control_state::tests::dd009_a_transfer_reserves_a_routed_or_unrouted_tenant`: a routed and an unrouted tenant both reserve, and the slot records the route found. A held slot (the transfer's own included), the operation's own released slot and a withdrawal refuse and change nothing. The other kinds keep their routing rule.
  - `control_state::tests::dd009_the_served_operation_kinds_are_exactly_the_kinds`: the served enum names exactly the kinds, in declaration order. An exhaustive `match` makes a new kind fail to compile until it is named.
  - `tenant_provisioning::tests::dd009_a_transfer_request_is_strict`: 24 invalid rows (the tenant, every target field and every acknowledgement field, including charset, case, length and traversal), plus unknown fields at all three levels. An empty prefix is valid.
  - `tenant_provisioning::admin::tests::dd009_no_https_route_accepts_a_transfer`: a pin. Each of the four submit routes refuses a valid transfer request with `operation_request_invalid`, and nothing is persisted.
  - `tests/admin_tools.test.cjs`: the kind parity with `CLI_ONLY_KINDS`.
- **Red** (`d23-kind-red.txt`, `d23-kind-red-node.txt`). The scaffold had the variant and the payload but the old `reserve` rule, no target-form check and the old OpenAPI enum.
  - `dd009_a_transfer_reserves_a_routed_or_unrouted_tenant`: `refused lifecycle_transition_unavailable` (the old rule refused an unrouted transfer).
  - `dd009_a_transfer_request_is_strict`: `target id: valid` (a request with an empty target ID validated).
  - `dd009_the_served_operation_kinds_are_exactly_the_kinds`: `left: ["create","set_readers","migrate","retire"]`, `right: [..., "transfer"]`.
  - The pin passed, as it should. Node: `fail 1` (the Rust kinds named `transfer`, the panel's labels did not).
- **Green.** 5 passed, 0 failed (the four tests and the neighbouring `lifecycle_tests::dd009_a_transfer_receipt_is_not_lifecycle_success`). Node `pass 1`. `graph_surface_parity` 7/7.
- **Mutants.** 31, all killed. The batch ran at `220ac92d` with `-- server::control_state server::tenant_provisioning`; N1-N3 ran `node --test tests/admin_tools.test.cjs` (`mutate-node.ps1`); O1-O2 ran the lib contract test and `cargo test --features server,mcp --test graph_surface_parity` (`mutate-openapi.ps1`). Every file was restored byte-exact (SHA-256 checked), including `src/dashboard/tenant-deployments.js` after N2.

  | ID | Mutation | Killed by |
  |---|---|---|
  | K1 | `reserve` treats a transfer like `create` (unrouted only) | `dd009_a_transfer_reserves_a_routed_or_unrouted_tenant` |
  | K2 | `reserve` applies the old rule to a transfer (routed only) | the same |
  | K3 | `reserve` skips the routing rule for every kind | the same, and `reservation_serializes_operations_per_tenant` |
  | K4 | a held slot does not refuse a transfer | `dd009_a_transfer_reserves_a_routed_or_unrouted_tenant` |
  | K5 | the operation's own released slot does not refuse a transfer | the same |
  | K6 | a withdrawn transfer reserves | the same |
  | V1-V4 | `validate` skips the target form, the report ID, the epoch or the revision (one each) | `dd009_a_transfer_request_is_strict` |
  | T1-T10 | `TargetBinding::valid` drops one clause each: target ID, app, environment, installation, scope, lineage, store, prefix, receipt digest, generation | the same |
  | T11 | an ARM ID need not start `/subscriptions/` | the same |
  | T12 | a token admits any non-control byte (a space) | the same |
  | T13 | a token may be empty | the same |
  | T14 | an ID may be 129 bytes | the same |
  | T15 | an ID admits any graphic byte | the same |
  | T16 | hex admits uppercase | the same |
  | N1 | `CLI_ONLY_KINDS` empty | node: the kind parity (`deepEqual`) |
  | N2 | `transfer` also labelled in `DEPLOY_KINDS` | node: "transfer is labelled in DEPLOY_KINDS and listed in CLI_ONLY_KINDS" |
  | N3 | an unlisted Rust kind (`Rebalance`) | node: the kind parity |
  | O1 | the served enum without `transfer` | `dd009_the_served_operation_kinds_are_exactly_the_kinds`, and parity `reg008_served_openapi_matches_baseline_except_approved_additions` |
  | O2 | the approved parity edit dropped | parity `reg008_served_openapi_matches_baseline_except_approved_additions` |

- **Validation at `220ac92d`.** Full lib (`cargo test --locked --features server --lib -j 6 --no-fail-fast`): 3190 passed, 0 failed, 10 ignored (`d23-kind-fulllib.txt`). Clippy 1.100 (`--workspace --all-targets --all-features -- -D warnings`): clean (`d23-kind-clippy.txt`). `cargo fmt --check`: clean. `tests/openapi_contract.py` (6 tests), `tests/api_reference.py` (952 items), `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass, with no `src/dashboard` or `site` change.
- **Noted, not changed.** The served OpenAPI's operation phase enum lacks `retired`, which the routes can return today. That predates this slice; it was reported to the coordinator, who approved closing it ("The served phase enum names `retired`", below).

### Slice 2 (23(b)): the production phase-two adapter and the managed step 4

- **Change.**
  - `authority.rs`: `AuthorityStore::transfer_exact(current, candidate)`, T under the caller's revision (phase two digests it, so `history` recognises its own T). The candidate must be exactly `current`'s transfer successor: E+1, the head (else the base) frozen as the base, no writer, `Recovering`, no claim time, and every other field unchanged, the identity and the writer profile included. Anything else is `Invalid` before any write. The write is conditioned on `current`'s version; an unknown outcome counts only on the exact bytes read back, and otherwise is `Lost`.
  - `failover_lifecycle.rs`: `AuthorityAdapter`, the production phase-two adapter, built by `AuthorityAdapter::new(objects, store_id, prefix)`.
    - It reads, retires (the barrier) and transfers (`transfer_exact`) exactly the authority record of its store and prefix. Any other target is `Binding` before any I/O.
    - It has no safety proof source (`safety` is `MissingProof`). Alone it never reserves, owns or passes the guard check (`Ownership`): only `Managed` wrapping it grants those, from the slot, the fence and the guard.
    - Store outcomes: a read of a missing record is `MissingProof`, of an invalid one `Invalid`, otherwise `Indeterminate`. A barrier of a missing record is `MissingProof`, an unfinished or unproven one `Indeterminate`. A lost CAS is `Conflict`, which dispatch settles through `reconcile`; a non-successor is `Invalid`; anything else `Indeterminate`.
    - Nothing outside tests calls the constructor yet. The verbs slice wires it, and defines the production `authority_store_id` there.
  - `failover.rs`: `Profile::of(record)`, the one mapping of a record's writer profile. The production classifier (`AuthorityProfiles`, unchanged in behaviour) and the managed step 4 both use it.
  - `failover_phase_two.rs`:
    - `ManagedEvidence`: private, typed, with no `Deserialize`; only `ManagedEvidence::mint` makes one. It requires `Profile::of` to be `Managed` for the observation, and `report_matches(report, observation, target)`: this target's identity, and the report's E, revision, phase, writer prefix, digest, and archived position equal to the head (else the base). Its digest binds the observation (record and ETag) and the report ID.
    - `check_safety_on(execution, settling, observed)`: the reservation claim first, as before. A managed observation then needs only its evidence and `check_guard(target, settling)`, which for `Managed` is the slot, the fence and the guard (`check_owner_transfer`). Any other observation, or none, takes the legacy path unchanged, with every proof.
    - `check_safety` passes the retained snapshot and report, so prepare, both dispatch checks and reconcile judge exactly the observation the transfer CAS is conditioned on.
    - `publish_report` now observes once, builds the report, runs step 4 on that observation, then refuses caller diagnostics and runs `report_matches` and the validating second read (G5 unchanged). Before, step 4 ran before the observation. The two authority reads keep their count and order; only the claim, slot and guard reads move after the first one.
    - The module docs now say the production adapter exists, while the driver and `Managed` keep test-only constructors, so production runs no phase two yet.
  - A marked record takes the managed step 4 over any adapter, the test fixture included: `phase_two_transfer_keeps_the_writer_profile` now passes through it, with the same outcome. In production the only adapter will be `Managed` over `AuthorityAdapter`.
- **Tests.** The first five were written first, against compiling scaffolds: `transfer_exact` wrote any valid candidate; the adapter checked no target, reserved for anyone, owned without a slot and used the legacy guard check; and step 4 had no managed path.
  1. `authority::tests::transfer_exact_writes_only_the_exact_successor`: for both profiles, ten non-successor rows refuse `Invalid` with the bytes unchanged (E+2, no base, another base, a writer, a claim time, another installation, scope, lineage or profile, an invalid revision). A stale version is `Lost`. The successor lands and keeps the profile. `Fault::After` lands; `Fault::Before` is `Lost` with the record unchanged.
  2. `lifecycle_tests::dd009_a_managed_target_transfers_on_its_marker_without_any_arm_proof`: `Managed` over `AuthorityAdapter`, a marked record and no proof source. The barrier retires the version without changing the record. The operation reaches `TransferPrepared`: E+1, the old head as the base, no writer, `Recovering`, the marker kept. The receipt reads back; a second dispatch is `Indeterminate`; T ran once.
  3. `dd009_only_a_managed_observation_takes_the_managed_step_four`: a legacy record's report refuses `MissingProof`, with nothing reported and nothing landed. A marker removed by a raw write after the report makes prepare and dispatch `Stale`, with nothing recorded and nothing landed.
  4. `dd009_the_production_adapter_acts_only_on_its_store_and_prefix`: another store or prefix is `Binding` for the read, the barrier and the CAS, with no object read or written.
  5. `dd009_the_production_adapter_alone_never_reserves_owns_or_guards`: `reservation`, `check_owner` and `check_guard` (both `settling` values) are `Ownership`; the driver's reserve is `Ownership`, with no claim and the authority unchanged.

  Four pins were added after green. Each kills a mutant below.

  6. `dd009_the_managed_step_four_rechecks_the_lifecycle_owner`: report, prepare and dispatch, each with the slot released, a cancellation requested, a takeover by another attempt or the guard released, refuse with the lifecycle code and write nothing.
  7. `dd009_a_managed_transfer_settles_under_a_requested_cancellation`: a request between the dispatch's last check and its CAS lets T land, and the holder still seals `TransferPrepared` with its receipt (FR-006). A request once `Reconciling` is journaled, before the last check, is refused: nothing lands, and the journal stays `Reconciling`.
  8. `dd009_a_marker_of_another_identity_is_no_managed_evidence`: a marked record of another installation, scope or lineage takes the legacy step 4, so its report refuses `MissingProof`.
  9. `dd009_the_production_adapter_maps_each_store_outcome`: every store outcome listed above.
- **Red** (`d23-adapter-red.txt`): 0 passed, 5 failed.
  - Test 1: `epoch + 2` (the scaffold wrote the first non-successor).
  - Tests 2 and 3: `called Result::unwrap() on an Err value: MissingProof` (the report demanded the legacy proofs).
  - Test 4: `another store`, `left: Err(Indeterminate)`, `right: Err(Binding)` (the scaffold read the other target and consumed the armed fault).
  - Test 5: `left: Ok(Reservation { .., tenant: "", .. })`, `right: Err(Ownership)`.
- **Green.** `-- server::failover server::authority server::auto_failover`: 223 passed, 0 failed (`d23-adapter-green.txt`); 227 with the pins (`d23-adapter-pins.txt`).
- **Mutants.** 32, all killed. The batch (`mutations-d23-adapter.ps1`) ran at `34e18101` with `-- server::failover server::authority` (192 tests); every file was restored byte-exact (SHA-256 checked).

  | ID | Mutation | Killed by |
  |---|---|---|
  | TE1 | `transfer_exact` skips the successor check | `transfer_exact_writes_only_the_exact_successor`, `dd009_the_production_adapter_maps_each_store_outcome` |
  | TE2-TE9 | the successor takes the candidate's E, base, writer, claim time, installation, scope, lineage or profile (one each) | `transfer_exact_writes_only_the_exact_successor` (TE2 also `dd009_the_production_adapter_maps_each_store_outcome`) |
  | TE10 | an unknown write outcome that read back other bytes counts as landed | the same two |
  | AA1, AA2 | the adapter's target check drops the store ID, or the prefix | `dd009_the_production_adapter_acts_only_on_its_store_and_prefix` |
  | AA3-AA5 | the read, the barrier or the CAS skips the target check | the same |
  | AA6 | the adapter alone reserves | `dd009_the_production_adapter_alone_never_reserves_owns_or_guards` |
  | AA7, AA8 | the adapter alone passes the guard check, or the owner check | the same |
  | AA9-AA13 | a missing record read as `Indeterminate`; an invalid one as `Indeterminate`; a barrier of a missing record as done; a lost CAS as `Indeterminate`; a non-successor CAS as `Indeterminate` | `dd009_the_production_adapter_maps_each_store_outcome` |
  | P1 | `ManagedEvidence` minted without the marker | 10 tests, among them `dd009_only_a_managed_observation_takes_the_managed_step_four`, `dd009_lifecycle_ownership_is_never_a_safety_proof` and `phase_two_requires_each_independent_proof_before_report_or_dispatch` |
  | P2 | `ManagedEvidence` minted without `report_matches` | `dd009_a_marker_of_another_identity_is_no_managed_evidence` |
  | P3 | `check_safety` passes no observation (the legacy step 4 for every later step) | `dd009_a_managed_target_transfers_on_its_marker_without_any_arm_proof`, `dd009_a_managed_transfer_settles_under_a_requested_cancellation`, `dd009_only_a_managed_observation_takes_the_managed_step_four`, `dd009_the_managed_step_four_rechecks_the_lifecycle_owner` |
  | P4 | `publish_report` passes no observation | the same four |
  | P5 | the managed step 4 skips the lifecycle owner | `dd009_a_managed_transfer_settles_under_a_requested_cancellation`, `dd009_the_managed_step_four_rechecks_the_lifecycle_owner` |
  | P6 | the managed step 4 never settles (a requested cancellation refuses sealing a landed T) | `dd009_a_managed_transfer_settles_under_a_requested_cancellation` |
  | P7 | the managed step 4 always settles (a requested cancellation never refuses new work) | `dd009_a_managed_transfer_settles_under_a_requested_cancellation`, `dd009_the_managed_step_four_rechecks_the_lifecycle_owner` |
  | P8 | `reserve` skips the barrier | `dd009_a_managed_target_transfers_on_its_marker_without_any_arm_proof` and four phase-two barrier tests |
  | P9 | dispatch runs again after `TransferPrepared` | `dd009_a_managed_target_transfers_on_its_marker_without_any_arm_proof`, `dd009_a_post_transfer_rollback_is_refused_and_changes_nothing` |
  | PO1 | `Profile::of` reads a marked record as legacy | 6 tests, among them `dd009_the_production_classifier_refuses_a_marked_target_before_any_effect` |
- **Validation.**
  - Full lib: 3199 passed, 0 failed, 10 ignored (`d23-adapter-fulllib.txt`).
  - CR-S5-S2a in both directions, with `--features server,ha-fault-barriers` (the disposable test is in `mod flow`, which compiles on Linux or with that feature): 2 passed (`d23-adapter-s2a.txt`).
  - Clippy 1.100 (`--workspace --all-targets --all-features -- -D warnings`): clean (`d23-adapter-clippy.txt`). `cargo fmt --check`: clean.
  - The guard differential was not rerun: `guard.rs` is unchanged.
- **What this does not do.** Production still runs no phase two: `Managed` and the driver have test-only constructors and nothing calls `AuthorityAdapter::new` outside tests. The verbs slice adds the entry point. A legacy target's step 4 is unchanged: it needs every proof, so it still refuses in production, and `failover execute` keeps `--old-replicas 0`.

### The served phase enum names `retired` (REG-008)

- **Basis.** HA-COORD 2026-12-02, approving the gap reported with slice 1 under REG-008: the status view renders `retired` for a retired tenant (`admin.rs`, `TerminalOutcome::Retired`, EPIC-004 ITEM-011), but the served `TenantDeploymentOperation.phase` enum omitted it. The ruling asked for a reviewed addition edit and a test that every phase the view can render is in the served enum, with a mutant that drops a value killed. The panel already labels `retired` ("Retired: route removed, data kept"), so there is no `src/dashboard` edit and no recapture. `docs/HA-ACA.md` already lists `retired` among the status phases.
- **Change.**
  - `tenant_provisioning/admin.rs`: `render`'s phase `match` moves, unchanged, into a pure `shown(outcome, Standing)`, where `Standing` carries the seven flags `render` read (create, pins sets, reserved, cancelling, activated, withdrawn, release pending). `render` computes the two payload flags eagerly; both are pure, so the view is unchanged (the 49 other admin tests pass).
  - `src/openapi.json`: the phase enum gains `retired`, last. `tests/graph_surface_parity.rs` records it as a second `APPROVED_OPENAPI_ADDITION_EDITS` entry (the schema is an approved addition, as with `transfer`). `tests/openapi_contract.py` expects the seven phases.
- **Test.** `admin::tests::the_served_operation_phases_are_exactly_those_rendered`: `shown` over no outcome and one of each `TerminalOutcome` (an exhaustive `match` makes a new outcome fail to compile until it is listed), times all 128 combinations of the flags. The set of phases it renders must equal the served enum, so a value missing from either side fails. Decision 28's `Transferred` renders `succeeded`, so its slice adds it to the list and the set stays the same.
- **Red.** The lib test: `left: {"accepted", "activated", "cancelled", "cancelling", "reserved", "succeeded"}`, `right: {.., "retired", ..}` (`phases-red.txt`). `tests/openapi_contract.py`: `AssertionError: Items in the second set but not the first` (`retired`).
- **Green.** `-- server::tenant_provisioning::admin server::control_state::tests::dd009_the_served_operation_kinds`: 51 passed, 0 failed (`phases-green.txt`). `tests/openapi_contract.py`: 6 tests OK. `graph_surface_parity`: 7 passed.
- **Mutants.** 8, all killed (`mutate-phase.ps1`: one replacement, the lib test, `tests/openapi_contract.py`, and parity for R7; every file restored byte-exact).

  | ID | Mutation | Killed by |
  |---|---|---|
  | PH-R1 to PH-R6 | the served enum drops `accepted`, `reserved`, `cancelling`, `activated`, `succeeded` or `cancelled` (one each) | `the_served_operation_phases_are_exactly_those_rendered`, and `tests/openapi_contract.py` |
  | PH-R7 | the served enum drops `retired` (the change reverted) | the same, and parity `reg008_served_openapi_matches_baseline_except_approved_additions` |
  | PH-S1 | `shown` renders a retired tenant as `succeeded` | `the_served_operation_phases_are_exactly_those_rendered` (the enum then names a phase nothing renders) |

- **Validation.** Full lib: 3200 passed, 0 failed, 10 ignored (`phases-fulllib.txt`). Clippy 1.100: clean (`phases-clippy.txt`). `cargo fmt --check`: clean. `tests/openapi_contract.py`, `tests/api_reference.py` (952 items), `tests/admin_route_coverage.py`, `tests/dashboard_tours.py site` and `node --test tests/admin_tools.test.cjs`: pass. The node suite scrapes the phase `match` from `admin.rs` to check that the panel's `DEPLOY_PHASES` lists exactly the rendered phases; its pattern now finds that `match` in `shown` (it found it in `render` before), and it still reads the same seven phases.

### Slice 3 (23(a)): the guard handoff and the custody grant

- **Change.**
  - `tenant_provisioning/guard.rs`: `Guards::check_owner_after_transfer`, the holder's custody grant after its T. It is the transfer grant (`check_owner_transfer`: the exact target, the holding tenant and operation, the fence the operation's journal holds now, and the guard version unchanged across the fence check), except that it also admits the holder's write-enabled guard. Both grants now share one body, `check_owner(.., after_transfer)`; the transfer grant's behaviour is unchanged and still refuses a write-enabled guard (`lifecycle_transfer_write_enabled`).
  - `failover_lifecycle.rs`:
    - `Managed::check_after_transfer(settling)`: the live slot, then the custody grant. `Managed::check` keeps the transfer grant, and every step up to and including T keeps using it, so T never runs once writes are enabled.
    - `transferred` and `after_transfer` use the custody grant, so they still answer after the handoff. `transferred` still settles (a requested cancellation does not refuse it); `after_transfer` is still new work.
    - `Driver::hand_over(id)`, the last step of the entry point: `transferred` (the receipt read back), then the owner checked again with no cancellation requested (the handoff is new work), then `Guards::enable_writes` (`Held` to `WriteEnabled` by this operation). It returns the receipt. The slot, the reservation and custody stay held and nothing is released. A retry finds the guard write-enabled by this operation and writes nothing.
  - Like every check, the handoff is point-in-time: a takeover or cancellation request that lands after its last check does not stop its `enable_writes`. After a sealed T, enabling writes is the step any attempt of this operation takes next, so a late write equals the current attempt's (the 23(e) condition (iii)).
- **Tests.** Written first, against scaffolds (the custody grant was the transfer grant, and `hand_over` only read the receipt).
  1. `guard::tests::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer`: no guard, held, write-enabled (custody admits it, the transfer grant and the legacy check refuse it, a writer claim passes), another operation, tenant, target or attempt, an unclaimed generation, a retained fence after a takeover, the guard unchanged by the checks, released, and another operation's write-enabled guard.
  2. `guard::tests::dd009_custody_is_refused_if_the_guard_moves_during_its_fence_check`: held or write-enabled, a release, a release then a successor's hold, or a same-bytes rewrite during the fence check is `lifecycle_guard_conflict`.
  3. `lifecycle_tests::dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody`: no claim before the handoff; after it the guard is `WriteEnabled` by this operation, a claim passes, `check_transfer` and this operation's own transfer grant refuse, the slot and the reservation stay held, the receipt reads back, a retry writes nothing, the suffix is reached, and T runs once.
  4. `dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims`: a refused or unknown guard write that did not land leaves the guard `Held` and a claim refused; an unknown write that landed is reported; each retry hands over.
  5. `dd009_the_handoff_needs_its_owner_and_no_cancellation_request`: the slot released, a cancellation requested, a takeover or the guard released refuse with the lifecycle code and write nothing.
  6. `dd009_writes_are_never_enabled_before_t_and_t_refuses_once_they_are`, a pin: a handoff before T is `Indeterminate` and writes nothing; a guard write-enabled before T makes the dispatch refuse `lifecycle_transfer_write_enabled` before anything is journaled, and nothing lands.
- **Red** (`handoff-red.txt`): 1 passed (the pin), 5 failed.
  - Test 1: `write enabled: got Err("lifecycle_transfer_write_enabled"), want Ok(())`, and the rows after it the same way.
  - Test 2: `true release`, `left: "lifecycle_transfer_write_enabled"`, `right: "lifecycle_guard_conflict"`.
  - Test 3: `left: Some((Held, ..))`, `right: Some((WriteEnabled, ..))`.
  - Test 4: `Refuse`, `left: Ok(())`, `right: Err(Lifecycle("lifecycle_guard_unavailable"))`.
  - Test 5: `cancellation requested: got Ok(())`.
- **Green.** `-- server::failover server::authority server::auto_failover server::tenant_provisioning::guard`: 248 passed, 0 failed (`handoff-green.txt`).
- **Mutants.** 14, all killed. The batch (`mutations-d23-handoff.ps1`, results in `mutations-d23-handoff.txt`) ran at `69f31080` with `-- server::failover server::tenant_provisioning::guard` (191 tests); every file was restored byte-exact (SHA-256 checked).

  | ID | Mutation | Killed by |
  |---|---|---|
  | D23H-G1 | the transfer grant also admits a write-enabled guard (`State::WriteEnabled if true`) | `dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody`, `dd009_writes_are_never_enabled_before_t_and_t_refuses_once_they_are`, `guard::tests::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer`, `guard::tests::only_the_holder_at_its_current_fence_may_transfer_while_it_holds` |
  | D23H-G2 | the custody grant refuses a write-enabled guard (its arm removed) | `dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims`, `dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody`, `guard::tests::dd009_custody_is_refused_if_the_guard_moves_during_its_fence_check`, `guard::tests::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer` |
  | D23H-G3 | the custody grant skips the fence check (`Operations::holds`) | `dd009_a_retained_fence_is_refused_after_a_takeover_and_back`, `dd009_the_handoff_needs_its_owner_and_no_cancellation_request`, and the two custody tests of `guard.rs` |
  | D23H-G4 | the custody grant admits another holder's guard | `guard::tests::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer` |
  | D23H-G5 | the custody grant returns after the fence check, without reading the guard or comparing its version | `guard::tests::dd009_custody_is_refused_if_the_guard_moves_during_its_fence_check` |
  | D23H-G6 | the custody grant skips the target check | `guard::tests::dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer` |
  | D23H-L1 | `transferred` uses the transfer grant | `dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims`, `dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody` |
  | D23H-L2 | `after_transfer` uses the transfer grant | `dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody` |
  | D23H-L3 | `hand_over` skips its owner check | `dd009_the_handoff_needs_its_owner_and_no_cancellation_request` |
  | D23H-L4 | `hand_over` enables writes first, then reads the receipt and checks the owner | `dd009_the_handoff_needs_its_owner_and_no_cancellation_request`, `dd009_writes_are_never_enabled_before_t_and_t_refuses_once_they_are` |
  | D23H-L5 | `hand_over`'s owner check settles (a requested cancellation does not refuse it) | `dd009_the_handoff_needs_its_owner_and_no_cancellation_request` |
  | D23H-L6 | `hand_over` never enables writes | `dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims`, `dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody` |
  | D23H-L7 | `transferred` does not settle (a requested cancellation refuses reading a landed T) | `dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, `dd009_a_managed_transfer_settles_under_a_requested_cancellation`, `dd009_a_requested_cancellation_still_settles_a_landed_transfer` |
  | D23H-L8 | `Managed` never uses the custody grant (`if false`) | `dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims`, `dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody` |
- **Validation.**
  - Full lib: 3206 passed, 0 failed, 10 ignored (`handoff-fulllib.txt`).
  - `tests/server_guard_differential.rs` (`guard.rs` changed): 23 passed, 0 failed (`handoff-differential.txt`).
  - Clippy 1.100 (`--workspace --all-targets --all-features -- -D warnings`): clean (`handoff-clippy.txt`). `cargo fmt --check`: clean.
- **What this does not do.** Nothing in production calls `hand_over` yet: the verbs slice adds the entry point that runs steps 1-6, then the handoff. Slice E's suffix (steps 7-10) and the seal-then-release are unchanged.
- **Open question for the verbs slice.** A cancellation requested after T refuses the handoff and the suffix, because both are new work, and decision 13 bars sealing `Cancelled` past T, so such a tenant would keep its slot held. The verbs slice's transfer cancel addresses it: it refuses before it requests anything once the operation's phase-two journal shows a dispatch, and only then sets the flag and reads that journal again (the linearizable check).

### Verbs slice (23(a)): `transfer-report`, `transfer`, and the work and cancel of a transfer (`3850c547`)

- **Basis.** Decision 23(a) and (f), the verbs-slice choices 1-5 with conditions 1-4, condition 2 as amended by the twin addendum, and the 23(a) addendum (A) (all HA-COORD 2026-12-02, under the user's delegation). Landing condition (b) holds: CR-S5-S2a is on HA, in both directions (above). The commit sits on `a7829c53`, the merge of HA `f99c4ad3`.
- **Change.**
  - `tenant_provisioning/transfer.rs` (new), the lifecycle side of the verbs:
    - `Authority`, the target's coordination store as a verb connects it. `connect` reads `--authority-target-file`, connects through `cloud_recovery::connect_explicit` with `--authority-shared-key-file` or the file's own `auth` (never the ambient `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE`, which `cloud_recovery::connect` would use), reads the file again and requires the same bytes, then derives the store ID from those bytes. `names(target)` admits exactly the target's `(authority_store_id, authority_prefix)`.
    - `report`: one authority read. It prints the loss report phase two publishes from such a read (`report_from`, no diagnostics) and its text; the observation's writer profile, outside the report and its digest; and the target fields this read and the published control state fix: installation, scope, lineage, store ID, prefix and the lifecycle generation the reservation will reach. It writes nothing.
    - `check`: `names`, then one read, which must show the marker (else `transfer_target_not_managed`) and the request's installation, scope and lineage (else `lifecycle_target_mismatch`). It returns a `MarkedTarget`, which nothing else makes.
    - `reserve`: one control-state CAS that takes the slot (`Snapshot::reserve`), requires it at the target's lifecycle generation (else `lifecycle_target_mismatch`) and adds the twin (`mark_writer_profile`). It does nothing once the operation holds the slot or has ended.
    - `bind`: CR-S5-L1's `bind_target` over the authority's guard; this is its production caller.
    - `work`: `names`, then `failover_lifecycle::transfer` over `Deployments::slots()`. `record` journals T in the operation journal, fenced and settled with its receipt; a retry finds it settled.
    - `stage` and `view` read the transfer's phase-two journal only.
    - `check_cancellable`: a transfer whose phase two shows a dispatch refuses `transfer_dispatched`. Every other kind passes.
    - `cancel`: `names`; for an unsealed operation, `check_cancellable`, `request_cancel`, `check_cancellable` again; then the guard is fenced at the binding's guard version; then `release`, whose seal reads the phase two once more. A transfer already sealed `Cancelled` completes its fence and release.
  - `failover_lifecycle.rs`, the entry point:
    - `store_id(&Target)`: condition 1, below.
    - `phase_two_id(principal, operation, target)`: the ID of the transfer's one phase-two operation, the phase-two journal's own ID for the lifecycle operation's principal, keyed by the lifecycle operation. Its intent names no diagnostics, and its mode is a record only: the old writer is fenced by E+1, never asked to stop.
    - `transfer(TransferRun)`: step 1 (`own`: the slot, this attempt's claim, the guard hold), steps 2-6 over `Managed` wrapping `AuthorityAdapter`, then `hand_over`. It is the only production constructor of `Managed`.
    - `Stage { Absent, NotDispatched, Dispatched, Landed { epoch, receipt } }`, from `stage` and `view`. They are drivers over an adapter that reads and writes nothing, so a dispatched T stays unsettled instead of being guessed from an authority they never read.
    - The operator codes: `transfer_acknowledgement_mismatch` (409), `transfer_indeterminate` (503) and `transfer_refused` (409, with the reason). The lifecycle owner's codes pass through with operator messages; a code ending `_unavailable` or `_indeterminate` is 503, the rest 409.
  - `tenant_provisioning/admin.rs`:
    - The parser: `transfer-report --tenant`, `transfer --tenant --request-file`, and `--authority-target-file [--authority-shared-key-file]` on those two and on `work` and `cancel` only. A key file without a target file, or a target file on `work` without `--operation`, is `invalid_arguments`.
    - `Command`: `Act` and `Work` are unchanged. New: `TransferReport`, `Transfer`, `TransferWork { operation, attempt, authority }` and `TransferCancel { operation, request, authority }`. `work` keeps its signature and delegates to `work_with(.., authority, ..)`.
    - `run`'s `Transfer`: the kind and tenant must match, `validate`, then `check`, all before anything is persisted; then `accept`, `reserve` and `bind`. An error after acceptance names the accepted operation.
    - `work_with`: a transfer works only over its store (else `transfer_cli_only`), and the store serves only a transfer (else `operation_request_invalid`). `work_transfer` audits each attempt; its outcome is read from the phase-two journal: `Ok` is `transferred`; an error with the stage `absent` or `not_dispatched` is `blocked`, `landed` is `transferred`, and `dispatched` or an unreadable stage is `unknown`.
    - `act`: the cancel of a transfer needs the store (else `transfer_cli_only`, so the HTTPS route always refuses it) and `names`, and runs `check_cancellable` before its action record is persisted. A replay of an unfinished action skips that check; the cancel's own first read covers it.
    - Status: `TransferStanding` (`Unbound`, `Ready`, `Claimed`, `Dispatched`, `Landed`, `Unknown`) picks the `next_step` of `reserved`, `cancelling` and `accepted`; there is no new phase. The command-line status adds `transfer`, the phase-two view or the error reading it.
  - `tenant_provisioning.rs`: `seal` runs `transfer::check_cancellable` for a `Cancelled` outcome (decision 13: nothing goes back past T); `request_cancel` withdraws an unreserved transfer, like a reader change or a retirement; `Operations` is `Clone`.
  - `control_state.rs`: `mark_writer_profile` also admits an uncancelled `Transfer` slot, routed or not.
  - `failover.rs`: `LossReport::render_for(profile)`. A legacy target gets `render()`, byte-identical. A managed one ends: "The transfer moves the authority to epoch {E+1}, which fences the old writer whether or not it is still running. Acknowledge this report only if losing the commits above is acceptable." `failover_phase_two.rs` publishes and validates `render_for(Profile::of(record))`.
  - Surfaces: below (condition 3).
- **Condition 1: one canonical store ID.** `store_id` parses the endpoint (or `https://{account}.blob.core.windows.net` when the target names none) with `Url`, which lower-cases the scheme and host and drops a default port, trims the trailing slash, and appends `/` and the coordination container, else the container. The binding producer (`check`, before `bind`) and the `work` and `cancel` of a transfer all call `names`, and `TargetBinding` keeps `authority_prefix` separately, so `(store_id, prefix)` names one authority. Pinned by `dd009_a_transfer_names_exactly_the_authority_it_read` (two managed authorities under two prefixes of one container never match each other's binding) and `dd009_work_and_cancel_act_only_over_the_authority_the_transfer_names`.
- **Condition 2, amended: the twin.**
  - Only `reserve` adds the twin, in the same CAS as the transfer's slot, and only from a `MarkedTarget`: `check` mints one only after this invocation's single authority read showed the marker (`Profile::of == Managed`) and the request's installation, scope and lineage, and the flags named exactly the request's store ID and prefix.
  - `work`, `cancel`, the seal and every other path never write it (`dd009_work_and_cancel_never_write_the_twin`: the twin is removed raw after the reservation, and neither verb writes it back).
  - It only goes from absent to `DisposableV1`: `mark_writer_profile` writes nothing when the tenant is already marked `DisposableV1` (the bytes are pinned unchanged across a second transfer), and refuses another profile (`lifecycle_managed_tenant`, unreachable while `WriterProfile` has one value). `keep_writer_profiles` puts every published mark back into every control-state CAS, so no transition can remove one. A cancelled or withdrawn transfer keeps it.
  - An unmarked authority refuses `transfer_target_not_managed` and a mismatch `lifecycle_target_mismatch`, both before anything is persisted.
  - **Race-free.** A tenant has one lifecycle slot. The CAS that adds the twin is the one that takes the tenant's slot for the transfer, conditioned on the control state's version. A reader change needs the same slot, so it cannot hold the tenant while that CAS flips the twin: reader dispatch reading the twin from the same snapshot as the slot sees either no twin and no transfer in flight, or the twin. A reader already configured legacy against the target is still refused by the reader backstop, `reader_enrollment_required` (`reader_apply/follower.rs:317-328`: no strict enrollment target on a `disposable-v1` authority).
- **Condition 3: surfaces.**
  - `src/openapi.json`: the action route's 409 names `transfer_cli_only`, a reviewed edit of an approved addition (`APPROVED_OPENAPI_ADDITION_EDITS`), asserted by `tests/openapi_contract.py`. `docs/API.md` and `site/api.html` name it for the same route, and `docs/API.md` says list and status can return transfers that only the command line submits, works and cancels.
  - `docs/HA-ACA.md`: a new subsection, "Transfer a managed target's writer (DD-009, command line only)": the commands, the store flags without an environment fallback, the report, the request (the four fields the report does not print are the operator's), the work outcomes, the status and the cancel before T, and a code table for every code the verbs raise: `transfer_target_not_managed`, `transfer_cli_only`, `transfer_dispatched`, `transfer_acknowledgement_mismatch`, `transfer_indeterminate`, `transfer_refused`, `lifecycle_target_mismatch`, the four other step-1 codes (`lifecycle_slot_unavailable`, `lifecycle_slot_not_held`, `lifecycle_slot_foreign`, `lifecycle_cancellation_requested`), `lifecycle_guard_held` and `lifecycle_transfer_write_enabled`. The failover section's `failover_managed_target` text no longer says the code is not expected (`authority init --writer-profile disposable-v1` creates marked records) and points to the transfer verbs. The local-evidence table lists the new suites.
  - `tests/admin_tools.test.cjs`: the code scan also reads `transfer.rs`, `binding.rs` and `failover_lifecycle.rs`. Their command-line codes join `NOT_FROM_PANEL_ROUTES`: `lifecycle_cancellation_requested`, `lifecycle_guard_held`, `lifecycle_target_mismatch`, `transfer_acknowledgement_mismatch`, `transfer_dispatched`, `transfer_indeterminate`, `transfer_refused` and `transfer_target_not_managed`. `transfer_cli_only` does reach the panel (its cancel of a listed transfer), so it gets a named exemption, `CLI_ONLY_KIND_CODES`, which mirrors `CLI_ONLY_KINDS` and fails if the code is also explained in `DEPLOY_HINTS`. UI task (B) gives it a hint and removes the exemption. There is no `src/dashboard` edit.
- **Condition 4 and the other residuals.** A cancel reads the dispatch before it requests cancellation and again after; a dispatch persists `Reconciling` before its last owner check, which refuses once cancellation is requested.
  - R2 (condition 4): a dispatch that passed its pre-dispatch checks before the request and persisted `Reconciling` after the cancel's second read. The seal reads the phase two again and refuses (`transfer_dispatched`), so the slot stays held with the cancellation requested and the operation unsealed. T cannot land: the dispatch's owner check after `Reconciling` refuses on the request (`lifecycle_cancellation_requested`), and so does every later work, whichever attempt. Decision 23(e) settles it. A new cancel refuses with nothing written. Test: `dd009_a_dispatch_persisted_after_the_cancels_reads_keeps_the_slot_and_t_cannot_land`.
  - R3: `Reconciling` persisted while the cancellation was being requested. The second read refuses before the guard is fenced, so the operation keeps custody, and the dispatch's owner check refuses on the request. Test: `dd009_a_dispatch_persisted_during_the_cancellation_request_keeps_custody`.
  - R1: the cancel ran to its seal before the dispatch persisted `Reconciling`. The operation is sealed `Cancelled` and its slot released; the dispatch's owner check refuses (`lifecycle_slot_not_held`), so the orphaned phase two stays `Reconciling`, T never lands from it, and the tenant's next transfer lands. Test: `dd009_a_cancel_sealed_before_the_dispatch_persisted_leaves_t_unlandable`.
- **Tests.** In `tenant_provisioning::admin::tests::transfer_verbs` (new), through the command-line core (`run`) over two in-memory stores, the control store and the target's:
  1. `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch`: the report writes nothing and prints the managed text (no zero-replica assertion), the profile and the target fields; the transfer reserves and binds, writing nothing to the target's store, and a replay is the same operation; the work lands E=2 with the head as the base, no writer and the marker kept, the guard write-enabled and the slot held; T is journaled once and audited, and the status reads it back with the acknowledged text; a same-attempt retry returns the receipt and writes nothing, and a fresh attempt is refused `actuator_fence_unproven` (outcome `transferred`).
  2. `dd009_a_legacy_target_is_refused_before_anything_is_written`: the report shows `legacy`, the legacy text unchanged and the legacy verbs; the transfer refuses `transfer_target_not_managed` with no operation, slot or twin.
  3. `dd009_a_transfer_names_exactly_the_authority_it_read`: another store, another prefix (both sides) and another installation, scope or lineage refuse `lifecycle_target_mismatch` with nothing written; each authority's own request is accepted.
  4. `dd009_work_and_cancel_act_only_over_the_authority_the_transfer_names`: work and cancel over another prefix or store refuse `lifecycle_target_mismatch` with nothing written (no claim, no action record); over the right store the cancel goes through.
  5. `dd009_a_transfer_from_a_stale_report_reserves_nothing_and_withdraws`: a stale generation is accepted, reserves nothing (`lifecycle_target_mismatch`, the control state and twin unwritten), refuses the same way on replay, and its cancel withdraws it with no guard touched.
  6. `dd009_only_the_transfer_reserve_sets_the_twin_and_nothing_unsets_it`: the reservation sets the twin; reader dispatch then classifies the tenant managed and a legacy deletion refuses; the cancel keeps the twin, so a legacy directory replacement refuses with nothing written; the next transfer reserves generation 2 with the twin's bytes unchanged.
  7. `dd009_work_and_cancel_never_write_the_twin`, a pin (above).
  8. `dd009_a_report_the_authority_outran_is_never_acknowledged`: the old writer published after the report; the work claims and holds the guard, but the acknowledgement refuses (`transfer_acknowledgement_mismatch`, outcome `blocked`); the status says only that attempt may continue; the cancel fences the guard, seals and releases.
  9. `dd009_a_dispatched_transfer_is_never_cancelled`: a dispatch persisted `Reconciling`, then failed a read (outcome `unknown`); the cancel refuses `transfer_dispatched` with nothing persisted and the guard still held.
  10. `dd009_a_replayed_cancel_reads_the_dispatch_before_requesting_cancellation`: a cancel whose first read failed is replayed after the dispatch persisted; the replay skips the act-level check (its action record exists), so its own first read refuses before cancellation is requested.
  11-13. R2, R3 and R1 (above). R2 and R3 race a work thread against the cancel at an exact store operation; each wait is bounded (60 s), and a failed side drops its hooks, so a regression fails instead of hanging.
  14. `dd009_a_transfer_acts_only_from_the_command_line_over_its_store` (tokio, the REST fixture): `work --operation` and `cancel` without the store, and the REST cancel route, refuse `transfer_cli_only` before anything is persisted; the work of a non-transfer over the store refuses `operation_request_invalid`.
  15. `cli_transfer_verbs_take_the_targets_store_only_where_they_act_on_it`: the parser rows (the flags only on the four verbs, a missing or partial pair, an unreadable target file), all before the admin directory or a store is touched.
  - In `tenant_provisioning::transfer::tests`: `dd009_a_coordination_store_has_one_canonical_id` (case, default port, trailing slash, the public endpoint, the container fallback) and `dd009_a_transfer_verb_connects_only_the_target_file_it_is_given` (the connected store ID and prefix).
  - In `tests/server_cli.rs`: `tenant_deployment_transfer_verbs_take_no_ambient_shared_key`, a subprocess with `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` set: without `--authority-shared-key-file` an emulator target is refused (`emulator_shared_key needs a shared key file`); with it, the command reaches the admin-directory check.
  - The phase test `the_served_operation_phases_are_exactly_those_rendered` now iterates every transfer standing.
- **Red.** A compiling scaffold (`scaffold-d23-verbs.ps1`, edits SC1-SC10) wired the verbs but neutralized each check and effect of this slice: SC1 `check` reads nothing; SC2 `reserve` neither checks the generation nor sets the twin; SC3 no dispatch check (act, cancel, seal); SC4 the cancel never fences the guard; SC5 every target gets the legacy text; SC6 a transfer cancels like any operation; SC7 the work of a transfer goes to the worker; SC8 no verb takes the store flags; SC9 the store ID as the file spells its endpoint; SC10 the control store's connector, with its ambient key. Every file was restored and SHA-256 checked.
  - Lib (`d23-verbs-red.txt`): 1 passed (the pin, test 7), 15 failed:
    - test 1: the text lacks "whether or not it is still running" (SC5);
    - tests 2, 3: `unwrap_err()` on `Ok` (SC1: accepted);
    - test 5: "no slot and no twin", the control state at generation 2 (SC2 reserved);
    - test 6: `left: None`, `right: Some(DisposableV1)` (SC2);
    - tests 8 and 13 (R1): the guard `Held`, not `Released` (SC4);
    - tests 9, 10 and 12 (R3): `unwrap_err()` on `Ok` (SC3: the cancel went through);
    - test 11 (R2): a racing thread panicked (SC3: the seal went through);
    - test 14: `left: (200, None)`, `right: (409, Some("transfer_cli_only"))` (SC6);
    - test 15: `--authority-shared-key-file` "is not an option of this command" (SC8);
    - the two `transfer::tests`: `HTTP://LocalHost:10000/...` against `http://localhost:10000/...` (SC9).
  - Test 4, written after the first red with the same scaffold (`d23-verbs-red-names.txt`): "another prefix: nothing was written" (SC6: the cancel persisted its action record before `transfer::cancel` refused).
  - `server_cli`, SC10 alone (`d23-verbs-red-cli.txt`): the command connected with the ambient key and reached `--admin-dir must be an existing admin directory`.
- **Green.** `-- transfer_verbs:: tenant_provisioning::transfer::tests::`: 17 passed, 0 failed; `server_cli` `tenant_deployment_transfer_verbs_take_no_ambient_shared_key`: passed.
- **Mutants** (`mutations-d23-verbs-1.ps1` and `-2.ps1` with `mutate2.ps1`, in the side worktree detached at `3850c547`, `-j 4`; selector `-- server::tenant_provisioning server::control_state server::failover`, base 933 passed). 30 mutants; 27 killed. V8 and V32 survived, and their strengthened forms (V8b, V32b) are killed; V17 is equivalent.

  | ID | Mutation | Killed by (`transfer_verbs::` unless named) |
  |---|---|---|
  | V1 | `check` admits an unmarked authority | `dd009_a_legacy_target_is_refused_before_anything_is_written` |
  | V2 | `check` skips `names` | `dd009_a_transfer_names_exactly_the_authority_it_read` |
  | V3 | `check` skips the installation, scope and lineage comparison | the same |
  | V4 | `reserve` skips the lifecycle generation check | `dd009_a_transfer_from_a_stale_report_reserves_nothing_and_withdraws` |
  | V5 | `reserve` never sets the twin | `dd009_only_the_transfer_reserve_sets_the_twin_and_nothing_unsets_it`, `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` |
  | V6 | the transfer's `work` command writes the twin first | `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch`, `dd009_work_and_cancel_act_only_over_the_authority_the_transfer_names`, `dd009_work_and_cancel_never_write_the_twin` |
  | V7 | the cancel writes the twin first | `dd009_a_dispatch_persisted_during_the_cancellation_request_keeps_custody`, `dd009_work_and_cancel_never_write_the_twin` |
  | V8 | the withdrawing CAS drops the tenant's mark | survived: `keep_writer_profiles` puts every published mark back into every control-state CAS. V8b, the same with that restore disabled, is killed by `control_state::tests::dd009_a_writer_profile_mark_is_permanent` and `dd009_only_the_transfer_reserve_sets_the_twin_and_nothing_unsets_it` |
  | V30 | `mark_writer_profile` refuses an uncancelled transfer slot | 12 tests: every one that reserves a managed transfer |
  | V15 | `act` skips `names` for a transfer cancel | `dd009_work_and_cancel_act_only_over_the_authority_the_transfer_names` |
  | V16 | `transfer::work` skips `names` | the same |
  | V17 | `transfer::cancel` skips `names` | equivalent: its only caller, `act`, runs `names` first (V15) |
  | V23 | the store ID is the endpoint as written | `transfer::tests::dd009_a_coordination_store_has_one_canonical_id`, `transfer::tests::dd009_a_transfer_verb_connects_only_the_target_file_it_is_given` |
  | V28 | `request_cancel` no longer withdraws an unreserved transfer | `dd009_a_transfer_from_a_stale_report_reserves_nothing_and_withdraws` |
  | V29 | the action's withdrawal path omits a transfer | the same |
  | V9 | the seal's `check_cancellable` removed | R2 (`dd009_a_dispatch_persisted_after_the_cancels_reads_keeps_the_slot_and_t_cannot_land`) |
  | V10 | the cancel's first read removed | `dd009_a_replayed_cancel_reads_the_dispatch_before_requesting_cancellation` |
  | V11 | the cancel's second read removed | R3 (`dd009_a_dispatch_persisted_during_the_cancellation_request_keeps_custody`) |
  | V12 | `act`'s read removed | R2, `dd009_a_dispatched_transfer_is_never_cancelled`, the replayed cancel |
  | V13 | the cancel never fences the guard | R1, R2, `dd009_a_report_the_authority_outran_is_never_acknowledged` |
  | V14 | `act` admits a transfer cancel without the store | `dd009_a_transfer_acts_only_from_the_command_line_over_its_store` |
  | V18 | the `work` of a transfer goes ahead without its store | the same |
  | V19 | the store goes ahead on the `work` of another kind | the same |
  | V20, V21 | phase two publishes, or validates, the legacy text | 17 each, 9 of them in `failover::operations::phase_two` |
  | V22 | `render_for` always renders the legacy text | `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` |
  | V25 | no dispatch is `unknown` | `dd009_a_report_the_authority_outran_is_never_acknowledged` |
  | V26 | `Landed` is `unknown` | `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` |
  | V27 | `Dispatched` or an unreadable stage is `blocked` | R1, `dd009_a_dispatched_transfer_is_never_cancelled` |
  | V31 | the status's `Claimed` standing removed | `dd009_a_report_the_authority_outran_is_never_acknowledged` |
  | V32 | the status's after-dispatch `cancelling` arm removed | survived at `3850c547`; V32b, the same arm over decision 28's standings, is killed at `473c97ff` (below) |

  V25 and V27 pin the classification as it stood at `3850c547`; review 69104bc4 F2 replaced it (`473c97ff`, mutants F2-M1 to F2-M4 below).
- **Validation at `3850c547`.** Full lib: 3253 passed, 0 failed, 10 ignored (`d23-verbs-fulllib-3850.txt`). An earlier full run while two other sessions were building failed `server::gateway_mode::tests::gateway_shared_pool_ignores_epoch_header` with a 504 (`d23-verbs-fulllib.txt`, 3251 passed); it passes in the clean run at the same commit, and this branch does not edit `gateway_mode.rs`, so no action (HA-COORD). Clippy 1.100: clean (`d23-verbs-clippy.txt`).

### Decision 28: a headless transfer ends at T (`11e07e4a`)

- **Basis.** Decision 28 and its conditions (a)-(e); the approved `aca.rs` arms and their conditions; the approved order of the end (seal, then guard, then slot) with its mutants and the tenant-and-operation scope; and review 69104bc4 F1's cases (all HA-COORD 2026-12-02, under the user's delegation; recorded in docs `02d7f14f`).
- **Change.**
  - `tenant_provisioning.rs`: `TerminalOutcome::Transferred { transfer_receipt }`. The seal's transfer arm covers only a reserved, uncancelled `Transfer` slot with no receipt, of an unrouted tenant. It reads the phase two again (`transfer::landed`) and seals `Transferred` only when T settled `Landed` in a sealed `TransferPrepared` record whose expected record had no head; the receipt is the SHA-256 of those exact bytes. Anything else refuses `operation_not_terminal`, so a head-bearing or routed transfer keeps its slot for the suffix (decision 23(f)). An `Uncertain` step in the operation journal still refuses every seal (`cleanup_pending`). `release` reads T again inside its CAS closure, on every attempt.
  - `control_state.rs`: `release_lifecycle` admits `Transferred` only for this operation's uncancelled `Transfer` reservation with no control-state receipt, for an unrouted tenant, when the T read in that CAS attempt names this operation and this slot's lifecycle generation and its receipt equals the terminal's `transfer_receipt` (decision 28(a)).
  - `failover_lifecycle.rs`: `sealed` also says whether T was headless, and `Stage::Landed` carries it.
  - `transfer.rs`:
    - `landed`: the phase two read now. Only this read mints a `TransferLanded` (operation, the target's lifecycle generation, phase-two ID, epoch, receipt, headless); it is never stored or deserialized, so the seal and the release each act on a read of their own.
    - `finishable`: an uncancelled transfer slot without a receipt, of an unrouted tenant, whose T landed headless and is journaled in the operation journal with that receipt.
    - `end`: `names`, the seal (which must be `Transferred`, else `operation_terminal_conflict`), then this operation's guard released on the target, by tenant and operation (`WriteEnabled` to `Released`; a guard another operation holds refuses `lifecycle_guard_held`), then the slot. Each step is idempotent.
  - `admin.rs`: `work_transfer` records T, then ends a finishable transfer in the same invocation, and reports `journal_recorded` and `ended`. A work that finds T already landed and journaled only ends it: no claim and no T. The status has two more standings, `LandedHeadless` and `Unrecorded`; `Transferred` renders the existing phase `succeeded` (decision 28(b)).
  - `tests/admin_tools.test.cjs` (`82cf6ccb`): the parity test lists `transferred` among the `TerminalOutcome` variants and keeps the terminal phases `cancelled`, `retired` and `succeeded` (decision 28(b)). At `11e07e4a` to `f4ac40fb` it failed (the actual outcomes ended with `transferred`); there is no `src/dashboard` edit, and `git merge-tree` of `82cf6ccb` with the UI task's `d7b37d6a` is clean.
  - `aca.rs`, the two approved compile-forced arms and nothing else: the activation-anchor lookup refuses `Transferred` (`mismatch`, like `Retired`), and `terminal_ready` admits it (`Ok(())`: its evidence is the sealed phase two that the seal and the release read again; there is no cloud step).
- **The order of the end (slice E ruling D8: terminal, then guard, then slot).** `bind_target` admits only an absent or `Released` guard, and `check_write_enable` refuses only `Held`. So releasing the guard after the seal never blocks the successor, which keeps writing across `WriteEnabled` to `Released`. Releasing the slot last means the tenant's next transfer can reserve only once the guard is released, so its `bind_target` succeeds. Releasing the slot first would let the next transfer reserve and then fail `bind_target` on a guard still `WriteEnabled` (mutant D28-G2). A guard released before the seal would end custody of an operation that may never seal (D28-G3).
- **Compatibility (decision 28(c)).** A reader older than this commit refuses a terminal or control-state record holding `Transferred` (the tagged enums deny unknown variants), which fails closed. As for `writer_profiles`, every control-state reader must be upgraded before any managed lifecycle record exists.
- **Residuals.**
  - A refused journal entry after T: the work exits 1 saying T landed unrecorded; T stays landed, the slot stays held, nothing is sealed and the guard stays write-enabled for the successor. Only the attempt that sent T can record it, so a fresh attempt is refused (`actuator_fence_unproven`) with nothing written; decision 23(e)'s resume settles it (`dd009_t_landed_but_unrecorded_keeps_the_slot_held`).
  - An interrupted end (the seal, the guard release or the slot release refused once): exit 1 with T landed and journaled and every earlier step done; any later work, by any attempt, finishes the end with no claim and no T (`dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t`).
  - A cancellation requested after T (slice E ruling D5): `dd009_a_cancellation_requested_after_a_headless_t_keeps_the_slot_held` (`f4ac40fb`). The work hands over and journals T and does not end; later works refuse `lifecycle_cancellation_requested` and the cancel `transfer_dispatched`; nothing is sealed or released.
  - A head-bearing or routed transfer stays held after T until slice E's suffix.
- **Tests** (`transfer_verbs::` unless named):
  1. `dd009_a_headless_transfer_ends_at_t_and_frees_the_tenant`: one work lands T at E=2 with neither head nor base, journals it, seals `Transferred` with the digest of the sealed phase-two bytes, releases the guard and then the slot; the status is `succeeded` with its `next_step`; retries by the same or a fresh attempt refuse `operation_terminal` with nothing written; the tenant's next transfer reserves generation 2 and ends the same way at E=3.
  2. `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` (`Lab::managed()`, head-bearing): the slot stays held, the guard `WriteEnabled`, `ended: false`, and the seal refuses `operation_not_terminal`.
  3. `dd009_a_routed_tenants_transfer_keeps_its_slot_for_the_suffix`: headless but routed, so held.
  4. `dd009_t_landed_but_unrecorded_keeps_the_slot_held` and 5. `dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t` (the residuals).
  6. `dd009_the_end_never_releases_a_guard_another_operation_holds`: the guard is rebound to another operation after T; the end refuses `lifecycle_guard_held` with that guard untouched and the slot held.
  7. `dd009_headless_transfer_releases_only_exact_transferprepared_bytes`: after the seal, ten rows each edit the control state, the sealed terminal or the sealed phase two raw, and the release refuses with nothing written and the slot held: a routed tenant, a route receipt on the slot, a cancellation requested, another kind, a successor lifecycle generation, a foreign `transfer_receipt` in the terminal, other phase-two bytes (the same record re-serialized), the phase two restored to its `Reconciling` bytes or deleted (each `operation_terminal_conflict`), or malformed (`transfer_refused`). The unedited release goes through.
  8. `dd009_a_transferred_release_reads_t_again_on_every_attempt`: a release CAS that loses once reads T again on its retry (a cached read is the decision-28(d) mutant).
  9. `dd009_only_a_settled_landed_headless_t_seals_transferred`: before T and while T is dispatched but unsettled, the seal refuses `operation_not_terminal` with nothing written; a T step the operation journal holds `Uncertain` (its settle refused after T landed) holds the seal (`cleanup_pending`), with T landed and the slot held.
  10. `tenant_provisioning::tests::...::dd009_a_slot_a_transfer_released_anchors_nothing`: after a released transfer, a reader change refuses `readers_unanchored` before any cloud call (`aca.rs` arm 1).
- **Red** (`scaffold-d28.ps1`): SC1 the seal never decides `Transferred`; SC2 nothing is finishable; SC3 the work never ends a transfer, and a refused journal entry is reported only in `journal_recorded`. With it (`d28-red.txt`): 18 passed, 7 failed, all behavioural: tests 1, 4, 5, 6, 7, 8 and 9 (for example `ended`: `left: false`, `right: true`; the release refused `operation_not_terminal`). Tests 2, 3 and 10 pin behaviour that already held.
- **Mutants** (`mutations-d28-1.ps1` to `-4.ps1`, two side worktrees on `Q:` targets, `-j 4`; selector as above; base 947 passed at `11f15d17` and 951 at `473c97ff`).

  | ID | Mutation | Result (`transfer_verbs::` unless named) |
  |---|---|---|
  | M1 | `release_lifecycle` skips the routed check | killed: `dd009_headless_transfer_releases_only_exact_transferprepared_bytes` |
  | M2 | skips the slot-receipt check | equivalent: a published slot receipt needs the tenant's route, so the routed check (M1) refuses first. M1M2, both removed, is killed by the same test's slot-receipt row |
  | M3 | admits a cancelled slot | killed: the same |
  | M4 | admits any kind of slot | killed: the same |
  | M5 | skips the digest equality | killed: the same, `dd009_a_transferred_release_reads_t_again_on_every_attempt` |
  | M6 | reads T once, outside the CAS closure (the cached digest) | killed: `dd009_a_transferred_release_reads_t_again_on_every_attempt` |
  | M7 | skips the lifecycle generation | killed: `dd009_headless_transfer_releases_only_exact_transferprepared_bytes` |
  | M8 | skips the operation match | equivalent: `landed` is read for the sealed operation's own intent, so it always names it |
  | M9 | admits a missing T (`is_none_or`) | killed: `dd009_headless_transfer_releases_only_exact_transferprepared_bytes` |
  | S1 | the seal admits a head-bearing T | killed: `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` |
  | S2 | the seal admits a routed tenant | killed: `dd009_a_routed_tenants_transfer_keeps_its_slot_for_the_suffix` |
  | S3 | an `Uncertain` step no longer refuses a `Transferred` seal | killed: `dd009_only_a_settled_landed_headless_t_seals_transferred` |
  | A1 | `aca.rs` arm 1 falls through like `Succeeded` | equivalent: the `Succeeded`-only let-else after it refuses every other outcome |
  | A1b | arm 1 yields an anchor (a receipt made from the current route) | killed: `tenant_provisioning::tests::...::dd009_a_slot_a_transfer_released_anchors_nothing` |
  | A2 | `aca.rs` arm 2 refuses (`cleanup_pending`) | killed: 5, including `dd009_a_headless_transfer_ends_at_t_and_frees_the_tenant` |
  | G1 | the end never releases the guard | killed: 3, including test 1 |
  | G2 | the slot is released before the guard | killed: `dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t`, `dd009_the_end_never_releases_a_guard_another_operation_holds` |
  | G3 | the guard is released before the seal | killed: `dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t` |
  | G4 | the guard is released by tenant only (whoever holds it) | killed: `dd009_the_end_never_releases_a_guard_another_operation_holds` |
  | F1 | `finishable` skips the journal | killed: `dd009_t_landed_but_unrecorded_keeps_the_slot_held` |
  | F2 | `finishable` admits a head-bearing T | killed: 4, including test 2 and a seed publication test |
  | F3 | `finishable` admits a routed tenant | killed: `dd009_a_routed_tenants_transfer_keeps_its_slot_for_the_suffix` |
  | F4 | `finishable` admits a cancelled slot | survived at `11f15d17`; replayed as F4r against `f4ac40fb` (below) |
  | W1 | a refused journal entry is reported, not refused | killed: `dd009_only_a_settled_landed_headless_t_seals_transferred`, `dd009_t_landed_but_unrecorded_keeps_the_slot_held` |
  | W2 | a refused end is reported, not refused | killed: 4 |
  | W3 | the work never finishes an interrupted end | killed: 2 |
  | R1 | the status arm of a sealed `Transferred` whose slot is still held removed | killed: `dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t` |
  | R2 | the `LandedHeadless` `next_step` removed | killed: the same |
  | R3 | the `Unrecorded` `next_step` removed | killed: `dd009_t_landed_but_unrecorded_keeps_the_slot_held` |
  | R4 | an unrecorded T shows as recorded | killed: the same |
  | R5 | a headless T shows as head-bearing | killed: `dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t` |
  | V32b | the after-dispatch `cancelling` arm removed | killed: R2 |
  | F5a | the seal's `check_cancellable` for `Cancelled` removed | killed: R2 (`dd009_a_dispatch_persisted_after_the_cancels_reads_keeps_the_slot_and_t_cannot_land`) |
  | F5b | the dispatch's owner check after persisting `Reconciling` removed | killed: 12, among them `phase_two_rechecks_proofs_after_uncertainty_is_journaled` and R1 to R3 |

  Decision 28(d)'s six mutants are M1 (a routed tenant), M1M2 (a control-state receipt), M3 (a cancelled slot), M4 (a non-`Transfer` slot), M5 (no digest equality) and M6 (a cached `TransferPrepared` digest); all six are killed. Review 69104bc4 F1's mutants are M5 (any receipt), M6 (no reread), M7 (no generation match), M3 and M1. F5a and F5b are the review's F5 mutants on the domain guard (the seal hook and the owner check after `Reconciling` persisted), so no proof type was added, as ruled.

### Review 69104bc4 F2: a work reports `blocked` only when no T can follow (`473c97ff`)

- **Finding.** A work that does not hold the operation's claim sampled the phase two before the claimant dispatched T and reported `blocked`, while the claimant could still land T (reproduced by the reviewer with two CLI processes).
- **Change.** `admin::outcome_of(stage, no_t_follows)`: `Landed` is `transferred`; `Absent` or `NotDispatched` is `blocked` only when `transfer::no_t_follows` holds, else `unknown`; `Dispatched` or an unreadable stage is `unknown`. `no_t_follows(ops, intent, attempt)` holds when the operation is sealed `Cancelled` (a released slot implies a sealed terminal) or this attempt is the operation's claimant: only the claimant dispatches T (OD-002), and it stopped. `docs/HA-ACA.md`'s outcome table says the same.
- **Tests:** `dd009_a_work_that_lost_the_claim_reports_unknown_while_the_claimant_may_send_t` (two workers: the claimant pauses just before persisting `Reconciling`, the loser's last read sees `not_dispatched`, then the claimant lands T); `dd009_a_work_that_lost_the_claim_before_its_phase_two_existed_reports_unknown` (the same before the phase two exists: `absent`); `dd009_a_work_reports_blocked_only_when_no_t_can_follow` (eight rows of stage and proof); and the sealed-`Cancelled` refusal in `dd009_a_report_the_authority_outran_is_never_acknowledged` stays `blocked`.
- **Red** (`scaffold-f2.ps1`, the classification as at `3850c547`): the three new tests fail with `left: "blocked"`, `right: "unknown"` (`f2-red.txt`).
- **Mutants:** F2-M1 (any claimant counts as this one) killed by the two race tests; F2-M2 (a sealed `Cancelled` does not count) killed by `dd009_a_report_the_authority_outran_is_never_acknowledged`; F2-M3 (`Dispatched` or unreadable is `blocked`) killed by 3; F2-M4 (no dispatch is always `blocked`) killed by 3.

### Review 69104bc4 F3: the store ID names the path the connection reads (`473c97ff`)

- **Finding.** The connector sends every request under the endpoint as written (`{endpoint}/{container}/{blob}`), while the store ID was derived from the parsed endpoint. `http://127.0.0.1:P/devstoreaccount1` and the same with a final backslash got the same ID, but the second sent requests to `/devstoreaccount1//coord/...`.
- **Change.** `failover_lifecycle::store_id` refuses an endpoint whose joined path differs from the canonical one (`Url::parse` of `{endpoint}/{container}/` against `{id}/`): "the authority endpoint does not name one path: write it as {canonical}" (`invalid_target`). Accepted spellings keep their ID: case, a default port, a trailing slash and dot segments reach the same path. `Authority::connect` derives the store ID from the captured target-file bytes before connecting; the re-read check after connecting stays. Residual: `connect_explicit` still re-reads the file path (an A-B-A window between two reads with the same bytes); the optional single-buffer connect was not taken, since the bytes are compared after the connection.
- **Tests:** rows for a final backslash, a final `/\` and a final space in `transfer::tests::dd009_a_coordination_store_has_one_canonical_id`; and `transfer::tests::dd009_the_store_id_names_the_path_the_connection_reads`, a loopback HTTP fixture that answers 404 and records every request path: each accepted spelling sends `GET /devstoreaccount1/coord/p/authority.json` under the ID it names, and each refused spelling sends nothing.
- **Red** (`scaffold-f3.ps1`, the ID from the parsed endpoint alone): both fail (`f3-red.txt`). **Mutant** F3-M1 (the joined-path check disabled): killed by both.

### Review 69104bc4 F4 (ac151bd1 F2): an unknown T read back unchanged is unresolved (`f1ded332`)

- **Change.** After a transfer PUT with an unknown outcome, `AuthorityStore::transfer_exact` answers `Unresolved` while the read-back version is still the one T is conditioned on (the pending request may yet land), and `Lost` only once another version replaced it; a refused precondition stays `Lost`. The production adapter maps `Unresolved` to `Indeterminate`, which dispatch settles through reconcile as before.
- **Tests:** `authority::tests::transfer_exact_writes_only_the_exact_successor` (delayed completion: `Unresolved`, then the pending conditional PUT lands; replaced version: `Lost`, and the pending PUT conflicts) and `dd009_the_production_adapter_maps_each_store_outcome` (now `Indeterminate`).
- **Red** (`scaffold-f4.ps1`, as at `3850c547`): both fail (`f4-red.txt`: `left: Err(Conflict)`, `right: Err(Indeterminate)`). **Mutant** F4-M1 (the unchanged-version arm removed): below.

### Review ac151bd1: the domain guard and tests 1, 2, 4, 5 and 6 (`908e7f3f`, `f4ac40fb`)

- **Item 1 (F1, the domain guard).** As ruled after review 69104bc4 (F5), the seal hook stays unconditional for a transfer and no proof type is added; F5a and F5b above kill its removal and the removal of the owner check after `Reconciling` persisted. Test 2 pins the action layer.
- **Item 4 (F5, the guarantee).** `docs/HA-ACA.md` (`473c97ff`) states the guarantee as fencing on ownership checks, no authority CAS by the old epoch after T, and no new grant after an observed cancellation; it says the old process may still run.
- **Tests** (`transfer_verbs::`):
  - 1. `dd009_work_acknowledges_with_the_requests_acknowledgement_only`: a request whose acknowledgement names another report ID, epoch or revision, while the authority stays as reported, is reserved, but its work refuses `transfer_acknowledgement_mismatch` (`blocked`) with no T, twice; a fresh report still describes the authority as reported, so nothing re-acknowledges.
  - 2. `dd009_an_https_cancel_of_a_transfer_changes_nothing_at_any_stage` (tokio, the REST fixture): at `not_dispatched`, `dispatched` and `landed`, the HTTPS cancel returns 409 `transfer_cli_only` and leaves every object of both stores unchanged.
  - 4. `dd009_the_slot_binding_adapter_and_handoff_agree_on_one_transfer`: `ControlSlots`, the persisted payload and binding, the adapter and the handoff together. Unedited, the work lands T and hands over. A successor generation or another request digest on the slot refuses `lifecycle_slot_unavailable`, another prefix in the binding `lifecycle_target_mismatch`, and another operation on the slot `lifecycle_slot_foreign`, each before anything is written.
  - 5. `dd009_after_the_handoff_one_successor_claims_and_the_old_writer_is_fenced` (in process): after the handoff, the real `AuthorityStore::claim` at E=2 succeeds once; a competing claim of the same version, the old claim's `verify_writer` (`Fenced`) and the old writer's head CAS on the version it last read are refused, with nothing written.
  - 6. `dd009_a_transfer_competes_for_the_slot_with_a_reader_change_and_a_retirement`: transfer against set-readers and against retire, each in both orders; the second reservation refuses `lifecycle_reserved` and the slot stays the first operation's.
  - Test 7 is decision 28's (above); test 8 (legacy byte goldens) moved to the docs owner; test 9 is covered by R1 to R3.
  - D5. `dd009_a_cancellation_requested_after_a_headless_t_keeps_the_slot_held` (`f4ac40fb`), above.
- **Mutants** (`mutations-d28-5.ps1` at `908e7f3f` and `-6.ps1` at `f4ac40fb`; selector also `server::authority`; base 978 passed at `908e7f3f`).

  | ID | Mutation | Result |
  |---|---|---|
  | RV1 | `acknowledged` takes the report ID, epoch and revision from the report read again | killed: test 1, test 2, `dd009_a_report_the_authority_outran_is_never_acknowledged` |
  | RV2 | `act` admits a transfer cancel without the store | killed: test 2, `dd009_a_transfer_acts_only_from_the_command_line_over_its_store` |
  | RV4a | `ControlSlots` accepts a binding by tenant only | killed: test 4, `failover::operations::phase_two::tests::lifecycle_tests::dd009_control_slots_refuse_every_doubt_as_unavailable` |
  | RV4b | `check_slot` skips the target comparison | killed: test 4, `lifecycle_tests::dd009_a_holder_owns_and_transfers_only_the_target_it_bound`, `lifecycle_tests::dd009_lifecycle_owner_must_be_exact_before_any_effect` |
  | RV5a | `hand_over` skips the write enable | killed: 9, among them test 5, `lifecycle_tests::dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims` and `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch` |
  | RV5b | `check_writer` admits any claim | killed: test 5 and six `authority::tests` (among them `verify_writer_fences_on_new_epoch`) |
  | RV6a | a held slot admits a transfer | killed: test 6, `control_state::tests::dd009_a_transfer_reserves_a_routed_or_unrouted_tenant` |
  | RV6b | a held slot admits every kind but a transfer | killed: test 6, `tenant_provisioning::tests::reservation_serializes_operations_per_tenant` |
  | F4-M1 | `transfer_exact` answers `Lost` for an unchanged version | killed: `authority::tests::transfer_exact_writes_only_the_exact_successor`, `lifecycle_tests::dd009_the_production_adapter_maps_each_store_outcome` |
  | F4r | `finishable` admits a cancelled slot (D28-F4 replayed) | killed: `dd009_a_cancellation_requested_after_a_headless_t_keeps_the_slot_held` (the later work seals into `operation_not_terminal` instead of refusing `lifecycle_cancellation_requested`) |

### Validation of this push (`82cf6ccb`, code as at `f4ac40fb` plus the node test)

- Full lib at `f4ac40fb` (`push-f4ac-fulllib.txt`): 3296 passed, 0 failed, 10 ignored (`push-f4ac-fulllib-2.txt`). A first run while the mutant batches were building failed three `server::gateway_mode` tests on timeouts (504 or 503 for 503 or 202; `push-f4ac-fulllib.txt`, 3293 passed); `server::gateway_mode` alone then passed 55 of 55 at the same commit, and this branch does not edit `gateway_mode.rs`.
- Clippy 1.100 (`--workspace --all-targets --all-features -- -D warnings`): clean at `82cf6ccb` (`push-82cf-clippy.txt`). `cargo fmt --check`: clean.
- `tests/server_cli.rs` `tenant_deployment_transfer_verbs_take_no_ambient_shared_key` (F3 changed `Authority::connect`): passed (`push-82cf-server-cli.txt`). `graph_surface_parity`: 7 passed (`push-82cf-parity.txt`).
- `node --test tests/admin_tools.test.cjs`: 1 passed (after `82cf6ccb`). `tests/api_reference.py` (952 items), `tests/openapi_contract.py`, `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass. Since `3850c547` this branch changed no surface file: `src/openapi.json` and `tests/graph_surface_parity.rs` differ only by HA's merged S3 and S4 lines, and `site/`, `src/dashboard/` and `docs/API.md` are unchanged.
- `guard.rs` is unchanged since `3850c547`, so `server_guard_differential` was not re-run.

### Seed-publish integration (`9d105054`, merged at `481948b2`; `a813042f`)

- **Basis.** Decision 23.3(b) item 1 (the seed-publish facade), moved to pool plan `f25a0b82` and delivered as `9d105054` on HA `b417e420` (its evidence: `dd009-seed-publish.md`), with rulings R1 (no writer-ID input) and R2 (the ordinary baseline protocol). The coordinator's integration asks (HA-COORD 2026-12-02): merge it and review it as owner, add its runbook rows, skip its `NOT_FROM_PANEL_ROUTES` lines, add test 6's transfer end-to-end cases, and amend 23.3(b) with R1 (done above).
- **Merge.** `481948b2` merges `9d105054`, and with it HA `b417e420` (batch 21), cleanly: the facade adds only `seed/bootstrap.rs`, `seed/bootstrap_tests.rs`, three module lines in `seed.rs` and its record, and batch 21 touches no file the slices above edit.
- **Owner review of `seed/bootstrap.rs`.** No change requested.
  - Admission is complete before any remote write. The policy capture is checked and the seed is run or verified first. The record is created only from the seed's lineage with the marker (a concurrent creation is read back and checked), and the identity check covers installation, scope, lineage and marker. Recovery is taken only for `Serving` with a head and no base. Then a writer refuses `seed_publish_claimed`, a base or head `seed_publish_base_present`, and anything but `Recovering` `seed_publish_receipt_mismatch` (as reviewed; the seed review's B1, `2e81f7e5`, later put the base check first, so a base refuses `seed_publish_base_present` even under a writer, and `seed_publish_claimed` is only a claimed, headless, base-free record).
  - The guard is read (`check_write_enable`), never written, before the single claim; a `Lost` claim is `seed_publish_claimed` and every other error propagates (R1). Publication is authorized by `verify_writer` against that claim, so a T that lands after the claim fences it (the publication fails, and a rerun at E+1 starts again from an empty record).
  - Recovery never claims or republishes, and the receipt is create-only with a strict comparison on an existing one.
  - Note, no change: a claim lost to a concurrent T is also reported `seed_publish_claimed`, whose text says the authority is already claimed. That fails closed, and the rerun after the T publishes at E+1.
- **Runbook** (`docs/HA-ACA.md`, "Publish a seed to a managed target"): the facade's steps and outputs, that it is not a command until S2's wrapper, and the codes `seed_publish_claimed`, `seed_publish_base_present`, `seed_publish_receipt_mismatch`, `authority_identity_mismatch`, `lifecycle_write_disabled`, `seed_artifact_unverified` and `seed_configuration_unsupported`. `transfer_target_not_managed` is already in the transfer table. No `NOT_FROM_PANEL_ROUTES` entry: `tests/admin_tools.test.cjs` scans only the files that raise panel-reachable codes, and the `seed_publish_*` codes are raised only in `seed/bootstrap.rs`, so listing them would fail its "codes no longer raised" check.
- **Tests** (review ac151bd1 test 6, `transfer_verbs::`; `Lab::build_over` lets a test set up the target's authority, here with the facade itself):
  1. `dd009_a_published_seed_is_the_base_of_its_first_transfer`: seed-publish creates the managed authority from the seed's lineage and publishes the seed at E=1 (the receipt names the record's writer and head). The transfer verbs move it to E=2 with the seed head as the base, no writer, the lineage and marker kept; the slot stays held and writes are enabled. The seed publisher's claim is fenced, and a rerun of seed-publish refuses `seed_publish_base_present` with nothing written.
  2. `dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`: the first archive upload is refused, so seed-publish stops after its claim (E=1, a writer, no head or base); a rerun refuses `seed_publish_claimed` with nothing written. The transfer is headless, so it ends at T (E=2, sealed `Transferred`, guard released). Seed-publish then publishes at E=2 under a fresh claim whose writer ID the receipt names (R1), without writing the guard. A second transfer reserves generation 2 and moves the authority to E=3 with the seed head as the base, keeping its slot.
- **Red.** Both tests compose behaviour already implemented and tested on each side (the facade's 17 tests and the transfer verbs'), so they pass on first run; their mutants below show they detect a break in the composition.
- **Mutants** (`mutations-seed-1.ps1` at `a813042f`, selector `-- server::tenant_provisioning`; base 755 passed):

  | ID | Mutation | Result |
  |---|---|---|
  | SEED-M1 | `transfer::end` never releases the slot (the headless end refuses after the guard release) | killed by 5: both of test 6's (`dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`: the second transfer cannot reserve), `dd009_a_headless_transfer_ends_at_t_and_frees_the_tenant`, `dd009_a_transferred_release_reads_t_again_on_every_attempt`, `dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t` and `dd009_headless_transfer_releases_only_exact_transferprepared_bytes` |
  | SEED-M2 | seed-publish admits a claimed authority (the `writer_id.is_some()` refusal removed) | killed by 2: `dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again` (the rerun after the stop must refuse `seed_publish_claimed` with nothing written) and `bootstrap_tests::crash_after_claim_requires_headless_transfer_then_resumes_at_next_epoch` |
  | SEED-M3 | R1: the receipt names another writer than its claim generated | killed by 5: both of test 6's and `bootstrap_tests::{claim_unknown_requires_exact_readback_and_other_errors_propagate, happy_path_binds_seed_identity_head_and_create_only_receipt, valid_but_differently_bound_receipts_are_never_overwritten}` |

### CI: the name-lookup scan reads modules declared inside inline test modules (`5ceaf8a4`)

- **Ask.** Batch 24 (`6e2434c7`, carrying `324fb40c`) was red in CI 46998155548. `tests/server_name_lookup_scan.rs::no_server_code_looks_a_name_up_outside_the_guard` reported 28 `.reserved(` findings, all in `src/server/tenant_provisioning/admin/tests/transfer_verbs.rs`. The coordinator ruled: fix the scanner, not `ALLOWED` and not the test calls.
- **Cause.** The scan's module discovery (`module_declarations`) collected only out-of-line `mod x;` items at a file's top level. `admin.rs` declares `mod custody; mod transfer_verbs;` inside its inline `#[cfg(test)] mod tests { .. }`, so both files were scanned as server code; `custody.rs` passed only because it makes no flagged call.
- **Change.** `5ceaf8a4` sits directly on `324fb40c` and edits only `tests/server_name_lookup_scan.rs`:
  - Discovery descends into inline module bodies (`mod a { .. }`, with any visibility), never into function or other item bodies. An out-of-line module inside an inline module that is `cfg(test)` or `cfg(all(test, ..))`, directly or through an ancestor, is test-only. A non-test inline module keeps its files scanned.
  - Files resolve by Rust's rules: the declaring file's module directory plus the inline modules' names (`admin/tests/transfer_verbs.rs` or `.../transfer_verbs/mod.rs`), and a `#[path]` inside an inline module resolves there too. A top-level `#[path]` stays relative to the declaring file's directory.
  - Any visibility is read: a top-level `#[cfg(test)] pub(in ..) mod tests;` was missed before.
  - `ALLOWED` is unchanged and no rule is relaxed. The real tree now skips five more files, each reachable only from test code, and drops none (38 files before, 43 after):
    - `cloud_backup/tests/quarantine.rs` (inside `cloud_backup.rs`'s inline test module);
    - `tenant_provisioning/aca/evidence/tests.rs` (a top-level `#[cfg(test)] pub(in crate::server::tenant_provisioning) mod tests;`);
    - `admin/tests/custody.rs` and `admin/tests/transfer_verbs.rs`;
    - `seed_tests/create/publication/filerest.rs` (inside an inline module of the test-only `seed_tests.rs`).
- **Red first** at `324fb40c` with the new self-test added (`scanfix-red.txt`): `files_declared_inside_inline_test_modules_are_test_only` failed (`left: []`), and the real-tree test failed with the `transfer_verbs.rs` findings.
  - The self-test covers the four asked cases: `#[cfg(test)] mod tests { mod x; }` (x and x's own child are test-only); `mod inner { mod y; }` (y is still scanned); depth, `#[cfg(test)] mod a { mod b { mod z; } }`; and a `#[path]` inside an inline `cfg(test)` module.
  - It also covers `cfg(all(test, ..))` and `cfg(any(test, ..))` inline modules in a `mod.rs` file, and a module declared in a function body, which is not descended into.
  - `module_declarations_carry_their_cfg_and_path` had pinned the missed descent. It now expects `#[cfg(test)] mod inline { mod hidden; }` to declare `hidden`, test-only and inside `inline`.
- **Green**: 23 of 23 (`scanfix-green.txt`), also on Rust 1.89.0 (`scanfix-189.txt`). Clippy 1.100.0 (`--test server_name_lookup_scan -- -D warnings`) and `cargo fmt --check`: clean.
- **Mutants** (`mutations-scan-1.ps1`, `cargo test --locked --test server_name_lookup_scan`; base 23 passed):

  | ID | Mutation | Result |
  |---|---|---|
  | SCAN-M1 | no descent into inline modules (the coordinator's mutant) | killed by 3: the real-tree test (`transfer_verbs.rs` flagged again), the new self-test and `module_declarations_carry_their_cfg_and_path` |
  | SCAN-M2 | no `cfg(test)` inheritance into an inline module | killed by the same 3 |
  | SCAN-M3 | an inline module passes on only its own `cfg`, not an ancestor's | killed by the new self-test (the depth case) |
  | SCAN-M4 | a `#[path]` inside an inline module resolves like a top-level one | killed by the new self-test |
  | SCAN-M5 | the inline modules' names are left out of the directory | killed by 2: the new self-test and the real-tree test |
  | SCAN-M6 | every inline module counts as test-only | killed by the new self-test (the still-scanned case) |

- **CI's suite** at `5ceaf8a4` (`cargo nextest run --locked --workspace --all-targets --all-features`, on Windows with `--test-threads 6` and `CARGO_PROFILE_DEV_DEBUG=0` for disk space; `scanfix-nextest.txt`): 5980 tests run, 5980 passed (18 slow), 29 skipped, in 1178 s. The scan's 23 tests are among them.

### Slice E0: the suffix facade, suffix-only ownership and the published signatures

- **Basis.** Ruling D10 on slice E's design report (`8e76c355`, `reports/6e3fe312cf804b7bba1b2bddea83e23a/ad2a4a36766543c3aaabb4982c6e4bb4.md`): S5 owns E0. It reconciles decision 28 and the verbs with the report's terms, declares the suffix facade and publishes the port signatures below. The pool then takes E1 and E5 (new files); S5 keeps E2, E4 and E6. The rulings applied are D1 C, D2 B, D3 B, D4 B, D5 B, D6 B, D7 C, D8 A, D9 B and D10 B.
- **What E0 changes.** Nothing sets the new state, so no production behaviour changes, and no suffix runs (D9).
  - **Module layout.** Each file is registered from an existing S5 file with `#[path]`:

    | Module | File | Declared in | Owner after E0 |
    |---|---|---|---|
    | `failover::operations::phase_two::lifecycle::suffix` (the facade) | `src/server/failover_suffix.rs` | `failover_lifecycle.rs` | E1 (pool) |
    | `…::suffix::contract` | `src/server/failover_suffix/contract.rs` | `failover_suffix.rs` | E1 |
    | `…::suffix::driver` | `src/server/failover_suffix/driver.rs` | `failover_suffix.rs` | E5 (pool) |
    | `tenant_provisioning::suffix_journal` | `src/server/failover_suffix/journal.rs` | `tenant_provisioning.rs` | E1 |
    | `…::lifecycle::resume` (E2, not yet declared) | `src/server/failover_lifecycle_resume.rs` | `failover_lifecycle.rs` | S5 |

    `suffix_journal` is a child of `tenant_provisioning`, so it shares the journal's private compare-and-swap, fence and high-water helpers (`update_journal_at`, `read_journal_at`, `read_mark`, `raise_mark`, `current`) rather than a second owner store (D1). New modules inside these files need an explicit `#[path]`: rustc resolves a plain `mod x;` in a file loaded through `#[path]` beside that file, not in a subdirectory. A `#[path]` is relative to the declaring file's directory: `failover_suffix/x.rs` from `failover_suffix.rs`, and plain `x.rs` from a file already in `failover_suffix/`. Each file under `operations` inherits `failover.rs`'s `#[allow(dead_code)]`, and `suffix_journal` inherits `tenant_provisioning`'s.
  - **Suffix-only ownership, persisted (D1).** `Journal` gains `suffix: Option<suffix_journal::SuffixState>`. It is written only when set, so a journal without a suffix keeps its exact bytes; a binary that predates the field refuses a journal that has it, which fails closed. `SuffixState` is strict, with the schema `vlite.tenant-deployment.transfer-suffix.v1` and the fields `schema`, `phase_two_id`, `lifecycle_generation` (L) and `transfer_receipt`. E1 may add fields, each optional, so a state written with these four still reads.
    - Once the state is set, every generic path refuses the operation with `operation_suffix_only` (409): `claim` (by its owner, by another attempt, and with an `ActuatorStopped` proof), `holds`, `record`, `record_fenced`, `observe_fenced`, `settle`, `settle_fenced` and the generic `seal`.
    - The guard's owner checks (`check_owner_transfer`, `check_owner_after_transfer`) read `holds`. So the prefix's grants, `transfer::work`'s step 1 and decision 28's `end` refuse a suffix-owned operation, and T never runs again.
    - Refusing a proven general takeover is deliberate. Production never builds `ActuatorStopped`, and an ARM step inside a suffix would need its own reviewed grant (D2: ARM always needs `ActuatorStopped`). No suffix step in v1 is an ARM step: the platform restarts the writer.
  - **No unit success.** The facade has `SuffixResult::{Pending(SuffixPending), Complete(ResolvedSuffixCompletion)}`.
    - `ResolvedSuffixCompletion`'s fields are private to the facade and its children: only the driver makes one (E5), and only the transfer seal takes it (E6).
    - `SuffixPending { reason: &'static str }` grants nothing. The durable Pending record is the journal's (E1).
    - The prefix's `Suffix::after_transfer` and `Driver::after_transfer` now return `Result<SuffixResult, Error>`, and the T8 tests' suffixes report Pending. That seam stays test-only until E5 replaces it with the suffix-owned entry, and E5 re-pins its T8 properties there (no T re-run; a cancellation refuses new work).
  - **Operator surface.** The runbook's transfer table (`docs/HA-ACA.md`) lists `operation_suffix_only`, and `failover_lifecycle.rs`'s `lifecycle_refusal` explains it. `tests/admin_tools.test.cjs` lists it in `NOT_FROM_PANEL_ROUTES`, edited on lines that merge cleanly with UI commit `d7b37d6a` (checked with `git merge-file`).
- **Reconciliation with decision 28 and the verbs.**
  - **One landed proof.** `tenant_provisioning::TransferLanded` (`transfer.rs`) is the report's opaque `TransferLanded`. Only `transfer::landed` makes one, from `stage()`: G4 `history` shows `Landed`, then `sealed()` reads the sealed `TransferPrepared` bytes back. It is never stored or deserialized and has no other constructor.
    - E2 adds the second path, the Reconciling settlement. It seals `Reconciling` to `TransferPrepared` only on an exact G4 `Landed`, reads the exact bytes back, then mints through the same read.
    - E2 also adds `TransferLanded::record()`, T's candidate record (E+1, base frozen, no writer), which `sealed()` will return beside the digest. Step 7 binds to that record, never to T's ETag.
  - **Two digests, never compared.** `TransferLanded::receipt()` is the SHA-256 of the exact sealed phase-two record bytes: decision 28's `transfer_receipt`, the operation journal's settled T step (`transfer::record`) and `SuffixState.transfer_receipt`. Phase two's `execution.terminal_digest` digests a defined tuple (`failover_phase_two.rs` `seal`, line 387, checked at line 505) and stays inside phase two.
  - **Generations.** L is `TargetBinding.lifecycle_generation` = `TransferLanded::lifecycle_generation()` = `SuffixState.lifecycle_generation`. It is never the control-state route generation A, the phase-two reservation generation or the journal fence.
  - **Verbs dispatch.** `work_transfer` runs decision 28's `finishable` and `end` first, else `transfer::work`, then `record`, then `finishable` and `end` again. E6 adds the suffix branch: an operation whose journal has a suffix, or whose T landed and cannot end under decision 28, resumes its suffix instead of calling `transfer::work`. Before E6, `transfer::work` on a suffix-owned operation refuses `operation_suffix_only` at step 1.
  - **D8.** Decision 28's `end` already runs terminal, then guard (by tenant and operation), then slot, each idempotent. E6's release follows the same order.
  - **D5.** `hand_over` refuses under a cancellation flag and `transferred` settles. A suffix claimed on a transfer cancelled after T may settle and persist Pending only.
- **Published signatures.** E1, E2, E5 and E6 build against these. Identifiers are binding; a parameter list may gain a context argument (an `&Objects`, a clock) if the owner records it here.
  - **E1 (pool)**, in `failover_suffix/journal.rs` (`impl Operations`) and `failover_suffix/contract.rs`:

    ```rust
    // journal.rs
    pub(in crate::server) struct SuffixPredecessor { /* private: attempt, fence, journal generation */ }
    pub(in crate::server) struct SuffixOwned { /* private: operation_id, Fence, SuffixState, cancellation_requested */ }
    impl SuffixOwned {
        pub(in crate::server) fn operation_id(&self) -> &str;
        pub(in crate::server) fn attempt(&self) -> &str;
        pub(in crate::server) fn lifecycle_generation(&self) -> u64;
        pub(in crate::server) fn transfer_receipt(&self) -> &str;
        pub(in crate::server) fn cancellation_requested(&self) -> bool;
    }
    impl Operations {
        pub(in crate::server) fn suffix_predecessor(&self, operation_id: &str) -> Result<SuffixPredecessor, ApiError>;
        pub(in crate::server) fn claim_suffix(&self, objects: &Objects, intent: &Intent, attempt: &str,
            landed: &TransferLanded, expected: &SuffixPredecessor) -> Result<SuffixOwned, ApiError>;
        pub(in crate::server) fn suffix_holds(&self, owned: &SuffixOwned) -> Result<(), ApiError>;
        pub(in crate::server) fn append_suffix_event(&self, owned: &SuffixOwned, event: &contract::SuffixEvent)
            -> Result<contract::EventRef, ApiError>;
        pub(in crate::server) fn read_suffix_events(&self, operation_id: &str) -> Result<contract::SuffixLog, ApiError>;
        pub(in crate::server) fn close_transfer_suffix(&self, owned: &SuffixOwned,
            completion: &ResolvedSuffixCompletion) -> Result<(), ApiError>;
    }
    // contract.rs: SuffixIdentity, SuffixEvent (LandedBound, HandoffConfirmed, ClaimObserved, FirstHeadObserved,
    // AdmissionConfirmed, ReaderPlanPrepared, RouteObserved, ReaderClosed, RoundClosed, PendingClassification,
    // QuarantineCommitted, CompletionResolved, SealPrepared), EventRef, SuffixLog, ReceiptRef, StartupBinding,
    // RouteBinding, VolumeRoundRef, SuffixCompletion.
    ```

    Required behaviour:
    - `SuffixPredecessor` is the journal owner and fence a resumer read. It is opaque, so a caller never builds a `Fence`.
    - `claim_suffix` admits only a `Transfer` intent whose `TransferLanded` names this operation. The tenant's slot must hold it (`kind` `Transfer`) at L. Decision 28's headless end must not apply (a headless T of an unrouted tenant refuses).
    - The journal's attempt and fence must still be `expected`'s: otherwise one of two concurrent resumers loses `actuator_fence_stale`, and never takes over the winner.
    - It sets the attempt and fence + 1 by compare-and-swap. Its first claim sets `suffix`; a later one keeps it byte-equal, and another receipt, L or phase-two operation refuses. Nothing clears it.
    - It raises the high-water mark and reads the journal back before returning the grant: no acting grant before the readback (R-M9).
    - A cancellation flag does not refuse the claim (D5: settling and Pending stay possible). `SuffixOwned` records the flag, and every acting method refuses it.
    - The suffix methods check their own ownership (`attempt`, fence, `suffix` present, not closed); generic `owned()` refuses them by design.
    - Events are immutable bounded payload objects under the operation's namespace. Their digest, sequence and parent digest enter the journal's fenced compare-and-swap, so a payload the committed journal does not index is not an event (E-M3).
    - The Pending decoder is independent of S6's classification decoder, with strict owned-string categories (`Missing`, `Unreadable`, `Invalid`, `Changed`, `Persistence`, `Capacity`). `image_quarantine::Unknown` is never persisted: its `Deserialize` always fails.
    - Bounds refuse, never truncate.
    - `close_transfer_suffix` closes the journal by compare-and-swap. It needs no step to be `Uncertain`, and it records the completion's digest in `SuffixState` for the seal to read back.
  - **E2 (S5)**, in `failover_phase_two.rs`, `transfer.rs` and the new `failover_lifecycle_resume.rs`:

    ```rust
    impl TransferLanded {
        pub(in crate::server) fn record(&self) -> &authority::Record;   // T's candidate: E+1, base frozen, no writer
        pub(in crate::server) fn phase_two_id(&self) -> &str;
        pub(in crate::server) fn epoch(&self) -> u64;
        pub(in crate::server) fn headless(&self) -> bool;
    }
    // transfer.rs: settles a dispatched T read-only and mints its TransferLanded; never reserves, reports,
    // acknowledges, prepares, dispatches, refreshes an observation or issues T. `pub(super)`: it takes the
    // module's `Authority`.
    pub(super) fn settle_landed(ops: &Operations, objects: &Objects, authority: &Authority,
        intent: &Intent) -> Result<Option<TransferLanded>, ApiError>;
    ```

    `Reconciling` settles only to an exact G4 `Landed`. An unchanged expected ETag stays indeterminate. The same E with other bytes is `Lost`, and a later non-candidate record is `Overtaken`; both remain Pending, never minted.
  - **E5 (pool)**, in `failover_suffix/driver.rs`. **Frozen** against E1 `e881bc10`, K3 with E3 and E3′ (HA `ab294867`) and E4 `5c2e2672`. The identifiers and parameter lists below are binding. E5 may add private helpers, test fakes and the additive accessors listed after the code. Each port returns typed evidence built from the existing verifiers, never a caller string. No port gets a production constructor before D9's prerequisites, so E5's tests fake every port.

    ```rust
    use crate::server::{control_state, reader_apply::closure};
    use crate::server::tenant_provisioning::{Operations, SuffixOwned, TransferLanded};
    use super::{ResolvedSuffixCompletion, SuffixPending, SuffixResult, contract};

    /// Why a port has no evidence for this run.
    pub(in crate::server) enum PortError {
        /// Missing, unreadable, invalid or changed evidence, or a bound: E1's six categories, never S6's `Unknown`.
        Pending(contract::PendingReason),
        /// An effect's outcome is unknown: the run stops; the action stays unresolved and is never repeated blindly.
        Unresolved(contract::ReceiptRef),
        /// Ownership, a resource fence or a cancellation refused: the run stops with this error.
        Refused(ApiError),
    }
    /// The identity fields the grant cannot derive. S5's caller (E6) supplies them.
    pub(in crate::server) struct IdentityContext {
        pub reservation_id: String,        // the phase-two reservation T was issued under
        pub reservation_generation: u64,
        pub context_digest: String,        // S6's `Context` digest
        pub measurement_profile: String,   // the measured-capacity profile (S6 C1)
    }
    pub(in crate::server) trait HandoffPort {          // S5 (decision 23 slice 3): the guard handoff, forward-only and idempotent
        fn hand_over(&self, landed: &TransferLanded) -> Result<contract::ReceiptRef, PortError>;   // the guard WriteEnabled for this operation
    }
    pub(in crate::server) trait StartupPort {          // S2 slice C: the one claim at E+1; the platform starts the writer (D2)
        fn claim(&self, landed: &TransferLanded) -> Result<contract::StartupBinding, PortError>;
    }
    pub(in crate::server) trait AdmissionPort {        // S3 B2, with K1's verify
        fn first_head(&self, landed: &TransferLanded, startup: &contract::StartupBinding)
            -> Result<contract::StartupBinding, PortError>;
        fn admitted(&self, startup: &contract::StartupBinding) -> Result<contract::ReceiptRef, PortError>;
    }
    pub(in crate::server) struct RoutePlan {
        pub tenant: String,
        pub operation_id: String,
        pub lifecycle_generation: u64,       // L
        pub expected_route: Option<String>,  // E4's anchor: the reserved route (None: the bootstrap), or this transfer's own receipt route
        pub route: control_state::Route,     // the successor route at E+1
        pub route_generation: u64,           // A: the Prepared K3 plan's `route.generation`
        pub proof_digest: String,            // over the startup binding, the admission receipt and the K3 Prepared checkpoint; never S6 (D4)
    }
    /// v2 (G1): the route E4 would publish and its anchor. The adapter reads both from the
    /// slot's control state when called; they never come from the suffix log.
    pub(in crate::server) struct RouteTarget {
        pub expected_route: Option<String>,  // E4's anchor: this transfer's receipt route if the slot holds one, else the reservation's `expected_route` (None: the bootstrap)
        pub route: control_state::Route,     // the successor route at E+1
    }
    pub(in crate::server) trait RoutePort {            // E4: `Snapshot::transfer_route` through `Objects::update`
        fn target(&self, landed: &TransferLanded, startup: &contract::StartupBinding, planned: &closure::Route)
            -> Result<RouteTarget, PortError>;   // v2 (G1)
        fn publish(&self, plan: &RoutePlan) -> Result<contract::RouteBinding, PortError>;
        fn read(&self, plan: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError>;
    }
    pub(in crate::server) trait ClosureReplayPort {    // K3 over E3's journal; the adapter holds ClosurePort, ClosureIndex, Sets and VerifiedEnrollment
        fn binding(&self, identity: &contract::SuffixIdentity, startup: &contract::StartupBinding)
            -> Result<closure::Binding, PortError>;
        fn resume(&self, binding: &closure::Binding, owner: &closure::Owner) -> Result<closure::Resumed, PortError>;
        fn begin(&self, binding: &closure::Binding, owner: &closure::Owner) -> Result<closure::ParentHeld, PortError>;
        fn supersede(&self, held: closure::ParentHeld) -> Result<closure::ParentHeld, PortError>;   // CR-E3-1 below
        fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError>;
        fn reresolve(&self, binding: &closure::Binding, owner: &closure::Owner, digest: &str)
            -> Result<closure::ResolvedClosure, PortError>;
    }
    pub(in crate::server) enum VolumeOutcome {
        Committed(contract::ReceiptRef),        // the committed S6 record, read back exactly (native revision string, D7)
        Pending(Vec<contract::PendingReason>),  // S6's `Unknown`, mapped to E1's categories
    }
    pub(in crate::server) trait ClassificationPort {   // S6: `image_quarantine::assess`, with fresh ports per call
        fn rounds(&self, identity: &contract::SuffixIdentity) -> Result<Vec<contract::VolumeRoundRef>, PortError>;
        fn assess(&self, identity: &contract::SuffixIdentity, round: &contract::VolumeRoundRef,
            readers: &closure::ResolvedClosure) -> Result<VolumeOutcome, PortError>;
    }
    pub(in crate::server) trait SuffixPorts {
        type Handoff: HandoffPort;
        type Startup: StartupPort;
        type Admission: AdmissionPort;
        type Route: RoutePort;
        type Closure: ClosureReplayPort;
        type Classification: ClassificationPort;
        fn handoff(&self) -> &Self::Handoff;
        fn startup(&self) -> &Self::Startup;
        fn admission(&self) -> &Self::Admission;
        fn route(&self) -> &Self::Route;
        fn closure(&self) -> &Self::Closure;
        fn classification(&self) -> &Self::Classification;
    }
    pub(in crate::server) fn run_suffix(ops: &Operations, owned: &SuffixOwned, landed: &TransferLanded,
        context: &IdentityContext, ports: &impl SuffixPorts) -> Result<SuffixResult, ApiError>;
    pub(in crate::server) fn resolve_completion(ops: &Operations, owned: &SuffixOwned, landed: &TransferLanded,
        context: &IdentityContext, ports: &impl SuffixPorts) -> Result<SuffixResult, ApiError>;   // the only maker of ResolvedSuffixCompletion
    ```

    - **Owner amendments to the draft.**
      - `landed` and `context` are new driver parameters. `SuffixOwned` keeps only T's receipt, but the startup check needs T's record, and the identity needs the four fields the grant cannot derive.
      - The ports take E1's `contract` types. `HandoffPort` is new: the handoff is an effect, so it is faked like the others.
      - `ClosureReplayPort` mirrors K3's own functions one to one (`resume`, `begin`, `ParentHeld::finish`, `reresolve`), with `binding` and `supersede` added.
    - **Additive edits, which E5 makes** (the pool landed all three as `31800ef0`; E5 replays it, see E5 v2):
      - in `tenant_provisioning.rs`, one line beside `TransferLanded`'s re-export: `pub(in crate::server) use suffix_journal::SuffixOwned;`. `suffix_journal` is private and the driver is the first user outside it; S5, the file's owner, authorizes this line only. Added now, it would be an unused import.
      - in `journal.rs`, `SuffixOwned::identity(&self, landed: &TransferLanded, context: &IdentityContext) -> Result<contract::SuffixIdentity, ApiError>`. It builds the identity from the grant's private intent and state exactly as `identity_matches` checks it, with the grant's attempt and fence. It refuses `landed` unless its operation, L and receipt are the grant's.
      - in `closure.rs`, the read-only `ParentHeld::{route, checkpoint, plan_digest}`: the Prepared plan's `closure::Route`, its checkpoint digest, and the SHA-256 of the plan's canonical bytes.
    - **The K3 owner.** `closure::Owner { owner_digest: SHA-256 of the identity's (operation_id, attempt), fence: owned.fence_generation() }`. The adapter installs it in the `ClosureIndex` by a fenced takeover before `resume` or `begin`. A later suffix owner (a higher fence) takes over K3 replay the same way and never takes fresh holds.
    - **The order and the events** (D3). A run reads the committed log (`read_suffix_events`) and walks these steps in order. A committed event under the current identity (attempt and fence) is re-verified, not appended again. One under an earlier owner is history: its step re-resolves the evidence and appends the event under the current identity. An effect is never repeated: its step first reads its resource (the guard, K3's journal, the slot's receipt, S6's ledger) and adopts an applied outcome.

      | Step | Evidence (port) | Event appended | Kind of append (E1) |
      |---|---|---|---|
      | 1 | `TransferLanded`: T's sealed record | `LandedBound { receipt }` | settling |
      | 2 | `HandoffPort::hand_over` (an effect, refused under cancellation) | `HandoffConfirmed { receipt }` | settling |
      | 3 | `StartupPort::claim`: `claim.json`'s exact bytes and ETag; E+1, W, the nonce and the base checked against `landed.record()`, never T's ETag; `first_head` None | `ClaimObserved { startup }` | settling |
      | 4 | `AdmissionPort::first_head`: K1 `verify` with `Expect { lifecycle: Some(T's record), route_binding_generation }`, authenticated with the claim digest | `FirstHeadObserved { startup }` | settling |
      | 5 | `AdmissionPort::admitted`: positive admission for this claim, not an unauthenticated 200 or authority `Serving` | `AdmissionConfirmed { receipt }` | settling |
      | 6 | K3 `begin`, or `resume` to `Prepared`: holds placed and the plan checkpointed, before any reader-affecting route | `ReaderPlanPrepared { receipt }` (the Prepared checkpoint) | acting |
      | 7 | `RoutePort::publish` (or `read`, adopting an applied one) at the plan's A, through E4 | `RouteObserved { route }` (A, the route digest, the plan digest) | settling |
      | 8 | K3 `finish`, or `resume` to `Drained` or `Closed`: serving readback, drain, `Closed` | `ReaderClosed { receipt }` | settling |
      | 9, per round | `ClassificationPort::rounds`, then per closed volume round in roster order: `assess` with `Lifecycle.reader` from K3's kind (`Handoff(digest)` or `NoReadersRequired(digest)`) | `RoundClosed { round }`, then `QuarantineCommitted { receipt }`, or `PendingClassification { pending }` and the run returns `Pending` | settling, then acting or settling |
      | 10 | `resolve_completion`: fresh reads of the claim, the first head, admission, the route receipt at its historical A (with its digest still the published one), K3 `reresolve` and every committed S6 record, each compared with its event | `CompletionResolved { completion }` (schema `vlite.transfer-suffix.completion.v1`, one round and one quarantine per volume) | acting |
      | 11 (E6) | the frozen terminal metadata | `SealPrepared { receipt }`, then `close_transfer_suffix` | acting |

      - `ResolvedSuffixCompletion`'s digest is the SHA-256 of `serde_json::to_vec(&completion)` for the completion step 10 appended. E5 makes it; E6 reads it back from the closed suffix (`completion_digest`) before sealing.
      - Every acting step calls `suffix_holds` and its adapter re-reads its resource's version just before its final owner check (D2). A failed compare-and-swap repeats both checks.
      - A port's `Pending` before step 9 returns `SuffixResult::Pending` with nothing appended: the log's last event is the checkpoint, and custody stays held. `Unresolved` and `Refused` stop the run.
    - **The route** (E4).
      - The driver builds the `RoutePlan` from the Prepared plan: `route_generation` is its `route.generation`, `route_digest(route)` is its `route.sha256`, and `route.binding_generation` is its `route.binding_generation`. `route` and `expected_route` come from `RoutePort::target`, checked against the plan (E5 v2, G1).
      - The `RouteBinding` that `RoutePort` returns names the slot's route receipt (`control_state::Receipt`) exactly, and E6's seal checks every field against the slot it seals: `receipt.locator` is `control-state/lifecycle/{tenant}`, `receipt.digest` is the SHA-256 of `serde_json::to_vec(&receipt)`, `receipt.revision` is A in decimal, `generation` is A, and `route_digest` is the receipt's `route_digest`. `plan_digest` is `ParentHeld::plan_digest`.
      - `publish` that refuses `control_state_generation_mismatch` means A moved after K3 planned. The plan is superseded: never retried at another A. The driver calls `ClosureReplayPort::supersede`, which makes a fresh plan at the current A chained after the superseded checkpoint, with every hold kept; then it publishes again.
      - Until CR-E3-1 landed (`3c21b01c`), `supersede` answered `PortError::Pending` with category `Changed` and subject `route plan superseded`, and the run stayed Pending with every hold kept. Since then the production adapter's `supersede` is K3's `ParentHeld::supersede` (`failover_suffix/closure_adapter.rs:217-222`; `reader_apply/closure.rs:492`).
    - **No readers (decision 32).** With no successor readers (desired 0), K3's plan has no readers and the route has no reader endpoint. K3 still places and proves its holds over the empty old-reader, in-flight, restore and raw-pin inventories (`ClosureKind::NoReadersRequired`). Steps 6 to 8 still run in the same order, `ReaderClosed` carries that `Closed` receipt, and S6 gets `ReaderRequirement::NoReadersRequired(digest)`. `desired == 0` alone is never closure evidence. E5's tests cover both kinds end to end, and so do E6's.
    - **Under a cancellation** (`owned.cancellation_requested()`, D5), only settling runs: steps 1, 3, 4, 5, 7 and 8 when their evidence already exists, step 2's event when the guard is already write-enabled, and `RoundClosed` and `PendingClassification`. No handoff, K3 `begin` or `supersede`, route publication, S6 commit or completion. The result is `Pending`, with the slot held.
    - **Change requests** from this freeze, for K3's owner:
      - **CR-E3-1:** a supersede of a `Prepared` plan whose route generation can no longer publish. It is a new checkpoint for the same binding and owner, chained after the old one, with every hold kept and never an in-place edit. Done in `3c21b01c` (`dd009-k3-supersede.md`): `ParentHeld::supersede` and `load`'s Prepared-to-Prepared arm (`reader_apply/closure/journal.rs:175-193`).
      - **CR-E3-2:** the read-only `ParentHeld` accessors listed under the additive edits and, from E5 v2, `ResolvedClosure::{route, plan_digest, prepared_checkpoint}` (G2). E5 makes both.
    - S6's binding revisions carry S2's native revision string (D7, done by S2 in C2), compared for equality only.
    - **E5 v2: the owner's amendments after pool run `c94b24c3` stopped on three gaps (frozen).** Where they differ from the text above, these win. E5 runs as one task.
      - **The replay first.** E5 starts by cherry-picking `31800ef0`, the three additive edits above.
        - That commit does not compile alone: `driver::IdentityContext` exists only in this doc. `cargo check --locked --features server --lib` on `2314d292` plus the pick fails with E0425 at `journal.rs:77`, and the re-export is an unused import.
        - So E5 declares `IdentityContext` in `driver.rs` exactly as frozen, in the same commit, and the driver uses every replayed item. Clippy runs with `-D warnings`.
      - **G1: the route's source.** `RouteTarget` and `RoutePort::target` are new, in the code above; `publish` and `read` are unchanged.
        - `planned` is K3's plan route: `ParentHeld::route()` while K3 is `Prepared`, and G2's `ResolvedClosure::route()` once it is `Drained` or `Closed`. A restart therefore rebuilds the same `RoutePlan`.
        - The driver checks every target, in this order, before it builds the plan:
          1. `control_state::route_digest(&target.route) == planned.sha256`, the digest check against the Prepared plan's `route.sha256`;
          2. `target.route.tenant` is the identity's tenant;
          3. `target.route.epoch == Some(startup.epoch)`: E+1, from the claim;
          4. `target.route.binding_generation == planned.binding_generation`.
        - A failed check is `PortError::Pending` with category `Changed` and subject `route target differs from the reader plan`. Nothing is published, the run returns `Pending`, and every hold is kept.
        - The driver does not judge `expected_route`. E4 compares it with the slot's anchor and the published route, and otherwise refuses `lifecycle_transition_unavailable`.
        - The plan is `RoutePlan { tenant, operation_id, lifecycle_generation: L, expected_route, route, route_generation: planned.generation, proof_digest }`.
        - `proof_digest` is frozen as the SHA-256 of `serde_json::to_vec(&(startup, admission, prepared))`:
          - `startup`: step 4's `StartupBinding`, with `first_head`;
          - `admission`: step 5's `ReceiptRef`;
          - `prepared`: the Prepared checkpoint digest, `ParentHeld::checkpoint()` or G2's `ResolvedClosure::prepared_checkpoint()`.
      - **G2: K3's plan after a restart** (CR-E3-2, extended; the owner's call). `Resumed` is unchanged.
        - `ResolvedClosure` gains three private fields, with read-only accessors. They are set only in `reresolve`, its sole constructor. `ParentHeld::finish`, `resume` to `Drained` and `resume` to `Closed` all reach it.
          - `route(&self) -> &closure::Route`: the verified Closed receipt's `plan.route` (A, `sha256`, the readers and `binding_generation`).
          - `plan_digest(&self) -> &str`: `cloud::sha_hex(&encode(&receipt.plan)?)`. That is `ParentHeld::plan_digest`'s formula, so the two agree for one plan.
          - `prepared_checkpoint(&self) -> &str`: the digest of the Prepared checkpoint this receipt descends from.
        - `journal::History` gains `prepared: Option<String>`. `load` sets it on the `None → Prepared` transition; CR-E3-1's supersede moves it to the newest Prepared (`3c21b01c`; `reader_apply/closure/journal.rs:192`). `reresolve` refuses `ClosureError::Invalid("prepared checkpoint absent")` when it is `None`.
        - Test, in `closure/replay_tests.rs`: `begin`'s `ParentHeld::{route, plan_digest, checkpoint}` equal `ResolvedClosure::{route, plan_digest, prepared_checkpoint}`, both from `finish` and from a restarted `resume` (`Closed`).
        - Mutants, each killed: `plan_digest` computed over another value, and `prepared` taken from the newest checkpoint of any phase.
        - With these, a restart past step 8 re-verifies `ReaderPlanPrepared` (its receipt digest is `prepared_checkpoint`) and `RouteObserved` (A, the route digest and the plan digest) against K3's fresh evidence. It also rebuilds the `RoutePlan` that `RoutePort::read` takes.
      - **G3: an authentic landed transfer for the driver's tests.** S5 authorizes one new test-only file, `src/server/tenant_provisioning/landed_fixture.rs`.
        - Declare it in `tenant_provisioning.rs`, on the line after `pub(in crate::server) use transfer::TransferLanded;` (line 2921 at `2314d292`, 2922 after the replay):

          ```rust
          #[cfg(test)]
          pub(in crate::server) mod landed_fixture;
          ```

        - It is E1's `journal_tests.rs` `Lab::build` (lines 31-114) behind a `pub(in crate::server)` surface, with the tenant known: `tenants::Store::for_test(vec![tenants::Tenant::for_test(TENANT, None)])`, as in S5's E6 lab.
        - The transfer goes through the real verbs (`accept`, `transfer::check`, `reserve`, `bind`, `work` and `record`). `TransferLanded` comes only from `transfer::landed`. No `TransferLanded` or `SuffixOwned` constructor is added, test-only or not.

          ```rust
          pub(in crate::server) struct Landed { /* memory, operations, objects, intent, landed */ }
          impl Landed {
              pub(in crate::server) fn new() -> Self;                                  // a head at E=1, transferred to E=2
              pub(in crate::server) fn memory(&self) -> &Arc<Memory>;                  // fault injection (`Memory::fault`)
              pub(in crate::server) fn operations(&self) -> &Operations;
              pub(in crate::server) fn objects(&self) -> &Objects;
              pub(in crate::server) fn intent(&self) -> &Intent;
              pub(in crate::server) fn landed(&self) -> &TransferLanded;
              pub(in crate::server) fn claim(&self, attempt: &str) -> Result<SuffixOwned, ApiError>;  // E1's `claim_suffix` over `suffix_predecessor`
          }
          ```

        - The driver's tests build `IdentityContext` themselves, with the values E1's `Lab::identity` uses. Nothing else in `tenant_provisioning` changes.
      - **F1 from the E1 review: single-flight appends.** This precondition binds the driver. There is no content dedup anywhere: E1 keeps tail-only adoption.
        - At most one `append_suffix_event` is in flight. A step's event is appended only once every earlier append in the run has a known outcome.
        - Any error from `append_suffix_event` leaves that event's outcome unknown. The run's next store operation is a re-read with `read_suffix_events`.
          - If the log's tail is exactly that event, under the current identity, the run adopts the tail's `EventRef` and continues.
          - Otherwise (an unchanged log, another tail, or an unreadable log), the run stops with `PortError::Unresolved` and appends nothing more. The next run starts from the log, as every run does.
        - The driver never looks for an equal event earlier in history.
        - Tests, on `landed_fixture` with E1's fault store (`memory.fault(Op::Put, "journal.json", ..)`, as the review's reproducer does):
          - (a) `Fault::After` on one event's journal write, a lost acknowledgement. The same run adopts that event and appends the next step's. The log holds each event once, in step order, and never A, B, A.
          - (b) `Fault::Before` on that write. The run stops, and the next step's event is absent. A second run appends both, once each.
        - Mutants, each killed:
          - the next append without the re-read, killed by (b): the next event lands without its predecessor;
          - adopting without comparing the tail, killed by (b);
          - stopping even when the tail is the event, killed by (a).
      - **E7 entry requirements.** Each must hold before any production adapter or runner is wired (D9); they were added after E5 v2.
        - **Per-grant single-flight, enforced** (E6 review `8323edf5`, ruling 3). **Done**; the evidence follows.
          - The requirement: the rule above was a precondition the code did not enforce. Both runner entry points take a shared `&SuffixOwned`, and `close_transfer_suffix` (`journal.rs:477-511` before this change) did not assert the log tail it observed. E7 must enforce it per grant, with a controlled concurrent-schedule test of a competing seal and release on the same grant.
          - **The enforcement.** The seal's two journal writes are checked against what the seal validated, inside the journal's compare-and-swap:
            - `Operations::append_suffix_event_after(owned, event, tail)` (`journal.rs`) appends only while the log's last reference is exactly `tail`. A lost acknowledgement is adopted only when the matching last event is `tail`'s direct successor: its parent is `tail`'s digest and its sequence is `tail`'s plus one. Anything else refuses `suffix_tail_changed` (409) and writes nothing. `append_suffix_event` is unchanged; it is the same code without a tail.
            - `close_transfer_suffix(owned, completion, sealed)` takes the `SealPrepared` reference the seal committed or validated. After the settled-steps check, the log's last event must be this owner's `SealPrepared` (its attempt and fence), and the log's last reference must be exactly `sealed`. Otherwise it refuses `suffix_tail_changed`.
            - `seal_transfer_suffix` (`suffix_seal.rs`) reads the tail once, after validating the log. On the reuse path it closes over that tail, the committed `SealPrepared` it validated. On the append path it appends after the tail and closes over the reference the append returns.
            - Every refusal leaves the suffix open, with its slot, guard and custody held and no terminal, so the grant's latest completion still seals.
          - **Tests** (`tenant_provisioning::suffix_seal::tests`). Each is a controlled schedule on the fake store's hooks. The same grant commits a competing completion C2, which names another quarantine and so has another digest:
            - T-SF1 `dd009_e7_single_flight_the_seal_never_appends_past_an_unvalidated_tail`: C2 lands after the seal validated the log and before its `SealPrepared` (a hook on the manifest write).
            - T-SF2 `dd009_e7_single_flight_the_close_never_closes_past_an_unvalidated_tail`: C2 lands right after `SealPrepared` commits and before the close (chained hooks: the manifest write, then the journal write, then `hook_nth(0)`).
            - T-SF3 `dd009_e7_single_flight_the_close_closes_only_over_the_seal_it_committed`: as T-SF2, then the same grant appends its own `SealPrepared` naming another manifest. The tail is again an owner's `SealPrepared`, but not the one the seal committed.
            - T-SF4 `dd009_e7_single_flight_the_seal_adopts_only_its_validated_tails_successor`: while the seal writes its event object (before its journal compare-and-swap), the same grant commits C2 and appends an exact copy of the seal's `SealPrepared`. The seal's retry finds its own event last, but after another tail.
            - T-SF1 to T-SF4 assert that the refusal leaves the suffix open, with the slot, the guard and custody held and no terminal. T-SF1 and T-SF2 then seal C2.
            - T-SF5 `dd009_e7_single_flight_a_competing_seal_and_release_wins_alone` is the ruling's literal schedule. Inside the same window, the competitor commits C2 and runs its whole `end_suffix`, the seal and the release. The first call refuses `operation_terminal` and adds only its own manifest, which no event names. The guard's store is unchanged, and `finish_suffix` returns the competitor's terminal. The pre-change code already refused this schedule (the competitor closed first), so T-SF5 pins the schedule rather than showing a red.
            - The existing callers of `close_transfer_suffix` in `journal_tests.rs` and `e1_review_tests.rs` pass `never_sealed()` where the close must refuse earlier (cancelled, fenced, an unsettled action), and append a `SealPrepared` first where it must succeed.
          - **Red**, on SF-0 below: the pre-change behaviour with the new signatures, all three guards removed. T-SF1 to T-SF4 fail at `suffix_seal_tests.rs:1353`, "never closed past a tail the seal did not validate": the pre-change code closed the suffix over C2 while its `SealPrepared` named C1's manifest. With the helper's two assertions in the other order, the same run failed with `left: "operation_state_invalid"`, `right: "suffix_tail_changed"`: a suffix closed that way refuses in `sealed_suffix`, so neither completion can ever seal, and custody is stuck. T-SF5 passes: 40 passed, 4 failed.
          - **Mutants.** Each is one exact replacement in `journal.rs`, run as `cargo test --locked --features server --lib --no-fail-fast -- server::tenant_provisioning::suffix_seal server::tenant_provisioning::suffix_journal` (44 tests). Afterwards the file is restored by bytes and its SHA-256 checked. All compiled and all are killed:

            | Mutant | Replacement | Killed by |
            |---|---|---|
            | SF-1 | the append's tail check becomes `if false {` | T-SF1 |
            | SF-2 | the close's check becomes `if false {` | T-SF2, T-SF3 |
            | SF-3 | the close's check becomes `if !owners_seal {`, dropping the exact reference | T-SF3 |
            | SF-4 | the adoption's successor check becomes `if false {` | T-SF4 |
            | SF-0 | all three: the pre-change behaviour | T-SF1, T-SF2, T-SF3, T-SF4 |

          - **Validation:** `cargo test --locked --features server --lib --no-fail-fast`: 3699 passed, 0 failed, 10 ignored. `cargo +1.100.0 fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean. No touched file has barrier-gated code, and clippy's all-features build compiles every caller of the two changed signatures.
        - **The E5 driver review's obligations** (pool `f1a65202`, report `92483d6a`, "Single-flight and remaining `work_transfer` obligations"):
          1. Serialize the runners, resolvers and sealers of one grant, and use unique attempt identities. Never advance after an ambiguous append until its exact tail is settled. Keep E6's appends out of a concurrent driver run.
          2. Settle or read T and claim suffix-only ownership; never re-enter prefix work.
             - Supply authentic, stable reservation, context and profile values.
             - Fence every external effect at its resource's final compare-and-swap. A journal ownership read alone fences neither the guard, nor the route, nor K3, nor S6.
          3. Make the claim, the handoff, the publication and the classification read-first adoptions of effects already applied: no second startup claim, no blind publication, and no duplicate ledger effect after an unknown result. Resume K3 under a fenced takeover, keeping its holds; F1's adoption (`8e763de8`) is the driver's part.
          4. Build `rounds` from a closed, complete registered-volume roster, in its native order and revisions, and map every S6 `Unknown` to Pending. Plain `ReceiptRef` fields prevent neither an omitted inaccessible volume nor a fabricated committed receipt.
          5. Keep custody on every Pending or error.
             - Pass E6 only the current resolved completion; never use the low-level journal close in place of E6's seal.
             - Keep the live cancellation and resource-owner checks in the adapters and the seal: `SuffixOwned` captures cancellation at claim time.
        - **A resumer journals T** (the coordinator's ruling on the E5-W residual).
          - Before `claim_suffix`, a resumer journals T read-first and idempotently: it adopts an existing exact record, and otherwise appends one; an uncertain append is settled by reading back.
          - The alternative is a written argument that nothing downstream reads the journal's T record.
          - Today the path is test-only, because production cannot resume under D9, so there is no code change yet.
      - **E5's write scope.** Nothing else; S5 owns E6's seal and release and the `work_transfer` wiring, and production ports stay absent (D9).
        - `failover_suffix/driver.rs`, and a new `failover_suffix/driver_tests.rs` declared from it with `#[cfg(test)] #[path]`;
        - the three files `31800ef0` touches;
        - for G2: `reader_apply/closure.rs`, `closure/journal.rs` and `closure/replay_tests.rs`;
        - the new `tenant_provisioning/landed_fixture.rs`, and its two lines in `tenant_provisioning.rs`;
        - optionally `failover_suffix/journal_tests.rs`, to reuse the fixture;
        - a new evidence doc, `dd009-e5-suffix-driver.md`.
  - **E4 (S5)**, in `control_state.rs` (implemented in `5c2e2672`, with the owner's amendment adding `route_generation`):
    `Snapshot::transfer_route(&self, tenant: &str, operation_id: &str, lifecycle_generation: u64, expected_route: Option<&str>, route: &Route, route_generation: u64, proof_digest: &str) -> Result<Self, ApiError>`. It requires the exact `Transfer` slot at L, and either the expected predecessor route digest or the explicit unrouted bootstrap. It publishes the route and the slot receipt atomically, at exactly `route_generation` (A, the K3 plan's; a retried compare-and-swap refuses `control_state_generation_mismatch`). The receipt's proof binds only the pre-publication startup, admission and plan evidence (D4: no digest cycle with S6).
  - **E6 (S5)**, in `tenant_provisioning.rs`: `Operations::seal_transfer_suffix(&self, intent: &Intent, owned: &SuffixOwned, completion: &ResolvedSuffixCompletion, snapshot: &Snapshot, now: u64) -> Result<Sealed, ApiError>`.
    - It seals `Succeeded { receipt }` with the final E+1 route receipt.
    - It reads the completion back from the log, so E5 must leave the log in this shape: the last `CompletionResolved` carries exactly this completion (its digest), under the grant's attempt and fence, and only `SealPrepared` events follow it. The completion's `route` must name the slot's receipt (above), and its `startup.epoch` must be the receipt's epoch.
    - A transfer-only completion manifest goes into immutable terminal history (D4). It binds the route receipt, then K3 Closed and the S6 receipts, with no new rendered phase.
    - Then the release, in D8's order (terminal, guard, slot), against exact historical evidence. The generic seal keeps refusing a suffix-owned operation.
- **Tests.**
  - `tenant_provisioning::tests::dd009_e0_a_suffix_owned_journal_refuses_every_generic_path` (red first; see Red). An activated operation's journal is given a suffix state raw, the way E1's claim will write it. All ten generic paths then refuse `operation_suffix_only`: the claim three ways, `holds`, `record_fenced`, `record`, `observe_fenced`, `settle_fenced`, `settle` and the seal through `release`. The journal and the control state are byte-identical afterwards, no terminal exists, and the slot stays reserved.
  - `tenant_provisioning::tests::dd009_e0_a_journal_without_a_suffix_keeps_its_bytes` (a regression pin, green before the change): a journal without a suffix has exactly its seven keys, and a suffix state with an unknown field is refused `operation_state_invalid`.
  - The four T8 tests in `failover_lifecycle_tests.rs` now return `SuffixResult::Pending` from their suffixes.
- **Red.** At `61dfa9b2` plus E0, with only `tenant_provisioning.rs` reverted to `61dfa9b2` (no field, no refusals, no `suffix_journal`; `e0-red.txt`), `dd009_e0_a_suffix_owned_journal_refuses_every_generic_path` failed: the journal with a suffix state was refused `operation_state_invalid` (an unknown field), not `operation_suffix_only`. `dd009_e0_a_journal_without_a_suffix_keeps_its_bytes` and the retyped `dd009_a_transfer_receipt_is_not_lifecycle_success` passed. Green (`e0-green.txt`): `server::tenant_provisioning` and `server::failover`, 931 passed. The first green build warned that `SuffixState` was more private than `Journal::suffix`; it is now `pub(in crate::server)`, with its fields still `pub(super)`.
- **Mutants** (`mutations-e0-1.ps1` at `80565cb5`, selector `-- server::tenant_provisioning::tests server::failover`; base 403 passed):

  | ID | Mutation | Result |
  |---|---|---|
  | E0-M1 | the generic `claim` admits a suffix-owned operation (its refusal arm removed) | killed: `dd009_e0_a_suffix_owned_journal_refuses_every_generic_path` |
  | E0-M2 | the refusal arm moves after the same-owner arm, so the suffix's own attempt re-enters with a general fence | killed: the same test (the owner's claim must refuse) |
  | E0-M3 | `owned()` admits a suffix-owned operation (`holds`, `record`, `record_fenced`, `observe_fenced`, `settle` and `settle_fenced` stop refusing) | killed: the same test |
  | E0-M4 | the generic seal closes a suffix-owned journal | killed: the same test (`release` must refuse, with no terminal) |
  | E0-M5 | every journal is written with the field (`"suffix":null`, which a binary that predates it refuses) | killed: `dd009_e0_a_journal_without_a_suffix_keeps_its_bytes` |
  | E0-M6 | `SuffixState` accepts unknown fields | killed: `dd009_e0_a_journal_without_a_suffix_keeps_its_bytes` |

### Validation of the push of `4716f71c`

- Seed-publish integration, full lib at `a813042f` (`cargo test --locked --features server --lib`; `seed-a813-fulllib.txt`): 3323 passed, 0 failed, 10 ignored.
- The scan fix: its section above (CI's suite at `5ceaf8a4`, 5980 of 5980).
- Slice E0, at `80565cb5`:
  - CI's suite (`cargo nextest run --locked --workspace --all-targets --all-features`, on Windows with `--test-threads 6` and `CARGO_PROFILE_DEV_DEBUG=0`; `e0-nextest.txt`): 6009 tests run, 6009 passed (6 slow), 29 skipped.
  - Full lib (`cargo test --locked --features server --lib`; `e0-fulllib.txt`): 3324 passed, 1 failed, 10 ignored. The failure is `server::gateway_trust_tests::a_projection_backend_serves_only_the_pending_validator_read_only` ("a proven projection backend starts", line 715). That test starts a backend whose clock proof leaves about 0.5 s, and this run shared the CPU with CI's suite. It passed in CI's suite at the same commit (0.65 s), and this branch edits no gateway file.
  - Clippy 1.100.0 (`--workspace --all-targets --all-features -- -D warnings`): clean (`e0-clippy.txt`). `cargo fmt --check`: clean.
  - `node --test tests/admin_tools.test.cjs`: 1 passed. `tests/api_reference.py` (952 items), `tests/openapi_contract.py`, `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass (`e0-checks.txt`).
  - `guard.rs` is unchanged since `3850c547`, so `server_guard_differential` was not re-run.

### Slice E2: the exact landed gate (`4c19b287`)

- **Basis.** Ruling D1 C on slice E's design report: post-T resume uses an opaque `TransferLanded`, made only from a sealed, read-back `TransferPrepared`, and `Reconciling` settles only to an exact G4 `Landed`. E2's signatures are E0's published ones, unchanged: `TransferLanded::{record, phase_two_id, epoch, headless}` and `transfer::settle_landed(ops, objects, authority, intent)`. The residual it addresses is decision 28's "T landed but unrecorded" and verbs evidence F6: when the attempt that dispatched T ends before sealing it, only that attempt holds the operation's fence (OD-002), so no later work can settle the T.
- **What changes.**
  - Phase two (`failover_phase_two.rs`):
    - G4's judgement of one authority read is factored out of `history` into `verdict`, unchanged. The execution-less case is factored into `unreserved`. `history` now calls both.
    - `reconcile`'s seal is factored into `seal_landed`, unchanged: the step-4 safety re-checked (settling), then the `TransferPrepared` terminal with the observation it read, its terminal digest, and the journal compare-and-swap.
    - New `Driver::settle(id, owner) -> TransferHistory`: the resumer's settlement (described below).
  - `failover_lifecycle_resume.rs`, new (`lifecycle::resume`, declared with `#[path]` in `failover_lifecycle.rs`):
    - the `Settler` adapter;
    - `Settle`, which carries the production slot port, the phase-two journal and the target's store and identity;
    - `settle(Settle) -> Stage`.
  - `failover_lifecycle.rs`:
    - `Stage::Landed` gains `record: Box<Record>`, T's candidate.
    - `sealed()` returns the `Stage` it read back.
    - `check_slot` is split so `check_holder` checks the slot for an operation, whichever attempt asks.
    - The module docs name the third production phase-two driver.
  - `guard.rs`: the holder check of `check_owner` is factored into `held_by`, unchanged. New `check_custody(tenant, operation_id)` reads the guard `Held` by that operation, with no fence.
  - `transfer.rs`:
    - `TransferLanded` gains `record` (T's candidate: E+1, base frozen, no writer), and its accessors are widened to `pub(in crate::server)`.
    - `minted` is its one constructor, and it takes only a `Stage::Landed`.
    - `landed` mints through it.
    - New `settle_landed`.
- **Behaviour.**
  - **What it settles.** `settle_landed` refuses another kind (`operation_state_invalid`) and an authority that is not the target's (`lifecycle_target_mismatch`) before any read. It then runs `resume::settle`:
    - `Absent` (no phase two) and `NotDispatched` answer `None`.
    - A sealed `TransferPrepared` answers once its reservation claim reads back as current.
    - A dispatched (`Reconciling`) T is judged by G4 from one authority read. Only an exact `Landed` (this operation's candidate under a version its CAS was not conditioned on) is sealed, through `seal_landed`. An unretired version, or an authority that cannot be read, refuses `transfer_indeterminate`. `Lost` and `Overtaken` refuse `transfer_refused` and stay unsealed.
    - A reservation claim superseded by a newer reservation refuses `transfer_refused`: only `history` reads such an operation (F2). A missing or invalid claim refuses `transfer_refused` too.
    - The sealed record is then read back (`sealed()`), and `minted` makes the `TransferLanded` from it: its receipt is the SHA-256 of those bytes.
    - `Stage::Dispatched` is never returned.
  - **The seal's conditions.** They are `reconcile`'s, except the fence:
    - the reservation claim;
    - the managed step-4 evidence (`ManagedEvidence`, minted from the record's own observation and report);
    - custody, through `Settler::check_guard` and only while settling: the tenant's slot held by exactly this operation on exactly this target (`check_holder`), then the guard `Held` by it (`check_custody`).
  - **Why no fence.** A resumer is a different attempt by definition, so it cannot hold the fence. The seal only records an exact outcome, and it is a compare-and-swap on the phase-two record: if the attempt that sent T is still alive, one of the two seals wins, the other reads a conflict, and a rerun reads the seal.
  - **What custody admits.** A requested cancellation does not stop the seal (D5, FR-006: exact outcomes are settled). A write-enabled guard is refused, because the handoff only follows a seal.
  - **What `Settler` refuses.** Everything but the authority read and custody: reserve, the legacy step-4 proofs (`MissingProof`, so a legacy T is never sealed here), owner checks, custody for new work, the barrier and the CAS. So no settlement can issue T or any step before it.
  - **Nothing else changes.** It claims nothing: the operation journal and its fence are unchanged, so a fresh attempt's work is still refused `actuator_fence_unproven`. It writes no authority, hands nothing over and releases nothing. It grants nothing either: E1's `claim_suffix` takes the `TransferLanded`, and E6 wires the settlement into `work`. Until then, decision 28's residual is unchanged for the operator.
  - **The sealed record outlives the authority.** After the handoff, the successor's claim at E+1 and its first head, a settlement still mints the same `TransferLanded` from the sealed record, and reads no authority.
- **Tests.**
  - `failover_phase_two_tests.rs`, over the recording fixture:
    - `dd009_e2_settle_seals_only_an_exact_g4_landed`: the unretired version (`Indeterminate`), `Lost`, `Overtaken` and each of `history`'s nine refusals write nothing and issue no CAS. A lost exclusion proof stops the seal. The candidate delivered late is sealed with the observation read (record and version), `reconcile` then reads that seal, and a second settlement writes nothing.
    - `dd009_e2_settle_answers_only_the_current_reservation`: a foreign owner is refused before any read. A superseded claim is `Stale` for an unlanded T, a landed one and a sealed one. Every undispatched phase, and the accepted and the cancelled records, are `NotDispatched`, read-only.
  - `failover_lifecycle_tests.rs`, over the production adapter:
    - `dd009_e2_a_resumer_seals_a_landed_t_only_with_custody`: eight custody rows each refuse with nothing written (the slot unreadable, not held, held by another operation, or bound to another generation; the guard absent, released, held by another operation, or write-enabled). Under a requested cancellation, a settlement by an attempt that never owned the operation seals the T. It leaves the operation journal, the guard and the authority untouched, and the owner then reads the same receipt.
    - `dd009_e2_the_settlement_adapter_never_acts_and_never_seals_a_legacy_t`: every acting adapter method refuses with the authority unchanged, another target is refused before any read, and a legacy T is refused `MissingProof`.
  - `transfer_verbs.rs`, end to end through the CLI's stores:
    - `dd009_e2_a_resumer_settles_a_landed_t_and_mints_it_from_the_sealed_bytes`: the seal write is refused after T landed, so the work fails `transfer_indeterminate`. The settlement then mints every field from the sealed bytes, with no claim, authority write, handoff or release. A fresh attempt is still refused, and a second settlement writes nothing. The attempt that sent T finishes with the same receipt. After the successor claims and publishes a head, a settlement mints the same `TransferLanded`.
    - `dd009_e2_only_an_exact_landed_t_settles`: absent and not dispatched answer `None`; a CAS outcome unknown and unapplied is `transfer_indeterminate`; the old writer's head at E (`Lost`) and another operation's T at E+1 (`Overtaken`) are `transfer_refused`, each with its reason. None of them writes.
    - `dd009_e2_a_settlement_refuses_what_it_cannot_prove`: the guard released, the guard held by another operation, the slot held by another operation, the claim removed, the claim superseded, and another prefix each refuse with nothing written. A requested cancellation settles, and a sealed record changed afterwards no longer mints.
  - `dd009_a_work_reports_blocked_only_when_no_t_can_follow` builds a `Stage::Landed`, which now carries a record.
- **Red** (`red-e2.ps1`; `e2-red.txt`). The scaffold keeps every E2 signature and none of its behaviour: phase two's `settle` answers `history` (no owner, claim, custody or seal), and `settle_landed` mints only a T already sealed (`landed`). It compiles, and all seven tests fail on assertions:
  - The two phase-two tests: a lost proof was settled `Ok(Landed)` instead of `MissingProof`, and a foreign owner got `Err(Indeterminate)` instead of `Ownership`.
  - The two lifecycle tests: an unreadable slot, and a legacy T, were settled `Ok(Landed)`.
  - The three end-to-end tests: `settle_landed` answered `Ok(None)` for a landed T ("T landed"), for an unretired version (expected `transfer_indeterminate`) and for a guard released raw (expected `operation_terminal`).
- **Mutants** (`mutations-e2-a.ps1` on the branch, `mutations-e2-b.ps1` on a side worktree, both at `4c19b287`; selector `-- server::failover server::tenant_provisioning::admin::tests::transfer_verbs server::tenant_provisioning::guard`; each base 232 passed; `mutations-e2-a.txt`, `mutations-e2-b.txt`). Nineteen killed, one equivalent; no E2-M20 was defined.

  | ID | Mutation | Result |
  |---|---|---|
  | E2-M1 | R-M4: phase two's `settle` seals a dispatched T whatever G4 says | killed: `dd009_e2_settle_seals_only_an_exact_g4_landed`, `dd009_e2_only_an_exact_landed_t_settles` |
  | E2-M2 | R-M5: `verdict` ignores the candidate's content (the epoch alone) | killed: the same two, and six G4 tests (`phase_two_history_never_guesses_an_old_transfer`, `phase_two_history_rejects_matching_revision_with_foreign_base`, `phase_two_landed_needs_this_expected_etag`, `…_operation_id`, `…_report_id`, `…_reservation`) |
  | E2-M3 | R-M5: `verdict` ignores whether the expected version is retired | killed: the same two, `phase_two_history_never_guesses_an_old_transfer`, `phase_two_history_refuses_what_it_cannot_attribute` |
  | E2-M4 | R-M6: `settle` sends T again on an unchanged expected version | killed: `dd009_e2_settle_seals_only_an_exact_g4_landed` (no CAS may be issued) |
  | E2-M5 | `settle` reads a dispatched record's authority without its claim | killed: `dd009_e2_settle_answers_only_the_current_reservation` |
  | E2-M6 | `settle` answers a sealed record without its claim | killed: the same test |
  | E2-M7 | `settle` answers any owner | killed: the same test |
  | E2-M8 | the shared seal (`seal_landed`) skips the step-4 safety | killed: `dd009_e2_settle_seals_only_an_exact_g4_landed`, `dd009_e2_a_resumer_seals_a_landed_t_only_with_custody`, `dd009_e2_the_settlement_adapter_never_acts_and_never_seals_a_legacy_t`, `dd009_e2_a_settlement_refuses_what_it_cannot_prove`, and four existing tests (`dd009_a_transfer_receipt_is_not_lifecycle_success`, `phase_two_barrier_orders_both_sides_without_erasing_the_old_transfer`, `phase_two_history_never_guesses_an_old_transfer`, `phase_two_matching_authority_does_not_replace_missing_exclusion_on_recovery`) |
  | E2-M9 | the settlement's custody skips the slot | killed: `dd009_e2_a_resumer_seals_a_landed_t_only_with_custody`, `dd009_e2_a_settlement_refuses_what_it_cannot_prove` |
  | E2-M10 | the settlement's custody skips the guard | killed: the same two |
  | E2-M11 | the guard's custody read admits a write-enabled guard | killed: `dd009_e2_a_resumer_seals_a_landed_t_only_with_custody` |
  | E2-M12 | `Settler` grants custody to new work (not only while settling) | killed: `dd009_e2_the_settlement_adapter_never_acts_and_never_seals_a_legacy_t` |
  | E2-M13 | `Settler`'s compare-and-swap delegates (it transfers) | killed: the same test |
  | E2-M14 | `Settler`'s barrier delegates (it retires a version) | killed: the same test |
  | E2-M15 | `Settler::safety` delegates to the production adapter | survived, equivalent: `AuthorityAdapter::safety` refuses `MissingProof` unconditionally (`failover_lifecycle.rs`, line 448), as `Settler` does. `Settler`'s own refusal keeps a legacy T unsealable if that adapter ever gains a proof. |
  | E2-M16 | R-M1: `settle_landed` mints from the stage it reads (`landed`), without settling | killed: `dd009_e2_a_resumer_settles_a_landed_t_and_mints_it_from_the_sealed_bytes`, `dd009_e2_a_settlement_refuses_what_it_cannot_prove`, `dd009_e2_only_an_exact_landed_t_settles` |
  | E2-M17 | `settle_landed` skips `authority.names`, so it settles over an authority it never checked is the target's | killed: `dd009_e2_a_settlement_refuses_what_it_cannot_prove` (another prefix) |
  | E2-M18 | a `Lost` T is answered `NotDispatched` | killed: `dd009_e2_only_an_exact_landed_t_settles` |
  | E2-M19 | an `Overtaken` T is read as sealed | killed: the same test |
  | E2-M21 | the guard's `held_by` ignores the holder's identity | killed: `dd009_e2_a_resumer_seals_a_landed_t_only_with_custody`, `dd009_e2_a_settlement_refuses_what_it_cannot_prove`, and three existing guard tests (`dd009_the_holder_transfers_while_every_other_path_is_refused`, `dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer`, `only_the_holder_at_its_current_fence_may_transfer_while_it_holds`) |

### Validation of the push of `9b075959`

At `185c102f` (slice E2 `4c19b287` merged with HA `700a5a96`), in a side worktree (`validate-push.ps1`):

- CI's suite (`cargo nextest run --locked --workspace --all-targets --all-features`, on Windows with `--test-threads 6` and `CARGO_PROFILE_DEV_DEBUG=0`; `e2-nextest.txt`): 6044 tests run, 6044 passed (14 slow), 29 skipped.
- Full lib (`cargo test --locked --features server --lib`; `e2-fulllib.txt`): 3355 passed, 0 failed, 10 ignored.
- `guard.rs` changed, so `cargo test --locked --features server --test server_guard_differential` ran: 23 passed (`e2-guard.txt`).
- Clippy 1.100.0 (`--workspace --all-targets --all-features -- -D warnings`): clean (`e2-clippy.txt`). `cargo fmt --check`: clean.
- `node --test tests/admin_tools.test.cjs`: 1 passed. `tests/api_reference.py` (952 items), `tests/openapi_contract.py` (6 tests), `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass (`e2-checks.txt`).

### Slice E4: the transfer route (`5c2e2672`)

- **Basis.** Ruling D10 gives S5 slice E's E4: a transfer-specific route transition, in `control_state.rs` and its inline tests only (report table, "E4: Transfer route transition"). It implements E0's published signature with one parameter its owner adds (below). Rulings D3 (admission, then K3 `Prepared`, then any reader-affecting route), D4 (the receipt's proof binds pre-publication evidence only, and `Succeeded { receipt }` carries the final E+1 route receipt) and D5 (after T, a cancellation allows only exact settling and Pending) apply.
- **The signature, amended.** `Snapshot::transfer_route(&self, tenant, operation_id, lifecycle_generation: u64, expected_route: Option<&str>, route: &Route, route_generation: u64, proof_digest: &str) -> Result<Self, ApiError>`.
  - `route_generation` is new. It is A, the control-state generation the route is planned to publish at. K3's plan fixes it in advance (`reader_apply::closure::Plan.route.generation`), and `finish` compares it exactly (`check_route`).
  - Without it, `Objects::update`'s retry after a lost race would re-apply the change to the winner and publish at a generation K3 never planned. The report (3.4) says instead: "if unrelated policy CASes advance A before route commit, retain protections, abandon that plan as superseded and start a fresh coherent plan".
  - The E0 section's published signature is amended to match.
- **What it does.** One pure transition, applied through the control-state compare-and-swap, which still runs G9's `keep_route_epochs` and the writer-profile keep after it.
  - **The slot.** `operation_id` holds the tenant's slot (else `lifecycle_not_reserved`), for kind `transfer`, at lifecycle generation L exactly, and the tenant's writer profile is marked (a DD-009 managed tenant). A requested cancellation refuses `operation_cancelled` (D5). Every other mismatch refuses `lifecycle_transition_unavailable`.
  - **The plan's generation.** `route_generation` must be this snapshot's next generation, else `control_state_generation_mismatch`, an existing code that `Objects::apply` raises for the same condition. So a retried compare-and-swap publishes nothing.
  - **The route it replaces.** `expected_route` must equal the slot's anchor, and the published route must digest to it. On the first publication the anchor is the route the reservation found (None for the bootstrap of a tenant never activated). On a later one it is the route of the transfer's own receipt.
  - **The route.** It is dedicated, authoritative (no `authority_mode`), writer-only and the same tenant's, with a positive epoch and a 64-hex proof.
    - A first publication over a predecessor needs an authoritative dedicated predecessor, and keeps its lineage and audience.
    - A first publication's epoch (on either path) is above every epoch the lineage ever published, in the directory and the retained G9 floors. So a transfer route never reuses or rolls back an epoch; G9 alone allows an equal one.
    - A later publication changes only the reader endpoint. D3 lets a writer-only change come first only if it does not affect reader selection, and a reader-affecting one comes after K3 `Prepared`. The control state cannot see K3; the driver (E5) orders the calls, and the barrier pins each call to its plan.
  - **The receipt.** In the same generation: the operation and request digest, A, the route's digest, lineage and epoch, and `proof_digest`. A later publication replaces it, so the slot's receipt always describes the published route (`valid_slot`).
  - **After it.** A cancel refuses `retirement_required`, and decision 28's `Transferred` release refuses a slot with a receipt or a routed tenant; both are existing behaviour.
- **Not in E4.**
  - No caller: production stays refusing (D9), and `#[cfg_attr(not(test), allow(dead_code))]` keeps clippy clean.
  - The status view renders a transfer slot holding a receipt as the existing `activated` phase, with `activated`'s generic next step ("retire the tenant to undo"). E6's pending status view gives transfers their own next step, with no new phase (D4). Nothing reaches that state before E6 wires the suffix.
  - No new error code, so no runbook or `NOT_FROM_PANEL_ROUTES` change.
- **Tests** (`control_state.rs`, inline):
  - `dd009_e4_a_transfer_publishes_its_route_with_its_receipt`, through the compare-and-swap:
    - Over the activated predecessor, E=4 to 5 with a new writer and binding: the route and its exact receipt in one generation, read back. The lineage's G9 floor rises to 5.
    - A later publication that changes only the reader, against the first receipt, replaces that receipt with one at its own generation and proof. A cancel then refuses `retirement_required`.
    - The bootstrap: a seeded tenant marked by its transfer's reservation is routed with its first receipt.
  - `dd009_e4_a_transfer_route_refuses_what_its_slot_does_not_hold`, on the pure transition. Each row edits one argument or one field of the state, and the transition refuses with its code:
    - the slot: another operation, each other kind, L - 1 and L + 1, a requested cancellation, an unmarked tenant;
    - the anchor: no expected route, another digest, the new route's digest, a route moved since the reservation (whether the old or the moved digest is named);
    - the plan: A and A + 2;
    - the route: another tenant, shared, authority off, reader routing, another lineage, another audience, E again, below E, and three malformed proofs;
    - a later publication: the reserved route named instead of the receipt's, another epoch, writer or binding;
    - a shared and an authority-off predecessor (lineage and audience equal, so only the predecessor's shape refuses);
    - the bootstrap with a retained G9 floor of 5: epochs 5 and 4, and a bootstrap that names a route. Another lineage has no floor and takes epoch 1, but not 0 or none.
  - `dd009_e4_a_retried_route_cas_never_publishes_at_an_unplanned_generation`: an unrelated revocation wins the race, and the retry refuses `control_state_generation_mismatch` on the winner. Only the winner is published, with the route and the slot unchanged. A fresh plan at the winner's next generation publishes.
- **Red** (`e4-red.txt`). The scaffold keeps the signature and documentation but always refuses `lifecycle_transition_unavailable` (no transfer can publish a route, as before E4). It compiles, and all three tests fail on assertions:
  - the publication over the activated predecessor is refused;
  - the valid call the refusal table starts from is refused;
  - the retried compare-and-swap refuses `lifecycle_transition_unavailable` instead of `control_state_generation_mismatch`.

  Green (`e4-green.txt`): `server::control_state`, 50 passed.
- **Mutants** (`mutations-e4-a.ps1` on the branch and `mutations-e4-b.ps1` on a side worktree, each with the E4 source of `5c2e2672` over `185c102f`; selector `-- server::control_state`; each base 50 passed; `mutations-e4-a.txt`, `mutations-e4-b.txt`). All 29 killed. "Refuses" is `dd009_e4_a_transfer_route_refuses_what_its_slot_does_not_hold`, "publishes" is `dd009_e4_a_transfer_publishes_its_route_with_its_receipt`, and "retried" is `dd009_e4_a_retried_route_cas_never_publishes_at_an_unplanned_generation`.

  | ID | Mutation | Killed by |
  |---|---|---|
  | E4-M1 | another kind's slot publishes (the kind check removed) | refuses |
  | E4-M2 | any lifecycle generation | refuses |
  | E4-M3 | a requested cancellation publishes | refuses |
  | E4-M4 | an unmarked tenant publishes | refuses |
  | E4-M5 | the expected route is not compared with the anchor | refuses |
  | E4-M6 | the published route is not compared with the anchor | refuses |
  | E4-M7 | K3's plan barrier removed | retried, refuses |
  | E4-M8a | the barrier admits a later planned generation | refuses (A + 2) |
  | E4-M8b | the barrier admits an earlier planned generation | retried, refuses (A) |
  | E4-M9a | another tenant's route | refuses |
  | E4-M9b | a shared-pool route | refuses |
  | E4-M9c | an authority-off route | refuses |
  | E4-M9d | reader routing | refuses |
  | E4-M9e | epoch 0 (only `Some`) | refuses (the bootstrap on a lineage without floors) |
  | E4-M9f | a malformed proof | refuses |
  | E4-M10a | a shared-pool predecessor | refuses |
  | E4-M10b | an authority-off predecessor | refuses |
  | E4-M11a | another lineage over the predecessor | refuses |
  | E4-M11b | another audience over the predecessor | refuses |
  | E4-M12 | an epoch equal to a floor is fresh | refuses |
  | E4-M13 | freshness removed | refuses |
  | E4-M13b | freshness from the directory only, not the retained G9 floors | refuses (the bootstrap rows) |
  | E4-M14 | a later publication may change anything | refuses |
  | E4-M15 | a later publication anchored on the reserved route, not its receipt | publishes, refuses |
  | E4-M16 | the receipt records the snapshot's generation, not the planned one | publishes |
  | E4-M17 | the route published without its receipt | publishes, refuses |
  | E4-M18 | the route added beside its predecessor instead of replacing it | all three |

- **Independent replay** (pool `5da4c5ea`, base `f530e149`; synthesis report at commit `41b9dd48`, `reports/5da4c5ea598b43d4bf1753f88b979e8b/ec234e96283f47ef9db523e421bb2783.md`). The pool defined its own 20 mutants; both baselines were 822 passed and 0 failed. 19 were killed, and its M20 survived as an equivalent mutant.
  - M20 turns the `(None, Some(_))` arm of `follows` (`control_state.rs:1877`) to `true`. With a receipt, the anchor is `Some(receipt.route_digest)` (`:1852-1855`). So when the tenant has no current route, `current.map(route_digest).as_deref() != anchor` (`:1889`) already refuses that arm. The explicit `false` arm stays, so the arm does not rely on that later check.
  - The replay's selector `server::failover_suffix` matched no tests, because that module is `server::failover_lifecycle::suffix`. No verdict depends on it. This section's selector, `server::control_state`, is unaffected.

### Validation of this push (`8c6f9b9e`)

- The head is E4 (`5c2e2672`), with the pool's E1 (`e881bc10`, merged as `a74c85da`) and HA `ab294867` (batch 26b, merged as `8c6f9b9e`).
- CI's suite (`cargo nextest run --locked --workspace --all-targets --all-features`, on Windows with `--test-threads 6` and `CARGO_PROFILE_DEV_DEBUG=0`; `e4-nextest.txt`): 6083 tests run, 6083 passed (3 slow), 29 skipped.
- Full lib (`cargo test --locked --features server --lib`; `e4-fulllib.txt`): 3394 passed, 0 failed, 10 ignored.
- `server_guard_differential`: 23 passed (`e4-guard.txt`). `guard.rs` is unchanged; it ran because E1 and batch 26b are new on this branch.
- Clippy 1.100.0 (`--workspace --all-targets --all-features -- -D warnings`): clean, on the branch and on the side tree (`e4-clippy-main.txt`, `e4-clippy.txt`). `cargo fmt --check`: clean.
- `node --test tests/admin_tools.test.cjs`: passed. `tests/api_reference.py` (952 items), `tests/openapi_contract.py`, `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass (`e4-checks.txt`).

### Slice E6: the seal and the release (`599c5495`)

- **Basis.**
  - Ruling D10 keeps E6 with S5.
  - Ruling D4: `Succeeded { receipt }` carries the final E+1 route receipt. A transfer-only completion manifest in immutable terminal history binds it, then K3's `Closed` and S6's receipts. There is no digest cycle and no new rendered phase.
  - Ruling D5: a cancellation flag after T allows only exact settling and Pending, and the slot stays held.
  - Ruling D8 (option A): the terminal, then the guard, then the slot, each against exact historical evidence. Decision 28's headless end already runs that order (approved with its three mutants), so nothing is realigned.
  - Ruling D9: production stays refusing.
  - The E0 review's A1 (D5's cancel-flag exception) and A2 (seal precedence and the exclusion from terminal replay), which E6 owns.
  - The frozen route binding and log shape from "Slice E0".
- **What it does** (`suffix_seal.rs`, a child of `tenant_provisioning`).
  - **The seal**, the suffix's step 11: `Operations::seal_transfer_suffix(intent, owned, completion, snapshot, now)`.
    - It re-reads its ownership (`suffix_holds`).
    - **The slot.** The slot must be the one the transfer reserved at L, for its request; otherwise `actuator_not_owner`. A requested cancellation refuses `operation_cancelled` (D5), and an unpublished route refuses `operation_not_terminal`.
    - **The completion.** The log's last `CompletionResolved` must carry exactly `completion` (its digest), under this owner's attempt and fence, with only `SealPrepared` events after it.
      - Its completion must name the slot's receipt the way the frozen route binding does: the locator, the receipt's digest, its revision and generation A, and the route digest, all at the epoch its startup claimed.
      - Any mismatch refuses `suffix_completion_mismatch`, before anything is written.
    - **The manifest.** It writes the completion manifest (schema `vlite.tenant-deployment.transfer-completion.v1`) create-only at `transfer-completion/{digest}.json` and reads it back.
      - It binds the operation, the tenant, the request, L, the phase two, T's receipt, the completion and its digest, the route receipt, the seal time, and the SHA-256 of the exact terminal bytes it freezes.
      - The seal then appends `SealPrepared` naming the manifest, closes the suffix with the completion's digest (E1's `close_transfer_suffix`), and only then creates the terminal record from the manifest.
    - **A retry.** It reuses a `SealPrepared` committed after this completion only if its manifest is exactly the one this seal would write at that manifest's own time. So the terminal's bytes are the first run's. Any other manifest refuses `suffix_completion_mismatch`.
    - **A closed suffix.** The seal only finishes the terminal and refuses another completion.
  - **The frozen terminal** (`sealed_suffix(intent)`).
    - Any attempt, with no claim, recreates exactly the terminal the manifest froze, from the closed suffix's last `SealPrepared`.
    - The manifest must bind this operation, its suffix and the completion it closed with; otherwise `operation_state_invalid`. A stored terminal other than those bytes refuses `operation_terminal_conflict`.
  - **The release** (D8), through `transfer::end_suffix` and then `finish_suffix`, in this order:
    1. the terminal: `sealed_suffix`, read again;
    2. this operation's guard: `WriteEnabled` to `Released`, by tenant and operation. Another holder refuses `lifecycle_guard_held`.
    3. the slot (`release_suffix`): the slot reserved at L, for this request, uncancelled and holding the very receipt the terminal sealed, released through `release_lifecycle`.

    Each step is idempotent. A slot already released with this terminal's digest is done.
  - **`work`** (`admin.rs`): any attempt finishes a transfer whose suffix closed, with no claim and no T (`finish_suffix`). The outcome reports `ended`.
  - **Status.** No new phase (D4).
    - A sealed transfer still reserved shows `succeeded`, with the command that releases it.
    - A released transfer shows `succeeded`, with "the successor writer serves the tenant's route at the next epoch".
    - An activated transfer shows its own next step: it cannot be cancelled, and T is not sent again.
  - **A1.** `request_cancel` of a transfer its suffix owns refuses `operation_suffix_only` and writes nothing. It used to set the flag on the suffix's slot.
  - **A2.** The generic seal refuses a transfer its suffix owns first, before it replays a stored terminal. A generic replay of the suffix's terminal would release the slot with the guard still write-enabled, skipping D8's guard step.
- **What a parsed control state guarantees** (`valid_slot`).
  - A receipt is never beside a cancellation flag, never for another request or operation, and always describes the published route (its digest, lineage and epoch).
  - A cancel after a receipt refuses `retirement_required`, and E4 refuses under the flag.
  - So the seal takes the published route from the receipt, and the tests build only representable states.
- **Residuals, accepted.**
  - **D5's race.** A cancellation can be requested after `request_cancel` read the journal but before its compare-and-swap, while the suffix claims. It sets the flag on a suffix-owned slot.
    - The flag is never cleared, and only settling and Pending follow.
    - E4 and the seal refuse `operation_cancelled`, and the slot stays held.
  - **A stale suffix owner.** One paused after its final owner check could republish the route between the seal's snapshot read and its close. The terminal would then name a receipt the slot no longer holds. The release refuses, and the slot stays held (fail closed).
  - **A lost acknowledgement plus a successor.** Once the slot is released and the next operation reserved the tenant, a stale end or finish refuses (`actuator_not_owner` or `lifecycle_guard_held`) and touches nothing.
- **Not in E6.**
  - E5's driver (the pool), the production ports and `work_transfer`'s suffix branch (claim, run, then `end_suffix`) wait for E5 and D9.
    - Until then, the tests commit the completion the way step 10 will (`commit_completion`), with E1's test-only `ResolvedSuffixCompletion::for_test`.
    - `work` finishes only a closed suffix.
  - `suffix_completion_mismatch` is raised only in `suffix_seal.rs`, which `admin_tools.test.cjs` does not scan, so `NOT_FROM_PANEL_ROUTES` is unchanged.
  - `docs/HA-ACA.md` changes:
    - new rows for `suffix_completion_mismatch` and `operation_cancelled`;
    - `operation_suffix_only` widened to the seal's replay and a cancellation;
    - transfer step 3's end and the meaning of `ended`.
- **Tests** (`suffix_seal_tests.rs`, plus one in `admin/tests/transfer_verbs.rs`).
  - **The lab.** A known tenant that was never routed, whose old writer published a head at E=1, transferred to E=2 through the transfer verbs' own functions (the reservation, the binding, T and the handoff).
    - E1 claims the suffix, and E4's `transfer_route` publishes the route.
    - The completion is committed as step 10 will commit it.
  - `dd009_e6_a_completed_suffix_seals_then_releases_the_guard_then_the_slot`, with a reader endpoint and with none (decision 32):
    - the manifest's fields, `SealPrepared` and the close's digest;
    - the terminal `Succeeded` with the route receipt;
    - the guard released, then the slot;
    - a rerun by the owner or by any attempt writes nothing, and the next operation reserves after it.
  - `dd009_e6_an_interrupted_end_finishes_with_the_terminal_its_seal_froze`, five faults:
    - the close fails after `SealPrepared`: the owner's retry reuses it, with one `SealPrepared`;
    - the terminal's write fails: any attempt recreates the frozen bytes, with no claim;
    - the guard's release fails: the slot stays held;
    - the slot's release fails: the guard stays released;
    - the slot release's acknowledgement is lost: it is read back.
  - `dd009_e6_the_seal_takes_only_its_owners_completion_of_the_published_route`. Each case refuses with nothing written:
    - another completion;
    - each of the six route-binding fields;
    - an event after the completion;
    - no committed completion;
    - a route republished after the completion;
    - an earlier owner's completion sealed by the next owner, and the stale owner itself (`actuator_fence_stale`);
    - no route published (`operation_not_terminal`);
    - the slot at another L, or for another request (`actuator_not_owner`);
    - a committed `SealPrepared` whose manifest names another route receipt.
  - `dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again`:
    - a closed suffix whose manifest names another route receipt or another terminal digest refuses `operation_state_invalid` and writes nothing;
    - a stored terminal sealed at another time refuses `operation_terminal_conflict`;
    - with the guard released and the slot's release failed, a slot at another L or for another request refuses `actuator_not_owner`, and the slot stays held. Restored, the finish releases it.
  - `dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed` (D5 and A1):
    - the flag is set inside `request_cancel`'s compare-and-swap, while the suffix claims;
    - the earlier grant's acting events and a later claim's refuse;
    - E4 and the seal refuse `operation_cancelled`, and the generic seal `operation_suffix_only`;
    - no terminal is written, and the slot stays held with its flag.
  - `dd009_e6_the_generic_seal_refuses_a_suffix_owned_transfer_first` (A2): before the route and after E6 sealed it. Decision 28's end refuses alike. Nothing is written.
  - `dd009_e6_a_generic_cancellation_refuses_a_suffix_owned_transfer` (A1).
  - `dd009_e6_an_old_end_never_touches_the_next_operations_slot_or_guard`.
  - `transfer_verbs::dd009_e6_work_finishes_a_sealed_suffix_with_no_claim_and_no_t`, through the command line: status at `activated` and at `succeeded`, then `work` by another worker finishes the release with no claim and no T, and reports `ended`.
- **Red** (`e6-red.txt`, made by `e6-scaffold.py`). The scaffold compiles: E6's methods refuse `operation_not_terminal`, and A1, A2 and the status arms are reverted.
  - All 9 tests fail on assertions or on an unwrap of the scaffold's refusal. The refusals carry `operation_not_terminal` where `operation_suffix_only`, `operation_cancelled`, `operation_state_invalid` or `suffix_completion_mismatch` was expected.
  - Green (`e6-green.txt`): 9 passed.
- **Mutants, first run** (`mutations-e6-a.ps1` and `mutations-e6-b.ps1` with `mutate2.ps1`, in two side worktrees detached at `599c5495`; selector `-- server::tenant_provisioning`; each base 781 passed; `e6-mut-a.txt`, `e6-mut-b.txt`). 44 mutants: 31 killed, 13 survived.
- **The survivors' tests** (`93b71cd7`, tests only). Each survivor's binding was reached only through another check, so the first tests could not tell it was gone:
  - E6-M3: the slot for another operation with the same request. The seal refuses it (three rows), and so does the release with the guard released (three rows).
  - E6-M7: a next owner resolves its own completion after an earlier owner's, and the seal takes the last one committed.
  - E6-M8: a completion committed under this owner's fence by another attempt. E1 appends only the owner's own events, so the test writes it raw (`rewrite_last_event`).
  - E6-M9: the same attempt, claimed again after another owner. The completion it resolved at its earlier fence is not this owner's.
  - E6-M16a, b, d, e and f: the manifest rows now number 11, one per field the frozen terminal binds.
  - E6-M19: after a seal whose close failed, the open suffix's journal is given the completion's digest raw (`edit_journal`). Nothing seals it (`operation_not_terminal`).
  - E6-M20: a slot this operation already released, but with another terminal, is not this release done (`actuator_not_owner`).
  - E6-M33 and E6-M33b: the new `dd009_e6_only_a_closed_suffix_with_its_completion_counts_as_closed`. No suffix, an open suffix, and a closed suffix without its completion (written raw) are not closed, so `work` finishes none of them.
- **Mutants, re-run** (`mutations-e6-c.ps1` in the same two side worktrees, detached at `76155a40`, which carries `93b71cd7`; same selector; each base 789 passed; `e6-mut-c1.txt`, `e6-mut-c2.txt`). All 13 survivors are killed. Every file was restored byte-exact (SHA-256 checked).

  In the table, "seal" is `dd009_e6_the_seal_takes_only_its_owners_completion_of_the_published_route`, "history" `dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again`, "race" `dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed`, "generic" `dd009_e6_the_generic_seal_refuses_a_suffix_owned_transfer_first`, "cancel" `dd009_e6_a_generic_cancellation_refuses_a_suffix_owned_transfer`, "old end" `dd009_e6_an_old_end_never_touches_the_next_operations_slot_or_guard`, "interrupted" `dd009_e6_an_interrupted_end_finishes_with_the_terminal_its_seal_froze`, "completed" `dd009_e6_a_completed_suffix_seals_then_releases_the_guard_then_the_slot`, "closed" `dd009_e6_only_a_closed_suffix_with_its_completion_counts_as_closed`, and "work" `transfer_verbs::dd009_e6_work_finishes_a_sealed_suffix_with_no_claim_and_no_t`.

  | ID | Mutation | First run (`599c5495`) | Re-run (`76155a40`) |
  |---|---|---|---|
  | E6-M1 | the slot's cancellation flag ignored (D5) | race | |
  | E6-M2 | the slot's lifecycle generation L ignored | history, seal | |
  | E6-M3 | the slot's operation ignored | survived | seal, history |
  | E6-M3b | the slot's request digest ignored | history, seal | |
  | E6-M4a | the route binding's locator not compared | seal | |
  | E6-M4b | the route binding's receipt digest not compared | seal | |
  | E6-M4c | the route binding's revision not compared | seal | |
  | E6-M4d | the route binding's generation A not compared | seal | |
  | E6-M4e | the route binding's route digest not compared | seal | |
  | E6-M4f | the route binding's epoch not compared | seal | |
  | E6-M5 | the committed completion's digest not compared | seal | |
  | E6-M6 | any event may follow the committed completion | seal | |
  | E6-M7 | the first `CompletionResolved`, not the last | survived | seal |
  | E6-M8 | the owner's attempt not compared | survived | seal |
  | E6-M9 | the owner's fence not compared | survived | seal |
  | E6-M10 | the seal's route binding skipped | seal | |
  | E6-M11 | the seal's ownership re-read skipped | seal | |
  | E6-M12 | a committed `SealPrepared` never reused (a new manifest each time) | interrupted, seal | |
  | E6-M13 | a reused manifest not verified | seal | |
  | E6-M14 | a closed suffix takes another completion | completed | |
  | E6-M16a | the frozen terminal: the manifest's completion digest not compared | survived | history |
  | E6-M16b | the frozen terminal: the manifest's completion not compared | survived | history |
  | E6-M16c | the frozen terminal: the manifest's route binding skipped | history | |
  | E6-M16d | the frozen terminal: the manifest's T receipt not compared | survived | history |
  | E6-M16e | the frozen terminal: the manifest's lifecycle generation not compared | survived | history |
  | E6-M16f | the frozen terminal: the manifest's request digest not compared | survived | history |
  | E6-M17 | the frozen terminal's digest not compared | history | |
  | E6-M18 | a stored terminal that differs is not a conflict | history | |
  | E6-M19 | the frozen terminal before the suffix closed | survived | history |
  | E6-M20 | the release's done check ignores the terminal digest | survived | history |
  | E6-M21 | the release does not read the slot again (L, request, flag) | old end, history | |
  | E6-M22 | D8: the slot before the guard | work, interrupted, old end, history, generic | |
  | E6-M23 | D8: no guard release | work, completed, interrupted, old end, history, generic | |
  | E6-M24 | D8: the guard before the terminal | race, history | |
  | E6-M26 | A2 removed | race, generic | |
  | E6-M27 | A2 after the terminal replay | generic | |
  | E6-M28 | A1 removed | race, cancel | |
  | E6-M29 | `work`'s finish branch removed | work | |
  | E6-M30 | status: the arm of a sealed transfer still reserved | work | |
  | E6-M31 | status: the arm of a released transfer | work | |
  | E6-M32 | status: the arm of an activated transfer | work | |
  | E6-M33 | `suffix_closed`: any suffix-owned journal | survived | closed |
  | E6-M33b | `suffix_closed`: closed, without the completion | survived | closed |
  | E6-M36 | `work`'s finish branch does not report `ended` | work | |

### Review 9f1ca36a (E1): F2-F6 pinned (`0d26fe6f`)

The pool's independent review of E1 (report `4055804a…`, at `3646871e`) showed no safety violation and six Majors.

- F1 (an ambiguous append is idempotent only at the tail) is frozen into E5 v2 by ruling: single-flight appends, and every `Unknown` reconciled before progress ("Slice E0").
- F2-F6 needed tests only. The production code already enforced each property, and the mutants below show that the earlier tests did not pin them.

- **Tests** (`failover_suffix/contract_tests.rs` and `journal_tests.rs`):
  - **F2**, each literal bound alone, accepted at the bound and refused one past it:
    - `review_f2_a_text_is_at_most_2048_utf8_bytes`: 2048 and 2049 UTF-8 bytes, by the validator, the encoder and the decoder, whatever the character count;
    - `review_f2_a_vector_holds_at_most_128_entries`: 128 and 129, for each vector of a pending classification and for a round's dependencies;
    - `review_f2_an_event_is_at_most_65536_bytes`: 65536 and 65537 encoded bytes, and a valid encoding padded with whitespace to each;
    - `review_f2_a_suffix_holds_at_most_256_events`: the 256th append lands, a distinct 257th refuses `suffix_capacity` and writes nothing, and a journal indexing 257 does not read.
  - **F3** `review_f3_legacy_suffix_state_round_trips_byte_exact`: E0's suffix state is the 193-byte golden (no newline), with its four fields in order and both optional fields omitted while unset. Once set, each optional field has its exact encoding after them.
  - **F4** `review_f4_an_ambiguous_claim_retry_needs_the_exact_resulting_generation`: once the owner has appended, a retry of the original claim with its predecessor refuses `actuator_fence_stale` and writes nothing.
  - **F5** (ruling D5):
    - `review_f5_a_claim_captures_cancellation_at_its_final_read`: a cancellation requested during the claim's journal write, after its earlier slot reads found none, is captured, and the grant cannot act.
    - `review_f5_a_cancelled_owner_appends_all_nine_settling_events`: `RouteObserved` included; the four acting events refuse.
  - **F6** `review_f6_close_refuses_a_readback_without_its_exact_completion_digest`: the close's write lands, then its read-back finds another digest, none, or bytes that do not parse, and the close refuses `operation_indeterminate`.
- **Mutants** (`mutations-e1r.ps1` on the branch at `0d26fe6f`'s tree; selector `-- server::tenant_provisioning server::failover`; base 970 passed; `e1r-mut.txt`). All 13 killed, each by the test written for its property, with exactly one test failing per mutant.

  | ID | Mutation | Killed by |
  |---|---|---|
  | R-F2a | `MAX_TEXT` 2049 | `review_f2_a_text_is_at_most_2048_utf8_bytes` |
  | R-F2b | `MAX_REFERENCES` 129 | `review_f2_a_vector_holds_at_most_128_entries` |
  | R-F2c | `MAX_EVENT_BYTES` 65537 | `review_f2_an_event_is_at_most_65536_bytes` |
  | R-F2d | `MAX_EVENTS` 257 | `review_f2_a_suffix_holds_at_most_256_events` |
  | R-F2e | a text bounded in characters, not UTF-8 bytes | `review_f2_a_text_is_at_most_2048_utf8_bytes` |
  | R-F2f | the references' bound removed | `review_f2_a_vector_holds_at_most_128_entries` |
  | R-F2g | the rounds' bound removed | the same |
  | R-F2h | the reasons' bound removed | the same |
  | R-F3 | the suffix state's field order changed | `review_f3_legacy_suffix_state_round_trips_byte_exact` |
  | R-F4 | an ambiguous claim settles at any later generation | `review_f4_an_ambiguous_claim_retry_needs_the_exact_resulting_generation` |
  | R-F5a | the grant keeps the cancellation its first slot read found | `review_f5_a_claim_captures_cancellation_at_its_final_read` |
  | R-F5b | `RouteObserved` is acting | `review_f5_a_cancelled_owner_appends_all_nine_settling_events` |
  | R-F6 | the close's read-back digest not compared | `review_f6_close_refuses_a_readback_without_its_exact_completion_digest` |

### Review of E0, A3: exact-byte journal goldens (`76155a40`)

The E0 review's A3 asked that a journal with no suffix keep its exact pre-E0 bytes, field order included. The earlier tests compared keys, through `to_value`.

- **Test** (`tenant_provisioning/tests.rs`, `dd009_e0_review_a3_a_journal_without_a_suffix_keeps_its_exact_bytes`):
  - The real writer's claimed journal, without a step and with one, is byte for byte its pre-E0 golden.
  - A journal from before the fence (no attempt, fence 0) and a closed one decode and re-encode to their exact bytes.
  - A frozen copy of the pre-E0 struct reads each golden, and refuses a journal with a suffix.
- **Mutants** (in `mutations-e6-c.ps1`, the same run at `76155a40`):

  | ID | Mutation | Killed by |
  |---|---|---|
  | A3-M1 | the review's mutant: `closed` before `steps` | the A3 test |
  | A3-M2 | an absent attempt written as `null` | the A3 test |
  | A3-M3 | fence 0 written | the A3 test, and `arm::tests::an_untimed_legacy_handle_requires_operator_reconciliation` and `arm::tests::legacy_handles_decode_without_rewriting_the_journal` |

### Seed-publish review B1-B3, and two of its test gaps (`2e81f7e5`)

The coordinator's review of the seed facade (`review-seed.md`, on the pool's `9d105054`) found three Majors in `seed/bootstrap.rs`, each reproduced with a fixture test. It also predicted, without running them, three mutants that the tests would not kill. Each fix below is test-first.

- **B1: a recovery base takes precedence over a claimed writer.**
  - Before, a successor writer that a transfer left with a recovery base was refused `seed_publish_claimed`. That code's action, clearing a stopped seed publication with a headless transfer, is wrong for a live successor.
  - `seed_publish` now checks the base first and refuses `seed_publish_base_present`, before and after the successor publishes its own head.
  - `seed_publish_claimed` stays for the headless, base-free stopped publication. A head without a base still refuses `seed_publish_base_present`.
- **B2: recovery binds the seed's own, unextended baseline.**
  - Before, after a crash lost the publication receipt, recovery accepted any empty baseline under the claim with the seed's lineage, format and dimensions. It could write a receipt binding the seed to another database's head.
  - Recovery now requires the manifest's database object to be the verified seed's (`seed.database_digest`), and a head with no index.
  - It does not check the head's chain digest or sequence again. For an unindexed head, `open_archive_ha_at` (through `resolve_ha_baseline`) already requires the chain digest to be that database object's and the sequence to be its commit count (`cloud_backup/archive.rs`, the `None` arm of `index`). `Manifest::check` already requires exactly one database object (`cloud_backup.rs`, lines 840-849).
- **B3: an oversized Published record is corrupt metadata, not an outage.**
  - Before, a record past its 1 MiB bound surfaced as the store failure `cloud_store_failed` (502), unlike a malformed record within the bound, because `resolve_ha_baseline` reads the record with `ApiError::from`.
  - `recovery_error` now maps exactly that error to `seed_publish_receipt_mismatch`: `cloud_store_failed` with the message "the cloud object is larger than expected", the only form `StoreError::TooLarge` takes. Other store failures still propagate.
  - **CR-S5-8** (owner, `cloud_backup.rs`): in `resolve_ha_baseline`, map `StoreError::TooLarge` on the Published record to `cloud_set_corrupt`, as the archive's own reads already do (`missing_object` in `cloud_backup/archive.rs`). The facade's arm is then unused and can go.
- **Test gaps** (the reviewer's predictions; the production code is unchanged):
  - Gap 1: recovery's two authority reads must agree. A same-seed, unextended baseline published under the claim between them passes every other check.
  - Gap 2: a concurrent create of the authority record is a race the facade resolves by reading the winner back, not a refusal.
  - Gap 3 (the receipt's file and directory synchronization) needs a filesystem fault seam the facade does not have, so it stays a residual.
- **Tests** (`seed/bootstrap_tests.rs`). The helper `publish_baseline` makes a second publication under the seed claim through the ordinary protocol.
  - `review_b1_a_successor_with_a_recovery_base_refuses_base_present`.
  - `review_b2_recovery_refuses_a_manifest_naming_another_database` (a `rewrite_manifest` `"database"` arm).
  - `review_b2_recovery_refuses_a_different_valid_empty_baseline`: the reviewer's fixture.
  - `review_b2_recovery_refuses_a_head_the_writer_extended`: the claimed writer appends a genuine checkpoint (`append_checkpoint_ha`).
  - `review_b3_an_oversized_published_record_is_a_receipt_mismatch`.
  - `review_gap_recovery_refuses_a_head_that_moved_between_its_reads`: the other baseline is published by a store hook between the two reads.
  - `review_gap_a_concurrent_create_reads_the_winner_back`: the other record is created by a store hook just before the facade's create-only write. A matching record is claimed and published at E=1. Another scope's record refuses `authority_identity_mismatch` and stays unclaimed.
- **Red** (`seedb-red.txt`, before the fix):
  - B1 refused `seed_publish_claimed`.
  - B2's replacement baseline was accepted: `unwrap_err` met `Ok`.
  - B3 refused `cloud_store_failed`.
  - The `"database"` row passed before the fix. The rewrite leaves the head's chain digest at the seed's, so the archive already refuses the manifest; the row is a pin.
  - The extended-head and gap tests were written after the fix. Their red is their mutant below: SB-B2-index restores the pre-fix behaviour for that test, and SG-1 and SG-2 remove the guard each pins.
- **Green:** 24 passed (`-- seed::bootstrap_tests`).
- **Mutants** (in the branch's working tree, selector `-- seed::bootstrap_tests`). Both batches ran against `bootstrap.rs` exactly as `2e81f7e5` commits it, and the second also against its tests as committed:
  - `mutations-seedb.ps1`, before the gap tests, base 22 passed (`seedb-mut.txt`);
  - `mutations-seedg.ps1`, base 24 passed (`seedg-mut.txt`).

  Every file was restored byte-exact.

  | ID | Mutation | Killed by |
  |---|---|---|
  | SB-B1 | the claimed writer checked before the recovery base | `review_b1_a_successor_with_a_recovery_base_refuses_base_present` |
  | SB-B2-digest | any single database object, not the seed's | `review_b2_recovery_refuses_a_different_valid_empty_baseline` |
  | SB-B2-index | an extended (indexed) head accepted | `review_b2_recovery_refuses_a_head_the_writer_extended` |
  | SB-B3 | the oversized-record arm removed | `review_b3_an_oversized_published_record_is_a_receipt_mismatch` |
  | SG-1 | recovery's two authority reads not compared | `review_gap_recovery_refuses_a_head_that_moved_between_its_reads` |
  | SG-2 | a concurrent create refuses `writer_authority_exists` instead of reading the winner back | `review_gap_a_concurrent_create_reads_the_winner_back` |
  | SB-B2-digest-2 | SB-B2-digest again, over the test as refactored onto `publish_baseline` | `review_b2_recovery_refuses_a_different_valid_empty_baseline` |
- **Docs.**
  - `HA-ACA.md`: the rows for `seed_publish_claimed`, `seed_publish_base_present` and `seed_publish_receipt_mismatch`, in the decision 23(c) section and in S2's runbook rows (`83f8abed`, after S2's command `6988d6b7` merged with batch 28).
    - The section's opening now points to S2's usage instead of saying the command does not exist yet.
    - Its recovery sentence now says a rebuilt receipt records the publication only. It is not permission to publish or serve, and a later transfer makes it historical. This is the review's closing recommendation.
  - `dd009-seed-publish.md`: step 2's precedence, the recovery paragraph and its runbook lines.
  - Not mine: the review also finds "No environment variable is read" too broad in `dd009-s2-image.md` (line 596), because `azure::connect` reads `IDENTITY_ENDPOINT` and `IDENTITY_HEADER` for managed identity. That is S2's record.

### Validation of this push (code as at `83f8abed`)

- **The head.**
  - E6 (`599c5495`) and its survivors' tests (`93b71cd7`).
  - The E1 review's F2-F6 tests (`0d26fe6f`) and the A3 goldens (`76155a40`).
  - The seed review (`2e81f7e5`).
  - `cargo fmt` for the three test commits before it (`85e1b25c`). `0d26fe6f`, `93b71cd7` and `76155a40` each fail `cargo fmt --check` on their own. They are not rewritten, so the mutant runs above stay attributable to them.
  - HA `8d2c7cd5` (batch 28, with S2's `authority seed-publish` `6988d6b7`), merged as `f318a3c8`.
  - The seed rows in `HA-ACA.md` (`83f8abed`), then this record and one more `HA-ACA.md` sentence, both docs only.
- **Results**, in a side worktree detached at `83f8abed` (`validate-push.ps1`):
  - CI's suite (`cargo nextest run --locked --workspace --all-targets --all-features`, on Windows with `--test-threads 6` and `CARGO_PROFILE_DEV_DEBUG=0`; `e6-nextest.txt`): 6143 tests run, 6143 passed (5 slow), 30 skipped.
  - Full lib (`cargo test --locked --features server --lib`; `e6-fulllib.txt`): 3452 passed, 0 failed, 10 ignored.
  - `server_guard_differential`: 23 passed (`e6-guard.txt`). `guard.rs` is unchanged; the test ran because batch 28 is new on this branch.
  - Clippy 1.100.0 (`--workspace --all-targets --all-features -- -D warnings`): clean (`e6-clippy.txt`). `cargo fmt --check`: clean.
  - `node --test tests/admin_tools.test.cjs`: 1 passed. `tests/api_reference.py` (952 items), `tests/openapi_contract.py` (6 tests), `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass (`e6-checks.txt`).
- **Not merged: HA `1da1a8dc` (batch 29).**
  - It appeared after this validation began. A dry run (`git merge-tree`) merges it cleanly.
  - Outside docs, it changes none of this branch's files: `writer_authority.rs` and its `bootstrap.rs`, `vlite-server.rs`, `Cargo.toml`, the CI workflow, the qualify scripts and their tests.
  - Its tests run seed-publish once and assert no code that B1-B3 change.

### Slice E5-W: `work` runs the transfer suffix (`5ac51fff`, `1ee9ff92`)

- **Basis.**
  - The coordinator, after E5 v2 landed (batch 30): "start wiring `work_transfer`'s suffix branch (claim, run, end_suffix; production refuses per D9)".
  - Ruling D1 C: a post-T resume uses an opaque `TransferLanded`, minted only from a sealed, read-back `TransferPrepared` (a `Reconciling` phase two settles only to G4's exact `Landed`). Any attempt may claim the suffix, with no `ActuatorStopped`, from the predecessor fence it read.
  - Ruling D5 (a cancellation flag after T allows only settling and Pending), D8 (the terminal, the guard, then the slot: E6's `end_suffix`) and D9 (production stays refusing; a durable Pending with custody held is an honest interim result).
  - Decision 28: a headless transfer of a never-routed tenant ends at T and never through a suffix.
- **What it does.**
  - `transfer.rs`:
    - `SuffixRunner { ready, run }`: what runs a transfer's suffix for `work`, E5's driver over its ports.
    - `Unqualified`, the production runner: `ready` and `run` refuse `qualification_missing` (409), the create worker's existing code for "no accepted qualification evidence". There is no production runner over `driver::run_suffix` (D9: no production constructors).
    - `ends_at_t(objects, intent, landed)`: T moved a record with no head and the tenant is unrouted (the case `claim_suffix` refuses `suffix_headless`).
    - `resumable(ops, objects, authority, intent, runner)`: only when `runner.ready()`. Stage `Landed` mints from the sealed record (`minted`); stage `Dispatched` settles through E2's `settle_landed`, whose refusals pass through; any other stage is `None`. A transfer that ends at T is never resumed.
    - `suffix(ops, objects, authority, intent, attempt, runner, now)`, in this order: the authority names the target; T read again (`landed`); `None` for a transfer that ends at T, with nothing claimed; `runner.ready()?`, so production refuses before anything is claimed; `suffix_predecessor` read now; `claim_suffix`; `runner.run`. `Complete` runs `end_suffix` (seal, guard, slot) and reports `Ended`; `Pending` reports its reason and keeps custody, as does a refusal.
  - `admin.rs`: `work_with` and `work_transfer` take the runner. The command line's `TransferWork` and the generic `work` pass `&transfer::Unqualified`. `work_transfer`'s order:
    1. a closed suffix: `finish_suffix` (E6, unchanged);
    2. `finishable`: decision 28's `end` (unchanged);
    3. `resumable`: if `Some`, no `transfer::work`, and `journal_recorded` is read from the journal;
    4. otherwise `transfer::work` (steps 1-6, T, the handoff) and `record`, then `finishable` ends a headless transfer as before;
    5. `suffix`.
  - The output's `transfer` object gains `suffix_pending` (`null`, or why the suffix this work ran is pending), and the audit event names it when pending.
- **Behaviour change in production.**
  - Before: `work` of a transfer with steps after T (T moved a head, or the tenant is routed) returned `outcome: transferred`, `ended: false`, exit 0.
  - Now: the same effects up to T, the handoff and T's journal step, then `qualification_missing` (exit 1), the message ending "; T landed and is recorded, but the transfer did not end; operation …, attempt …, outcome transferred", audited with the code. A retry by the same attempt writes nothing and refuses the same way. Another attempt is refused `actuator_fence_unproven`, as before: production never resumes, so its path up to T is unchanged and it never settles a dispatched T as another attempt (W-M2 pins this).
  - Why exit 1: D9 says production refuses, and automation must not treat a transfer that cannot finish as progressing. Where a suffix runs, a Pending one is exit 0 with `suffix_pending`.
  - Headless never-routed transfers are unchanged: they end at T, and one whose slot was cancelled after T still returns `ended: false` (exit 0).
- **Tests** (`admin/tests/transfer_verbs.rs`).
  - Fakes:
    - `Runner`: `Completes` (what E5's driver does with every port's evidence at hand: the guard handoff, E4's `transfer_route` at T's epoch, then `commit_completion`), `Pending(reason)` or `Refuses(code)`. It counts its runs.
    - `Driven`: E5's real `driver::run_suffix` over ports whose evidence is all pending.
    - `Lab::work_by` runs `work_with` with a runner; `Lab::listed()` lists the tenant in the control state so E4 may publish a route for it.
  - New:
    - `dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing`: `qualification_missing` after T with T recorded, custody held and no suffix in the journal; the audit event; a retry writes nothing; a fresh attempt is refused `actuator_fence_unproven` with nothing written, also over a T its attempt never sealed.
    - `dd009_e5w_a_completed_suffix_ends_the_transfer_in_the_same_work`: claim, run, `end_suffix`: `Succeeded`, the guard and then the slot released, `ended: true` in the output and the audit; later work by any attempt, from the command line too, writes nothing and runs no suffix.
    - `dd009_e5w_a_pending_suffix_keeps_custody_and_any_attempt_resumes_it`: exit 0 with `suffix_pending`, custody held; three resumes (one attempt twice) each re-claim the suffix with the authority and the phase two unchanged; a completing run then ends it.
    - `dd009_e5w_a_fresh_attempt_resumes_a_landed_t_without_proof`: after the command line's refusal and an `actuator_fence_unproven`, a fresh attempt resumes and ends the transfer with no T. The failover reservation's claims are unreadable during the resume (`1ee9ff92`): a sealed T resumes from its own record.
    - `dd009_e5w_a_resumer_settles_a_dispatched_t_and_runs_the_suffix`: over `landed_unsealed` (`Reconciling`, guard held), a fresh attempt settles T (sealed `TransferPrepared`), the suffix hands over the guard and the transfer ends, with `journal_recorded: false`; over `dispatched_unlanded`, `transfer_indeterminate` (outcome `unknown`), no run, nothing written.
    - `dd009_e5w_a_refused_suffix_keeps_custody`: the suffix's code with "T landed and is recorded, but the transfer did not end"; custody held; a later work resumes and ends it.
    - `dd009_e5w_a_headless_transfer_of_an_unrouted_tenant_never_runs_a_suffix`: it ends at T (`Transferred`); unrecorded, a fresh attempt is refused `actuator_fence_unproven` and the attempt that sent T ends it; the runner never runs. It passes on the scaffold by design: it pins decision 28's exclusion (W-M8, W-M11).
    - `dd009_e5w_the_driver_keeps_a_pending_suffix_durable`: E5's driver binds T (`LandedBound`) and stops at the handoff; a resume by another attempt binds it again under its own fence, one event per claim (see Residuals).
  - Updated for the refusal (`unqualified(lab, id, attempt)` asserts it), fourteen tests that ran `work` on a transfer with steps after T: `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch`, `dd009_a_routed_tenants_transfer_keeps_its_slot_for_the_suffix`, `dd009_an_https_cancel_of_a_transfer_changes_nothing_at_any_stage`, `dd009_a_published_seed_is_the_base_of_its_first_transfer`, `dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`, `dd009_e2_a_resumer_settles_a_landed_t_and_mints_it_from_the_sealed_bytes`, `dd009_e6_work_finishes_a_sealed_suffix_with_no_claim_and_no_t`, `dd009_a_work_that_lost_the_claim_reports_unknown_while_the_claimant_may_send_t`, `dd009_a_work_that_lost_the_claim_before_its_phase_two_existed_reports_unknown`, `dd009_a_transfer_competes_for_the_slot_with_a_reader_change_and_a_retirement`, `dd009_after_the_handoff_one_successor_claims_and_the_old_writer_is_fenced`, `dd009_a_cancel_sealed_before_the_dispatch_persisted_leaves_t_unlandable`, `dd009_the_slot_binding_adapter_and_handoff_agree_on_one_transfer` and `dd009_work_and_cancel_never_write_the_twin`.
  - **Red.** A scaffold (the trait, `Unqualified` and the runner threaded through unused) compiles; `cargo test --locked --features server --lib -- server::tenant_provisioning::admin::tests::transfer_verbs` then fails 19 and passes 27 (`wiring-red.txt`): seven new tests (all but the headless one) and twelve updated ones, each behaviourally (`Ok` where the refusal is expected, `suffix_pending` null, `ended: false`, or `actuator_fence_unproven` where a resume is expected). The last two updated tests were found by the green run. W-M16 below (the suffix branch removed) fails exactly the 21.
- **Mutants** (`mutations-wiring.ps1` over `mutate2.ps1`, selector `-- server::tenant_provisioning`, in a side tree at `5ac51fff`; W-M6b at `d039d821`; logs `wiring-mut.txt`, `wiring-mut-m6b.txt`). W-BASE: 804 passed.

  | Mutant | Change | Failing tests |
  |--------|--------|---------------|
  | W-M1 | the suffix claims before the runner's readiness | `dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing`, `dd009_e5w_a_fresh_attempt_resumes_a_landed_t_without_proof`, `dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch`, `dd009_a_routed_tenants_transfer_keeps_its_slot_for_the_suffix` |
  | W-M2 | the resume ignores readiness (production resumes) | 7, including the production test, `dd009_e2_a_resumer_settles_a_landed_t_and_mints_it_from_the_sealed_bytes` and `dd009_a_cancel_sealed_before_the_dispatch_persisted_leaves_t_unlandable` |
  | W-M3 | a pending suffix reported as ended | the pending test, the driver test |
  | W-M4 | a completed suffix does not end the transfer | 5 `dd009_e5w_*` |
  | W-M5 | no resume | 5 `dd009_e5w_*` |
  | W-M6 | the resume settles a sealed T too (`settle_landed` for every stage) | survived at `5ac51fff`: on a sealed phase two `settle` answers `Landed` after re-reading the reservation claim, so it is stricter, not weaker. Killed as W-M6b at `d039d821` by the fresh-attempt test, whose claims are unreadable (`1ee9ff92`) |
  | W-M7 | the resume never settles a dispatched T | the resumer test |
  | W-M8 | the resume ignores decision 28 | the headless test |
  | W-M9 | the suffix ignores decision 28 | `dd009_a_cancellation_requested_after_a_headless_t_keeps_the_slot_held` |
  | W-M10 | a headless transfer ends at T even when routed | the routed-tenant test |
  | W-M11 | no transfer ends at T | the cancelled-headless test, the headless test |
  | W-M12 | a resumed T reported journaled without reading the journal | the resumer test |
  | W-M13 | a completed suffix not reported as ended | 5 `dd009_e5w_*` |
  | W-M14 | the audit omits `suffix_pending` | the pending test |
  | W-M15 | production is ready (refuses only when run) | 7, as W-M2 |
  | W-M16 | no suffix branch (the work after T as before) | 21: the 14 updated tests and every new one but the headless test |
  | W-M17 | the output omits `suffix_pending` | the pending test, the driver test |

- **Docs.**
  - `HA-ACA.md`: the transfer section (ruling D9: `work` refuses `qualification_missing` once T landed and is recorded; where a suffix runs, the claim, the run and the end, and a Pending exit 0 with `transfer.suffix_pending`), the outcome table, a `qualification_missing` row and the test inventory row.
  - `tests/admin_tools.test.cjs`: `qualification_missing` is now raised in `transfer.rs`, which the scan reads, so it joins `NOT_FROM_PANEL_ROUTES`, with its comment line. The panel never calls a `work` route.
- **Residuals and reports.**
  - **The suffix log grows per claim.** E5's driver matches earlier events per identity, and every `work` claims the suffix again under a new fence, so each run of a Pending suffix appends its events again (one `LandedBound` per claim when it stops at the handoff). E1's bound (`suffix_capacity`, the journal's size limit) stops it, after which the claim refuses. A long-Pending suffix in production would reach it. This belongs to E1 and E5's design; options are to re-claim only from a stale owner, or to keep the identity for the same attempt.
  - **E5's mutants.** E5's evidence re-ran only D-M7 after the pool hardened the append tail; the other 19 were killed on the code before. This wiring does not change the driver.
  - **No completion through `work` with E5's driver.** *(Resolved by `f7730f7b`: see "E6 review ruling 1" below.)* `Driven` shows the driver's durable Pending through `work`. A completion through `work` with the real driver needs route ports that publish through E4; E5's `Fake` is private and fakes publication. The completing path is covered by `Runner::Completes`, which commits the completion E5 resolves.
  - **A resumed T that its sender never recorded stays unrecorded.** The suffix's claim moves the fence past the sender's, and the suffix state carries T's receipt, so `journal_recorded: false` is the final answer for such a transfer. *(Now an E7 entry requirement: before `claim_suffix`, a resumer journals T read-first; see "Slice E0", the E7 entry requirements.)*

### Seed review B3: the arm's removal, held back for WP-B1

- CR-S5-8 (`7528c6a4`, batch 32) makes `resolve_ha_baseline` report an oversized Published record as `cloud_set_corrupt`, which `recovery_error` maps to `seed_publish_receipt_mismatch`. The arm matching the store's "larger than expected" message is then unused.
- Its removal is written and tested. Without that arm, `review_b3_an_oversized_published_record_is_a_receipt_mismatch` passes through the `cloud_set_corrupt` arm. SB-B3b (that arm removed too) fails it, with `recovery_refuses_another_epoch` and `review_b2_recovery_refuses_a_manifest_naming_another_database`.
- It is not in this push. WP-B1 (pool plan `41520354`) owns `seed/bootstrap.rs` and `dd009-seed-publish.md` until it lands, so the removal and its sentence in `dd009-seed-publish.md` follow WP-B1. Until then the unused arm stays; B3's behaviour is the same either way.

### E6 review ruling 1: E5's driver composed with K3, E4 and E6 through `work` (`f7730f7b`)

- **Basis.** The E6 review (pool `8323edf5`, report `a6891449`), ruling 1: a real driver-produced completion (real K3 replay plus E4 publication, no forged manifest) goes through `work_transfer` into `end_suffix`, for both closure kinds, a Pending classification and an empty roster; Pending and an empty roster produce no terminal and no custody release. This is the driver-to-E6 integration pin the review found missing.
- **The runner** (test-only: `admin/tests/transfer_composition.rs`, declared by `#[path]` at the end of `transfer_verbs.rs`). `Composed` is `work`'s `SuffixRunner` over E5's real `driver::run_suffix`. Its ports act for real wherever this crate can:
  - the handoff: the guard's `enable_writes` for the seeded target, under T's operation;
  - K3: `closure::begin`, `resume`, `finish` and `reresolve` over the reader-enrollment fixture's authentic records (`enrollment::tests::fixture`, at K3 epoch 2, which is the Lab's T epoch), with K3's own index and journal;
  - E4: `Snapshot::transfer_route` on the Lab's control state at the K3 plan's generation, read back from the slot's receipt. The plan's route generation is the control state's generation plus one at its first read.
  - Only the successor's claim, its first head, its admission and the volumes' classification are fixtures. Nothing forges the completion: the driver resolves it, `work` hands it to E6 (`end_suffix`), and E6 seals it against the slot.
- **Tests** (selector `server::tenant_provisioning::admin::tests::transfer_verbs::composition`):
  - `dd009_compose_a_driver_completion_ends_the_transfer_through_work`, for the reader-fleet handoff and for `NoReadersRequired` (none desired): one `work` runs T, claims the suffix and runs the driver through the 14 event kinds of `COMPLETED` (D3's order, ending with E6's `SealPrepared`). E6 seals `Succeeded` with the slot's receipt of exactly the published route, closes the suffix, and releases the guard and then the slot. K3 released the old readers' references and still holds the replacement's. Later work writes nothing.
  - `dd009_compose_a_pending_classification_keeps_custody_until_it_commits`: after the route was published and K3 closed, a pending volume ends the work with exit 0 and `suffix_pending`. Nothing is sealed, the guard and the slot stay held, and the log ends with `PendingClassification`. Once the volumes commit, another attempt resumes K3's Closed closure, reads the route back (it publishes nothing) and ends the transfer.
  - `dd009_compose_an_empty_roster_never_completes`: the driver stops pending after K3 closed, with no round, no classification and no completion. No terminal and no custody release, and a second run finds it the same.
  - These pin the integration and passed when written (slice A alone, `f7730f7b`: clippy 1.100 clean, `server::tenant_provisioning::admin::tests` 108 passed). They are not a red; the epoch tests below are this runner's reds.
- **Closes the E5-W residual** "No completion through `work` with E5's driver".

### The startup epoch check (`39409982`)

- **Basis.** The coordinator approved a driver check that startup evidence names T's epoch, on condition that a legitimate startup claim's epoch equals T's landed epoch on every path (fresh, resumed and re-claimed), shown by file and line, with a red-first test (a startup port returning an epoch above every floor but not T's), the check and a mutant.
- **The precondition holds by construction** (lines at `39409982`):
  - T writes the successor at `current.epoch + 1`, with no writer and phase `Recovering` (`AuthorityStore::transfer_exact`, `authority.rs:488-530`, the epoch at 494-498).
  - The one successor claim requires no writer and `Recovering` (`authority.rs:335`) and claims at the record's epoch unchanged (`AuthorityStore::claim`, `authority.rs:329-361`, the epoch at 340). It is one-shot.
  - `TransferLanded` has one constructor, `minted` (`transfer.rs:504-526`), from `Stage::Landed`, whose sealed candidate sets `epoch: candidate.epoch` (`failover_lifecycle.rs` `sealed`, 835-867, at 860). Every path reaches it:
    - fresh: `landed` → `stage` (`failover_lifecycle.rs:952-970`) → `sealed`;
    - resumed: `settle_landed` → `resume::settle` (`failover_lifecycle_resume.rs:139-182`) → `sealed`;
    - re-claimed: the suffix identity must match T's receipt (`journal.rs:79-84`, and `same_landed` in `claim_suffix`), so it carries the same `TransferLanded`.
- **The check.** `driver.rs` `at_t(landed, startup)`: startup evidence whose epoch is not `landed.epoch()` is `Changed` (Pending). `drive` checks the claim before it records `ClaimObserved` and the first head before it records `FirstHeadObserved`. `completion` needs no second check: it `require`s those recorded events.
- **Tests** (`transfer_composition.rs`, the composed runner):
  - `dd009_compose_a_startup_claim_not_at_ts_epoch_is_never_acted_on`: the old writer served E=2 (`served_at_two`), so T lands at 3, while the claim, K3's binding and the route all name 2. That is above every floor of this never-routed tenant, so E4 would publish it and E6 would seal it. The driver stops pending after the guard handoff (T's own effect); K3 began nothing, no route, no seal.
  - `dd009_compose_a_first_head_not_at_ts_epoch_is_never_acted_on`: the claim is at T's epoch, the first head names 3; the driver stops pending before it records the first head.
- **Red** (`epoch-red.txt`, the tests without the check): the claim test's transfer ended `Succeeded` with its route at 2 while T landed at 3 (`left: (Bool(true), Null)`); the first-head test ran on into K3 (`ReaderPlanPrepared`). Green (`epoch-green.txt`): `server::tenant_provisioning` and `server::failover`, 1245 passed.
- **Mutants** (`mutations-f1.ps1` over `mutate2.ps1`, in the side tree at `8e763de8`; selector `-- server::failover server::reader_apply server::tenant_provisioning`):

  | ID | Mutation | Result |
  |---|---|---|
  | EC-M1 | drop the claim's check, `at_t(landed, &claim)?` | killed: `dd009_compose_a_startup_claim_not_at_ts_epoch_is_never_acted_on` |
  | EC-M2 | drop the first head's check, `at_t(landed, &startup)?` | killed: `dd009_compose_a_first_head_not_at_ts_epoch_is_never_acted_on` |
  | EC-M3 | the check always passes (`if true`) | killed: both tests |
  | EC-M4 | `==` becomes `>=`, so a later epoch passes | killed: the first-head test (its head names 3, above T's 2) |
  | EC-M5 | `==` becomes `<=`, so an earlier epoch passes | killed: the claim test (its claim names 2, below T's 3) |

### E5 driver review F1: a same-owner replay adopts its own unrecorded supersession (`8e763de8`)

- **Basis.** The E5 driver review (pool `f1a65202`, report `92483d6a`), F1 (medium, recovery):
  - K3 durably supersedes P1 with P2 (`driver.rs` conflict path).
  - The process then crashes, or the `ReaderPlanPrepared(P2)` append is unapplied or unknown, before E1 records P2.
  - Every same-owner retry resumes P2 from K3, meets P1 under the same identity in `record()`, returns `Changed`, and stays Pending forever. Only a fresh claim (a new identity) recovers.
- **Ruling:** option 1, adopted. On replay, when K3's resumed Prepared differs from the recorded one, the driver appends it only if all of these hold:
  - it is exactly one validated supersession step from the recorded checkpoint;
  - the binding and the owner are the same;
  - the holds are retained;
  - no publication or closure evidence for the old plan conflicts.
  Anything else keeps the refusal, and `record()`'s equality is not relaxed for arbitrary plans.
- **K3** (CR-E3-2's surface, `reader_apply/closure.rs`, `closure/journal.rs`, `closure/replay.rs`):
  - `closure::Supersession { predecessor, owner }`, with read-only accessors: the validated Prepared-to-Prepared step (CR-E3-1) that installed a Prepared checkpoint. `predecessor` is the checkpoint it superseded; `owner` is the owner whose index entry appended it (never the owner that later loads it).
  - `journal::load` sets `History::superseded` at each chained step it validates (`closure/journal.rs` Prepared→Prepared arm), so it names the step behind the latest Prepared checkpoint.
  - `ParentHeld::superseded()`: `None` from `begin`; the step from `supersede` in the run; `History::superseded` from `resume`. A run and its replay agree.
  - The encodings, the chain validation and the hold checks are unchanged.
- **Driver** (`driver.rs` `held_prepared`, the Prepared arm of `drive`). Under cancellation it records nothing, as `prepared()` does. Otherwise it appends K3's resumed checkpoint as `ReaderPlanPrepared` only when:
  - K3 names a step (`held.superseded()` is `Some`);
  - the step's owner is this run's K3 owner (`owner(identity, owned)`);
  - this identity's last event is a `ReaderPlanPrepared` whose receipt is `checkpoint(binding, step.predecessor())`. That receipt names the binding, and K3's load binds every entry of the chain to it. Being the last event also rules out any `RouteObserved`, `ReaderClosed` or later evidence after the old plan.
  - The holds: `resume` returned `Prepared` only after `require_held` on every old and replacement hold.
  - Otherwise the arm falls through to `prepared()` and `record()`, unchanged.
  - The adoption is an ordinary acting append: an unknown outcome stops the run `Unresolved`, as every append does.
- **Driver fake aligned with real K3** (`driver_tests.rs` `Fake::supersede`): it now calls the real `ParentHeld::supersede` with the route generation bumped, so K3's own index gains one chained step and the inventory is kept. It no longer resets the index or rewrites the inventory revision. `publish_conflict_supersedes_or_stays_pending_without_retrying_another_a` asserts that shape: the index's first two checkpoints are the chain, the route generation is 9 and the inventory revision is the original.
- **Tests** (selector `server::failover::operations::phase_two::lifecycle::suffix::driver`; K3: `server::reader_apply::closure::supersede_tests`):
  - `a_same_owner_retry_adopts_the_supersession_a_crash_left_unrecorded`: the report's regression, adapted to the fix. The first run stops at publication; `supersede_unrecorded` performs a real K3 supersession that no run recorded. The same owner's retry completes: E1 records P1 then P2 (14 events), the route is published at generation 9, and K3 began once.
  - `an_unapplied_supersession_append_is_adopted_by_the_same_owner_retry`: a publication conflict, and `Fault::Before` on the run's own P2 append (journal write 6). The run stops `suffix effect unresolved` with nothing published. The retry adopts and completes, with one K3 begin, one supersession and the route at 9.
  - `an_unapplied_adoption_stops_unresolved_then_the_next_retry_adopts`: `Fault::Before` on the adoption's own append. The run stops `suffix effect unresolved` before any route; the next retry adopts.
  - `replay_refuses_every_supersession_but_its_own_single_step`, five cases. Each retry stays `suffix evidence pending` with the log, the published route and the holds unchanged:
    - `two-steps`: K3 is two steps ahead of the recorded plan.
    - `other-owner`: the first owner began P1; the second owner resumed and recorded P1; then the first owner's late step landed in K3.
    - `binding`: the binding changed (K3's load refuses).
    - `released-hold`: a hold is gone (K3's resume refuses).
    - `route-observed`: P1's route was published and observed before K3 superseded.
  - `superseded_names_the_one_step_behind_each_prepared_in_run_and_on_resume` (K3): `None` for the first checkpoint, in the run and on resume. After each of two steps, the immediate predecessor and the appending owner, equal on resume. A loader at a higher fence still sees the appending owner.
- **Red** (`f1-red.txt`): the side tree at `39409982` with only the new `driver_tests.rs` (the fix and the K3 accessor absent), `-- suffix::driver`: 3 failed, 20 passed.
  - The regression and the in-run append test got `Pending(SuffixPending { reason: "suffix evidence pending" })` from the retry.
  - The adoption-fault test got the same reason instead of `suffix effect unresolved`: no append was attempted.
  - The refusal table and the aligned conflict test pass before the fix, as expected: they pin that the fix adopts nothing else, and the mutants below show their teeth. The K3 test needs the new accessor, so it has no pre-change red; F1-M5 to F1-M8 kill through it.
- **Green** (`f1-green.txt`): `-- server::failover server::reader_apply server::tenant_provisioning`, 1200 passed. Clippy 1.100 (all targets, all features) and fmt are clean.
- **Mutants** (`mutations-f1.ps1`, side tree at `8e763de8`, same selector; base 1200 passed):

  | ID | Mutation | Result |
  |---|---|---|
  | F1-M1 | adopt a step of any owner (`step.owner() == owner` becomes `true`) | killed: the refusal table, its `other-owner` case |
  | F1-M2 | adopt without the chain check (`*receipt == checkpoint(binding, step.predecessor())` becomes `true`) | killed: the refusal table, its `two-steps` case |
  | F1-M3 | compare the identity's last `ReaderPlanPrepared` instead of its last event | killed: the refusal table, its `route-observed` case |
  | F1-M4 | never adopt (`if false && adopt`) | killed: the three adoption tests |
  | F1-M5 | K3's load names the loader, not the appending owner, as the step's owner | killed: the refusal table (`other-owner`) and the K3 test |
  | F1-M6 | `supersede` installs the checkpoint without naming the step | killed: the K3 test (the driver adopts only on resume, from K3's load) |
  | F1-M7 | K3's load never names the step (`History::superseded` stays `None`) | killed: the three adoption tests and the K3 test |
  | F1-M8 | K3's load names the new checkpoint as its own predecessor | killed: the three adoption tests and the K3 test |

### E6 review ruling 2: `plan_digest` is authenticated by the driver, not by E6

- E6's `binds` (`suffix_seal.rs:161-176`) compares the completion's route with the slot's receipt: the locator, the receipt's digest, the decimal revision, the generation A, the route digest, and the startup epoch. It does not compare `RouteBinding::plan_digest`.
- The driver does. `route_binding` (`driver.rs:467-498`) rebuilds the whole expected `RouteBinding`, including `plan_digest` from K3's `ParentHeld::plan_digest` or `ResolvedClosure::plan_digest`, and requires equality before it records `RouteObserved` (in the drive) and again in `completion` (`driver.rs:810`), before it resolves.
- So `plan_digest` is authenticated only transitively: E6 trusts that a `ResolvedSuffixCompletion` comes from the driver. `ResolvedSuffixCompletion` (`failover_suffix.rs:58-76`) has private fields. Its only production constructor is `driver::resolve_completion` (`driver.rs:139-166`); `for_test` exists only under `cfg(test)`.
- **Dependency, recorded:** if anything ever needs a second production constructor of `ResolvedSuffixCompletion`, E6 must compare `plan_digest` itself (against K3's Prepared plan), in the same change.

### E5 mutant replay 92a3dcb9: D-M3 as two boundaries

- **Basis.** The E5 replay (pool `92a3dcb9`, at HA `8c422bb1`; synthesis `2ec05939:reports/92a3dcb90ce548ec992f074a7a8804cb/99603c20a8a5452ca786e197ea7937f6.md`) compiled all 33 variants and killed every one under both `server` and `server ha-fault-barriers`. It is labelled INCOMPLETE only because of D-M3's pre-K3-begin reading. The coordinator ruled that D-M3 is recorded as two boundaries.
- **K3's durable begin is enforced by construction.**
  - In `driver.rs` (unchanged since `8c422bb1`, lines 570-604), publication's inputs exist only in K3's `ParentHeld`, which only `closure.resume` or `closure.begin` returns (575-579). Those inputs are the plan digest (`held.plan_digest()`, 590) and the route plan built from `held.route()` and `held.checkpoint()` (593-600).
  - So a publication before the durable begin has no inputs. A mutant cannot place one there without fabricating a plan, and that would add semantics rather than remove a check.
- **E1's durable Prepared observation is the executed variant, and it is killed.** R1 moved `held_prepared(&binding, &held, &owner)?` (589) after the route publication, before `observe_route`. It failed the publisher's last-event assertion (`ReaderPlanPrepared` must be the last event before publication; driver tests, `T:471`).
- **The six S-only survivors stay killed by the named gate.** EC-M1..EC-M5 survive the driver selector `S` alone; composed tests C (`dd009_compose_a_startup_claim_not_at_ts_epoch_is_never_acted_on`) and H (`dd009_compose_a_first_head_not_at_ts_epoch_is_never_acted_on`) kill them. Supersession F1-M6 survives `S`; K3's `superseded_names_the_one_step_behind_each_prepared_in_run_and_on_resume` (K) kills it.
  - C, H and K stay in E5's named gate: `server::tenant_provisioning::admin::tests::transfer_verbs::composition` and `server::reader_apply::closure::supersede_tests`.
  - The synthesis's smaller focused killers are optional. They would duplicate C, H and K.
