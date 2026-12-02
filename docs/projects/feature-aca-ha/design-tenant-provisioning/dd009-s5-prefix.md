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
  - `NotDispatched`: the journal never reached `Reconciling` (`Accepted`, `Reserved`, `ReportReady`, `Acknowledged`, `TransferPending`, `Cancelled`). Dispatch persists `Reconciling` before its CAS, so this operation never issued T.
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

- **What this does not do.** `history` seals nothing, so a superseded `Reconciling` journal stays `Reconciling`; the settlement is the returned value. `Overtaken` stays ambiguous by design. A later operation's own journal (its expected record equal to the old candidate, as in side 2) is evidence the lifecycle can combine, but `history` reads one journal and the current authority only. No production caller exists; the lifecycle coordinator below uses it for superseded operations.

## Change requests for the integrator

These need files outside this slice's write scope, so they are proposed rather than made.

- **CR-S5-1: production target-profile classifier.** Replace `failover::NoManagedTargets` in `failover_command` and `auto_command` with a positive classifier of DD-009 targets before any DD-009 creation is enabled: `Managed` for every target created under DD-009, `Legacy` only on positive evidence, `Err(ProfileUnavailable)` on any doubt. It runs once per manual command and once per supervisor tick, so it should be cheap or cache an immutable positive answer. Target guards must not be used: legacy shared-SMB managed tenants hold them too.
- **CR-S5-2: runbook codes.** Add `failover_managed_target` and `failover_profile_unavailable` to the failover refusal codes in `docs/HA-ACA.md` (the list near "`failover_fence_unconfirmed`, mismatches with `failover_ack_mismatch`") and to the runbook-link list in `feature-aca-ha.prd.md` (EPIC-010 item 7). Both codes are unreachable until CR-S5-1 lands.