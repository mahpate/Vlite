# DD-009 G9: retained route-epoch floor (T12)

## Decision and implementation

For each exact `(tenant, lineage)` that has published an authority-enabled
dedicated route, its epoch is a permanent lower bound. A subsequent route
for that key must remain dedicated, authority-enabled and carry `E >= floor`.
Otherwise the write returns HTTP 409 `route_epoch_regression`, without changing
the object or its generation. Removing a route is allowed but never removes its
floor. A different tenant or lineage has independent history. `A` is only the
snapshot CAS generation, never an epoch or an epoch floor.

`Snapshot.route_epoch_floors` is an optional array of
`{"tenant": "...", "lineage": L, "epoch": E}` records, defaulting to empty and
omitted when empty. Floors are raised with `max`, never pruned, including after
tenant deletion, lifecycle release, reimport or a change closure returning a
stale snapshot/fresh import. The existing 1 MiB object limit bounds retained
history; exhaustion refuses publication, not history retention. No dependency,
Azure call, new schema version or new route representation is introduced.

The common `Objects::update_guarded` CAS loop checks and merges history from
the actual current object on every attempt, covering `update`, `apply`, managed
activation, retirement, reader changes and migration transitions. `create`
and every accepted update record their resulting authoritative routes before
publication. `apply` additionally checks before `keep_reservations` so epoch
regressions have the same 409 code even while a slot is held; other reservation
restrictions remain unchanged. Legacy objects without floors derive their first
floor from the current route, including when that first write removes it.
Parsing validates floor identity, positive epoch, unique keys, and consistency
with any currently routed matching key.

Shared-pool and never-authoritative routes acquire no floor. Restriction-only
edits, unrelated tenants, same-E endpoint/read-routing/binding-generation edits,
and higher E remain supported.

## Test-first evidence

Evidence source fetched before inspection:
`655067afb8cac87ac47401a99c40488b689b661e`, report
`reports/a4554bacddcf49b3a1b470781ceb9852/7a15be1378fc406abb1900538535410a.md`,
rows G9 and T12. Working task base: `68a4d5fc`.

Before any production implementation change:

```text
cargo test --locked --features server --lib dd009_ --no-fail-fast
running 11 tests
test result: FAILED. 3 passed; 8 failed; 0 ignored; 0 measured; 2980 filtered out
```

Real RED assertion output:

```text
dd009_policy_generation_cannot_rollback_route_epoch:
route epoch regression must be refused

dd009_lower_epoch_is_refused_by_every_directory_write_path:
route epoch regression must be refused

dd009_epochless_and_shared_downgrades_are_conflicts_even_while_reserved:
assertion `left == right` failed
  left: (503, "control_state_invalid")
 right: (409, "route_epoch_regression")

dd009_cas_retry_rechecks_the_winners_epoch_floor:
retry must reject E=8 after the winner published E=9
```

The other four failures were
`dd009_different_lineage_and_tenant_have_independent_floors`,
`dd009_legacy_snapshot_seeds_the_floor_on_its_first_write`,
`dd009_removal_reimport_and_readdition_retain_the_epoch_floor`, and
`dd009_floor_is_raised_and_cannot_be_lowered_by_a_stale_snapshot`, each with
`route epoch regression must be refused`. Restrictions/unrelated edits,
same/higher E, and never-authoritative/shared behavior already passed.

Initial implementation GREEN: **11 passed, 0 failed, 2980 filtered out**.
The tests were then strengthened with all downgrade shapes after removal,
positive rollback while reserved, byte-identical legacy parsing, and a twelfth
test for floor wire validation and history surviving tenant deletion.
Final restored implementation GREEN: **all 12 G9 tests passed** as part of the
full server library run below.

T12 uses real reserve/activate publication and verifies its receipt's E=8.
It installs the existing `Released` slot fixture shape to isolate the directory
invariant from provisioning's private sealed-journal construction, then rejects
E=7 and authority-off at the next A. It does not claim to test sealed-journal
authentication, S3 admission ordering, or composed failover (T11).

## Consumer compatibility review

Repository searches covered `Snapshot`, `control_state`, the schema string,
directory setters, direct directory mutations and JSON deserialization.

| Consumer/path | Compatibility |
| --- | --- |
| `control_state::{Objects, Poller, Feed, Source}` | All store reads use `Snapshot::parse`; cached snapshots retain the optional field. Existing A/ETag freshness rules are unchanged. |
| `gateway_mode` CLI publish/update and gateway | Imports use `Snapshot::import`; writes funnel through `create`/`apply`/`update`. Routes are read via methods, not a second snapshot schema. |
| `gateway`, `gateway_trust` | Consume the shared Feed/Snapshot and route/credential accessors. No field enumeration or independent full-snapshot decoder. |
| `users/gateway_session` | Consumes generation and authentication/admission methods; no serialization change required. |
| `tenant_provisioning`, admin/worker/readers, candidate/seed paths | Shared Snapshot and Objects APIs; activation/retirement/reader writes all pass the common CAS gate. Receipt/route digests exclude the new snapshot-only field. |
| `tenant_provisioning/projection` | Derives a tenant-only projection via accessors; does not copy the full snapshot or expose cross-tenant floor history. Its separate projection schema is unchanged. |
| `tenant_migration` | Shared Snapshot/Objects APIs; source/target route and credential checks unchanged. Its authority-off target on a new lineage remains valid. |
| Inline and integration fixtures | Import/build snapshots via existing APIs or deserialize the shared Snapshot; no external struct literals require a new field. The in-scope pre-withdrawal decoder fixture now starts without routes, isolating its old-field compatibility assertion from newly published floor history. Other `Snapshot` types in backup/failover/provider/storage modules are unrelated. |

