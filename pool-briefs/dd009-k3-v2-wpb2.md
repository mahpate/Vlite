# DD-009 decision 32(b) WP-B2: K3 v2 authority union (pool brief)

You implement one bounded change to K3, the parent-owned reader reference closure in
`src/server/reader_apply/closure.rs` and its `closure/` submodules. This is test-first Rust work on the VLite
repository at this brief's base commit (batch 30 = HA 8d2c7cd5 + WP-B3 + C2a + E5 v2).

Read first:
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-no-readers-evidence.md` (WP-B3, the sibling evidence module).
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e5-suffix-driver.md` (E5, the K3 caller).
- `src/server/reader_apply/closure.rs` in full, plus `closure/journal.rs`, `closure/replay.rs`, `closure_tests.rs`, `closure/replay_tests.rs`.

## Why

Decision 32(b) adds a production path for a seeded tenant that has never had readers (ABSENT). Today K3 authenticates
every closure through a K2b reader-enrollment record (`Binding.enrollment`, `authenticate` at about lines 686-760).
An enrollment record is not an approval of ABSENT readers. 32(b) therefore needs a second, explicit authority: the
seed ABSENT authorization written by WP-B1 (another package, not yours).

## Frozen design (coordinator decision; do not redesign)

### 1. The union

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Authority {
    ReaderEnrollment(ObjectRef),
    NoReadersAuthorization(ObjectRef),
}
```

`Binding.enrollment: ObjectRef` becomes `Binding.authority: Authority`. Keep every other `Binding` field and its order.
There is no `Option`, no `Default`, and no fallback that turns a missing or unknown authority into either variant.

### 2. Wire form: one canonical encoding per value; v1 bytes unchanged

- **ReaderEnrollment.** It serializes exactly as today: the `Binding` JSON object ends with
  `"enrollment":{"name":…,"sha256":…,"etag":…}`. The bytes of every existing record, receipt, checkpoint or journal
  entry that contains a ReaderEnrollment binding must stay byte-identical, so their digests are unchanged.
- **NoReadersAuthorization.** It serializes with the field `"authority":{"no_readers_authorization":{…ObjectRef…}}`
  in the same position (last). This is the only encoding of this variant.
- **Decoding is strict.**
  - Exactly one of `enrollment` and `authority` is present.
  - `authority` must hold exactly one key, `no_readers_authorization`. Any other tag refuses, including
    `reader_enrollment` (which would be a second encoding of ReaderEnrollment).
  - Unknown fields refuse.
  - Implement this with private wire structs and `TryFrom`/`From`. Serde's `flatten` is NOT allowed: it disables
    `deny_unknown_fields`.
- **Receipt schema.**
  - A receipt whose binding is ReaderEnrollment keeps `schema = "vlite.reader-reference-closure/1"`.
  - A receipt whose binding is NoReadersAuthorization uses `schema = "vlite.reader-reference-closure/2"`.
  - `decode` and `decode_checkpoint` accept exactly those two pairings. Refuse a /1 receipt with a
    NoReadersAuthorization binding, a /2 receipt with a ReaderEnrollment binding, and any other schema string,
    each with `ClosureError::Invalid`.
- These rules apply wherever a `Binding` is (de)serialized: receipts, checkpoints, the journal, and any index key
  derived from bytes. Find every site.

### 3. Validation (`validate_plan`)

- **ReaderEnrollment:** exactly today's checks (valid object, name ends with `/enrollment.json`).
- **NoReadersAuthorization:**
  - a valid object whose name ends with `/no-readers-authorization.json` (WP-B1 will write that name);
  - AND `inventory.revision` is exactly 64 lowercase hex characters (the WP-B3 manifest revision).

### 4. Kind agreement (`kind`)

- ReaderEnrollment keeps today's behaviour for both kinds, unchanged.
- NoReadersAuthorization requires `kind(...)` to yield `NoReadersRequired`.
  - With desired != 0, refuse `ClosureError::Invalid("no-readers authorization with a reader fleet")`.
  - With any non-empty old/successor/inflight/restore/raw-pin membership, keep today's refusal.

### 5. Authentication (`authenticate`): K1 first, then the authority branch

1. Unchanged and first for both variants: `verified.reverify(sets)`, then the claim comparison (epoch, writer, nonce,
   binding generation).
2. Branch on the authority.
   - **ReaderEnrollment:** today's K2b path, verbatim.
   - **NoReadersAuthorization:** add two `ClosurePort` methods. Both have DEFAULT bodies that return
     `Err(ClosureError::Unavailable("no-readers authorization"))`, so every existing fake and every future adapter
     fails closed until it opts in.
     ```rust
     /// DD-009 32(b) C1: the exact retained seed ABSENT authorization object (bytes, ETag).
     fn no_readers_authorization(&self, name: &str) -> Result<(Vec<u8>, String)> { /* default refuses */ }
     /// DD-009 32(b) C1/C6: decode WP-B1's retained record from exactly these bytes and verify it against
     /// the live envelope (tenant, lineage, seed, archive target, administrator acceptance).
     /// Production adapters (WP-B4) implement this; it must never be satisfied by desired == 0 alone.
     fn verify_no_readers_authorization(
         &self,
         bytes: &[u8],
         verified: &VerifiedEnrollment,
         plan: &Plan,
     ) -> Result<AuthorizedAbsent> { /* default refuses */ }
     ```
     where `pub(in crate::server) struct AuthorizedAbsent { pub target_sha256: String, pub configuration_sha256: String }`.
     K3 then enforces, in this order:
     1. read through `no_readers_authorization(&object.name)`;
     2. `sha_hex(bytes) == object.sha256 && etag == object.etag`, else `Changed("no-readers authorization digest or ETag")`;
     3. call `verify_no_readers_authorization(&bytes, verified, plan)` and propagate its error;
     4. `target_sha256 == verified.binding().target_sha256`, else `Changed("no-readers authorization target")`;
     5. `configuration_sha256 == plan.inventory.configuration_sha256`, else `Changed("no-readers authorization configuration")`.
     The K2b record is never read on this branch.
3. Unchanged for both variants: everything after the K2b check in today's `authenticate` (anchor, current base and
   current head closures). ABSENT still requires those closures and the parent holds.
4. `begin`, `finish`, `resume`, `reresolve` and `journal::load` carry the union unchanged. They re-authenticate exactly
   as today, so a NoReadersAuthorization closure is re-verified on every entry, including restart and takeover.

### 6. What you must NOT do

- Change v1 bytes, the K2b path, the drain or hold logic, `NoReaderProof`, route checks, or any error code.
- Make the authority optional or defaulted.
- Add a production `ClosurePort` implementation, a WP-B1 record type or decoder, or any caller. The verifier is the
  adapter's job.
- Add dependencies.
- Touch files outside the write scope.

## Exclusive write scope

- `src/server/reader_apply/closure.rs`
- `src/server/reader_apply/closure/journal.rs`
- `src/server/reader_apply/closure/replay.rs`
- `src/server/reader_apply/closure_tests.rs`
- `src/server/reader_apply/closure/replay_tests.rs`
- `src/server/reader_apply/closure/authority_tests.rs` (NEW; declare it `#[cfg(test)]` from `closure.rs`)
- `src/server/failover_suffix/driver_tests.rs`: ONLY the `closure::Binding { … enrollment: … }` literal(s), rewritten
  to `authority: closure::Authority::ReaderEnrollment(…)`. No other edit.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-k3-v2-authority.md` (NEW; your evidence)

If a needed change falls outside this list, stop, list it in the evidence doc under "Needed outside scope", and make
the affected check fail closed. Keep goldens inline as string literals; add no fixture files.

## Tests (write them first; record a behavioural red, not a compile error)

1. **v1 golden.**
   - BEFORE changing any code, serialize today's ReaderEnrollment receipt (Prepared, and a Closed one if the fixtures
     reach it) from the existing `closure_tests.rs` fixture, and paste the exact bytes plus their SHA-256 as inline
     goldens.
   - After the change: decode → encode is byte-identical, the digest is unchanged, and `ResolvedClosure::digest()` is
     unchanged for the same scenario.
2. **v2 golden:** the canonical bytes of a NoReadersAuthorization receipt (schema /2), with decode → encode round-trip.
3. **Strict decoding** (each a separate case, each refused):
   - both `enrollment` and `authority`; neither;
   - `authority` with `reader_enrollment`, with an unknown tag, or with two keys;
   - an extra field;
   - schema /1 with NoReadersAuthorization; schema /2 with ReaderEnrollment; schema /3.
4. **ABSENT success, end to end** with a fake port that overrides both methods. NoReadersAuthorization goes through
   begin → Prepared → finish → Closed → `reresolve`, and also through `resume` after a restart. It yields
   `NoReadersRequired`, creates the parent holds and never calls `enrollment`.
5. **ABSENT refusals**, each independently:
   - K1 reverify fails: `Changed("verified enrollment")`, and neither new port method was called (assert the call
     log, which proves K1 comes first);
   - claim mismatch;
   - bytes digest or ETag mismatch;
   - the verifier refuses (its error propagates);
   - target mismatch; configuration mismatch;
   - desired != 0; a non-empty membership;
   - an object name without the `/no-readers-authorization.json` suffix;
   - a non-hex inventory revision;
   - the default port methods: a fake that doesn't override them refuses `Unavailable`;
   - a changed authorization object between begin and `reresolve`: refused on re-entry.
6. **ReaderEnrollment regression:** the whole existing K3, replay and E5 driver suites pass unchanged, apart from
   the literal rewrite.

## Mutants (run each in a copy OUTSIDE the checkout; each must be killed by a named test, not by a compile error)

- K3B2-M1: call the authorization methods before K1 reverify.
- M2: skip the bytes digest/ETag comparison.
- M3: skip the target comparison.
- M4: skip the configuration comparison.
- M5: admit NoReadersAuthorization with desired != 0.
- M6: accept schema /1 with NoReadersAuthorization.
- M7: accept `authority: {"reader_enrollment": …}`.
- M8: decode a binding with neither field as NoReadersAuthorization.
- M9: write schema /2 for ReaderEnrollment (the v1 golden must catch it).
- M10: skip `authenticate` in `reresolve` for /2.
- M11: accept an unknown authority tag.
- M12: accept a non-hex inventory revision.
- M13: make the default `verify_no_readers_authorization` return Ok.
- M14: read the K2b `enrollment` object on the ABSENT branch.

## Required checks (all must actually run; build output outside the checkout)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings`
- `cargo test --locked --features server --lib -- server::reader_apply server::failover`
- `cargo test --locked --features server --lib`

Record the exact pass, fail and ignored counts and the mutant table in the evidence doc. Report honestly anything not
run, and say why. Do not commit, push or switch branches; the pool collects your working tree.
