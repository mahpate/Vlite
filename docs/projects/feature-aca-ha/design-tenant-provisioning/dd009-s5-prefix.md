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

  Merges of `mahpate-vlite-ha-continue`: `d4efbe87` (`68a4d5fc`), `4551afc2` (`23ff83a8`), `f15523ea` (`24200a3b`) and `2332dd3e` (`6005c9df`). None of them changed a file in this write scope.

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
  - **The slot port (CR-S5-L1).** `LifecycleSlots::slot(tenant) -> Result<Option<Slot>, SlotUnavailable>` is read fresh at every check. `Slot` is `{ tenant, operation_id, target: TargetBinding, guard_bound, cancellation_requested }`. `check_slot` refuses, in this order:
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
  - No production constructor exists for `Managed` or the driver, and there is no production `LifecycleSlots` (CR-S5-L1). A production takeover still refuses `actuator_fence_unproven`.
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