Old bytes without the field still parse and reserialize byte-identically.
Unused histories stay omitted. Like `lifecycle`/`withdrawn`, older binaries
with `deny_unknown_fields` refuse snapshots once this field is present. Upgrade
all full-snapshot readers/writers before publishing authoritative routes with
this version; do not roll an old writer back over an established history.
Floors for routes removed before deployment cannot be reconstructed; this change
preserves current authoritative routes and all subsequent accepted history.

No out-of-scope source change was identified as necessary. No CR-G9-n requested.

## Mutation evidence

Each mutation was applied individually to production code, compiled and run
against all twelve `dd009_` tests using:

```text
cargo test --locked --features server --lib dd009_ --no-fail-fast
```

All six compiled, exited 101 because of real assertion failures, and were
reverted before the next mutation. Every run had 0 ignored, 0 measured and
2980 filtered out. No mutant remains.

Test aliases below are the suffix of the inline `dd009_` test name:
`T12` = `policy_generation_cannot_rollback_route_epoch`;
`paths` = `lower_epoch_is_refused_by_every_directory_write_path`;
`downgrades` = `epochless_and_shared_downgrades_are_conflicts_even_while_reserved`;
`removal` = `removal_reimport_and_readdition_retain_the_epoch_floor`;
`lineage` = `different_lineage_and_tenant_have_independent_floors`;
`same-E` = `same_epoch_edits_and_higher_epoch_are_not_policy_generations`;
`raised` = `floor_is_raised_and_cannot_be_lowered_by_a_stale_snapshot`;
`restrictions` = `restrictions_and_unrelated_edits_preserve_the_route`;
`legacy` = `legacy_snapshot_seeds_the_floor_on_its_first_write`;
`retry` = `cas_retry_rechecks_the_winners_epoch_floor`;
`wire` = `floor_wire_validation_and_retained_history_round_trip`.

| Mutation | Exact result (passed / failed) | Tests killing it |
| --- | --- | --- |
| M1: in `publish`, prune floors whose tenant has no directory route | 8 / 4 | raised, removal, legacy, wire |
| M2: in `check_route_epochs`, skip each floor unless its tenant's slot is held | 4 / 8 | T12, paths, downgrades, removal, lineage, raised, legacy, retry |
| M3: transition gate also rejects `next.E == floor.E` (regression `<=`, not `<`) | 7 / 5 | T12, downgrades, removal, same-E, restrictions |
| M4: transition gate replaces each floor E with `self.generation` (A) | 2 / 10 | T12, paths, downgrades, removal, lineage, same-E, raised, restrictions, legacy, retry |
| M5: remove the lineage exemption from `RouteEpochFloor::allows` | 11 / 1 | lineage |
| M6: replace `existing.epoch.max(floor.epoch)` with `min` | 11 / 1 | raised |

M1/M6 failed with `route epoch regression must be refused` after history loss;
M1's wire assertion also saw `left: Null` instead of its retained floor. M2
returned `(503, "control_state_invalid")` instead of the required
`(409, "route_epoch_regression")`: parser defense remained, but the transition
contract was broken. M3 rejected legitimate equal-E operations with 409. M4
both returned the wrong error for regressions and rejected E=1 once A overtook
it. M5 rejected the new lineage's legitimate E=1 with 409.

## Required validation

Windows, rustc 1.99.1, cargo 1.99.1, Python 3.13.17. No Azure.

| Command | Result |
| --- | --- |
| `cargo fmt --check` | Final run passed, exit 0; 0 formatting differences. |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Final run passed, exit 0; 0 warnings/errors. Initial run found 1 cloned-reference lint in the new tests; fixed with `std::slice::from_ref`. |
| `cargo test --locked --features server --lib --no-fail-fast` | Final run passed, exit 0: **2982 passed, 0 failed, 10 ignored, 0 measured, 0 filtered out** (2992 tests), 94.76s. Initial run had 2981 passed, 1 failed, 10 ignored; only failure was the pre-withdrawal older-consumer fixture described above, fixed in scope. |
| `python tests/api_reference.py` | Passed: all 952 items (Python 85, Node.js 83, Rust 390, C ABI 93, WASM 19, REST 189, gRPC 41, MCP 37, CLI 15). |

The initial locked server test run found its dependencies available. Cargo's
all-feature check downloaded additional locked feature dependencies normally;
no dependency manifest or lockfile was changed.

All four requested validation commands ran to completion. The full suite's 10
pre-existing ignored tests were not forced to run. No other required check was
blocked or omitted. `git diff --check` also passed. Changes are left uncommitted;
no branch switch, commit or push was performed.
