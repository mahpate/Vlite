# DD-009 E7 lane V round 3: adopt decision 39 (the seal's custody is MembershipOwnership), V2-2, a round-faithful test custody

## Read first

- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-v.md` § "Round 2": your predecessor's report.
- `pool-briefs/dd009-e7-v2-owner-review.md`: S2's owner review. You fix V2-1 (through decision 39) and V2-2, and keep notes (a)-(e) true.
- `pool-briefs/dd009-e7-v2-1-repro-test.rs`: S2's repro. Its `Faithful` custody is the model for section 3.
- `pool-briefs/dd009-decisions-39-40.md`, decision 39 and bindings 1 and 2.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md`, Amendment 3, notes 1 and 2: S5's frozen text.

## Your base

S5's merged line 239693a7, plus P1 with P1-1 on batch 43 (106059e3), plus V round 2 f85b9fd9.

- **S5's line** freezes `trait SuffixCustody: RecordOwnership + MembershipOwnership + Send + Sync` in `tenant_provisioning/trusted_invocation.rs`.
- **P1** is producer 1's REAL `Membership` (`writer_authority/image/membership.rs`): `open`, `epoch`, `register`, `request_claim`, `seal`, `sealed`, `member` and `lookup`, with `Seal` and `trait MembershipOwnership { fn check(&self, seal: &Seal) -> Evidence<()>; }`.

## Known red at this base (coordinator-observed): V does not compile

- V2's `custody.check(..)` calls on `dyn SuffixCustody` are now ambiguous (`RecordOwnership::check` vs `MembershipOwnership::check`). They are at `image_quarantine/production.rs` ~132, ~233, ~269 and ~316.
- The test doubles `CurrentOwner` and `LiveCustody` (`production_tests.rs` ~12-50) do not implement `MembershipOwnership`.
- **Fix this by adopting decision 39** (below). Never change S5's frozen traits or P1's `membership.rs`.

## 1. Adopt decision 39 (`image_quarantine/production.rs`)

**The constructor (coordinator ruling).** `ClassificationAdapter::new` takes the observed successor startup, `successor: contract::StartupBinding`, instead of a pre-round `lifecycle: Lifecycle`.
- Item 8 can supply that before any round exists. It cannot supply a lifecycle, because `expected_lifecycle` needs a round.
- Record the new signature under "Requested interface changes" in the doc, for S5 / item 8.

**`sealed()`**
- Remove `SealOwnership` and the pre-round `check(inputs.lifecycle)`.
- Build the requested `Seal` from the identity:

  | `Seal` field | Source |
  |---|---|
  | `operation_id` | `identity.operation_id` |
  | `lifecycle_generation` | `identity.lifecycle_generation` |
  | `fence` | `identity.fence` |
  | `transfer_digest` | `identity.transfer_receipt` |
  | `successor_epoch` | `successor.epoch` |
  | `sealed_unix_ms` | the adapter's |

- Require `membership.epoch() + 1 == successor.epoch`.
- Pass `&*inputs.custody` as `Membership::seal`'s ownership; it upcasts to `&dyn MembershipOwnership`.
- Check the stored seal in the `SealedRoster` that `seal()` returns exactly as round 2's post-seal readback does:
  - the same `operation_id`, `transfer_digest` and `successor_epoch`;
  - a stored `fence` ≤ the requested one, and a stored `lifecycle_generation` ≤ the requested one, i.e. same-operation idempotence, as P1 allows. A resumed invocation at a higher fence after a takeover must pass;
  - never compare `sealed_unix_ms`.
- Never call `ownership.check` with a stored seal (note (a)). P1 already implements binding 1, so do not duplicate it or bypass it.

**`assess`**
- Keep the per-round `expected_lifecycle` and the per-round live check.
- Name the trait explicitly: `RecordOwnership::check(&*inputs.custody, &lifecycle)`.

**Binding 2.** It belongs to item 8's `MembershipSource`: open only over the invocation's `authority()` pair at `successor.epoch - 1`. V keeps the epoch equality above. State binding 2 in the doc.

## 2. V2-2 (`image_quarantine/records.rs`)

