# Lane K round 1: owner review (I)

Reviewed `mahpate-ha-e7-k` = `3b85f59cdcbc47f83a4fd51be28903b07a7e5dbc` (base 7faa55f1). Files:
- `reader_apply/closure/production.rs`;
- `production_tests.rs`;
- `failover_suffix/closure_adapter.rs`;
- `dd009-e7-k.md`.

The checks are against the following:
- E7 design packet 4.5 and port table 3.2;
- `dd009-e7-scope.md` §1 and §3, including the B→K seam freeze (87184393);
- the §6.1 ACA-first minimum.

## Verdict

**APPROVED as a fenced ledger and replay wrapper. It does not satisfy §6.1's "K real Prepared ... and sound ABSENT finish".** That requires production K3 sources that the frozen construction cannot reach. The gap is I's (item 0 froze `Backend::verified(sets, verified, binding)` with no route or roster inputs). Lane K correctly refused to invent them ("Requested interface changes").

What holds:
- **Resource fence (D2).** `head.json`'s ETag is captured before the final owner check (`update`) and never refreshed (`commit`). Takeover rewrites that same head and reads it back. The paused-at-`ObjectStore::put` test (`takeover_rejects_paused_append_hold_and_release_at_store_cas`) is real store-CAS evidence for append, hold and release. It is not a fake re-running an owner check.
- **Holds.** Holds are create-only, and their IDs are fixed by K3's `hold_id`. A replacement hold is never released, and a released hold cannot be resurrected. A release requires:
  - the exact owner, binding and content;
  - a Drained receipt whose plan equals the live plan;
  - an indexed release intent.
- **Checkpoints.** An unindexed checkpoint is never history (`read_journal`, `append` and `read` all require `journals`).
- **Refusals and reads.** K1 is re-verified on every port call. Unsupported producers refuse with `Unavailable`. Raw pins are read completely and never deleted.
- **Adapter.** The adapter binds the canonical claim and first-head references to K1's authentic binding. It installs and reads back the owner before replay, and maps every `ClosureError` to a valid Pending category (`contract.rs:80-84`).
- **Mutants.** K1-K10 are killed behaviorally, and the K9 survivor was fixed with a focused assertion. My replay of a sample is optional.

## ABSENT-branch findings (fold into round 2's review)

**AB1 (blocking for §6.1, I-owned interface gap).** Round 2 (`with_no_readers`) wires only the authorization. Production still stops before publication:
- `ClosureAdapter::binding` calls `Backend::plan()`, which returns `Unavailable(SOURCES)`, so it gives Pending before `resume` and `begin`.
- The driver publishes only after `binding` and `begin` (`driver.rs:573-579`, then `601-605`).
- So the route is never published, and decision 33(b)'s first-transfer rows stay BLOCKED.

ABSENT `begin` needs these producers (`closure.rs:394-468`, `911-1067`):
- `plan()`:
  - `current` holds the authority's base (and head) closures, and `replacement` holds the head, which equals K1's anchor;
  - `desired` is 0, and the old, successor, in-flight, restore and writer-root lists are all empty;
  - `configuration_sha256` is WP-B1's approval digest, and `revision` is stable;
  - `route` is {A, the target route digest, `readers: []`, the binding generation}.
- `closure(head)`, for every current and replacement closure.
- `hold()` and `held()`.
- `route()` (live readback) and `drain()`, for the finish.

K cannot build these from `(sets, verified, binding)`:
- **(a) planned A.** `resume` and `check_sources` require `plan()` to equal the checkpointed plan exactly (`replay.rs:22`, `closure.rs:1045-1067`). `supersede` requires a strictly higher A with the same inventory (`closure.rs:501-511`). R5 forbids "current+1" as the planned A at R. The design says `plan` must "preserve planned A" but names no source for it.
- **(b) the plan's route digest.** It must equal `route_digest(RoutePort::target(..))` (`driver.rs:448-455`), and `target` needs `landed` and `startup`, which K's backend does not have.
- **(c) B's ABSENT roster.** The policy digest and a revision that is stable across runs.
- **(d) the live E4 route and slot readback** for `route()`.

