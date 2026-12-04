# Pool brief PA (S5, DD-009 E7 lane I, item 8): CR-I8-2's successor-route module

**Base:** HA `a717620212d8a4242553f175a319ac24e79a4b61` (`origin/mahpate-vlite-ha-continue`, batch 54). Merge nothing else.

## Goal

A staged suffix run publishes the successor's route. CR-I8-2 (approved 2026-12-04, with additions 1-5) makes that route a trusted input, frozen once per invocation and checked before the staged claim. Decision 41's section 1.8 addendum, amendment 1, carries it under W6 as `suffix.values.successor_route`.

Build the pure part: one module that decodes the route's bytes strictly and runs CR-I8-2's checks 1-3 over explicit inputs. It does no I/O, has no flag and no wiring. S5 wires it afterwards: the flag, freezing it in the invocation, the call before the staged claim and in `claimed()`, and W6's request value in P5.

## Exclusive write scope

- new `src/server/tenant_provisioning/successor_route.rs`;
- new `src/server/tenant_provisioning/successor_route_tests.rs` (`#[cfg(test)] #[path = "successor_route_tests.rs"] mod tests;` at the end of the module);
- one line in `src/server/tenant_provisioning.rs`'s module list: `mod successor_route;`, with a one-line comment `// DD-009 E7 lane I (CR-I8-2): the successor route's decode and checks.`, as P6 added `mod drv_request;`.

Nothing else. In particular, do not edit `trusted_invocation.rs`, `suffix_context.rs`, `transfer.rs`, `admin.rs`, `control_state.rs`, any `failover_*`, `writer_*` or `reader_apply*` file, `Cargo.toml`, or any doc.

The module has no production caller until S5 wires it. Start it with `#![cfg_attr(not(test), allow(dead_code))]` and the comment `// S5 wires it (CR-I8-2): the staged run's route.`

## Interface (exactly)

```rust
use crate::server::{control_state, ApiError};

/// CR-I8-2 addition 1: the route's bytes are bounded at 16 KiB.
pub(super) const MAX_ROUTE_BYTES: usize = 16 * 1024;

/// Decodes `bytes` as a `control_state::Route`, strictly. `source` names
/// where the bytes came from (`--successor-route-file`, or the request's
/// `successor_route`) and is the only input text an error may contain.
pub(super) fn decode(bytes: &[u8], source: &str) -> Result<control_state::Route, ApiError>;

/// The slot's anchored predecessor of a routed tenant.
pub(super) struct Predecessor<'a> {
    /// The control state's route record for the tenant.
    pub route: &'a control_state::Route,
    /// The slot's `expected_route`: `control_state::route_digest` of the
    /// route the transfer expects.
    pub expected_route: &'a str,
}

/// What CR-I8-2's checks compare the route with.
pub(super) struct Expected<'a> {
    /// The campaign binding's `scope.tenant_id`.
    pub tenant: &'a str,
    /// T's landed epoch, E+1.
    pub landed_epoch: u64,
    /// The authority record's `lineage`, 16 lower-case hex digits.
    pub lineage: &'a str,
    /// The transfer target's `app_resource_id`.
    pub app_resource_id: &'a str,
    /// The disposable-v1 profile's memory-binding generation. The caller
    /// feeds this one value to both this check and the admission adapter
    /// (addition 3). Do not hard-code it.
    pub binding_generation: u64,
    /// `Some` for a routed tenant (the slot's `expected_route` is `Some`);
    /// `None` for an unrouted tenant (a bootstrap).
    pub predecessor: Option<Predecessor<'a>>,
}

/// CR-I8-2's checks 1-3: `Ok` only if all hold.
pub(super) fn check(route: &control_state::Route, expected: &Expected<'_>) -> Result<(), ApiError>;
```

Visibility: `control_state::Route`, its fields, `Kind`, `ReadRouting` and `route_digest` are `pub(super)` in `crate::server::control_state`, so this module can use them. Do not change their visibility.

## Required behaviour

**`decode`.** It refuses 400 `invocation_file_invalid`, the code `trusted_invocation.rs` uses for an invocation file that isn't what it names. The message names `source` and the reason, and never echoes the bytes or any decoded value. Refuse:
- more than `MAX_ROUTE_BYTES` bytes;
- anything `serde_json::from_slice::<control_state::Route>` refuses: non-UTF-8, a BOM, not an object, a duplicate key, an unknown field, a missing required field, a wrong type, or trailing non-whitespace.

Any key order and any whitespace are accepted. The bytes need not be canonical: `lineage` is a random nonzero u64 (`format.rs:552`), usually above 2^53-1, so it cannot always be in a safe-integer canonical form.

**`check`.** It refuses 409 `invocation_binding_mismatch`. The message starts `DD-009 E7 (CR-I8-2): the successor route` and names the failed check and field. It never echoes the route's or the expected values. Check in this order and stop at the first failure.

