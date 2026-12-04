# DD-009 S2: the attempt membership ledger (producer 1)

**Status (2026-12-03): frozen interface, decision 38.** Coordinator decision 38 adopted S2's producer 1/4 design note for producer 1 and deferred producer 4 until after S8. This document freezes, for the pool and for lanes V and S:
- the ledger's layout and wire formats;
- the module's types and signatures (`src/server/writer_authority/image/membership.rs`, a compile-only scaffold today);
- each operation's contract, its refusals and their codes;
- the split between the pool (the module's internals) and S2 (the start-side wiring).

Agent decisions M1 to M7 below are recorded for coordinator confirmation, under the user's delegation ("take your best judement in my absens").

## 1. Why

S6's `Roster` must be sealed and complete, and must hold every member, including the inaccessible ones (`image_quarantine::inventory::validate`). C2c's `history::read(epoch)` cannot provide it:
- it is local to one volume, so a dead replica's EmptyDir cannot be read;
- it is a point-in-time listing, not a closed set: a concurrent start may register after it.

Lane S has the same need on ACA: the `work` CLI runs on the control side and cannot read the successor's EmptyDir. The ledger is a shared registry in the coordination store that serializes registration against a terminal seal.

## 2. Layout

```text
{prefix}writer-attempts/v1/e-<E:020>/members/head.json             the CAS head (by ETag)
{prefix}writer-attempts/v1/e-<E:020>/members/<seq:020>.json        a member (create-only)
{prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.claim.json    its claim request (create-only)
{prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.capacity.json its capacity record (create-only; decision 41)
```

- `{prefix}` is the authority store's prefix; `Membership::open` accepts it as `image::coordination_name` does (empty, or ending in `/`). The ledger sits beside S2's `claim.json` and S3's `first-head.json`, so the janitor's managed-history rule (`cloud_backup.rs`, `Sets::janitor`) already covers it.
- E is the epoch the attempts claim. A claim never advances the epoch (`authority.rs`, `claim`): only prepare-transfer does. A start that finds E already claimed refuses before it draws a nonce, so E's members are exactly the starts that saw E unclaimed.
- Digests are SHA-256, in lowercase hex, of an object's exact stored bytes. Writers encode with `serde_json::to_vec`, as `witness::encode` does.

## 3. Wire formats (frozen; `deny_unknown_fields` throughout)

**Head** (`Head`, schema `vlite.writer-attempt-membership/1`): `{schema, epoch, tip, count, seal}`.
- An absent head is an empty, open membership.
- `tip` is member `count`'s digest, or `null` while `count` is 0.
- `seal` is `null`, or a `Seal`. Once set, the head is terminal and never rewritten.

**Member** (`Member`, schema `vlite.writer-attempt-member/1`): `{schema, seq, prior, epoch, nonce, operation_id, child, context, volume, replica, process, binary_sha256, expected, registered_unix_ms}`.
- `seq` is dense from 1. It is both the member's place in the chain and its object name.
- `prior` is member `seq - 1`'s digest, and `null` only at seq 1.
- `operation_id` is `start-<nonce>`, `child` is `a-<nonce>`, and `nonce` is the attempt's 32 lowercase hex characters.
- `context` is S6's `Context`, with the measurement. `volume` is C1's lifetime ID.
- `replica`, `process` and `binary_sha256` are copied from C2c's `history::Provenance`. The replica is a diagnostic only, never decisive alone.
- `expected` is `{revision, etag, base}`: the authority revision and ETag that the claim CAS will condition on, and the `BaseRef` the start restores.

**Seal** (`Seal`): `{operation_id, lifecycle_generation, fence, transfer_digest, successor_epoch, sealed_unix_ms}`. These are the retiring operation's `Lifecycle` facts, and `successor_epoch` is E+1.

**Claim request**: C2c's `history::ClaimRequest` (schema `vlite.writer-image-claim-request/1`), re-exported. The central object holds exactly the bytes of the local `history/<nonce>.claim.json`.

**Capacity record** (decision 41 W4, `ClaimCapacity`, schema `vlite.writer-image-claim-capacity/1`): `{schema, epoch, nonce, volume, capacity_file_sha256, capacity_file, sample, sampled_unix_ms}`.
- `capacity_file` is the admitted capacity file's exact bytes in standard padded base64 (at most 16 KiB before encoding), and `capacity_file_sha256` their digest.
- `sample` is one `CapacitySample` of the attempt's image volume, taken under the volume ledger's shared lock after the restore's release, so nothing of the attempt is reserved.
- It must agree with its member: E, nonce and volume (the sample's too), the writer profile, the measurement (the sample's, and the digest of the file, which parses as a capacity file with that measurement), and the file's budget, overhead and free reserve as the sample's limits. `sampled_unix_ms` is positive.
- A restored attempt publishes it after its restore's release and before its local and central claim requests (`Membership::publish_capacity`): create-only, confirmed by an exact-bytes readback whatever the write returned. Other bytes there are 409 `writer_image_attempt_exists`; a record that disagrees with its member, or a write or readback that cannot be confirmed, is 503; a volume that cannot be measured is 507. Each sends no claim request and no CAS, and the attempt is quarantined at `restored`.
- D9's capacity readers read it back (`Membership::capacity`) for the member a claim receipt names, verified against that member; absent is `None`. The readers are in `dd009-s2-d9-readers.md`.

Every object is at most `MAX_OBJECT_BYTES` (64 KiB), and every walk is bounded by `MAX_MEMBERS` (4096).

## 4. API (frozen; `pub(in crate::server)`)

```rust
pub use super::history::ClaimRequest;
pub struct Expected { pub revision: String, pub etag: String, pub base: BaseRef }
pub struct Member { /* section 3 */ }
pub struct MemberDraft { pub nonce: String, pub context: Context, pub volume: String,
                         pub provenance: Provenance, pub expected: Expected, pub registered_unix_ms: u64 }
pub struct Head { pub schema: String, pub epoch: u64, pub tip: Option<String>, pub count: u64, pub seal: Option<Seal> }
pub struct Seal { /* section 3 */ }
pub struct SealedRoster { pub epoch: u64, pub seal: Seal, pub revision: String /* sealed head's ETag */,
                          pub inventory: String /* sealed tip; SHA-256 of zero bytes when empty */,
                          pub members: Vec<Member> /* seq order */ }
pub trait MembershipOwnership { fn check(&self, seal: &Seal) -> Evidence<()>; }
pub fn sealed_refusal(epoch: u64) -> String; // 409 writer_image_membership_sealed

impl<'a> Membership<'a> {
    pub fn open(store: &'a dyn ObjectStore, prefix: &str, epoch: u64) -> Result<Self, String>;
    pub fn epoch(&self) -> u64;
    pub fn head_name(&self) -> String;
    pub fn member_name(&self, seq: u64) -> String;
    pub fn claim_name(&self, nonce: &str) -> String;
    pub fn register(&self, draft: MemberDraft) -> Result<Member, String>;
    pub fn request_claim(&self, request: &ClaimRequest) -> Result<(), String>;
    pub fn seal(&self, seal: Seal, ownership: &dyn MembershipOwnership) -> Evidence<SealedRoster>;
    pub fn sealed(&self) -> Evidence<SealedRoster>;
    pub fn member(&self, roster: &SealedRoster, nonce: &str) -> Evidence<Member>;
    pub fn lookup(&self, nonce: &str) -> Evidence<(Member, Option<ClaimRequest>)>;
}
```

Constants: `MEMBER_SCHEMA`, `HEAD_SCHEMA`, `MEMBERS`, `MAX_MEMBERS = 4096`, `REGISTER_RETRIES = 8`, `MAX_OBJECT_BYTES = 64 KiB`, and `SEALED = "writer_image_membership_sealed"`.

**Scaffold behaviour** (until the internals land):
- `register` and `request_claim` refuse with 503 `writer_authority_unavailable: ... (membership unwired)`;
- `seal`, `sealed`, `member` and `lookup` return `Unknown::Missing("... (membership unwired)")`, which is Pending;
- nothing is read or written.

No start calls the module yet.

## 5. Contracts

### `register` (start side, after the nonce, before the reservation)

1. Read the head.
2. If it is sealed, refuse with 409 `sealed_refusal(E)`. If `count == MAX_MEMBERS`, refuse with 503.
3. Create `members/<count+1>` with `seq = count+1` and `prior = tip`. A lost reply is settled by reading back the bytes.
   - If this start's own bytes are there, continue at step 4.
   - **Different bytes mean another start's unlinked member holds that seq: link it first** (M1).
     - Verify it: size, strict decode, schema, `seq == count+1`, `prior == tip` and `epoch == E`.
     - CAS the head to `count+1`, with that object's digest as the tip. Whatever the CAS answers, retry from step 1.
     - An object that fails verification refuses this start with 503. The seal is unaffected, because nothing reads past `count`.
4. CAS the head, by its ETag, to `count+1` with this member's digest as the tip.
   - On a conflict or a lost reply, re-read the head:
     - if it links this member at its seq (another start linked it), return the member;
     - if it is sealed, refuse with 409;
     - otherwise retry from step 1. The head cannot pass `count` without linking this member, because its seq's object is create-only.
   - After `REGISTER_RETRIES` (8) head conflicts, refuse with 503.

Every refusal comes before the start's first effect: no reservation, no intent and no directory. A member object left unlinked by a refused or crashed start is not a member. The next registration in the open epoch links it, which is honest: its start made no effect. The seal never includes it.

### `request_claim` (start side, immediately before the one claim CAS)

1. The request must name a linked member, found as `lookup` finds one.
2. It must match that member: `operation_id`, `nonce`, `epoch == E`, `revision == expected.revision` and `etag == expected.etag`.
3. Create `members/<nonce>.claim.json` with exactly the local twin's bytes:
   - the same bytes already there are a lost reply, and it succeeds;
   - different bytes are 409 `writer_image_attempt_exists`, as for the local twin;
   - anything unsettled is 503 `writer_authority_unavailable`.

The request is write-ahead: the CAS may have been sent, and an absent receipt is unresolved.

### `seal` (suffix side, by the operation that retired E, after T)

1. Call `ownership.check(&seal)`, the custody check of amendment 3, the analogue of `RecordOwnership::check`. Any refusal is returned unchanged. The authority being past E is the caller's precondition, checked through the same custody.
2. The ledger itself requires `seal.successor_epoch == E + 1`.
3. On an unsealed head (absent counts as empty), CAS the seal onto the head as it is, conditioned on its ETag (create-only when the head is absent).
   - A conflict means a registration landed: re-read and retry, bounded by `REGISTER_RETRIES`, after which the result is `Changed`.
   - A lost reply is settled by re-reading the head.
4. If a seal is already there, it is accepted only when it has the same `operation_id`, `transfer_digest` and `successor_epoch`, and no higher `fence` or `lifecycle_generation` than the caller's seal: a takeover within one operation keeps one roster. Otherwise the result is `Changed`.
5. Return `sealed()`.

### `sealed`

- Returns `Missing` until the epoch is sealed.
- Otherwise it walks the chain from `count` down to 1, reading `members/<seq:020>.json`, and verifies:
  - each object's size, strict decode and schema;
  - `seq` equals its position and `epoch == E`;
  - each digest is the next member's `prior`, or the head's `tip` for the last;
  - `prior` is `null` only at seq 1;
  - `operation_id == start-<nonce>` and `child == a-<nonce>`, with the nonce in its 32-hex form;
  - nonces are unique, and `(volume, child)` pairs are unique;
  - every `Context` is valid, with the same incarnation, scope, lineage and store prefix across the roster.
- A store failure is `Unreadable`. An absent linked member or a failed check is `Invalid`. Nothing is listed.

### `member`

- Finds the nonce among `roster.members`. Absent is `Missing`.
- Re-reads that member's object and requires its digest to match the roster's chain, and its decode to equal the roster's member. Any difference is `Invalid`.
- It reads only immutable objects that the sealed chain names, so it gives the same answer after a restart.

### `lookup` (lane S; open or sealed, no seal needed)

- Walks the current chain from its tip, verifying it as `sealed` does, until it finds the nonce. It returns `Missing` when the nonce is not linked.
- Then it reads `<nonce>.claim.json`:
  - absent is `None`;
  - present, it must decode strictly and match the member as `request_claim` requires, or the result is `Invalid`.
- The chain only grows, so a member once found stays found. The live epoch E+1 is never sealed while it is live.

## 6. Start-side wiring (S2, decision 38 item 3d)

1. After the nonce, the announcement and the `Context`, and before the reservation: `register_member(...)?`, which opens epoch E's `Membership` and registers the draft.
   - This adds one `?` exit to `prepare_image`, after the base check. S8-03's guard (`s8-scenarios.test.ps1`) pins `prepare_image`'s exits only up to the base check, so its list is unchanged. The design note's expected re-derivation is not needed, and the guard is run to confirm it.
   - `refusal_status` maps `writer_image_membership_sealed` to 409, and gets its cross-check entry, its HA-ACA runbook row and its interface section 10 row.
2. Before the claim CAS, and after the local `history/<nonce>.claim.json`: `request_claim(&request)`, where `request` is the local request that `History::request_claim` now returns, so both objects hold the same bytes. A refusal is handled as the local twin's refusal at that step is (quarantine at `restored`, no CAS).
3. The claimant's own member is in E's chain before it claims. Its central claim request is published before its CAS.

## 7. Work split

- **Pool (module internals):** the bodies in `image/membership.rs` and `image/membership/tests.rs`, keeping every frozen item in section 4.
  - The internals cover the codecs, the CAS head with its retries and linking, the seal (idempotent per operation), the `sealed` walk with full verification, `member` and `lookup`.
  - Tests cover the register/seal race on the memory fake (`cloud_backup::fake::Memory`'s `hook`, `hook_nth` and `fault`), plus mutants.
- **The Azurite race needs one line outside the module (M7).** CI runs only the integration targets in `HA_AZURITE_TARGETS` (`ci.yml`). A lib `#[ignore]` test never runs there (V-2). The module is `pub(in crate::server)`, so the race needs:
  - a hidden driver `image/membership/harness.rs`;
  - one `#[doc(hidden)] pub use` line in `src/server.rs`, as for `read_attempts` (`tests/api_reference.py` skips `doc(hidden)`);
  - `tests/writer_membership_azurite.rs`;
  - the `HA_AZURITE_TARGETS` line, and `tests/ci_workflows.py`'s pins if they need it.
- **S2:** section 6, test-first.
- **Lane V round 2:** maps `sealed()` to `rounds()` and `roster()`.
- **Lane S round 3:** a central `ClaimHistory` over `lookup`.

## 8. Agent decisions for coordinator confirmation

- **M1. Members are named by seq, and a registration links an unlinked member first.**
  - The design note named members `<nonce>.json`, but a create-only member carries its `seq` and `prior`. After a head conflict, the retry needs a new seq, and the object can't be rewritten.
  - With seq names, the loser of a create race links the winner before retrying. A crashed creator's member is then linked by the next start instead of wedging its seq.
  - `Member`'s fields are unchanged.
- **M2.** `MemberDraft` carries C2c's `history::Provenance`, which the start already observes before its nonce. The ledger assigns `schema`, `seq`, `prior`, `epoch`, `operation_id` and `child`.
- **M3. The head is `{schema, epoch, tip, count, seal}`.**
  - An absent head is empty and open.
  - Sealing an absent head creates a sealed empty one.
  - An empty roster's `inventory` is the SHA-256 of zero bytes, so the field is always 64 hex characters.
- **M4. Bounds:** `MAX_MEMBERS = 4096` (a full chain refuses with 503) and `MAX_OBJECT_BYTES = 64 KiB`, with `REGISTER_RETRIES = 8` from decision 38.
- **M5. Codes.** `writer_image_membership_sealed` (409) is constructed only by `sealed_refusal`. It enters `refusal_status`, the runbook and the interface table with the wiring (section 6), when it becomes raisable. A conflicting central claim request reuses `writer_image_attempt_exists` (409), as its local twin does.
- **M6. Custody.** `MembershipOwnership::check(&Seal)` mirrors `RecordOwnership::check(&Lifecycle)`: every `Seal` field is a `Lifecycle` fact.
- **M7.** The Azurite race needs the single hidden `src/server.rs` re-export line in section 7. That is the module's only coupling outside its own files. The internals and the start-side wiring are otherwise separable, as decision 38 item 4 asks.

## 9. Residuals

- An epoch whose starts predate the ledger seals with an empty roster. Any local registration of it is then `Invalid("unregistered root")` and fails `validate`, so it fails closed. No such epoch exists before the ACA activation.
- Producer 4 (qualified process/root and measured-volume binding) is deferred until after S8 (decision 38 item 2). On ACA, every member is honestly `Missing("exact root observation")`.

## Internals (pool)

Implemented against the frozen section 4 API; no type, wire field, constant or
cross-lane signature changed. The original scaffold description above is
historical. Start-side wiring remains S2's work, and production qualification is
unchanged.

### Implementation notes

- All objects use bounded, strict JSON decoding and `serde_json::to_vec`
  encoding. The chain hashes exact stored bytes, not a decoded/re-encoded
  representation. Head validation enforces schema, epoch, count/tip consistency,
  the membership bound and successor epoch.
- Registration creates the sequence object before advancing the ETag-conditioned
  head. A conflicting, valid unlinked member is linked first; the caller then
  retries. Unknown create replies are compared byte-for-byte, and unknown or
  conflicting head replies are settled against the current verified chain,
  including when another start has already advanced and sealed it. Eight failed
  iterations refuse with 503. An initially sealed head causes no write.
- Seal publication uses the same conditional head, including create-only for an
  absent head. Custody is checked first and again after reading the version,
  before publication. Retry exhaustion is `Changed`; the final read settles a
  lost last reply. Existing seals preserve their original roster and bytes,
  and require the same operation/transfer/successor and a caller fence and
  lifecycle generation at least as high as the stored seal.
- A shared bounded chain walker verifies every digest/prior, dense position,
  epoch, schema, nonce/operation/child identity, unique nonce/root, valid context
  and common incarnation/scope/lineage/store prefix. Missing linked objects and
  malformed/oversized objects are `Invalid`; transport/store failures are
  `Unreadable`. No operation lists objects, and no roster/lookup walk reads
  members past `count`; registration alone inspects the prospective `count+1`
  object to settle creates and perform M1 linking.
- `member` re-reads the immutable sequence object and compares both exact-byte
  digest and decoded member against its roster position. `lookup` works on an
  open head and verifies an optional central claim request. `request_claim`
  finds the linked member without accepting the existing claim as authority:
  even malformed conflicting claim bytes remain unchanged and return 409.
- The hidden Azurite driver pauses immediately before the real head PUT, after
  the version has been captured. It checks both orders: a seal defeats a paused
  registration, and a registration defeats a paused seal, whose retry must
  include that member. It also checks restart resolution. Waits are bounded;
  the wrapper refuses listing. The ignored integration test creates its own
  uniquely named container and deletes it on exit, failing on cleanup errors.
  CI's HA target list and its exact pin include `writer_membership_azurite`.

### Red and green evidence

The initial red run was
`cargo test --locked --features server --lib writer_authority::image::membership -- --nocapture`.
It compiled the refusing scaffold: **3 passed, 11 failed**. These were behavioral
failures, not compile errors:

| Failing test suffix | Scaffold failure |
|---|---|
| `register_lookup_claim_seal_and_restart_resolver` | `register happy path`: 503 membership unwired |
| `sealed_registration_refuses_without_writing_any_object` | Seal returned `Missing(...membership unwired)` |
| `lost_create_and_head_replies_are_settled` | `settle lost reply`: 503 membership unwired |
| `crashed_creator_is_linked_first_but_unlinked_is_not_lookup_or_sealed_membership` | Registration returned 503 membership unwired |
| `racing_creators_link_both_with_dense_sequences` | Registration returned 503 membership unwired |
| `eight_head_conflicts_exhaust_registration_budget` | Lookup returned unwired Missing instead of `Missing("membership nonce")` |
| `every_register_seal_interleaving_is_included_or_refused` | Seal returned unwired Missing |
| `seal_identity_fence_generation_successor_and_custody_are_checked` | Registration returned 503 membership unwired |
| `sealed_verifies_every_link_identity_context_and_strict_codec` | Bad prior returned Missing instead of Invalid |
| `missing_link_is_invalid_store_fault_is_unreadable_and_member_digest_is_rechecked` | Registration returned 503 membership unwired |
| `conflicting_claim_bytes_are_never_overwritten_and_mismatches_are_invalid` | Registration returned 503 membership unwired |

Final-source checks on this Windows peer, with all Cargo outputs outside the
checkout:

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS |
| `cargo test --locked --features server --lib writer_authority::image::membership` | 19 passed, 0 failed |
| Same selector with `--features "server ha-fault-barriers"` | 19 passed, 0 failed |
| `cargo test --locked --features server --lib --no-fail-fast` | 3712 passed, 0 failed, 10 ignored |
| `python tests/api_reference.py` | PASS, all 952 public items covered; hidden driver adds no documented API |
| `python tests/ci_workflows.py` | 72 passed |
| `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1` | 584 checks passed |
| `cargo test --locked --features server --test writer_membership_azurite -- --ignored --nocapture` | 1 passed against locally started Azurite 3.38.0; both real-CAS interleavings executed |
| `git diff --check` | PASS |

**Follow-up P1-1 (S2 owner review).** The race now reads its endpoint from
`VLITE_AZURITE_BLOB_ENDPOINT`, as every other Azurite target does, and asserts
loopback `http` and the `/devstoreaccount1` path. CI already exports
`http://127.0.0.1:10000/devstoreaccount1`. Run it locally as:

`VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:<port>/devstoreaccount1 cargo test --locked --features server --test writer_membership_azurite -- --ignored`

The 19 membership tests include the twelve hook-driven register/seal scheduling
points, twelve independently constructed invalid chains, invalid heads and
unlinked members, full-chain and invalid-draft refusal, unknown claim writes,
lost seal replies, bounded seal retries, and settlement after a successor has
already linked and sealed. Duplicate nonce coverage uses different volumes so
the root-uniqueness check cannot mask a missing nonce-uniqueness check. A
duplicate valid `(volume, child)` necessarily also duplicates the nonce because
`child == a-<nonce>` is independently required; the wrong-child case separately
exercises this identity constraint.

### Mutant protocol

Each semantic edit is isolated outside the checkout, with a distinct checkout
and target directory per mutant. Dependencies may be copied from an external
baseline target, but every mutant and every pristine restore must print
`Compiling vlite` before its result counts. The invocation is
`cargo test --locked --features server --lib writer_authority::image::membership::tests::<test> -- --nocapture --test-threads=1`.
External mutation runs use the test profile with debug info disabled; they do
not alter a repository manifest or share a live target directory.

**14/14 behavioral kills; 14/14 pristine restores green.** Every counted mutant
compiled and failed its named assertion (one selected test, zero passed, one
failed); every restore recompiled and passed that same test (one passed, zero
failed). The external baseline passed all 19 membership tests.

| Mutant | Semantic change | Killing test suffix | Result |
|---|---|---|---|
| MM1 | Skip the sealed-head check | `sealed_registration_refuses_without_writing_any_object` | KILLED |
| MM2 | Ignore an unlinked creator instead of linking it | `crashed_creator_is_linked_first_but_unlinked_is_not_lookup_or_sealed_membership` | KILLED |
| MM3 | Blindly refresh a conflicted head's ETag and overwrite it | `every_register_seal_interleaving_is_included_or_refused` | KILLED |
| MM4 | Accept another operation's seal | `seal_identity_fence_generation_successor_and_custody_are_checked` | KILLED |
| MM5 | Accept a higher stored fence | `seal_identity_fence_generation_successor_and_custody_are_checked` | KILLED |
| MM6 | Skip digest/prior-chain comparison | `sealed_verifies_every_link_identity_context_and_strict_codec` | KILLED |
| MM7 | Accept duplicate nonces | `sealed_verifies_every_link_identity_context_and_strict_codec` | KILLED |
| MM8 | Resolve an unlinked member past count | `crashed_creator_is_linked_first_but_unlinked_is_not_lookup_or_sealed_membership` | KILLED |
| MM9 | Overwrite different claim bytes | `conflicting_claim_bytes_are_never_overwritten_and_mismatches_are_invalid` | KILLED |
| MM10 | Permit a ninth registration iteration | `eight_head_conflicts_exhaust_registration_budget` | KILLED |
| MM11 | Skip exact-byte member digest re-verification | `missing_link_is_invalid_store_fault_is_unreadable_and_member_digest_is_rechecked` | KILLED |
| MM12 | Accept a successor other than E+1 | `seal_identity_fence_generation_successor_and_custody_are_checked` | KILLED |
| MM13 | Return an unknown head-CAS reply as an error without settlement | `lost_create_and_head_replies_are_settled` | KILLED |
| MM14 | Include an unlinked object past sealed count | `crashed_creator_is_linked_first_but_unlinked_is_not_lookup_or_sealed_membership` | KILLED |

`ObjectStore` deliberately has no unconditional-write variant. MM3 therefore
models a blind overwrite by refreshing and retrying the head CAS without
revalidating its state; the captured original seal must remain terminal. MM12
removes both the publication check and the independent head decoder check, so
the test kills actual wrong-successor acceptance, not merely a readback error.

An initial MM8 patch still returned the pre-refactor `(Member, None)` from the
shared member-only resolver and did not compile. That result was discarded, not
counted as a kill. The corrected `Ok(unlinked)` patch below compiled, failed
behaviorally, and passed after restore in a fresh external copy. The initial
batch runner consequently reported an error for that discarded attempt even
though its remaining independent cases and restores completed; final evidence
was verified per mutant rather than inferred from the runner's overall status.

<details>
<summary>Exact counted mutation patches (all in membership.rs)</summary>

Each patch is applied independently to
`src/server/writer_authority/image/membership.rs`; hunk positions refer to this
implementation before mutation. Blank context lines below omit the diff's
single-space prefix to avoid trailing whitespace in this document.

MM1:
```diff
@@ -308,7 +308,7 @@
         encode(&own).map_err(unavailable)?;
         for _ in 0..REGISTER_RETRIES {
             let (mut head, etag) = self.read_head().map_err(unavailable)?;
-            if head.seal.is_some() {
+            if false && head.seal.is_some() {
                 return Err(sealed_refusal(self.epoch));
             }
             if head.count == MAX_MEMBERS {
```

MM2:
```diff
@@ -340,6 +340,7 @@
                 }
                 Err(error) => return Err(unavailable(error)),
             };
+            if stored != bytes { return Err(unavailable("ignore unlinked member")); }
             let candidate: Member = decode(&stored).map_err(unavailable)?;
             valid_member(&candidate, self.epoch).map_err(unavailable)?;
             if candidate.seq != own.seq
```

MM3:
```diff
@@ -580,7 +580,13 @@
             Some(etag) => Cond::Match(etag),
             None => Cond::Create,
         };
-        self.store.put(&self.head_name(), &bytes, condition)
+        let mut result = self.store.put(&self.head_name(), &bytes, condition);
+        for _ in 0..16 {
+            if !matches!(result, Err(StoreError::Conflict)) { return result; }
+            let current = self.store.get(&self.head_name(), MAX_OBJECT_BYTES)?;
+            result = self.store.put(&self.head_name(), &bytes, Cond::Match(&current.etag));
+        }
+        result
     }

     fn walk(&self, head: &Head) -> Evidence<Vec<Member>> {
```

MM4:
```diff
@@ -429,7 +429,7 @@
         for _ in 0..REGISTER_RETRIES {
             let (mut head, etag) = self.read_head()?;
             if let Some(existing) = &head.seal {
-                if existing.operation_id != seal.operation_id
+                if false
                     || existing.transfer_digest != seal.transfer_digest
                     || existing.successor_epoch != seal.successor_epoch
                     || existing.fence > seal.fence
```

MM5:
```diff
@@ -432,7 +432,7 @@
                 if existing.operation_id != seal.operation_id
                     || existing.transfer_digest != seal.transfer_digest
                     || existing.successor_epoch != seal.successor_epoch
-                    || existing.fence > seal.fence
+                    || false
                     || existing.lifecycle_generation > seal.lifecycle_generation
                 {
                     return Err(Unknown::Changed);
```

MM6:
```diff
@@ -596,7 +596,7 @@
             let member: Member = decode(&blob.bytes)?;
             valid_member(&member, self.epoch)?;
             if member.seq != seq
-                || Some(sha_hex(&blob.bytes)) != digest
+                || false
                 || !nonces.insert(member.nonce.clone())
                 || !roots.insert((member.volume.clone(), member.child.clone()))
                 || members
```

MM7:
```diff
@@ -597,7 +597,7 @@
             valid_member(&member, self.epoch)?;
             if member.seq != seq
                 || Some(sha_hex(&blob.bytes)) != digest
-                || !nonces.insert(member.nonce.clone())
+                || { nonces.insert(member.nonce.clone()); false }
                 || !roots.insert((member.volume.clone(), member.child.clone()))
                 || members
                     .first()
```

MM8:
```diff
@@ -534,6 +534,10 @@

     fn linked(&self, nonce: &str) -> Evidence<Member> {
         let (head, _) = self.read_head()?;
+        if let Ok(blob) = self.store.get(&self.member_name(head.count + 1), MAX_OBJECT_BYTES) {
+            let unlinked: Member = decode(&blob.bytes)?;
+            if unlinked.nonce == nonce { return Ok(unlinked); }
+        }
         self.walk(&head)?
             .into_iter()
             .find(|member| member.nonce == nonce)
```

MM9:
```diff
@@ -404,10 +404,8 @@
                 if existing.bytes == bytes {
                     Ok(())
                 } else {
-                    Err(
-                        "writer_image_attempt_exists: different membership claim request bytes"
-                            .into(),
-                    )
+                    self.store.put(&name, &bytes, Cond::Match(&existing.etag)).map_err(unavailable)?;
+                    Ok(())
                 }
             }
             Err(error) => Err(unavailable(error)),
```

MM10:
```diff
@@ -306,7 +306,7 @@
         };
         valid_member(&own, self.epoch).map_err(unavailable)?;
         encode(&own).map_err(unavailable)?;
-        for _ in 0..REGISTER_RETRIES {
+        for _ in 0..(REGISTER_RETRIES + 1) {
             let (mut head, etag) = self.read_head().map_err(unavailable)?;
             if head.seal.is_some() {
                 return Err(sealed_refusal(self.epoch));
```

MM11:
```diff
@@ -504,7 +504,7 @@
             .map_err(read_error)?;
         let member: Member = decode(&blob.bytes)?;
         valid_member(&member, self.epoch)?;
-        if sha_hex(&blob.bytes) != digest || member != *expected {
+        if member != *expected {
             return Err(Unknown::Invalid("membership member digest"));
         }
         Ok(member)
```

MM12:
```diff
@@ -423,9 +423,6 @@
         ownership: &dyn MembershipOwnership,
     ) -> Evidence<SealedRoster> {
         ownership.check(&seal)?;
-        if self.epoch.checked_add(1) != Some(seal.successor_epoch) {
-            return Err(Unknown::Invalid("membership successor epoch"));
-        }
         for _ in 0..REGISTER_RETRIES {
             let (mut head, etag) = self.read_head()?;
             if let Some(existing) = &head.seal {
@@ -563,10 +560,6 @@
             || head.count > MAX_MEMBERS
             || (head.count == 0) != head.tip.is_none()
             || head.tip.as_ref().is_some_and(|tip| !hex(tip, 64))
-            || head
-                .seal
-                .as_ref()
-                .is_some_and(|seal| self.epoch.checked_add(1) != Some(seal.successor_epoch))
             || blob.etag.is_empty()
         {
             return Err(Unknown::Invalid("membership head"));
```

MM13:
```diff
@@ -361,6 +361,9 @@
                     Err(error) => return Err(unavailable(error)),
                 }
             }
+            if matches!(result, Err(StoreError::Unknown(_))) {
+                return Err(unavailable("lost CAS reply"));
+            }
             match result {
                 Ok(_) => return Ok(own),
                 Err(StoreError::Conflict | StoreError::Unknown(_)) => {
```

MM14:
```diff
@@ -469,6 +469,11 @@
             .seal
             .clone()
             .ok_or(Unknown::Missing("membership not sealed"))?;
+        let mut head = head;
+        if let Ok(blob) = self.store.get(&self.member_name(head.count + 1), MAX_OBJECT_BYTES) {
+            head.count += 1;
+            head.tip = Some(sha_hex(&blob.bytes));
+        }
         let members = self.walk(&head)?;
         Ok(SealedRoster {
             epoch: self.epoch,
```

</details>

### Scope and residuals

No requested interface changes. Only the assigned internals, tests, hidden
re-export, CI target pin and this appended section were changed. No branch
switch, commit or push was performed.

All requested local validation commands were runnable. The full library's ten
pre-existing ignored tests were not forced by that command; the new ignored
Azurite target was run explicitly. Linux/ACA deployment, S7 process/capacity
qualification, live S8 campaign rows and positive old-volume closure are
**NOT RUN / NOT PASSED** by this implementation evidence. The ledger is closed
membership evidence, not proof that any process or volume is closed.

## 10. Evidence

### The scaffold (`036e8e90`)

- The coordinator confirmed M1 to M7 on 2026-12-03.
- Four pinning tests in `image/membership/tests.rs`:
  - the ledger's names;
  - the frozen wire fields, with an unknown field refused;
  - every method's refusal, with no store effect;
  - the 409 code.
- On Windows, the selector `server::writer_authority::image::membership` passes 4/0.
- `cargo fmt --all -- --check`: 0. `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: 0. `python tests/api_reference.py`: OK, 952 items; every item is `pub(in crate::server)`.

Single-edit mutants, each in a fresh copy outside the checkout with its own target directory. Every log shows the copy being compiled. All 6 are killed. MS2's first build ran out of host memory, and it was killed on its rerun.

| ID | Mutation | Killed by |
|---|---|---|
| MS1 | a member accepts unknown fields (`deny_unknown_fields` dropped) | `the_wire_fields_are_frozen_and_refuse_unknown_fields` |
| MS2 | a member's object name is not zero-padded | `the_ledger_names_are_frozen_under_the_epochs_attempt_objects`: `left: ".../members/1.json"` |
| MS3 | `open` accepts epoch 0 | the same |
| MS4 | an unwired start-side refusal has another code | `every_method_refuses_with_no_effect_until_it_is_wired` |
| MS5 | an unwired seal is `Changed`, not Pending | the same |
| MS6 | the sealed refusal has another code | `a_start_in_a_sealed_epoch_has_its_own_conflict_code` |

### The start-side wiring (section 6)

Red: on the merged scaffold branch with the tests but no wiring, with `server ha-fault-barriers` on Windows, all 6 tests fail for the intended reasons:
- `typed_startup_refusals_name_their_code_and_status`: no `code` or `status` for `writer_image_membership_sealed`;
- `a_start_in_a_sealed_epoch_refuses_before_any_effect`: the start succeeded;
- `a_member_that_cannot_be_registered_refuses_before_any_effect`: the start succeeded;
- `a_start_registers_its_member_before_its_reservation`: the member was never written;
- `the_central_claim_request_precedes_the_claim_cas_with_the_local_bytes`: `left: None` at the CAS;
- `a_central_claim_request_that_cannot_be_published_sends_no_claim`: the claim went through.

**Green**, on `6db84b77` (the wiring, over P1 `09cd5e20` merged as `9c8e450a`), tested as the tree `399b06c4` on Linux (WSL Ubuntu 24.04, rustc 1.99.1, as root):
- the six tests pass;
- the whole library passes with `server ha-fault-barriers` (3917 passed, 0 failed, 13 ignored) and with `server` (3913, 0, 13);
- `cargo fmt --all -- --check` and clippy (`--workspace --all-targets --all-features -- -D warnings`) are clean.

**Two test-fixture findings on the way.** Neither changes the wiring.
1. *Reused nonces.* `reserve_restore` registers each attempt's restore in `cloud_backup::inject`'s process-wide registry, once per nonce for the whole test binary, even after the restore ends. The first whole-library run failed three flow tests with `storage_full_conflict: this attempt's restore is already registered`: the new tests had reused the claim-receipt tests' nonce bytes, and one loop reused its own. They now use bytes no other test uses: `0x6a`, `0x6c`, `0x6d` and `0x6e` (one per loop case), `0x6f`, `0x8a` and `0x8b`.
2. *A substring needle.* The memory fake matches a fault's or a hook's name by substring. `an_unconfirmed_claim_receipt_quarantines_the_attempt` faulted `"claim.json"`, which now also matches the central `members/<nonce>.claim.json`, published first. In its "lost" case the central request took the fault, so the start never claimed. The test now names the receipt exactly (`CLAIM`). No other fault or hook needle in `src` matches a membership object: the only `head.json` needles are in the membership's own tests and in the reader closure tests, which run no start.

**Mutants MW1 to MW7.** Each is a single edit in a copy outside the checkout, run on Linux with `server ha-fault-barriers` and the selector `server::writer_authority::disposable` (67 tests at the base). Each mutant and each restore is written anew, and every log shows the copy recompiled. All 7 are killed.

| ID | Mutation | Killed by |
|---|---|---|
| MW1 | the member is never registered | 33 tests, among them `a_start_registers_its_member_before_its_reservation`, `a_start_in_a_sealed_epoch_refuses_before_any_effect` and `a_member_that_cannot_be_registered_refuses_before_any_effect`: every central claim request then fails |
| MW2 | the member is registered after the reservation | the same three: a refused registration leaves its reservation in the capacity ledger |
| MW3 | the central claim request is never published | `the_central_claim_request_precedes_the_claim_cas_with_the_local_bytes` (`left: None` at the CAS) and `a_central_claim_request_that_cannot_be_published_sends_no_claim` |
| MW4 | the central claim request is published after the claim CAS | the same two |
| MW5 | `refusal_status` has no status for the sealed refusal | `typed_startup_refusals_name_their_code_and_status`: the refusal has no `code` or `status` |
| MW6 | a central claim request's refusal is ignored | `a_central_claim_request_that_cannot_be_published_sends_no_claim` |
| MW7 | the member's expected ETag is the authority revision | 31 tests, among them `a_start_registers_its_member_before_its_reservation` (the member differs) and `the_central_claim_request_precedes_the_claim_cas_with_the_local_bytes`: the central request refuses the member's identity (`writer_authority_unavailable: attempt membership "claim request identity"`) |

**Lanes.**
- Linux, on `d5d3d7d5`, which differs from `399b06c4` only in `disposable/tests.rs`, so these carry over: `server_writer_authority_cli` 8/0; `server_cli` 36/0, and 38/0 with barriers; on Azurite 3.38.0, `authority_bootstrap_azurite` 2/0, `ha_disposable_writer_azurite` 80/0 and `ha_disposable_writer_admission` 15/0; `python tests/api_reference.py`: OK, 952 items.
- Windows, on `399b06c4`: S8-03's guard (`s8-scenarios.test.ps1`) passes 584 checks on pwsh and on Windows PowerShell 5.1, unchanged by section 6's new exit after the base check; `python tests/graph_build_boundary.py`: OK, 10 tests, in a detached worktree.

**On HA `faee6bd4`** (batch 46, merged as `f6eae916`; the merge is clean, and its tree was tested as `c2c76ce0`):
- the whole library passes with barriers (3995/0/13) and without (3991/0/13), so no landed test reuses a new nonce;
- `server_writer_authority_cli` 8/0 and `server_cli` with barriers 38/0; on Azurite, `authority_bootstrap_azurite` 2/0, `ha_disposable_writer_admission` 15/0 and `writer_membership_azurite` 1/0; api_reference (952), fmt and clippy are clean; S8-03 passes 596 checks on both shells, and graph_build_boundary passes;
- `ha_disposable_writer_azurite` fails 4 of 84. S7a's R01 (both orders), R03 and N01 list E's attempt prefix whole and expect only receipts, and E's membership now lives under that prefix. The objects listed are the ones section 6 writes, and the receipts are as the rows expect.

The rows' oracles are S7a's. By the coordinator's ruling (2026-12-04), S7a ports the split to every such row (also B03, C01, B11, F01 and F02, which have not landed) in one commit on top of this branch, and the wiring lands only in the same batch. A reference split for the three landed rows is on `mahpate-ha-s2-membership-split-ref`. Its `epoch_objects` splits a listing into the rest, which must still be exactly the receipts the rows expect, and E's membership, compared by name (`membership_names`). With it the target passes 84/84. MW3 then fails R01 and R03 at their membership comparison, with the request missing from E's membership, and N01, which expects none, still passes.
