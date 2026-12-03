# DD-009 E7 lane R (resource fencing, route adapter, retained route provenance)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. It governs the process, validation, mutants and your lane doc. Implement packet R per `pool-briefs/dd009-e7-design-report.md` section 4.2, against the signatures frozen in `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 1-3, lane R).

## Must hold

- Takeover linearizes at each resource's own CAS head (the guard, and the control-state route). The version is read before the final owner check.
- An old request prepared before retirement fails, and is never re-ETagged.
- `RouteAdapter` builds a frozen E4 target and publishes at the planned A only. Its readback checks the live route plus the exact slot receipt, L, E, A and the proof/plan. `HandoffAdapter` likewise fences at its own head.
- The retained provenance chain (an unrouted reservation preimage, then the E4 publications) has its head in the same control-state CAS. The record is written and read back before the head. Orphans confer nothing. Legacy records omit the field, and legacy bytes stay byte-identical (prove it with a test).
- `Objects::no_reader_route_history` returns the authentic retained history. For missing legacy or genesis data it returns `Unsupported`, never a backfill. Lane B consumes it; do not change its signature.
- The generic guard's semantics are unchanged. Only the fence-aware handoff helper and the version envelope are added.

## Tests and mutants

- Red-first tests (a)-(g) per 4.2, including the D2 paused-after-final-owner-check interleaving at the real backend for both the guard and the route.
- Mutants R1-R8. R1 and R2 must each be killed independently at the guard and at the route.

## Scope (literal; everything else is forbidden)

- `src/server/control_state_suffix.rs`
- `src/server/tenant_provisioning/guard_suffix.rs`
- `src/server/failover_suffix/route_adapter.rs`
- `src/server/failover_suffix/route_adapter_tests.rs`
- `src/server/control_state.rs`: only the hunks scope.md section 2 assigns to R (the optional transfer provenance and resource-fence state, the E4 and reservation atomic linkage, the takeover and history accessor, the conditional-write integration, and focused inline tests).
- `src/server/tenant_provisioning/guard.rs`: only the fence-aware handoff helper and version envelope.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-r.md` (your lane doc).