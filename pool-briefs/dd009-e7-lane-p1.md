# DD-009 producer 1: membership ledger internals, against S2's frozen scaffold

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it, including its rule on external scratch.

Your base contains S2's scaffold:
- `src/server/writer_authority/image/membership.rs`: every frozen item, with refusing bodies;
- `membership/tests.rs`;
- the frozen design, `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s2-membership.md`. Its §2-§5 are **binding**. §7 defines your share, and §8's M1-M7 are confirmed by the coordinator.

The rationale is in `pool-briefs/dd009-s2-producers-note.md`; where it differs from the frozen doc (for example M1's seq-named members), the doc wins.

## Implement the bodies, exactly per §5

- **Codecs.**
  - Decoding is strict (`deny_unknown_fields`), with size bounds (`MAX_OBJECT_BYTES`) and schema checks.
  - A digest is the SHA-256, in lowercase hex, of an object's exact stored bytes.
  - Writers encode with `serde_json::to_vec`.
- **`register`:** §5 steps 1-4.
  - M1: a different object at seq `count+1` is verified and linked first, then the call retries.
  - A lost reply is settled by reading back the bytes, and a lost head reply by re-reading the head.
  - `REGISTER_RETRIES` is 8, after which the call refuses with 503.
  - A sealed head refuses with 409 `sealed_refusal(E)`, and a full chain with 503.
  - Every refusal comes before any store effect.
- **`request_claim`:** §5. Identical bytes are a lost reply and succeed. Different bytes are 409 `writer_image_attempt_exists`. Anything unsettled is 503.
- **`seal`:** §5.
  - `ownership.check(&seal)` comes first, and its refusal passes through unchanged.
  - `successor_epoch` must be `E + 1`.
  - The seal is a CAS on the head's ETag, create-only when the head is absent.
  - Retries are bounded, after which the result is `Changed`.
  - An existing seal is accepted only for the same `operation_id`, `transfer_digest` and `successor_epoch`, with no higher `fence` or `lifecycle_generation` than the caller's. Then `sealed()`.
- **`sealed`:** the full walk and every verification in §5. It is `Missing` until sealed. A store failure is `Unreadable`; an absent linked member or a failed check is `Invalid`. **Nothing is ever listed.**
- **`member` and `lookup`:** §5.

Change no frozen item: no signature, type shape, code or constant in §4. Add no store listing anywhere.

## Tests (red-first against the scaffold's refusals)

Unit tests use the memory fake, `cloud_backup::fake::Memory`, with its `hook`, `hook_nth` and `fault`. Cover:
- **`register`:**
  - the happy path;
  - two starts racing for one seq: the create conflict links the winner, the loser retries, and both are linked with dense seqs;
  - a crashed creator's unlinked member is linked by the next start;
  - a lost create reply and a lost CAS reply, each settled by readback;
  - 8 head conflicts give 503;
  - a sealed head gives 409, with no object written.
- **The register/seal race:** under hook-driven interleavings, every start's member is in the sealed chain or the start got 409. Nothing in between.
- **`seal`:**
  - idempotent within one operation: a takeover with a lower fence keeps the same roster;
  - another operation's seal is `Changed`;
  - a `successor_epoch` other than `E+1` is refused;
  - an `ownership.check` refusal passes through.
- **`sealed` verification failures:**
  - a bad `prior`;
  - a wrong `seq`;
  - a duplicate nonce;
  - a duplicate `(volume, child)`;
  - a wrong epoch;
  - an oversized object;
  - an unknown field;
  - a missing linked member, which is `Invalid`;
  - a store fault, which is `Unreadable`.
- **`member`:** restart-safe, and a digest mismatch is `Invalid`.
- **`lookup`:**
  - it works before any seal;
  - an unlinked nonce is `Missing`;
  - a claim request that is absent gives `None`, and a mismatched one is `Invalid`.
- **`request_claim`:** identical bytes are `Ok`, different bytes are 409, and an unlinked member is refused.

**The Azurite race (M7):**
- a hidden driver, `image/membership/harness.rs`;
- one `#[doc(hidden)] pub use` line in `src/server.rs`, as for `read_attempts`;
- the integration target `tests/writer_membership_azurite.rs`:
  - it creates its own disposable container and deletes it afterwards;
  - its tests are `#[ignore]`, gated like the other HA Azurite targets;
  - it races registrations against a seal on the real backend;
- the target appended to `HA_AZURITE_TARGETS` in `.github/workflows/ci.yml`, plus `tests/ci_workflows.py`'s pins if they need it.

Run the target locally if you can start Azurite (`npx azurite`); otherwise mark it NOT RUN. CI runs it.

## Mutants (each killed behaviourally, in isolated external copies)

- MM1: `register` skips the sealed check.
- MM2: `register` overwrites or ignores an unlinked member instead of linking it.
- MM3: the head write is unconditional (no ETag condition).
- MM4: `seal` accepts another operation's existing seal.
- MM5: `seal` accepts an existing seal with a higher fence.
- MM6: `sealed` skips the `prior`-chain check.
- MM7: `sealed` accepts a duplicate nonce.
- MM8: `lookup` finds an unlinked member, for example by reading past `count`.
- MM9: `request_claim` overwrites different bytes.
- MM10: `REGISTER_RETRIES` is ignored.
- MM11: `member` skips the digest re-verification.
- MM12: `seal` accepts `successor_epoch != E+1`.
- MM13: a lost CAS reply on `register` is returned as an error instead of being settled by readback.
- MM14: `sealed` includes an unlinked member past `count`.

## Validation and doc

- Run `cargo fmt --all -- --check` and `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`.
- Run the selector `writer_authority::image::membership` under `server` and under `"server ha-fault-barriers"`.
- Run the full library with `--features server`, and `python tests/api_reference.py`.
- Run `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`.
- Append a section, "Internals (pool)", to `dd009-s2-membership.md`. It records the implementation notes, red and green evidence, the mutant table and what was NOT RUN.

## Scope (literal; everything else is forbidden)

- `src/server/writer_authority/image/membership.rs`: bodies only. Every frozen item stays unchanged.
- `src/server/writer_authority/image/membership/tests.rs`
- `src/server/writer_authority/image/membership/harness.rs` (new)
- `tests/writer_membership_azurite.rs` (new)
- `src/server.rs`: the one `#[doc(hidden)] pub use` line only.
- `.github/workflows/ci.yml`: the `HA_AZURITE_TARGETS` line only.
- `tests/ci_workflows.py`: its pins only, and only if needed.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s2-membership.md`: append only.

Do not touch `prepare_image`, the start-side wiring, `refusal_status` or the runbook. Those are S2's.
