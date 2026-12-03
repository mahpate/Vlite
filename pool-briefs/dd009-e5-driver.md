# DD-009 slice E5: the ordered suffix driver (pool code task; scratch brief, never merged)

Repository: mahpate/Vlite. Base: this scratch commit = S5 `2314d292` (E0, E1 `e881bc10`, E2, E4 `5c2e2672`, HA `ab294867`
with K3 E3/E3') plus this brief. Implement exactly the **frozen E5 contract** in
`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md`, section "Slice E0", block
"**E5 (pool)**" (it starts at the line `- **E5 (pool)**, in failover_suffix/driver.rs. **Frozen** ...`). That block is
normative: identifiers, parameter lists, the step/event table, the route rules, the no-reader rules (decision 32), the
cancellation rules (D5) and the additive edits. Read also: E1's evidence `dd009-e1-suffix-journal.md` (its "Decisions for
S5": which `SuffixEvent`s are settling and which are acting), `src/server/failover_suffix/{journal,contract}.rs`,
`src/server/reader_apply/closure.rs` and its journal/replay files, `src/server/control_state.rs` (`transfer_route`), and
`src/server/tenant_provisioning/transfer.rs` (`TransferLanded`).

## Exclusive write scope (every other path is forbidden; a change elsewhere fails the task)

1. `src/server/failover_suffix/driver.rs`: the implementation (today a declaration stub).
2. `src/server/failover_suffix/driver_tests.rs` (NEW): all E5 tests, declared from `driver.rs` with
   `#[cfg(test)] #[path = "driver_tests.rs"] mod tests;` (a `#[path]` inside a file under `failover_suffix/` resolves
   beside that file).
3. `src/server/tenant_provisioning.rs`: ONLY the one authorized line beside `TransferLanded`'s re-export:
   `pub(in crate::server) use suffix_journal::SuffixOwned;`.
4. `src/server/failover_suffix/journal.rs`: ONLY the authorized `SuffixOwned::identity(&self, landed: &TransferLanded,
   context: &IdentityContext) -> Result<contract::SuffixIdentity, ApiError>` (and private helpers it needs), built exactly
   as `identity_matches` checks it, refusing a `landed` whose operation, L or receipt differs from the grant's.
5. `src/server/reader_apply/closure.rs`: ONLY the read-only `ParentHeld::{route, checkpoint, plan_digest}` accessors
   (CR-E3-2): the Prepared plan's `closure::Route`, its checkpoint digest, and the SHA-256 of the plan's canonical bytes.
6. `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e5-suffix-driver.md` (NEW): your evidence.

Do NOT implement CR-E3-1 (K3 supersede); your fakes model both a supersede that answers
`PortError::Pending(Changed, "route plan superseded")` and one that returns a fresh chained plan. Add no production
constructor of any port and no production caller of `run_suffix`/`resolve_completion` (D9). No new dependency, no
Cargo.toml edit, no new error code.

## Required behaviour (tests must prove each; all ports faked, recording an effect log)

- Steps 1-11 in the frozen order (D3); K3 Prepared (step 6) strictly before any route publication (step 7); serving,
  drain and `Closed` (step 8) after the route; S6 per closed round in roster order (step 9); completion (step 10) only
  from fresh reads compared with their events.
- Restart/idempotency: an event committed under the current identity is re-verified, never appended twice; one under an
  earlier owner is history and is re-resolved and appended under the current identity; an effect is never repeated: its
  step first reads its resource and adopts an applied outcome. Crash at every step boundary and rerun.
- `PortError::Pending` before step 9 returns `SuffixResult::Pending` with nothing appended (log unchanged, custody held);
  `Unresolved` and `Refused` stop the run with no further effect and no blind retry.
- Route: plan built from the Prepared plan (`route_generation`, route digest, binding generation, E4 anchor);
  `control_state_generation_mismatch` from `publish` is never retried at another A: call `supersede`, then publish again;
  with the Pending supersede fake the run stays Pending with holds kept. `RouteBinding` names the slot receipt exactly
  (locator, digest, revision = A decimal, generation = A, route_digest).
- No readers (decision 32): steps 6-8 still run; `NoReadersRequired` reaches S6; desired == 0 alone is never evidence.
  Cover both closure kinds end to end.
- Cancellation (D5): only settling runs; no handoff, K3 begin/supersede, route publication, S6 commit or completion;
  result Pending with the slot held.
- Every acting step calls `suffix_holds` and re-reads its resource version just before its final owner check (D2); a
  failed CAS repeats both. K3 `Owner` = SHA-256 of the identity's (operation_id, attempt) with `owned.fence_generation()`.
- `resolve_completion` is the only maker of `ResolvedSuffixCompletion`; its digest is SHA-256 of
  `serde_json::to_vec(&completion)` of the completion step 10 appended; one round and one quarantine per volume.

## Evidence required (in your doc; no fabricated results)

1. Red-first: a compiling refusal-only scaffold; record the behavioural failures (not compile errors).
2. Mutants, each in a copy OUTSIDE the checkout, one at a time, each killed by a named test; at least: D-M1 Complete on a
   Pending port; D-M2 event appended before its effect's readback; D-M3 route before K3 Prepared; D-M4 publish retried at
   a new A instead of supersede; D-M5 skip steps 6-8 when desired == 0; D-M6 an acting step under cancellation; D-M7
   re-append a current-identity event; D-M8 repeat an Unresolved effect; D-M9 one completion read trusted from its event
   string; D-M10 completion omits a volume; D-M11 digest over other bytes; D-M12 `identity` accepts a foreign landed;
   D-M13 K3 owner not the current grant's.
3. Checks, all actually run: `cargo fmt --all -- --check`; `cargo clippy --locked --features server --lib --tests -- -D
   warnings`; `cargo test --locked --features server --lib -- server::failover server::tenant_provisioning
   server::reader_apply server::control_state`; and the full `cargo test --locked --features server --lib`. Put build
   output outside the checkout. Report exact counts; state anything not run.
