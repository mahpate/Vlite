# DD-009 E7 lane V, round 2: producer 1's membership roster, S2's owner review, and amendment 3's custody

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it, including its rule on external scratch. Then read `pool-briefs/dd009-e7-v-r1-review.md`, S2's owner review of round 1 (V-1 to V-4), which is binding.

Your base contains:
- lane V round 1: `src/server/image_quarantine/production.rs`, `production_tests.rs`, `records.rs` and `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-v.md`;
- item-0 amendment 3, `tenant_provisioning/trusted_invocation.rs`, with V's view `SuffixCustody`;
- S2's frozen membership scaffold, `writer_authority/image/membership.rs`, documented in `dd009-s2-membership.md`. Its bodies refuse, `sealed()` returns `Missing` until the pool's internals land, and its API is frozen.

These are binding, and each later item wins:
1. `dd009-e7-scope.md` section 4, "Item 0 amendment 3", its V bullet;
2. `dd009-s2-membership.md` sections 2-5 and 7;
3. design report section 6.1: V's ACA-first minimum is "complete known volume membership and honest Pending projection", and positive S6 classification of inaccessible rounds may stay unsupported;
4. this prompt.

## Implement, in V's files only

1. **The producer 1 mapping.**
   - Replace `rounds()`'s unconditional `Missing("authoritative closed operation volume membership")` (production.rs:49-56).
   - The operation's roster is **its retired epoch E's sealed membership**.
     - Seal E with `Membership::seal(seal, &ownership)`. The `Seal` is the retiring operation's `Lifecycle` facts, with `successor_epoch = E+1`.
     - `ownership` is a `MembershipOwnership` that you implement over amendment 3's `SuffixCustody`. Its `check(&Seal)` accepts exactly the facts of the lifecycle that custody expects, while custody holds, reading fresh each time.
     - Then read `sealed()`.
   - Map the `SealedRoster` to `rounds()`, one `VolumeRoundRef` per `volume`, and to `AttemptInventory::roster()`:
     - `sealed = true`;
     - `revision` and `operation` from the seal and the chain, per `dd009-s2-membership.md` and S6's `inventory::validate`;
     - `registered` built from the members.
   - A member whose volume V cannot read has **no** observation, which gives `Missing("exact root observation")`. That is the honest per-member Pending. Never mint a closure.
   - Until producer 1's internals land, `sealed()` is `Missing`. `rounds()` must then be a Pending that names the producer (item 5).
   - Test the mapping with constructed `SealedRoster` values: one volume, several volumes, a member with no observation, and duplicates refused by S6's `validate`.
2. **Amendment 3's custody.** `ObjectRecordStore::fenced` takes `SuffixCustody` as its `ownership`.
   - `expected_lifecycle` is the round's exact lifecycle.
   - Every effect runs `check` while custody holds, and any error is Pending.
3. **V-1: killing tests** for S2's five surviving resource-fence mutants:
   - VM3: `take_over` accepts an *equal* fence from another owner;
   - VM5: `read_exact` drops its final installed-owner check. Test this with a takeover during `read_exact`;
   - VM7: `state()` stops checking the installed owner against the newest commit;
   - VM8: a head owner with empty or zero fields is accepted;
   - VM10: `take_over` skips its pre-write check against the newest commit. Test: with the newest commit at fence 5, `take_over` at fence 3 gives `Changed` and leaves the head's bytes unchanged.
4. **V-2:** the real-backend D2 test (production_tests.rs:421) becomes **self-provisioning**.
   - It creates and deletes its own disposable container from `VLITE_AZURITE_BLOB_ENDPOINT`, and stays `#[ignore]`.
   - Record its exact test path in the lane doc. S7a adds it to a reusable lib-Azurite step in the ha-azurite job.
   - Do not edit CI files.
5. **V-3:** the operator-visible Pending, meaning the outcome's subject and not only `log::debug!`, names the missing producer and the reason. Examples: "V: E's membership is not sealed (producer 1)" and "V: no exact root observation for member <nonce> on <volume>".
6. **V-4:** the Committed path reads through `read_exact` and never through the unfenced `read_back`. Add a test that would catch a `read_back` use.

## Must not

- Edit `membership.rs`, `trusted_invocation.rs` or any S2, S6 or other-lane file.
- Construct custody or a membership in production: that is item 8.
- Read a volume through anything but S2's frozen accessors.
- Derive closure from ARM, logs, replica absence, time, `desired == 0` or a higher epoch.
- Add a dependency.

## Tests and mutants

- Red first for items 1-6.
- **Mutants**, each killed behaviourally in isolated external copies:
  - VM3, VM5, VM7, VM8 and VM10, now killed;
  - VM1, VM2, VM4, VM6 and VM9, re-run;
  - VP1: the mapping includes a member that is not in the sealed chain;
  - VP2: a member with no observation is classified closed instead of `Missing`;
  - VP3: `MembershipOwnership::check` accepts seal facts that differ from custody's;
  - VP4: `rounds()` returns an empty list when `sealed()` is `Missing`;
  - VP5: the Committed path uses `read_back`.
- Record S2's VM table (VM1-VM10) with the final results.

## Doc

Append "Round 2: membership roster, custody and owner review" to `dd009-e7-v.md`. Cover:
- the mapping, and the ACA-first statement: every member on an inaccessible volume is honestly Pending;
- the custody adapter;
- V-1 to V-4;
- red and green evidence and the mutant table;
- the D2 test path for S7a's CI list;
- the residuals:
  - positive classification of inaccessible rounds is unsupported, by design;
  - producer 4 is deferred;
  - the integration with the real `sealed()` follows producer 1's internals and item 8.

## Scope (literal; everything else is forbidden)

- `src/server/image_quarantine/production.rs`
- `src/server/image_quarantine/production_tests.rs`
- `src/server/image_quarantine/records.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-v.md`: append only.
