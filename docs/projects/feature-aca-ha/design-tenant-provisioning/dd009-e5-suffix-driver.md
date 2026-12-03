# DD-009 E5 v2: ordered suffix driver

Implemented against the E5/E5 v2 freeze in `dd009-s5-prefix.md`, on S5
`5ed51f9e` plus the pool brief. Replayed `31800ef0040ca71cf20c92ec7c26d9e2ee6ad758`
with `git cherry-pick -n`; no commit, branch switch, push, production adapter,
production caller, dependency, or error code was added.

## Implementation

`run_suffix` walks the landed, handoff, claim, first-head, admission, Prepared,
route, Closed, and per-volume classification boundaries in order.
`resolve_completion` alone constructs a resolved completion, after fresh reads
compared with the current identity's events. Its digest is SHA-256 of
`serde_json::to_vec(&completion)`. Completion retains the whole closed roster in
native order, with exactly one classification receipt per volume, and leaves
`CompletionResolved` last for E6 (which owns `SealPrepared` and sealing).
Once completion exists, a later Pending read cannot append a new classification
checkpoint after it. Re-resolution also refuses a completion followed by any
non-`SealPrepared` event; an existing seal-preparation tail remains valid.

Replay keys observations by their step and identity, and classification
receipts by their preceding closed volume, not by arbitrary receipt locators.
Current-identity evidence is compared, not appended again. A new owner
re-resolves and records its own evidence without repeating applied effects.
Pending classification is durable; other Pending ports stop at the previous
checkpoint. Refused errors propagate. Unresolved outcomes stop before another
port or append; adapters must read resources and adopt applied outcomes, never
blindly repeat an effect.

G1 obtains the actual target through `RoutePort::target`, checking route digest,
tenant, startup epoch, and binding generation in that order. Route publication
uses the Prepared generation, with the frozen startup/admission/Prepared proof
digest. Its result is read back before recording `RouteObserved`. The driver
checks the exact lifecycle receipt locator, canonical receipt digest, decimal
revision, generation, route digest, and plan digest. A publication generation
conflict calls `supersede`, never retries at a fabricated new generation.
A second conflict is superseded and left Pending rather than spun on.

G2 preserves the original Prepared digest separately from the latest K3
checkpoint. `ResolvedClosure` exposes the verified route, canonical plan digest,
and Prepared checkpoint; a Closed restart rebuilds the same route plan and
rechecks both `ReaderPlanPrepared` and `RouteObserved`.

G3's test-only landed fixture uses real accept/check/reserve/bind/work/record
verbs and `transfer::landed`, with a known tenant. No proof constructors were
introduced. Both Handoff and NoReadersRequired use real K3
begin/resume/finish/reresolve over fake resources and reach S6's fake.

Cancellation never dispatches handoff, begin, supersede, route publication,
classification commit, or completion. The frozen handoff interface has no
observation-only method, so the driver conservatively skips that port entirely
under cancellation while allowing the remaining settling observations. An
already published route can still be read and K3 finished, with a durable
Pending classification and custody retained. Every acting driver boundary
checks `suffix_holds`; adapters remain responsible for their resource-version
read and final resource-owner CAS (D2). K3 receives SHA-256 of the canonical
`(operation_id, attempt)` with the current suffix grant's fence.

F1 uses one synchronous append at a time. Immediately after any append error,
the next driver store operation is `read_suffix_events`. Only the exact
current-identity tail is adopted. An unchanged, different, or unreadable tail
stops Unresolved. An equal historical event is not tail adoption.

The supersede fake models both the frozen Changed/Pending response and a fresh
plan. The latter retains the prior index and all holds, and binds the prior
Prepared digest into the new immutable plan's inventory revision. This is
test-only modeling of the chain: the production K3 loader was not changed to
accept CR-E3-1's not-yet-landed Prepared-to-Prepared transition.

## Behavioral red first

