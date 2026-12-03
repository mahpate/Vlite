# DD-009 decision 32(b): WP-B2 K3 authority union

## Boundary and implementation

`Binding` requires either `Authority::ReaderEnrollment(ObjectRef)` or
`Authority::NoReadersAuthorization(ObjectRef)`. Neither authority has an
optional/default representation. Private, untagged wire alternatives contain
separate `deny_unknown_fields` structs; infallible `From` conversions operate
only on these already-decoded alternatives. No `flatten`, second enrollment
encoding, unknown-tag fallback, or missing-authority fallback is used.

Enrollment bindings retain their final `enrollment` field and receipt schema
`vlite.reader-reference-closure/1`. ABSENT bindings have a final
`authority: {"no_readers_authorization": ObjectRef}` field and receipt schema
`vlite.reader-reference-closure/2`. Both receipt decoders validate the exact
schema/authority pairing. The shared `Binding` serializer also covers plans,
hold IDs, journal entries, previous-entry digests, and index keys; journal and
replay need no separate encoding or migration. The existing journal index
schema remains unchanged.

ABSENT validation requires the authorization object suffix and a 64-character
lowercase hexadecimal inventory revision. Kind agreement refuses a reader
fleet and retains the existing empty-membership rules. Authentication first
reverifies K1 and compares every claim field, then reads the exact retained
authorization, checks its bytes and ETag, invokes the adapter verifier, and
compares target and configuration in that order. Both new port methods refuse
`Unavailable("no-readers authorization")` by default. The ABSENT branch never
reads K2b. Anchor/current-base/current-head checks, parent holds, route checks,
positive drain, and release fencing are unchanged.

Begin, finish, Prepared/Closed restart, takeover and re-resolution use the
existing authentication boundaries and carry the union intact. No production
adapter, WP-B1 decoder, caller, dependency, proof constructor, or error code
was added. The E5 fixture change only wraps its existing enrollment object in
`Authority::ReaderEnrollment`.

## Behavioral red and byte evidence

Before changing production code, a temporary fixture test serialized a real
Prepared receipt and finished it to Closed. A second compiling test,
`v2_absent_checkpoint_is_accepted`, changed an empty-reader checkpoint to the
frozen v2 authority wire shape and asserted acceptance. Running
`cargo test --locked --features server --lib -- capture_v1_receipt_goldens v2_absent_checkpoint_is_accepted --nocapture`
actually ran and exited 101: **1 passed, 1 failed, 0 ignored, 3,494 filtered
out**. The failure was the acceptance assertion, not compilation. Those
temporary tests were replaced with the retained golden and end-to-end tests.
The rest of the authority/refusal fixtures were added during implementation;
this is not a claim that every final test was run red individually.

The exact pre-change bytes are inline literals in `closure/authority_tests.rs`;
the macro only shares the identical body between the two captured phases.
Their SHA-256 values are:

| Golden | SHA-256 |
|---|---|
| v1 Prepared | `6c3fe7c4af7038da66c7e82f270b2c922674037b7080c5ccd920c7aae42644e9` |
| v1 Closed | `1918ad144c79d01bd8d2a5be6cfaf47fb4cdb590657dd17f88cbc6ad2d5d7fda` |
| v2 Prepared | `f907eeb9ae6ee2b26ba97d8515d07fff135d3e46a314e7c5017f5c1fbdb366c6` |

Both v1 phases decode and re-encode byte-identically, including their
binding-derived hold IDs. The live v1 fixture additionally compares canonical
binding/receipt bytes and `ResolvedClosure::digest()` against independent
legacy wire structs, avoiding assumptions about the fixture's random writer
and archive identities. The v2 literal independently fixes the new canonical
field order, authority tag, schema and digest.

## Retained coverage

All names below are in `server::reader_apply::closure::authority_tests`.

