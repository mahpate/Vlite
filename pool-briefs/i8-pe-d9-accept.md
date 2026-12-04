# Pool brief PE (S5, DD-009 decision 41 P5, verb core): `tenant-deployment d9-accept` over W6, and P5's `drv_request.rs` deltas

**Base:** branch `mahpate-ha-pool-briefs-i8e`: the composition slice `mahpate-ha-s5-item8-compose` = bc6fa7bc4ee5d973c7b6a0654967df23b1fdb1c9 merged with batch 55 (`mahpate-ha-batch55` = 291888f424de74a4a354d67e14a37419e02edb1a: P6's `drv_request.rs`, P1, P3 and the section 1.8 addendum), plus the one commit that adds this brief. Merge nothing else.

**Contracts (read them first):**
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1.md`, decision 41: section 1.8 (the verb), W6 and section 3;
- the section 1.8 addendum `dd009-d9-v1-values.md`, sections A-H, frozen: the steps, the `values` shapes, the trusted inputs, the consumption order and the golden vectors;
- G's `failover_suffix/qualification.rs`: `publish_acceptance`, `acceptance_key`, `LiveBindings` and `D9Candidate`.

If this brief and a frozen contract disagree, the contract wins. Report the disagreement.

## Goal

Decision 41's P5 belongs to S5. You take its self-contained part:
- **Part 1:** P5's four deltas to P6's `drv_request.rs`, the per-step `values` types, one checked artifact reader, and the golden and negative vectors.
- **Part 2:** a read-only accessor in G's module.
- **Part 3:** the `d9-accept` verb core in a new `d9_accept.rs`, over two port traits, tested with fakes.

S5 keeps the rest:
- the production adapters for your ports, in `trusted_invocation.rs` (the split of `connect`, and the `LiveBindings` delegations to the `d9_readers` functions);
- the `admin.rs` CLI arm and the help text;
- W6 for the other verbs.

## Exclusive write scope

- `src/server/tenant_provisioning/drv_request.rs` and `drv_request_tests.rs`;
- new `src/server/tenant_provisioning/d9_accept.rs` and `d9_accept_tests.rs` (`#[cfg(test)] #[path = "d9_accept_tests.rs"] mod tests;`);
- `src/server/tenant_provisioning.rs`: exactly one line, `mod d9_accept;`, in its module list next to `mod drv_request;`. Decision 41 section 3 makes this line P5's.
- `src/server/failover_suffix/qualification.rs`: exactly one new function, placed directly after `fn candidate_digest` (Part 2). Nothing else in that file.

Nothing else. In particular, do not edit:
- `trusted_invocation.rs`, `suffix_context.rs`, `transfer.rs`, `admin.rs` or `no_reader_sources.rs`;
- anything under `d9_readers/`;
- `cloud_backup/*`, `Cargo.toml` or the docs.

Change no visibility outside your files. `campaign_binding::stage_id` and `tenant_provisioning::is_hex` are already visible to `drv_request.rs`.

`d9_accept.rs` has no production caller until S5 wires it. Start it with `#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41 P5: S5 wires the CLI arm and the production ports.`

## Part 1: `drv_request.rs`

1. **The bound:** `MAX_BYTES` becomes 16,384 (16 KiB, addendum section B). Add the test "an envelope over 16 KiB" (16,385 bytes, otherwise valid): it is refused with no write.
2. **Every field's form, and the binding-less steps.**
   - `Expected` becomes `{ run_id: Option<&str>, tenant_id: &str, binding_digest: Option<&TaggedDigest>, step: &str, n: u64 }`.
   - `read` checks section B's form rule for every envelope field, always:
     - `run_id` is 12 lowercase hex;
     - `tenant_id` is 32 lowercase hex;
     - `binding_digest` is `{algorithm: "sha256", domain: "vlite.s8-c4-binding/1", value: <64 lowercase hex>}`;
     - `step` is in `STEPS`, and `n` is at most 9.
   - Then it checks equality with each trusted input that is `Some`. `tenant_id`, `step` and `n` are always trusted.
   - A malformed field is 409 `drv_request_invalid`, naming the field. A well-formed field that differs from a trusted input is 409 `drv_request_mismatch`, naming the field. Neither ever echoes a value.
3. **`STEPS`** becomes `["d9", "xfer", "stage", "work", "suffix"]`.
4. **The per-step `values` types**, closed (`#[serde(deny_unknown_fields)]`), exactly as addendum section C:
   - `D9Values { c4_packet: ArtifactRef, candidate: ArtifactRef, expected_candidate_digest: TaggedDigest, idempotency_key: String }`;
   - `XferValues { request: ArtifactRef }`;
   - `OperationValues { operation_id: String }`, for `work` and `stage`;
   - `SuffixValues { operation_id, suffix_attempt, suffix_fence: u64, campaign_binding, c4_foundation, c4_live, successor_route }`.

   Use G's `ArtifactRef` and `TaggedDigest`.

   `read` refuses with 409 `drv_request_invalid`, naming the field, unless the values pass their form rules (sections B and C):
   - each `ArtifactRef`:
     - `name` is `objects/<raw_sha256>`, and `raw_sha256` is 64 lowercase hex;
     - 1 ≤ `byte_length` ≤ 1,048,576. For `successor_route` the upper bound is 16,384;
     - `media_type` is `"application/json"`;
     - `retention_revision` is nonempty;
   - `operation_id` is 32 lowercase hex;
   - `suffix_attempt` passes `campaign_binding::stage_id`;
   - 1 ≤ `suffix_fence` ≤ 2^53-1;
   - `expected_candidate_digest` is `{algorithm: "sha256", domain: "vlite.dd009-d9-candidate/1", value: <64 lowercase hex>}`;
   - `idempotency_key` is 64 lowercase hex.

   Make the step-to-type pairing typed, so that one step's values type can't be read for another step. One way: a small trait that each values type implements, with its form check and the steps it serves.
5. **One checked artifact reader.** Add `pub(in crate::server) fn read_artifact(store: &dyn ObjectStore, prefix: &str, field: &str, reference: &ArtifactRef, max: u64) -> Result<Vec<u8>, ApiError>`. It:
   - applies the ArtifactRef form rules, with `max` as the upper bound;
   - does one bounded GET of `{prefix}{name}`, bounded by the reference's `byte_length`;
   - maps NotFound to 409 `drv_request_invalid` ("`field`: the referenced artifact is missing"), `TooLarge` and `Conflict` to 409 `drv_request_invalid`, and `Unknown` and `Failed` to 503 `drv_request_unavailable`;
   - then requires the ETag to equal `retention_revision`, and the length and raw SHA-256 to equal the reference's.

   It returns bytes only after all of these hold. A refusal names `field` and never echoes the contents.
6. **Vectors.**
   - **Golden.** The six envelopes are in `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values-vectors.txt`. Read that file with `include_str!` and parse its `## <step>…: <len> bytes, sha256 <hex>` headers, so the test can't drift from the frozen file.
     - For each one, build the envelope from section G's fixture with the product's own encoder (`canonical` over `Envelope<V>`), and assert the bytes and SHA-256 are equal to the vector.
     - Then `read` it back: d9 and suffix with `Some` trusted inputs, the others with `None`.
     - Fold in the coordinator's acceptance-only test, `pool-briefs/i8-pe-p6-golden-vectors-test.diff` in this base. Its five cases are a subset of these six. It was written for P6's `Expected`, so adapt it to the `Option` fields.
   - **Negative.** Add one test per item in section G's negative list. Each is refused, with zero writes to any store. Assert this with a counting store.

   Keep P6's existing tests green. Adapt them only where the deltas change `Expected` or the bound.

## Part 2: G's read-only accessor (`qualification.rs`, one function)

```rust
/// D9's candidate, decoded strictly and canonically, and its tagged digest
/// (`vlite.dd009-d9-candidate/1`), for I's d9-accept verb (decision 41 P5,
/// addendum section C). G's own decode and digest; no new derivation.
pub(in crate::server) fn decode_candidate(bytes: &[u8]) -> Result<(D9Candidate, TaggedDigest), ApiError> {
    let candidate: D9Candidate = decode(bytes)?;
    let digest = candidate_digest(&candidate)?;
    Ok((candidate, digest))
}
```

Place it directly after `fn candidate_digest`, exactly like that. Test it from `d9_accept_tests.rs`:
- G's fixture candidate's canonical bytes give `candidate_digest`'s value, cross-checked against `publish_acceptance`'s `candidate_digest`;
- whitespace, a reordered key, an unknown field, a duplicate key and an oversized input are each refused.

## Part 3: `d9_accept.rs`

**Ports, exactly** (S5 implements the production side):

```rust
/// What d9-accept needs from its connection, before the invocation is
/// assembled. Production: the stores `connect` connects from the four
/// projected target files, and the token the process acquired.
pub(in crate::server) trait D9Connection {
    /// The evidence pair: its store and scope prefix (P4's single container).
    fn evidence(&self) -> (&dyn ObjectStore, &str);
    /// The claims of the managed-identity token this process acquired for
    /// its operations-store connection (decision 41 section 1.5, item 1).
    fn claims(&self) -> Result<ManagedIdentityClaims, ApiError>;
    /// `connect`'s assembly and checks for `binding` and this C4 pair.
    /// Reads only.
    fn assemble(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
    ) -> Result<Box<dyn D9Invocation + '_>, ApiError>;
}

/// One assembled d9-accept invocation.
pub(in crate::server) trait D9Invocation {
    /// G's live bindings over this invocation.
    fn live(&self) -> &dyn LiveBindings;
    /// B's `C4Expected::SeedPreflight` verification of this invocation's
    /// C4 pair. It writes B's consumption record.
    fn verify_seed_preflight(&self) -> Result<VerifiedCampaignC4, ApiError>;
}

pub(in crate::server) struct D9Args<'a> {
    /// `--tenant`, fixed in the job template.
    pub tenant: &'a str,
    /// `--request <n>`, fixed in the job template.
    pub n: u64,
}

/// `tenant-deployment d9-accept` (decision 41 section 1.8; addendum
/// sections C-E for `d9`).
pub(in crate::server) fn accept(
    args: &D9Args<'_>,
    connection: &dyn D9Connection,
) -> Result<D9Acceptance, ApiError>;
```

**`accept`'s order, exactly.** Steps 1-6 only read. Each refusal there leaves every store unwritten.

1. `drv_request::read::<D9Values>` through `connection.evidence()`, with `Expected { run_id: None, tenant_id: args.tenant, binding_digest: None, step: "d9", n: args.n }`.
   - d9's run and binding digest are anchored in step 3, against the candidate.
   - It returns the values already form-checked (Part 1, item 4).
2. Read the candidate with `read_artifact(evidence, prefix, "candidate", &values.candidate, 1 MiB)`, then `decode_candidate`.
3. **The anchors** (addendum section D, row `d9`). Each refuses 409 `drv_request_mismatch`, naming the field:
   - `candidate.binding.scope.tenant_id == args.tenant`;
   - `request.run_id == candidate.binding.run_id`;
   - `request.binding_digest == candidate.c4.binding_digest`;
   - `values.expected_candidate_digest ==` `decode_candidate`'s digest;
   - `values.idempotency_key` equals the 64-hex stem of `acceptance_key(&candidate.binding)`, that is, `dd009-d9/acceptances/<stem>.json`.
4. `acceptor_from_claims(&connection.claims()?, &candidate.binding)` (P1).
5. `connection.assemble(&candidate.binding, &candidate.c4.foundation, &values.c4_packet)`.
6. `let (store, root) = invocation.live().operations_store()?;` Every anchor that needs only reads is now checked (addendum section E, step 3).
7. **The single-use marker:** `drv_request::consume(store, root, &request)`. It is the verb's first write. An existing marker is 409 `drv_request_consumed`, and nothing else runs.
8. `invocation.verify_seed_preflight()`, which writes B's consumption record.
9. `c4.binding_digest() == &request.binding_digest`. Otherwise refuse 409 `drv_request_mismatch` (`binding_digest` differs from B's verified one), with no acceptance.
10. `publish_acceptance(store, root, &candidate, &acceptor, &c4, invocation.live())`. Its refusals pass through unchanged: G's failures stay 409 `qualification_missing`.

The CLI arm (S5's) prints decision 41's 200 "confirmed acceptance; creation disposition unknown". `accept` itself prints nothing.

**Tests (fakes; copy what you need from G's `qualification_tests.rs`, including `scoped_candidate` and `Live`, into `d9_accept_tests.rs`).**
- Use `Memory` stores, with counting or logging wrappers that record every put, in order, across stores.
- The fake `D9Invocation` returns `VerifiedCampaignC4::for_test(...)`, consistent with the candidate's `c4`, and counts its calls.
- The fake connection's `claims` return the binding's drv identity, configurable.

Cover:
1. **The positive run.**
   - A request built with the product's encoder for a real retained candidate gives `publish_acceptance`'s acceptance.
   - The marker exists, with the request's raw SHA-256.
   - B was called exactly once.
   - The write order is: marker, then B's record (as the fake models it), then G's receipt and acceptance.
2. **Each anchor in step 3.** Each mismatch is refused, naming the field. There are zero writes and zero B calls.
3. **Step 2's artifact faults:** a missing candidate, the wrong ETag, the wrong bytes, the wrong length, non-canonical candidate bytes and an unknown field. Each is refused with zero writes and zero B calls.
4. **A claims refusal and a non-drv identity:** P1's refusal, with zero writes.
5. **An `assemble` refusal:** passed through unchanged, with zero writes. This pins that assembly precedes the marker.
6. **An existing marker:** 409 `drv_request_consumed`, with zero B calls and no acceptance.
7. **B's verified binding digest differs:** refused after the marker and B, with no receipt and no acceptance.
8. **G refuses** (the fake `Live` refusing `authorize`): passed through unchanged, after the marker and B, with no acceptance.
9. **A retry at the next `n`,** with the same candidate and a fresh C4 packet: it adopts the existing acceptance (G's adopt path), and the result is equal.

## Red, green and mutants

- Write each test first. Show a behavioural red against a stub. A compile error is not red.
- Then implement.
- Each mutant below must be killed. Use one exact text replacement per mutant: apply it, run, restore and hash-check. Record the killing test for each.
  - Part 1:
    - `MAX_BYTES` back to 65,536;
    - `STEPS` without `"suffix"`;
    - the `run_id` form rule skipped when `None`;
    - the binding-digest domain check removed;
    - the ArtifactRef content-address check removed;
    - `read_artifact` skipping the ETag, length or SHA-256 check (three mutants);
    - `successor_route`'s 16 KiB bound replaced by 1 MiB;
    - the step-to-type pairing bypassed.
  - Part 3:
    - each of the five anchors removed (five mutants);
    - the marker moved after B;
    - `assemble` moved after the marker;
    - the post-B binding-digest check removed;
    - `acceptor_from_claims` replaced by the binding's drv principal with no claims.

## Validation

- `cargo test --locked --features server --lib -j 6 -- tenant_provisioning::drv_request tenant_provisioning::d9_accept failover::operations::phase_two::lifecycle::suffix::qualification`
- `cargo test --locked --features server --lib -j 6 -- server::tenant_provisioning` (no regressions)
- `cargo fmt --all -- --check`
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`. CI uses Rust 1.100.
- No new dependency and no Azure call.

## Report

Report:
- the commit SHA on your result branch;
- the red;
- the green counts per selector;
- the mutant table;
- the clippy and fmt results;
- any contract disagreement.

Refuse rather than weaken a check, widen a visibility, or edit outside your scope. In particular, if `publish_acceptance` can't be driven to success through these ports with fakes, stop and report why.

## Coordinator scaffolding note (overrides the `tenant_provisioning.rs` item above)

The coordinator pre-registered `mod d9_accept;` in `src/server/tenant_provisioning.rs`, next to `mod drv_request;`, and committed an empty stub `src/server/tenant_provisioning/d9_accept.rs` on this base. That keeps concurrent pool packets off a shared file, so they don't serialize. So:
- do NOT edit `src/server/tenant_provisioning.rs`; it is not in your write scope;
- replace the stub file's whole content with your module;
- everything else in this brief stands, including the one accessor in `qualification.rs` (coordinator-approved: exactly G's own `decode` and `candidate_digest`, nothing else in that file).
