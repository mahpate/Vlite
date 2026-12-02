# DD-009 S5 decision 23(c): seed-publish facade

## Blocked before implementation: caller-supplied writer identity

Binding sources read: `dd009-s5-prefix.md` sections 23.3(b) and 23.4(c),
PRD decision 23(c), and the decision-23 twin-bootstrap addendum.
The facade must not write control state.

The requested facade takes a writer ID, but the existing
`AuthorityStore::claim` (`src/server/authority.rs:329`) takes only an
`Observed` and a timestamp:

```rust
pub fn claim(
    &self,
    prepared: &Observed,
    now_ms: u64,
) -> Result<(Claim, Observed), AuthorityError>
```

It unconditionally constructs `Claim.writer_id` using `Self::fresh_id()`.
Consequently, a facade cannot use the supplied writer ID for the authority,
HA manifest and receipt while making the required single call to this API.
Ignoring the input, using it only in the receipt, or changing the record
after claiming would not implement the requested identity binding.

The claim's intended-record serialization and exact-byte unknown-outcome
readback are private helpers (`AuthorityStore::encode` and
`AuthorityStore::readback`). Reimplementing their conditional write in the
facade would bypass the mandated `AuthorityStore::claim` path and duplicate
the authority protocol. Neither is an acceptable workaround.

### Required owner-applied prerequisite

In `src/server/authority.rs` (outside this peer's write allowance), extract
the existing claim body into a `pub(super)` helper accepting the writer ID:

```rust
pub(super) fn claim_with_writer_id(
    &self,
    prepared: &Observed,
    writer_id: &str,
    now_ms: u64,
) -> Result<(Claim, Observed), AuthorityError>
```

Keep the existing `claim` entry point as a delegating wrapper that supplies
`Self::fresh_id()?`, preserving existing callers. The extracted helper must
validate the supplied lowercase 32-hex ID before any write, retain the
fresh claim revision, and retain the existing single conditional put and
exact-byte readback on `StoreError::Unknown`. Do not expose the raw encoding
or readback helpers or add a second authority write in the facade.

The owner must also reconcile the facade's mandatory
`AuthorityStore::claim` call with the caller-supplied writer ID: either
authorize the extracted helper for this facade or revise that entry
point's signature and its dependent callers. Merely changing visibility
cannot make the current `claim` accept an ID.

Per the task's private-helper stop instruction, no facade, module wiring,
or tests were added. No CLI wiring snippets are asserted to be applicable
before this API decision; S2 still owns `authority_command`,
`AUTHORITY_USAGE`, the `vlite-server` usage line and `tests/server_cli.rs`.

## Evidence and validation status

- Red output: not produced; stopped at the prerequisite API incompatibility,
  before introducing tests against an unauthorized replacement claim path.
- Green output: not available; implementation is blocked.
- Mutants: not run. Outstanding cases are accepting another lineage;
  accepting a base; creating authority before the seed; skipping
  `check_write_enable`; recovering another writer, epoch or lineage; and
  claiming again on a successful rerun.
- `cargo fmt --check`, the requested workspace/all-target/all-feature
  Clippy command, and `cargo test --features server --lib`: not run because
  the private-helper stop instruction applies before implementation.
- No dependencies, control state, listeners, commits, branches or remote
  state were changed.

## Owner-applied runbook and panel-code entries

These are documentation snippets only, not edits to owner-controlled files.

For `docs/HA-ACA.md`:

> Seed-publish is a one-shot, non-serving bootstrap: seed and verify first,
> create the disposable-v1 authority from that seed's lineage, check the
> lifecycle write-enable guard, claim once, publish the first HA head, and
> write a create-only receipt. It writes no control state. A claimed,
> headless record requires a headless transfer before retrying at E+1.
> A Serving record with a head and no base permits receipt recovery only
> after verifying the head manifest's writer, epoch, scope, lineage, seed
> format, dimensions and empty record count; recovery makes no claim.
> The loss acknowledgement remains Unknown, not zero.
>
> `seed_publish_claimed`: the headless claim is occupied or unconfirmed;
> use the headless-transfer recovery, not another claim.
> `seed_publish_base_present`: a base or an ineligible head already exists;
> do not overwrite or bootstrap an established history.
> `seed_publish_receipt_mismatch`: the head or existing publish receipt
> cannot be bound to this verified seed and authority; preserve artifacts
> and investigate.
> `authority_identity_mismatch`: installation, scope, seed lineage or
> disposable-v1 marker differs; use the correct target, never reset it.

Add these seed-publish-only codes to `NOT_FROM_PANEL_ROUTES` when the facade
lands:

```rust
"seed_publish_claimed",
"seed_publish_base_present",
"seed_publish_receipt_mismatch",
```

The transfer owner separately adds `transfer_target_not_managed`, as
required by section 23.4(c). The existing identity-mismatch code is reused.