| Area | Named evidence |
|---|---|
| v1 bytes and live digest | `v1_prepared_and_closed_goldens_preserve_exact_bytes_and_digests`, `live_v1_resolved_digest_matches_the_legacy_wire` |
| v2 canonical bytes | `v2_golden_roundtrips` |
| Required strict wire refusals | `both_authority_fields_refuse`, `neither_authority_field_refuses`, `reader_enrollment_authority_tag_refuses`, `unknown_authority_tag_refuses`, `two_authority_tags_refuse`, `extra_binding_field_refuses`, `unknown_schema_refuses`, `schema_v1_with_absent_refuses_in_both_decoders`, `schema_v2_with_reader_refuses_in_both_decoders` |
| Additional strictness | `null_authority_refuses`, `null_enrollment_refuses`, `extra_authority_object_field_refuses`, `duplicate_binding_fields_and_authority_tags_refuse` |
| ABSENT success, restart, takeover, journal round-trip and holds | `absent_closes_resolves_and_restarts_with_parent_holds_without_k2b` |
| K1 before authority I/O; claim agreement | `k1_reverify_precedes_both_absent_methods`, `claim_mismatch_precedes_both_absent_methods` |
| Retained-object identity and verifier | `absent_digest_mismatch_refuses_before_verifier`, `absent_etag_mismatch_refuses_before_verifier`, `absent_verifier_error_propagates`, `absent_target_mismatch_refuses`, `absent_configuration_mismatch_refuses` |
| Inventory and object validation | `absent_reader_fleet_refuses`, `absent_nonempty_membership_refuses`, `absent_invalid_object_suffix_refuses`, `absent_inventory_revision_requires_lowercase_sha256` |
| Adapter defaults and reauthentication | `default_absent_methods_both_fail_closed`, `changed_absent_authorization_refuses_on_every_reentry`, `retained_authorization_is_verified_again_after_restart` |
| Archive closures still mandatory | `absent_still_requires_anchor_and_current_base_closures` |

## Required checks

All five required checks actually ran against the final implementation and
passed. All Cargo build
output uses `%TEMP%\vlite-k3b2-target-ef7120f3`, outside this checkout as required.
No commit, push or branch switch is performed.

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | Passed, exit 0 |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Passed, exit 0 |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | Passed, exit 0 |
| `cargo test --locked --features server --lib -- server::reader_apply server::failover` | Passed: **351 passed, 0 failed, 0 ignored, 3,176 filtered out**, exit 0 |
| `cargo test --locked --features server --lib` | Passed: **3,517 passed, 0 failed, 10 ignored, 0 filtered out** (3,527 discovered), exit 0 |

The final suite includes all **33** new authority tests, existing K3/replay
tests, and the E5 driver tests. The ten ignored tests remain ignored, not
counted as passes. Final command logs are `k3b2-clippy-server-final.log`,
`k3b2-clippy-barriers-final.log`, `k3b2-targeted-final.log`, and
`k3b2-full-final.log` under the external Cargo target directory above.

An intermediate K3-only run passed **50 passed, 0 failed, 0 ignored, 3,469
filtered out**. An intermediate strict Clippy run caught two accidentally
nested test declarations and a constant-size `chunks_exact` lint; the tests
were moved to module scope and the call-log assertion now checks both
`as_chunks::<2>()` pairs and the empty remainder.

## Mutation status and needed outside scope

No implementation changes outside the permitted paths are needed. Production
WP-B4 adapters must opt in to both new methods; their default remains refusal.

**The mutation campaign was not run.** The task requires mutant source copies
outside the checkout, while the enclosing peer instruction explicitly limits
work to this checkout and enumerated writable paths. Only the specifically
required external Cargo build output was used; no external source copy or
additional repository file was created. The table maps each unexecuted mutant
to its intended regression test; it does not claim a behavioral kill.

| Mutant | Status | Intended named test |
|---|---|---|
| K3B2-M1: authorization before K1 | Not run (checkout-only constraint) | `k1_reverify_precedes_both_absent_methods` |
| M2: omit digest/ETag comparison | Not run (same constraint) | `absent_digest_mismatch_refuses_before_verifier`, `absent_etag_mismatch_refuses_before_verifier` |
| M3: omit target comparison | Not run (same constraint) | `absent_target_mismatch_refuses` |
| M4: omit configuration comparison | Not run (same constraint) | `absent_configuration_mismatch_refuses` |
| M5: permit a reader fleet | Not run (same constraint) | `absent_reader_fleet_refuses` |
| M6: accept /1 with ABSENT | Not run (same constraint) | `schema_v1_with_absent_refuses_in_both_decoders` |
| M7: accept reader_enrollment tag | Not run (same constraint) | `reader_enrollment_authority_tag_refuses` |
| M8: default a missing authority | Not run (same constraint) | `neither_authority_field_refuses` |
| M9: write /2 for enrollment | Not run (same constraint) | `live_v1_resolved_digest_matches_the_legacy_wire` |
| M10: omit ABSENT re-resolution authentication | Not run (same constraint) | `changed_absent_authorization_refuses_on_every_reentry` |
| M11: accept an unknown authority tag | Not run (same constraint) | `unknown_authority_tag_refuses` |
| M12: permit a non-hex revision | Not run (same constraint) | `absent_inventory_revision_requires_lowercase_sha256` |
| M13: default verifier returns success | Not run (same constraint) | `default_absent_methods_both_fail_closed` |
| M14: read K2b on ABSENT | Not run (same constraint) | `absent_closes_resolves_and_restarts_with_parent_holds_without_k2b` |
