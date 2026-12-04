# Decisions 39 and 40 (coordinator, Dec 3 ~22:10 PST)

## Decision 39: V2-1, SuffixCustody gains MembershipOwnership (CONFIRMED by S5, amendment 3 note 1)

Frozen by S5 in `trusted_invocation.rs` and in dd009-e7-scope.md "Amendment 3, note 1":

```rust
trait SuffixCustody: RecordOwnership + MembershipOwnership + Send + Sync {
    fn expected_lifecycle(&self, identity: &contract::SuffixIdentity, round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure) -> Evidence<image_quarantine::Lifecycle>; // unchanged
}
// S2's, unchanged: trait MembershipOwnership { fn check(&self, seal: &Seal) -> Evidence<()>; }
```

**The custody's `MembershipOwnership::check(seal)` (item 8)**
- It accepts exactly a seal whose `operation_id`, `lifecycle_generation` (L), `fence` and `transfer_digest` (T) are the held grant's, and whose `successor_epoch` is T's landed epoch (E+1).
- It checks live: `suffix_holds`, the slot at L is still the transfer's, and the reservation is retained. Reads are fresh, and any error is Pending.
- `sealed_unix_ms` is not compared.

**V round 3**
- Pass `&*custody` as `Membership::seal`'s ownership.
- Build the seal from the identity, taking E+1 from the observed startup's epoch, and compare.
- Drop the pre-round `check`.
- `assess` keeps its per-round `expected_lifecycle`.
- Calling `check` directly on `dyn SuffixCustody` requires naming the trait.

**Binding 1 (producer 1)**
- `Membership::seal` refuses unless `seal.successor_epoch == epoch()+1`.
- It calls `ownership.check` with the *requested* seal around its effect, and compares a stored seal for idempotence only after that.
- Coordinator reading of P1 09cd5e20 `membership.rs` `seal()`: CONFORMS. It checks ownership with the requested seal first and again before the CAS. The epoch check is `Invalid`. The idempotence comparison accepts a stored fence and L ≤ the requested ones, and never compares `sealed_unix_ms`.

**Binding 2 (item 8):** V's membership is opened only over the invocation's `authority()` pair, at epoch `successor_epoch - 1`.

The "modulo round" alternative is rejected.

## Decision 40: K4 (S5's K3 review findings), approved for the pool after K3's mutant campaign

**K3-F1 (liveness).**
- **Today:** ABSENT re-reads the current head on every `plan()`, so once the successor writes after `begin`, every `check_sources` refuses, and a write between K1 and `begin` gives `Invalid("missing anchor closure")`. ABSENT can never reach Drained while the successor serves.
- **Ruling (S5's proposal):** for ABSENT, freeze `replacement` at the checkpoint (the anchor). Replace "current head ∈ replacement" with "current head descends from the anchor": the same epoch, a sequence ≥ the anchor's, and the anchor's chain at its sequence. With no readers, the successor's own writes create no reader obligation.

**K3-F2 (cost; part of RK1).** Add a per-run verification cache keyed by (name, ETag) for archive objects, so a begin+finish does not re-download each closure 37 times. Residual RK1 (a properties/HEAD read for archives over 256 MiB) stays open.

**K3-F3.** `closure()` maps a digest or ETag *corruption* from `ha_head_objects` to `Invalid` (operator-visible), not `Unavailable`.

**Status:** this does not block the ACA-first minimum (Pending suffix per 33(b)), but it is required before suffix completion or the second-transfer rows. It is dispatched to the pool once K3's mutant results are in, so that any K3 survivors fold into K4.

> **SUPERSEDED IN PART by decision 40, amendment 1 (`dd009-decision-40a.md`, Dec 3 ~22:30 PST):**
> - The K3-F1 descent rule above is withdrawn. The ABSENT plan becomes WP-B1's approved-empty inventory, because WP-B1's verifier refuses any ABSENT plan that names a closure.
> - K3-F2 and K3-F3 are deferred to a later Handoff round.
> - K4 is now on the critical path to route publication, and is dispatched without waiting for K3's mutant results.

## Offload (S5 agreed)

Pool report tasks will do the first-pass reviews of B3 and N5, using S5's B checklist. S5 does the final owner check from those reports. K3's verdict stays with S5.