Declared the frozen interfaces and a compiling refusal-only implementation,
using the replayed identity accessor and real landed fixture. The command
`cargo test --locked --features server --lib pending_port_keeps_the_landed_checkpoint_without_completing`
compiled and ran: **0 passed, 1 failed, 3405 filtered out**. The test received
Pending but found zero events instead of the required landed checkpoint
(`left: 0`, `right: 1`). This is behavioral red, not a compilation failure.
The scaffold's existing unused-item warnings were not counted as failures.

## Focused evidence

The final focused selector (`suffix::driver::tests` plus
`resolved_plan_preserves_the_prepared_checkpoint_across_restart`) passed
**20 tests**, with 3404 filtered out.

| Test | Evidence |
|---|---|
| `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` | Both kinds end to end; strict event/effect order; roster order; exact route receipt, proof, and completion digests |
| `restart_is_idempotent_for_current_identity_and_reresolves_for_new_owner` | Current identity appends nothing twice; takeover appends fresh evidence without new holds, handoff, route, or classification effects |
| `pending_at_each_boundary_stops_then_restart_adopts_effects` | Pending at 15 port boundaries; no completion; recovery adopts existing effects |
| `interruption_at_every_event_boundary_recovers_without_duplicate_effects` | Before-write failure at each of all 13 E5 events; restart restores the exact event sequence, with each effect applied once |
| `unresolved_and_refused_stop_without_later_effect_or_blind_retry` | Both outcomes stop; no drain, classification, or retry inside the run |
| `route_target_rejects_digest_tenant_epoch_and_binding_before_publish` | All four G1 checks, with later checks isolated from the digest check |
| `publish_conflict_supersedes_or_stays_pending_without_retrying_another_a` | Pending supersede keeps old holds; successful fake chains a fresh Prepared plan before publishing again |
| `lost_append_ack_adopts_exact_tail_and_continues_in_the_same_run` | `Memory::fault(Op::Put, "journal.json", Fault::After, 0, 1)`; one copy of each event, same-run progress |
| `unapplied_append_stops_before_the_next_step_then_restart_records_once` | Corresponding `Fault::Before`; next step absent, restart records both once |
| `an_equal_historical_event_is_not_an_ambiguous_append_tail` | An earlier equal event cannot settle an unapplied append |
| `completion_rereads_every_dependency_instead_of_trusting_events` | Ten fresh completion reads are independently made Pending; changed claim bytes are rejected |
| `completion_rejects_missing_duplicate_or_changed_volume_rosters` | Fresh roster cannot drop a volume, become empty, or duplicate one |
| `restart_rejects_changed_prepared_or_route_evidence_from_closed_k3` | Prepared digest and all six route-binding fields are independently changed and rejected |
| `pending_classification_is_durable_and_later_resolves_without_losing_a_volume` | S6 Pending survives replay, then resolves with complete volume coverage |
| `cancelled_grant_only_settles_and_keeps_custody` | Cancellation before handoff permits settling only |
| `cancellation_after_publication_never_commits_classification_or_completion` | Cancellation after publication settles Closed and Pending without acting |
| `identity_rejects_a_foreign_landed_transfer_and_invalid_context` | Foreign sealed transfer and malformed context are refused |
| `pending_port_keeps_the_landed_checkpoint_without_completing` | Original behavioral red is green |
| `resolved_plan_preserves_the_prepared_checkpoint_across_restart` | Prepared and resolved route/plan digest/checkpoint match through finish and restarted Closed resume |
| `completed_suffix_keeps_the_e6_tail_shape_even_when_a_later_read_is_pending` | A later Pending does not spoil a completed log; only seal-preparation events may follow completion |

## Required checks actually run

All commands used a session-local `CARGO_TARGET_DIR` outside the checkout.

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Passed |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | Passed |
| `cargo test --locked --features server --lib -- server::failover server::tenant_provisioning server::reader_apply server::control_state` | 1113 passed, 0 failed, 2311 filtered out |
| `cargo test --locked --features server --lib` | 3414 passed, 0 failed, 10 ignored |