- Replace the `#[cfg(not(test))]` production check and its `#[cfg(test)] if !self.legacy_fixture` twin with `check_installed`'s pattern:
  - a `#[cfg(test)] if self.legacy_fixture { skip }` early exit;
  - then ONE shared `self.ownership.check(lifecycle)?`, named via its trait.
- Mutant V3-6, below, must be killed by `custody_loss_after_payload_prevents_the_next_effect`.

## 3. A round-faithful test custody, over P1's REAL `Membership`

**The `Faithful` custody** (`production_tests.rs`), modelled on S2's repro:
- `RecordOwnership::check` accepts exactly a lifecycle that its `expected_lifecycle` returned in this test, field for field, including `round`.
- `MembershipOwnership::check(seal)` accepts exactly the held grant's operation, L, fence and T, with `successor_epoch` == E+1, and ignores `sealed_unix_ms`.
- Both refuse once a `lost` flag is set.

Keep the round-blind doubles only where a test needs them, and give them a `MembershipOwnership` that refuses.

**Tests**, over P1's real `Membership` on the memory store. Populate members with P1's `register`, plus `request_claim` where a test needs a claim. **Red first**, on the base with only the compile fix applied, i.e. V2's semantics.
- **S2's repro inverted.** With `Faithful`, `rounds()` returns one round per registered volume in seq order, with the native head ETag (`roster_revision`) and the tip (`inventory_revision`). The repro's `Changed` before the seal is gone.
- **Re-seal is idempotent.** A second invocation with a different `sealed_unix_ms` re-seals successfully. So does one at a higher fence and the same operation (a takeover). A stored seal from a different operation or T is refused.
- `assess` over those rounds gives honest Pending naming producer 4 per member, as in round 2, and never Committed.
- **Custody lost before the seal:** no seal is written and the result is Pending.
- **Custody lost after the seal but before `assess`:** Pending.
- **A mismatched identity** (operation, L, fence or T): refused by the custody, so Pending, and no seal.
- **A successor startup whose epoch is not `membership.epoch() + 1`:** refused before any effect.
- **D2** (`azurite_old_owner_append_rejected_at_actual_store_request`) stays unchanged and passing. Run it if you can start Azurite (`VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:<port>/devstoreaccount1`); otherwise record it as NOT RUN.

## 4. Mutants: execute all of them

External scratch is explicitly authorized: use ONE external copy and ONE external `CARGO_TARGET_DIR`, both outside the checkout. Restore and SHA-check after each mutant.

**Selector:**

```
cargo test --locked --features server --lib -- image_quarantine writer_authority::image::membership
```

If a mutant survives, also run it under `--features "server ha-fault-barriers"`.

| ID | Fault |
|---|---|
| V3-1 | the pre-round `RecordOwnership::check(inputs.lifecycle)`-style check is re-added before the seal |
| V3-2 | `successor_epoch` is built as `membership.epoch()` or `+2` |
| V3-3 | the stored-seal check accepts a HIGHER stored `fence` (then a higher L, then a different T: three sub-mutants) |
| V3-4 | the `membership.epoch() + 1 == successor.epoch` check is dropped |
| V3-5 | `assess` drops its per-round `expected_lifecycle` comparison |
| V3-6 | records.rs's shared ownership line is deleted |
| V3-7 | `Faithful`'s seal ownership is bypassed: V passes an always-Ok `MembershipOwnership` |
| re-run | round 2's mutant table (dd009-e7-v.md Round 2) wherever the target code still exists |

Record for each: the exact edit, whether it compiled, the counts, and the killing test with its first assertion. Survivors need a reason or a new killing test.

## Scope (literal: no other file may change, not even untracked copies inside the checkout)

- `src/server/image_quarantine/production.rs`
- `src/server/image_quarantine/production_tests.rs`
- `src/server/image_quarantine/records.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-v.md`: append "Round 3".

Do not touch:
- `trusted_invocation.rs`, `membership.rs` or `failover_suffix/*`;
- any CI file: the ha-azurite lib row for D2 is a separate commit.

## Checks

- `cargo fmt --all -- --check`;
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`;
- the selector under both `server` and `server ha-fault-barriers`;
- the full `--features server --lib`;
- `python tests/api_reference.py`.

Anything not run is NOT RUN. Gates stay NOT PASSED.
