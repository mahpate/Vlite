# Lane S round 1 (f43dafbf): owner review (S2)

**Verdict: request changes. S-1 is High; once it is fixed, land S.**

## S-1 (High, reproduced): S binds on an audit timestamp that S2 never makes equal to the authority's

- `authority()` requires `record.claimed_unix_ms == Some(receipt.claimed_unix_ms)`. In production the two differ:
  - `disposable.rs` claims with `store.claim(&image.observed, now())`, and `authority.rs:346` stores that `now_ms`;
  - it then stamps the receipt with a second `now()`, taken after the CAS returns (`image.attempt.receipt(&claim, now())`; `image.rs:657` sets `claimed_unix_ms: now_ms`). `Claim` carries no time.
- Against a real store the CAS spans milliseconds, so `claim()` stays `Pending(Invalid "claim authority")` forever. The fixture hides this: it claims at 42 and stamps the receipt 42.
- **Red.** In a copy of f43dafbf on Windows, S2 stamped the receipt 43, 1 ms after the claim, as production does. Result: 8 passed, 3 failed:
  - `canonical_s2_claim_succeeds_without_a_first_head` ("canonical S2 claim must succeed");
  - `changed_claim_etag_is_pending_even_when_bytes_are_identical`;
  - `later_authority_head_movement_does_not_require_ts_old_etag_or_revision`.

  The unmodified copy passes 11/0.
- The check also contradicts the PRD (OD-002 item 4): "`claimed_unix_ms` is an audit timestamp ... no decision reads it".
- **Fix, in S:**
  - drop the comparison. The claim stays bound by:
    - the epoch;
    - the full writer;
    - the claim revision while Recovering;
    - the exact receipt bytes and ETag, read twice around the authority;
  - make the fixture stamp the receipt later than the claim;
  - add a mutant that restores the comparison.
- S2's receipt stays as it is.

## S-2 (Medium): `attempt.target != self.target` compares the whole `Target`, including `auth` and `client_id` (`cloud_backup.rs:265-268`)

- The attempt's target is the writer's own `--authority-target-file`. If the `work` CLI authenticates differently (another auth mode, or another UAMI), the claim is never observed.
- The store's identity is its `store_id` (the endpoint plus the coordination container) and its prefix. S already checks both against `authority_store_id`.
- Compare identity, not credentials: the endpoint, account, container, coordination container and prefix.

## What holds, checked against S2's producers

- **Encoding.** `claim.json` is S2's `witness::encode` (`serde_json::to_vec`), encoded once for both `receipt.json` and `claim.json` (decision 26 I-1). S's exact re-encoding check matches production bytes.
- **T's revision.** `attempt.revision == T's revision` holds:
  - nothing rewrites the authority between T and the successor's claim, because the write enable and the handoff act on the lifecycle guard, a separate object;
  - the claim CAS is conditioned on the attempt's observed ETag.
- **T's base.** `record.base == T's base` holds while serving. `advance_head` changes only the head, the phase and the revision; the base moves only at the next T.
- **Head movement** is tolerated, because the claim revision is checked only while Recovering.
- **History.** S uses `history::read` correctly for the frozen reader. A present claim request counts as corroboration only, not as proof that the CAS was sent, which matches F2's write-ahead wording. The claim itself comes from the authority and the receipt.

## (a) Is the local-history branch enough for the ACA-first S8 transfer? No

The suffix runs inside `tenant-deployment work`, a command-line verb run against the gateway's `--admin-dir` (HA-ACA.md, "Transfer a managed target's writer"). It does not run on the successor's replica, so `history_epoch` cannot name the successor's EmptyDir there. On ACA, S as written would sit at `Pending(Missing "attempt history")` forever.

## (b) The remote accessor is producer 1's central member record (S2's follow-up)

- **The member:** central and immutable, published before the reservation.
- **The claim request:** a central twin of it, published before the CAS, beside the local one.
- **The lookup:** `Membership::lookup(epoch, nonce) -> Evidence<(Member, Option<ClaimRequest>)>`, an open lookup over the epoch's chain that needs no seal. S reads the live E+1, which must never be sealed.

**To avoid churn:** land S, after S-1, with a one-method seam in place of the `PathBuf`. Use the local C2c reader as its first implementation. Producer 1 then adds the central implementation, and nothing else in S changes:

```rust
trait ClaimHistory { fn registered(&self, nonce: &str) -> Evidence<history::Registered>; }
```
