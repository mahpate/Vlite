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

1. After the nonce and its paths, and before the reservation: `Membership::open(authority store, prefix, E)?.register(draft)?`.
   - This adds one `?` exit to `prepare_image`, so S8-03's pinned exit list is re-derived in the same batch.
   - `refusal_status` maps `writer_image_membership_sealed` to 409, and gets its cross-check entry, its HA-ACA runbook row and its interface section 10 row.
2. Before the claim CAS, and after the local `history/<nonce>.claim.json`: `request_claim(&request)`. A refusal is handled as the local twin's refusal at that step is (quarantine at `restored`).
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
