# DD-009 S5 prefix: lifecycle and reservation integration for steps 1-6 (offline evidence)

- **Authority.** Coordinator decision 4, made under the user's delegation ("Don't stop untill HA is delivered, take your best judement in my absens for any approval."), assigned this slice. It is an agent implementation record, not an owner confirmation, a qualification or a gate change. The owner session folds it into the PRDs; this file does not edit them.
- **Scope.** The S5 prefix: frozen steps 1-6 of the DD-009 identity and ordering contract (`design-tenant-provisioning.prd.md`, "DD-009 frozen identity and ordering contract") plus the managed-entry exclusions. Gap and test IDs (G1-G10, T1-T14) are those of the reviewed S5 gap report, `655067af:reports/a4554bacddcf49b3a1b470781ceb9852/7a15be1378fc406abb1900538535410a.md`. Steps 7-10 (S2/S3/S4/S6) are out of scope; only typed ports needed to compile are added.
- **Base.** Branch `mahpate-ha-s5-prefix`, created from `origin/mahpate-ha-ci-green` at `dd61a55e3a07da6063659b578e1622e052393356`.
- **Write scope.** `src/server/failover.rs`, `failover_operations.rs`, `failover_phase_two.rs`, `failover_phase_two_tests.rs`, `auto_failover.rs`, `tenant_provisioning/guard.rs`, the new `failover_lifecycle.rs` and `failover_lifecycle_tests.rs`, and this file. No integrator, S2, S3, reader or production-constructor file is edited.
- **Method.** Each test is written first and run against the code before its fix. Where a test needs an API that did not exist, a compiling scaffold that keeps the old behaviour is added first, so the red is behavioural, not a compile error; the scaffold is recorded with its red. After the fix, at least one mutation that reverts each guard is applied with `mutate.ps1` (one exact, unique text replacement; the file is restored and its SHA-256 re-checked), and the failing tests are listed.
- **Mutation selector** (unless a row says otherwise): `cargo test --locked --features server --lib -j 6 --no-fail-fast -- server::failover server::auto_failover server::tenant_provisioning::guard`. Baseline at `dd61a55e`: 162 passed, 0 failed (2980 lib tests in total).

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