**Proposal: item-0 amendment 3 (I).** Freeze an I-implemented input trait that K's backend consumes, as the seam does for authorization:
- `Backend::with_absent(self, Arc<dyn AbsentPlanInputs>)`;
- the methods: `roster()` (B), `target_route()` (R's frozen target), `control_generation()` (R) and `live_route()` (R);
- K's rules:
  - A comes from K's own latest checkpoint whenever one exists;
  - otherwise A is `control_generation()+1`;
  - only inside the adapter's `supersede` is A `control_generation()+1`, which must exceed the checkpointed A;
  - `sha256` is `route_digest(target_route())`.

I can push it, scaffolded to refuse, about 2 h after a go. Round 2 (`with_no_readers`) is independent and need not wait. The positive ABSENT plan becomes K round 3, unless round 2 has not started.

**AB2 (ruling needed: ABSENT holds are ledger-only).** Lane K refuses production holds because no archive-protection consumer reads the ledger (design 4.5: "Archive protection consumers must account for the ledger's retained ... references"). §6.1 needs K3 Prepared, and ABSENT `begin` holds the base and the head.
- **Proposed ruling:** for an ABSENT binding only, a ledger-only hold is sound, and the GC integration is required only for enrolled readers (Handoff).
- **Basis:** B's per-call proof establishes that no consumer relies on the held sets: an empty selection, work and restore roster; no raw pins (K3 `kind()` requires `pins.is_empty()`); and C4's no-reader credential. While the base and head are current, the authority's own record references them.
- **Contrary evidence:** raw `reader-pins/` holds are not an alternative for ABSENT, because K3's `kind()` would then see K's own pins and refuse "no-reader inventory is not empty".
- **Enforcement:** K must keep `hold()` Unavailable for `ReaderEnrollment`.

**AB3 (C4 single use against repeated K3 authentication).**
- K3 calls `verify_no_readers_authorization` at least three times per run: `authenticate` in `begin`, in each `check_sources` and in `drain`. `resume` and `finish` add more (`closure.rs:411`, `506`, `1047`; K's `drain`).
- Decision 35 makes B's C4 verification single-use and journaled. Single use must therefore be keyed per grant (`SuffixLiveStage` = {operation, attempt, fence, reservation}). Re-verifying under the same grant then adopts that use, and a second grant needs its own packet.
- Otherwise K3's second `authenticate` refuses. This needs one B test and one K-with-real-authorizer test in round 2.

**AB4 (archive closure accessor).** Production `closure(head)` refuses.
- The test seam's `archive_reference` (`production_tests.rs:76-121`) walks `open_archive_ha_at(head)`: the manifest objects, each checkpoint's segment and bundle, and the index.
- For ABSENT, the bookkeeping holds protect no consumer (AB2), so K may promote it to production for `NoReadersAuthorization` only.
- The Handoff domain still needs the archive owner's statement that this is the complete object set of a head.

## K fix list (not ABSENT)

**KF1 (Low, liveness, fail-closed).**
- `pin_names` refuses an empty page that carries a continuation marker (`production.rs:324-347`, the check at 343). Azure List Blobs may return one, and the crate's own `AzureStore::list` (`azure.rs:794-842`) and B3's scan (`no_readers.rs:166-197`) accept it.
- Fix: accept it, bounded by a page budget and the existing repeated-marker check.
- Test: a two-page listing whose first page is empty with a marker.

**KF2 (Low, defense in depth).**
- `ClosureAdapter::current()` acts under the adapter's last-installed owner, not the `ParentHeld`'s own owner. K3 and the ledger still refuse a cross-owner effect (entry and release owner checks).
- Fix: make `current()` take the held's owner, via a narrow K3 accessor `ParentHeld::owner()` allowed under §2's "narrow exports".
- Alternatively, document the adapter as per-grant, built per run. I will build it per run in item 8 either way.

**KF3 (Low, capacity).**
- Every `Hold` embeds the full `Plan`, and every `Entry` the full `Binding`. A large inventory reaches `MAX_BYTES` and stalls fail-closed.
- Record this as a residual, or store plan digests with the full plan once.

**KF4 (process, accepted).**
- A behavioral red was recorded only for the construction test, so rule 4 is short.
- K1-K10, each killed behaviorally, demonstrate that the replay and interleaving tests are behavioral. No rework is needed; the doc already says so.

## Doc and freeze follow-ups (mine, not K's)

- §3 says `struct Backend`, but K's is `Backend<'a>`, borrowing the K1 proof. Only K's adapter constructs it. I will ratify `Backend<'a>` and `ClosureAdapter::verified(sets, VerifiedEnrollment, &Binding)` in §3.
- `#![allow(dead_code)]` on both files stays until item 8 wires them.
- The full-suite flake `recovery_bundle::tests::a_failure_after_the_account_store_is_persisted_leaves_the_directory_empty` (Windows os error 5) is untouched code; route it to the CI child if it recurs.