No required check was skipped. The ten ignored tests are reported as ignored,
not as passes. Logs reside in the task session's `files` directory:
`e5-red.txt`, `e5-targeted-final.txt`, `fmt.txt`, `clippy-server.txt`,
`clippy-barriers.txt`, `tests-required.txt`, and `tests-full.txt`.

## Mutation evidence

All **20 requested mutants were killed**, in an external source copy, one at a
time. Each execution compiled, ran the named test below, and exited 101 with
`test result: FAILED`; compilation errors were not counted as kills.

| ID | Mutation | Killed by test |
|---|---|---|
| D-M1 | Return Complete for Pending | `pending_port_keeps_the_landed_checkpoint_without_completing` |
| D-M2 | Record route observation before publication readback | `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` |
| D-M3 | Publish before K3 begin/Prepared | `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` |
| D-M4 | Retry publication at another A without supersede | `publish_conflict_supersedes_or_stays_pending_without_retrying_another_a` |
| D-M5 | Skip reader-plan/route/Closed work for an empty reader roster | `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` |
| D-M6 | Dispatch handoff under cancellation | `cancelled_grant_only_settles_and_keeps_custody` |
| D-M7 | Re-append already verified current-identity events | `restart_is_idempotent_for_current_identity_and_reresolves_for_new_owner` |
| D-M8 | Retry an Unresolved publication | `unresolved_and_refused_stop_without_later_effect_or_blind_retry` |
| D-M9 | Take completion's claim from its event instead of a fresh read | `completion_rereads_every_dependency_instead_of_trusting_events` |
| D-M10 | Omit a volume and its quarantine from completion | `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` |
| D-M11 | Hash startup instead of the completion bytes | `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` |
| D-M12 | Skip the foreign-landed identity guard | `identity_rejects_a_foreign_landed_transfer_and_invalid_context` |
| D-M13 | Supply a different K3 owner digest | `both_closure_kinds_complete_in_order_with_exact_receipts_and_digest` |
| D-M14 | Omit target route-digest comparison | `route_target_rejects_digest_tenant_epoch_and_binding_before_publish` |
| D-M15 | Omit target epoch comparison | `route_target_rejects_digest_tenant_epoch_and_binding_before_publish` |
| G2-M1 | Hash the route instead of the whole resolved plan | `resolved_plan_preserves_the_prepared_checkpoint_across_restart` |
| G2-M2 | Use the latest checkpoint of any phase as Prepared | `resolved_plan_preserves_the_prepared_checkpoint_across_restart` |
| F1-M1 | Continue after append error without re-reading | `unapplied_append_stops_before_the_next_step_then_restart_records_once` |
| F1-M2 | Adopt the read log without comparing its tail | `unapplied_append_stops_before_the_next_step_then_restart_records_once` |
| F1-M3 | Stop on a lost acknowledgement despite the exact committed tail | `lost_append_ack_adopts_exact_tail_and_continues_in_the_same_run` |

During the campaign, review found the additional E6 tail case: a transient
classification Pending after a previously completed run must not append a
checkpoint after completion. The collected source now protects that boundary
and tests both a legitimate seal-preparation tail and an invalid non-seal tail.
After that hardening, the affected replay mutant D-M7 was compiled and killed
again against the collected implementation. This was **21 compiled mutation
executions**, not a claim that all twenty were re-run after the tail hardening.

`mutate-e5.py`, `mutants.json`, `mutants-recheck.json`, and
`mutant-<ID>.txt` retain the runner, observed summaries, and behavioral failures
in session artifacts. After the campaign, `cargo clean --package vlite` forced
a pristine package rebuild, followed by the final focused run and all five
required checks above, so no mutant executable was used for final validation.
The isolated source copy has been removed; build outputs and evidence logs
remain outside the checkout.
