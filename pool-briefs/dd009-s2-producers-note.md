# S2 design note: lane V producers 1 and 4 (for decision 34, V round 2)

## Producer 1: closed operation volume membership

### Problem

The S6 `Roster` must be `sealed && complete`, contain every member including inaccessible ones, and give each member exactly one root observation (`inventory::validate`). C2c's `history::read(epoch)` cannot meet that:
- it is local to one volume, so a dead replica's EmptyDir cannot be read;
- it is one point-in-time listing, not closed: a concurrent start may register after it.

Closure needs a shared registry that serializes registration against a terminal seal.

### Design: a per-epoch membership ledger in the coordination store

It lives beside S2's `claim.json` and S3's `first-head.json`, under the same per-epoch prefix, so the janitor's managed-history rule already covers it. It uses the records.rs chain pattern (immutable members, a CAS head), which V already reviewed.

```text
{prefix}writer-attempts/v1/e-<E:020>/members/head.json              CAS head (by ETag)
{prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.json           immutable member (Cond::Create; the chain links its SHA-256)
{prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.claim.json     immutable claim request (Cond::Create), before the claim CAS
```

The claim request is the central twin of C2c's `history/<nonce>.claim.json`. It is published immediately before the one claim CAS, after the local one. It is write-ahead, as F2 says: the CAS may have been sent. That is what lane S needs on ACA, where the `work` CLI cannot read the successor's EmptyDir.

