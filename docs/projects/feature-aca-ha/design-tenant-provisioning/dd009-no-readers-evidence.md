# DD-009 decision 32(b): WP-B3 seeded-ABSENT inventory evidence

## Boundary

This is a standalone evidence module, not a production no-reader producer,
`ClosurePort` adapter, authorization, enrollment, drain, or suffix bypass.
There is no production `Sources` implementation, constructor, or caller.
Missing live/provenance accessors return typed `Unsupported`; no snapshot or
latest-route fallback supplies them. C1 seed authorization, K1 authentication,
C4 inception/IAM qualification, K3 archive holds, positive drain, E4 readback,
and seal/release remain mandatory work of their respective packages.

The only parent-file change declares the new module. Existing K3 v1 bytes and
the enrollment/reader runtime are unchanged. No dependencies or HTTP codes were
added. The module deliberately allows dead code while it remains unwired.

## Implemented evidence

- `strict_scan` fixes a store reference and exact scope for the entire traversal,
  calls `ObjectStore::list_page` from `None` through terminal `None`, and hashes
  framed page boundaries, input/output markers, name counts, and ordered names.
  Prefix violations, nonascending/duplicate names, repeated/empty markers,
  oversized pages, and page/object/byte exhaustion refuse without truncation.
  Empty nonterminal pages continue. Listing evidence has no invented ETag.
- `reload` scans the whole `{A}reader-pins/`,
  `{O}/reader-materializations/{tenant}/`, and
  `{O}/archive-targets/{tenant}/` roots. **Every** name blocks the restricted
  domain, regardless of readability, syntax, app, or binding generation. No
  `Sets::reader_pins` or object deletion is used.
- The global `{O}/operations/` traversal fetches every listed raw object with
  a bound, charges its payload against the scan byte budget, and requires a
  trusted classification resolving the authentic retained intent. Any Create
  for this tenant refuses, including legacy Creates without a target (a
  conservative restriction). Unknown ancillary objects/corrupt history must
  refuse, not be skipped. Missing listed objects are `Pending(Changed)`.
- Route validation requires both absent reservation-time routes, a permanent
  writer-profile mark, source references, and a complete source-authenticated
  E4 chain ending at the observed current route. Each link checks its predecessor,
  increasing publication generation, dedicated authoritative writer-only shape,
  absent reader endpoint, and the actual `control_state::Receipt`'s operation,
  request, generation, route digest, lineage, epoch, and proof reference.
  A current writer-only route with no chain refuses. The trusted accessor must
  establish completeness and E4 provenance; these cannot be inferred from these
  consistency checks or from the current `Snapshot`.
- Fresh custody reads bracket all scans/provenance. They compare the full
  existing `SuffixIdentity`, exact slot reference, Transfer kind, cancellation,
  and owner against caller-supplied expectations. Changes, missing ownership,
  and same-attempt fence changes give `Pending(Changed)`; a different held
  owner gives `Refused(Owner)`. This does not claim an atomic snapshot or retire
  any previously dispatched operation.
- The immutable `vlite.no-reader-inventory/1` manifest includes exact store/
  container/prefix scopes, terminal scans/transcript digests, raw operation
  references and authentic-intent references, custody, reservation/route receipt
  sources, and explicit empty reader/successor/inflight/restore/raw-pin arrays.
  Its revision hashes its **exact canonical bytes**: fixed struct field order,
  compact serde JSON, ordered arrays, no maps or omitted optional fields.
  Create-only writes use a deterministic hash-addressed coordination name;
  conflicts/unknown acknowledgements adopt only identical readback bytes.
  Readback returns the actual object ETag. Different bytes, oversized evidence,
  or missing exact readback cannot produce success.

`Sources` is a trusted internal I/O boundary, not a deserializable capability.
Inventory evidence has private fields and no deserializer. The fake source
decoder is test-only and does not pretend to decode production operation bytes.
`Domain` inputs must come from authenticated store resolvers; there is no
production constructor that accepts request-selected scope identities.

`ObjectPage` exposes names/markers, not the underlying response-byte count.
The byte budget therefore covers decoded name/marker bytes and operation
payload bytes; the Azure native parser separately bounds its response.
The trait's compatibility fallback may sort a whole in-memory listing;
production must use the existing native Azure implementation, not claim that
the fallback validates a backend's original ordering.

## Needed accessors (production remains Unsupported)

Signatures below are requested additions, **not implemented APIs**. Type names
`Scope`, `Custody`, `OperationObject`, `RouteHistory`, and `Outcome` refer to
`crate::server::reader_apply::no_readers`; `SuffixIdentity` is the existing
`failover::operations::phase_two::lifecycle::suffix::contract` type.