Check 1, every derivable field exactly:
- `tenant == expected.tenant`;
- `kind == Kind::Dedicated`;
- `reader` is `None` and `read_routing == ReadRouting::WriterOnly`;
- `authority_mode` is `None`;
- `epoch == Some(expected.landed_epoch)`;
- `binding_generation == expected.binding_generation`;
- `lineage == u64::from_str_radix(expected.lineage, 16)`. A malformed `expected.lineage` (not exactly 16 lower-case hex digits) also refuses; it is never treated as a match;
- `audience` is non-empty, at most 2048 characters, with no control character (`Route::valid`'s text rule).

Check 2, `writer` (addendum section C; CR-I8-2's addition 2):
- `writer` is exactly `"https://"` followed by the host, with nothing after the host: no `/`, no userinfo, no port, no query and no fragment;
- the host is ASCII lowercase, at most 253 characters, and made of labels separated by `.`;
- each label is 1 to 63 characters of `[a-z0-9-]`, and doesn't start or end with `-`;
- the first label equals the last `/`-separated segment of `expected.app_resource_id`, compared ASCII-lowercase. An `app_resource_id` with no non-empty last segment refuses;
- at least two labels follow the first. An `.internal.` FQDN (`<app>.internal.<env>.<region>.azurecontainerapps.io`) is admitted.

Check 3, only when `expected.predecessor` is `Some(p)`:
- `control_state::route_digest(p.route) == p.expected_route`, else refuse ("the predecessor is not the slot's anchored route");
- `route.audience == p.route.audience`, and `route.lineage == p.route.lineage`.

When it is `None` (unrouted, a bootstrap), the audience is operator-trusted (CR-I8-2's residual), and check 3 doesn't apply.

## Tests (red first)

Write every test before the implementation. Run them against a stub whose `decode` is a plain `serde_json::from_slice` with no bound, and whose `check` returns `Ok(())`. Record which tests fail: that is the behavioural red. A compile error is not red.

1. **The golden route vector** (addendum section G, mirrored by the CI child on pwsh 7 and 5.1). It is 300 bytes, sha256 `86ea844371be6f8676170a6c3765591a202db9b53e99cc3ccb13a5f1a3f06120`:

   ```text
   {"audience":"backend-0123456789abcdef0123456789abcdef","binding_generation":0,"epoch":2,"kind":"dedicated","lineage":18364758544493064720,"read_routing":"writer_only","tenant":"0123456789abcdef0123456789abcdef","writer":"https://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io"}
   ```

   - Assert its length and SHA-256 in the test.
   - It decodes, and passes `check` with `tenant` `0123456789abcdef0123456789abcdef`, `landed_epoch` 2, `lineage` `fedcba9876543210`, `app_resource_id` `/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/vha-s8-0123456789ab-w1`, `binding_generation` 0, and `predecessor` `None`.
   - A reordered, whitespace-padded copy, with a trailing LF, decodes to an equal `Route`.
2. **Each `decode` refusal above** has its own row, among them 16384 + 1 bytes made of valid JSON padded with spaces. Check the code, and that the message has `source` but no byte of the input.
3. **Each check-1 field** has a mismatch row; the lineage gets both a different value and a malformed `expected.lineage`. Check the code, the field named, and no value echoed.
4. **Check 2:**
   - rows refused: `http://`; an uppercase host; a trailing `/`; a port; userinfo; a query; a fragment; a path; a first label other than the app; only one label after the app; an empty label; a label that starts or ends with `-`; a 64-character label; a 254-character host; an underscore; an `app_resource_id` ending in `/`;
   - rows admitted: an `.internal.` FQDN; an `app_resource_id` whose last segment is in uppercase.
5. **Check 3:**
   - a routed tenant whose predecessor matches passes;
   - a different audience, a different lineage, or a predecessor whose digest isn't `expected_route` each refuse;
   - with `predecessor` `None`, any valid audience passes.

## Mutants (each must be killed; record the killing test)

For each rule, revert just that rule and run your tests. Examples:
- drop the bound;
- accept `kind` `shared-pool`;
- skip `reader`, `read_routing`, `authority_mode` or `epoch`;
- compare `binding_generation` with 0 instead of the input;
- skip the lineage, or parse it as decimal;
- allow a trailing `/`;
- compare the first label case-sensitively;
- require 1 label after the app instead of 2;
- skip the predecessor's digest;
- skip the audience or the lineage in check 3.

Use the repository's own harness style: one exact text replacement, run, restore and hash-check. List every mutant with its result.

## Validation

- `cargo test --locked --features server --lib -j 6 -- tenant_provisioning::successor_route` (your tests) and `-- server::tenant_provisioning` (no regressions).
- `cargo fmt --all -- --check`.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`. CI uses Rust 1.100.
- `node --test tests/admin_tools.test.cjs`. `successor_route.rs` isn't in that test's scan list, and the codes already exist; confirm that it passes.
- No new dependency, no Azure call, no network, no production constructor, no flag.

## Report

Give:
- the commit SHA on your result branch;
- the red (failing tests against the stub);
- the green counts for both selectors;
- the mutant table;
- the clippy and fmt results.

Where this brief and the code disagree, don't weaken a rule: refuse, and report it. Examples would be a `Route` field this brief doesn't name, or a visibility that blocks you.
