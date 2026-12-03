# DD-009 decision 32(b), WP-B3: seeded-ABSENT evidence module (pool code task, ONE task; scratch brief, never merged)

Repository: mahpate/Vlite. Base: this scratch commit, which is batch 28 `8d2c7cd5` (HA 43222806 + S5 E4 `transfer_route` + docs) plus this brief and two reports:

- `pool-briefs/no-reader-design-A.md`: the full no-reader producer design (A). Read sections 3.1-3.4 and 4.
- `pool-briefs/no-reader-redteam-B.md`: the adversarial review of the restricted design B. Its conditions C1-C6 (section 5) are **normative** for this task; read all of it.

## Coordinator decision 32(b) (binding)

For this delivery, the production no-reader K3 closure for seeded disposable-v1 tenants uses design B with conditions C1-C6: a restricted *unreachability proof* for never-materialized, never-routable, explicitly ABSENT seeded tenants. It does NOT use A's general register-before-effect admission ledger. Anything that cannot be proven refuses or stays Pending; it never becomes an empty success.

The work is split into packages; **this task is WP-B3 only**:

- WP-B1 (C1, seed ABSENT approval): S5 and S2. NOT this task.
- WP-B2 (K3 v2 authority union): a later pool task. NOT this task.
- **WP-B3 (this task): the evidence module.** Strict scans, the no-binder proof (C2), the route-genesis proof (C3), the custody reload (C5) and the immutable inventory manifest (part of C6), as a standalone module with its own types. It is NOT yet wired into `ClosurePort` or the suffix.
- WP-B4 (ClosurePort adapter, drain and E4 readback, suffix integration): S5/E7 later. NOT this task.

## Exclusive write scope

Any other path fails the task, and so do untracked files in the checkout.

1. `src/server/reader_apply/no_readers.rs` (NEW): the module.
2. `src/server/reader_apply/no_readers_tests.rs` (NEW): its tests. Declare it from `no_readers.rs` with `#[cfg(test)] #[path = "no_readers_tests.rs"] mod tests;`.
3. `src/server/reader_apply.rs`: ONLY one line, `pub(in crate::server) mod no_readers;`, next to `pub(in crate::server) mod enrollment;`.
4. `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-no-readers-evidence.md` (NEW): your evidence.

If an existing accessor you need is private, or lives in a file outside this scope, do NOT edit that file and do NOT re-derive private state from guessed formats. Add it to a "Needed accessors" list in your evidence doc, with file:line and the exact signature you need, and make that check return a typed `Unsupported` refusal for now. That list is part of the deliverable.

## What to build

Every function returns typed evidence or a typed outcome: `Refused { code, reason }` (the domain is outside B), `Pending { category, reason }` (retry later), or `Unsupported { reason }` (missing accessor).

1. **The strict listing primitive** (redteam attack 5; design A section 3.3, steps 3-4):
   - Use native paging (`ObjectStore::list_page`; see `src/server/cloud_backup/azure.rs` around 745-790) from marker `None` to an explicit terminal `None`, for one fixed store, container and prefix.
   - Validate:
     - every name has the prefix;
     - names are strictly ascending, with no duplicates;
     - no marker repeats;
     - page, object and byte budgets are respected; any overflow refuses, never truncates.
   - An empty page with a continuation marker is not complete.
   - Return a transcript digest: SHA-256 over each page's names and markers, in order.
   - NEVER use `Sets::reader_pins`, which skips undecodable objects (`src/server/cloud_backup.rs` around 2005-2026).
2. **The empty-domain scans** (A section 3.2, as restricted by B):
   - raw pins: the whole `{A}reader-pins/` root, where A is the trusted coordination authority prefix. Any name at all blocks, even a malformed or unreadable one.
   - materializations: `{O}/reader-materializations/{tenant}/`. Any object blocks.
3. **The no-binder proof (C2):**
   - The archive-target binding ROOT `{O}/archive-targets/{tenant}/` must be strictly empty across all generations; see `src/server/tenant_provisioning/archive_target.rs` (names at about 158-160 and 217-219; bind at 366-383; resolution at 432-449).
   - No retained operation intent may be a Create for this tenant that could complete a bind (`src/server/tenant_provisioning.rs` at about 879-891, 925-958 and 967-1000). Operations are global, so strictly enumerate the operation prefix and decode authentic intents through the existing APIs.
   - Unknown, corrupt or undecodable relevant history refuses.
4. **The route-genesis proof (C3):**
   - The tenant must have been UNROUTED when the bootstrap Transfer slot was reserved: the slot's expected route is `None`, and `record_for(tenant)` was `None` at reservation.
   - It must carry the permanent writer-profile mark.
   - Every later route must be an E4 transfer route: dedicated, authoritative, writer-only, and chained through slot receipts (`Snapshot::transfer_route` in `src/server/control_state.rs`).
   - A current route without that authenticated chain refuses. Never infer the history from the latest route alone (redteam attack 3).
5. **The custody reload (C5).** One function re-reads, live and never from a cache:
   - the current Transfer slot: operation, request digest, lifecycle generation, target, cancellation;
   - the suffix owner's fence, compared with a caller-supplied expected value;
   - the results of steps 2-4.

   Any mismatch gives `Pending(Changed)`; a held-but-different owner gives `Refused`.
6. **The immutable inventory manifest (C6 part).**
   - Contents: schema `vlite.no-reader-inventory/1`; exact scope identities and prefixes; each scan's transcript digest and terminal completion; source binding references (slot and receipt ETags or digests); and the explicit empty memberships.
   - The revision is the SHA-256 of the canonical manifest bytes.
   - It is persisted create-only at a deterministic name under the coordination store, adopted only on identical bytes, with exact readback. Never synthesize an ETag for an empty prefix.

## Tests (required; written red first)

Use fake stores. Each case must produce the exact typed outcome:
- an empty page with a continuation marker;
- a repeated marker;
- out-of-order and duplicate names;
- a page or byte budget overflow;
- a malformed raw-pin name, which blocks;
- an unreadable listed object;
- a binding generation present;
- a Create intent for the tenant;
- a corrupt operation record;
- a route present at reservation;
- a reader route in the chain;
- a slot that changed between two reloads;
- an owner fence that changed;
- a manifest name taken with different bytes;
- a manifest readback that differs;
- and the happy path: a genuinely empty, qualified domain whose manifest is persisted and re-read identically.

## Mutants

Each runs in a copy OUTSIDE the checkout and must be killed by a named test:
- NR-M1: accept an empty page that has a continuation marker;
- NR-M2: skip the order check;
- NR-M3: drop the byte budget;
- NR-M4: ignore malformed pin names;
- NR-M5: check only `g1` of the binding root;
- NR-M6: skip the operation-intent scan;
- NR-M7: accept a current writer-only route without its chain;
- NR-M8: reuse a cached slot;
- NR-M9: compute the manifest revision over other bytes;
- NR-M10: adopt a manifest with different bytes.

## Checks

All of these must actually run, with build output outside the checkout:
- `cargo fmt --all -- --check`;
- `cargo clippy --locked --features server --lib --tests -- -D warnings`;
- `cargo test --locked --features server --lib -- server::reader_apply`;
- the full `cargo test --locked --features server --lib`.

Report exact counts, and state anything you did not run. Add no production constructor and no caller (D9). Add no dependency, no `Cargo.toml` edit and no new HTTP error code.