- **Member** (schema `vlite.writer-attempt-member/1`, `deny_unknown_fields`, bounded, no secret):
  - `seq` (dense, from 1) and `prior` (the previous member's digest, or null at seq 1);
  - `epoch`, `nonce`, `operation_id` (`start-<nonce>`), `child` (`a-<nonce>`);
  - `context` (S6's `Context`, measurement included);
  - `volume` (C1's lifetime ID), `replica` (a diagnostic only), `process` (C2c's `Process`), `binary_sha256`;
  - `expected` (the authority revision and ETag, and the `BaseRef` the start observed);
  - `registered_unix_ms`.
- **Head**: `{schema, epoch, tip, count, seal}`, where `seal` is `Option<Seal>`.
  - `Seal`: `{operation_id, lifecycle_generation, fence, transfer_digest, successor_epoch, sealed_unix_ms}`.
  - A sealed head is terminal and is never rewritten.

### What makes it closed

The **seal is a closure token on the same CAS head that every registration must advance.**
- Registration and seal are linearized by the head's ETag. Every member either committed before the seal (and is in the sealed chain) or fails after it.
- The sealed head's chain, walked from `tip` back to seq 1, **is** the roster. There is no listing, so no partial scan can pass for complete.
- `roster_revision` is the sealed head's native ETag string (D7: compared by equality, never parsed or hashed). `inventory_revision` is the sealed tip digest.

### Ordering in the start (S2)

The start registers its member **after the nonce and before the reservation**, which is its first effect on the volume. Every reservation, intent and attempt directory then belongs to a member.
- A registration refused on a sealed head is 409 `writer_image_membership_sealed`. Any other refusal is 503 `writer_authority_unavailable`. Either refuses before any effect, so nothing is released.
- A head conflict means another start registered. It is retried a bounded number of times (8). The member object is named by its nonce and written create-only, so a retry writes the same bytes: a create conflict is settled by comparing bytes, and the chain links the member's SHA-256. A lost head response is settled by reading back whether the chain contains the member.
- C2c's local history registration stays where it is, recording the reservation. The classifier joins the local and central records by `(volume, nonce)`. A local registration without a central member is `Invalid("unregistered root")`, which already fails S6's `validate`.
- S8-03: this adds one `?` exit in `prepare_image`, so its pinned exit list is re-derived in the same batch.

### Binding to the operation

- `seal` is called by the suffix's acting owner after T. It requires:
  - the authority to be past `E`, with `successor_epoch == E + 1` and the same `transfer_digest`, so a live epoch is never sealed;
  - the caller's `RecordOwnership` check over live custody (amendment 3).
- A seal already there is accepted only for the same `operation_id`, with a fence no higher than the caller's: a takeover inside one operation keeps the same roster. Any other operation is `Changed`.
- The operation's roster is **its retired epoch E's sealed membership**. Successor-epoch (E+1) members that lose the claim are classified when E+1 is retired. E+1 is never sealed while it is live, because that would refuse the successor's own restarts.

### API to freeze (`src/server/writer_authority/image/membership.rs`, `pub(in crate::server)`)

```rust
pub struct Membership<'a> { /* store: &'a dyn ObjectStore, prefix, epoch */ }
pub struct Member { /* fields above */ }
pub struct Seal { pub operation_id: String, pub lifecycle_generation: u64, pub fence: u64,
                  pub transfer_digest: String, pub successor_epoch: u64, pub sealed_unix_ms: u64 }
pub struct SealedRoster { pub epoch: u64, pub seal: Seal, pub revision: String /* head ETag */,
                          pub inventory: String /* tip digest hex */, pub members: Vec<Member> /* seq order */ }

impl<'a> Membership<'a> {
    pub fn open(store: &'a dyn ObjectStore, prefix: &str, epoch: u64) -> Result<Self, String>;
    /// Start side (S2): before the reservation. Refuses on a sealed head.
    pub fn register(&self, member: MemberDraft) -> Result<Member, String>;
    /// Suffix side (V): terminal and idempotent for the same operation.
    pub fn seal(&self, seal: Seal, ownership: &dyn MembershipOwnership) -> Evidence<SealedRoster>;
    /// Missing("membership not sealed") until sealed. Every member is verified:
    /// hash, dense seq, prior links, epoch, context and a unique nonce/volume-child.
    pub fn sealed(&self) -> Evidence<SealedRoster>;
    /// The exact resolver: survives restarts, because it reads only immutable
    /// objects named by the sealed chain.
    pub fn member(&self, roster: &SealedRoster, nonce: &str) -> Evidence<Member>;
    /// Lane S on ACA: an open lookup with no seal, so the live epoch E+1 is
    /// never sealed. The member must be in the current chain (walked from the tip).
    /// The claim request is read if present. Monotonic: the chain only grows.
    pub fn lookup(&self, nonce: &str) -> Evidence<(Member, Option<ClaimRequest>)>;
    /// Start side (S2): immediately before the claim CAS. Create-only;
    /// the member must already be in the chain.
    pub fn request_claim(&self, request: &ClaimRequest) -> Result<(), String>;
}
```

V round 2 maps the sealed roster to `rounds()`, one `VolumeRoundRef` per `volume`, and to `AttemptInventory::roster()`:
- `sealed = true`, `revision = count`, `operation = seal.operation_id`, and `registered` built from the members;
- for a member whose volume it cannot read, its `observation` stays absent, which gives `Missing("exact root observation")`: the honest, per-member Pending of the ACA-first subset.

### Estimate

About 2.5 agent-days for S2, test-first:
- the module and codecs;
- the start wiring: the member before the reservation, and the central claim request before the CAS;
- the S8-03 re-derivation;
- seal, lookup and resolver tests, including a concurrent register/seal race on the memory fake and Azurite;
- mutants, and the Linux lane.

Lane S then swaps its local `history::read` for `lookup` behind its seam.

**I'd rather implement producer 1 myself.** It sits in `prepare_image`'s order and S8-03's pinned exits, and it is the central twin of C2c's history. The pool can then do V round 2 against this frozen API.

## Producer 4: qualified process/root and measured-volume binding (the S2 part)

### Scope

S2 can supply exact local evidence for a volume it can read. It cannot prove an inaccessible volume is gone: that is S7/G's ACA closure, through ARM replica and revision evidence bound to the member's volume and replica. The `replica` stays a diagnostic only (amendment 1), never decisive by itself.

### API to freeze (`image::witness_v`, built on the history, reader.rs, the journal and `capacity::Work`)

```rust
pub struct VolumeWitness { pub volume: String /* C1 lifetime ID */, pub revision: u64 /* journal last_seq */,
                           pub sample: CapacitySample, pub observations: Vec<RootObservation>,
                           pub members: Vec<LocalMember> }
pub struct LocalMember { pub nonce: String, pub key: ProvisionalKey, pub evidence: AttemptEvidence,
                         pub stage: Stage, pub effects_settled: Evidence<bool>, pub late_upload: bool }
/// Reads one root: C1's volume ID, the journal's OpenState and last_seq,
/// `capacity::Work`'s sample, every epoch's history (`history::read`), and
/// each attempt's witnesses (reader.rs: no-link walk, D7 native revision).
pub fn witness(root: &Root, sealed: &SealedRoster) -> Evidence<VolumeWitness>;
/// OwnerWitness from C2c's `Process`:
/// - `Closed` when the boot ID differs: no process survives a reboot;
/// - `Closed` when it is the same boot and the same PID namespace, and the pid's start ticks differ or the pid is absent;
/// - `Active` when it is this process;
/// - otherwise `Unknown` (Pending).
/// Never derived from time, the replica name or ARM alone.
pub fn owner(member: &Member, here: &history::Process) -> Evidence<OwnerWitness>;
```

- `capacity_revision` is the journal's `last_seq`. `process_revision` is the member's seq. Both are durable counters, never hashes.
- A volume's witness is complete only if every sealed member naming this volume is matched one to one by a local registration, and nothing local is unregistered.

### Estimate

About 1.5 agent-days for the S2 part. The inaccessible-volume closure (S7/G) is separate, and without it those members stay honestly Pending.