| Existing location / unavailable state | Exact requested signature and obligation |
|---|---|
| `src/server/tenant_provisioning.rs:711-714,780-785`; private `Operations::{store,prefix,name}`; archive binding root private at `src/server/tenant_provisioning/archive_target.rs:217-219` | `pub(in crate::server) fn no_reader_store_scope(&self) -> Result<(Arc<dyn ObjectStore>, Scope), Outcome>` on `Operations`. Return the authenticated operation store and its base `O` scope, with canonical account/endpoint/container identity. No credentials in the scope. The composition must obtain `O` from this owner, not parse guessed private names or take a request prefix. The three scan suffixes are the exact namespaces specified by the WP-B3 brief, including the **whole** binding root, not guessed generation names. |
| `src/server/tenant_provisioning.rs:967-1000`; `Operations::load` is visible but raw-object classification/name derivation and raw intent ETags are not | `pub(in crate::server) fn no_reader_operation_object(&self, name: &str, bytes: &[u8]) -> Result<OperationObject, Outcome>`. Authenticate the raw object and its type, call existing `load` for the owning operation and retained content, retain the exact intent reference, and refuse unknown/corrupt history. Must not derive a permissive decoder or silently discard unknown ancillary objects. This supplies `Sources::operation_object`. |
| `src/server/control_state.rs:1198-1253,1813-1916,2056-2065`; only current state and its current receipt are exposed; no authenticated reservation-time `record_for` or complete publication history exists | `pub(in crate::server) fn no_reader_route_history(&self, tenant: &str) -> Result<RouteHistory, Outcome>` on `Objects`. Supply retained authenticated bootstrap reservation/prepublication observation, permanent disposable-v1 marking from inception, and **all** later E4 route publications/slot receipts through the live current route. Missing or legacy history must refuse/return Unsupported, not assert a complete chain from today's writer-only route. This supplies `Sources::route_history`. Retention of this evidence is a prerequisite, not merely a visibility change. |
| `src/server/failover_suffix/journal.rs:38-52,114-130,146-159,288-292`; current suffix owner/high-water state and exact live target mapping are private; `SuffixOwned` is cached and `suffix_holds` only checks ownership | `pub(in crate::server) fn no_reader_custody(&self, objects: &Objects, identity: &SuffixIdentity) -> Result<Custody, Outcome>` on `Operations`. Read the operation journal/high-water fence and actual current slot from storage, resolve the authentic Transfer intent/target, return current owner (including a different owner), cancellation, full identity and exact slot source reference. Never manufacture current state from `SuffixOwned`. This supplies `Sources::custody`. |

`Sets::coordination` already exposes the coordination store/prefix at
`src/server/cloud_backup.rs:1216-1218`; the future trusted resolver must also
bind its account/endpoint/container identity. The source signatures above are
integration requirements, not permission to change files outside WP-B3.

## Verification

Fixtures were written first. The red run of
`cargo test --locked --features server --lib -- server::reader_apply::no_readers`
failed with unresolved evidence types/functions before implementation.
The initial focused green run passed 23 tests; four further edge-case fixtures
were added for cancellation/missing ownership, receipt substitution/missing mark,
operation/manifest byte budgets, and store-error classification.

| Required command | Result |
|---|---|
| `cargo fmt --all -- --check` | Passed, exit 0. The first run identified declaration ordering; moving only the added module declaration corrected it. |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Passed, exit 0. |
| `cargo test --locked --features server --lib -- server::reader_apply` | Passed: **118 passed, 0 failed, 0 ignored**, 3,344 filtered out; includes all **27** no-reader fixtures. |
| `cargo test --locked --features server --lib` | Passed: **3,452 passed, 0 failed, 10 ignored**, 0 filtered out (3,462 discovered), exit 0. |

### Executed mutation qualification

A `git archive` copy outside the checkout was overlaid with the current module
and fixtures. Ten independent copies of the module, each with exactly one
mutation, were compiled together and ran the same 27 fixtures each. This avoids
ten redundant whole-crate builds without combining mutations in a module.
`cargo test --locked --features server --lib -- server::reader_apply::no_readers_mutant`
exited 101 **from failed test assertions**, not a compiler error:
**270 executed, 249 passed, 21 failed, 0 ignored**. All **10/10** mutants were
killed. The mutation build had one expected unused-variable warning after
removing the byte-limit check; this was not used as a kill.

Test names below are in `server::reader_apply::no_readers::tests`; the external
copy substitutes `no_readers_mutant_mN` for `no_readers`.

| Mutant | Mutation / named killing test |
|---|---|
| NR-M1 | Stop on an empty nonterminal page: `empty_intermediate_page_follows_marker_and_finds_pin`. |
| NR-M2 | Remove strict ordering/duplicate check: `out_of_order_and_duplicate_names_refuse_across_pages`. |
| NR-M3 | Remove byte-limit enforcement: `page_object_and_byte_budgets_refuse_without_truncation` (also the operation-payload budget fixture). |
| NR-M4 | Ignore raw-pin names, including malformed ones: `malformed_pin_name_blocks_without_decoding_or_get`. |
| NR-M5 | Limit binding scan to `g1.json`: `any_binding_generation_blocks` (fixture uses `g99.json`). |
| NR-M6 | Skip reading/classifying listed operation history: `retained_create_for_tenant_refuses` (also corrupt/unreadable-history fixtures). |
| NR-M7 | Permit current route without terminal chain agreement: `current_writer_route_without_chain_refuses`. |
| NR-M8 | Reuse the pre-scan cached custody instead of reloading: `slot_changed_between_live_reloads_is_pending` (also owner-fence fixture). |
| NR-M9 | Hash other bytes for the manifest revision: `empty_qualified_domain_persists_exact_manifest_and_adopts_identically`. |
| NR-M10 | Adopt unequal immutable manifest bytes: `manifest_conflicting_bytes_refuse` (also differing-readback fixture). |

No live Azure/Azurite, IAM-history qualification, cross-process suffix, C1/K1
composition, or positive-drain integration checks were run: they require the
unavailable production accessors/qualification and are outside WP-B3. These
omissions do not establish production readiness. All four required commands
and all ten mutations actually ran; no required command was blocked.

All Cargo build output and logs use a unique directory under the host temporary
directory, outside the checkout. Log basenames are
`vlite-dd009-wpb3-{red,unit,fmt,clippy,reader-apply,full,mutants}-d3cff16d.log`.
No commit, branch switch, or push is performed.
