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
