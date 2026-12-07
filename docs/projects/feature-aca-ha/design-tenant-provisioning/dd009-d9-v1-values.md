# DD-009 decision 41, section 1.8 addendum: the drv steps' request `values`

**Status:** frozen by S5 (product side) and the CI child (harness side), 2026-12-04, for the coordinator to land (decision 41, section 1.8 and W6):
- both sides' golden vectors match byte for byte (section G);
- the coordinator ruled on its open points (section F);
- amendment 1 (`successor_route`, section H) was accepted on 2026-12-04 and is folded into sections A, C, E and G. It changes only the `suffix` vector.
- amendment 2 (d9-accept's exit and stdout contract, section I) was sent to the CI child on 2026-12-04 and landed with P5's d9-accept. It changes no envelope, vector or step.

It changes no W6 envelope field. It names the steps, the request flags, each step's closed `values`, and the trusted input each envelope field is checked against. The coordinator ruled on its open points on 2026-12-04 (section F). It becomes decision 41's section 1.8 addendum when it lands.

## A. Steps and request flags

Every drv step after the checkpoint is a pre-created job whose admitted template fixes all its args (W6). It runs exactly one step:

| Step | Verb | Request flag | Step-specific fixed args |
|---|---|---|---|
| `d9` | `tenant-deployment d9-accept` | `--request <n>` | `--tenant` |
| `xfer` | `tenant-deployment transfer` | `--request <n>` | `--tenant` |
| `work` | `tenant-deployment work`: steps 1-6 and T, unstaged | `--request <n>` | `--tenant` (new for this verb) |
| `stage` | `tenant-deployment transfer-stage` | `--request <n>` | `--tenant` (new for this verb) |
| `suffix` | `tenant-deployment work`: the staged suffix run | `--suffix-request <n>` | `--tenant` (new for this verb) |

**Common fixed args:**
- `--target-file /run/vlite/control-target.json`;
- `--object <the run's control-state object>`;
- `--admin-dir /admin`;
- `--authority-target-file /run/vlite/archive-target.json`;
- `--evidence-target-file /run/vlite/evidence-target.json`, drv's fourth projected file.

`--evidence-shared-key-file` and `--authority-shared-key-file` are never used in S8, because the targets are managed identity.

**`n`:** one ASCII digit, `0`-`9`.
- The job name `vha-s8-<12hex>-drv-<step>-<n>` must fit ACA's 32-character limit. `suffix-9` is the longest, at 8 characters, so the v1 pool bound is at most 10 per step.
- Each step's pool, in the harness's request-step table, is its planned uses plus one spare, within that bound (coordinator ruling, 2026-12-05). A spare is a pre-created job, in C4's census like the others, that is started only after a refused or lost request.
- The verb derives the request's locator, `{evidence prefix}requests/v1/{step}/{n}.json`, from its own step and `n`. No flag names a step, a prefix or a URL, so no job can read another step's request.

**Why `work` has two steps.** `transfer-stage` needs T landed (`transfer_not_landed`), and a staged run never runs steps 1-6 or T (section 13 of `dd009-e7-scope.md`). So the unstaged T `work` is its own post-checkpoint step, with its own values. The flag, not the request, selects the step, as for every other verb.

**The request flags replace the per-invocation flags:**
- `--request` is mutually exclusive with `--request-file` (`xfer`) and `--operation` (`work`, `stage`).
- `--suffix-request` is mutually exclusive with `--operation`, `--suffix-attempt`, `--suffix-fence`, `--campaign-binding-file`, `--c4-foundation-file`, `--c4-live-file` and `--successor-route-file`.
- A mix is refused `invalid_arguments`, naming the flags and never echoing a value.
- Without a request flag, each verb is unchanged, for local runs and tests.
- `d9-accept` takes only `--request`.

**`--tenant` on `work`, `transfer-stage` and the staged run** is new, and is admitted only with a request flag. It is the job's admitted tenant. It anchors the envelope's `tenant_id`, and the tenant of the operation the values name, to the job's template.

## B. The envelope's v1 field rules (W6's fields, unchanged)

| Field | v1 rule |
|---|---|
| `schema` | `"vlite.s8-drv-request/1"` |
| `run_id` | 12 lowercase hex: G's `CampaignBinding.run_id` rule (`qualification.rs::check_binding`) |
| `tenant_id` | 32 lowercase hex |
| `binding_digest` | a TaggedDigest `{algorithm: "sha256", domain: "vlite.s8-c4-binding/1", value: <64 lowercase hex>}` |
| `step` | one of the five steps in section A |
| `n` | an integer, 0-9 |
| `values` | closed per step (section C) |

`binding_digest` is B's C4 binding digest over the canonical campaign binding (`no_reader_sources.rs::tagged`, the same length-framed SHA-256 as G's `framed_hash`). It is the value the C4 foundation and `candidate.c4.binding_digest` already carry. No second algorithm.

**Encoding.**
- The encoding is G's restricted canonical profile (`qualification.rs::canonical`):
  - object keys sorted, no whitespace;
  - strings of printable ASCII (0x20-0x7E), at most 4096 characters;
  - integers from 0 to 2^53-1;
  - no booleans, nulls, floats or negative numbers.
- The stored bytes must equal the canonical encoding of what they decode to.
- Unknown or duplicate keys refuse, at every level.
- Bound: 16 KiB, P6's bounded GET. Every v1 envelope is under 1.3 KiB.

**An `ArtifactRef` in `values`** is `{name, raw_sha256, byte_length, media_type, retention_revision}`, under the rules of G's `artifact()`:
- `name` is `objects/<raw_sha256>`, and `raw_sha256` is 64 lowercase hex;
- 1 ≤ `byte_length` ≤ 1 MiB;
- it is read only through the evidence pair, under its prefix;
- the read's ETag must equal `retention_revision`, with the exact length and raw SHA-256;
- `media_type` is `"application/json"`. It is carried but not observable through `ObjectStore`.

## C. Each step's `values` (closed)

### `d9` (W6's shape, made exact)

| Field | Type | Meaning and check |
|---|---|---|
| `c4_packet` | ArtifactRef | The fresh seed-preflight C4 live packet (today `--c4-live-file`'s content). B reads it (`C4Expected::SeedPreflight`) and consumes it, so every retry needs a fresh one. |
| `candidate` | ArtifactRef | The canonical D9 candidate. It is read under the artifact rules and decoded strictly and canonically. |
| `expected_candidate_digest` | TaggedDigest | `{algorithm: "sha256", domain: "vlite.dd009-d9-candidate/1", value}`. It must equal G's candidate digest of the candidate read. |
| `idempotency_key` | 64 lowercase hex | The file stem of G's `acceptance_key(candidate.binding)` (`dd009-d9/acceptances/<hex>.json`), which is also the hex of W5's revocation marker. It must be equal: it names the one acceptance the request is for, and never creates another key. |

The C4 foundation and the binding come from the candidate (`candidate.c4.foundation`, `candidate.binding`), never from separate references.

### `xfer`

| Field | Type | Meaning and check |
|---|---|---|
| `request` | ArtifactRef | The exact TransferRequest bytes `--request-file` carries today, at most `MAX_BYTES` (1 MiB). The verb then runs as with `--request-file`, over exactly those bytes. |

It is a reference, not inline, because the verb consumes the request's exact bytes. Inline, they would become the envelope's canonical re-encoding.

### `work` (T)

| Field | Type | Meaning and check |
|---|---|---|
| `operation_id` | 32 lowercase hex | Replaces `--operation`. |

### `stage`

| Field | Type | Meaning and check |
|---|---|---|
| `operation_id` | 32 lowercase hex | Replaces `--operation`. The stdout stage line is unchanged. The verb is read-only, so its single-use marker is its only write. |

### `suffix` (the staged run)

| Field | Type | Meaning and check |
|---|---|---|
| `operation_id` | 32 lowercase hex | Replaces `--operation`. |
| `suffix_attempt` | string | The live packet's grammar, `[A-Za-z0-9._-]{1,128}` (`campaign_binding::stage_id`), exactly as `stage` printed it (`worker-<32 hex>`). |
| `suffix_fence` | integer, 1 to 2^53-1 | Exactly as `stage` printed it. |
| `campaign_binding` | ArtifactRef | The canonical campaign binding bytes. Replaces `--campaign-binding-file`. |
| `c4_foundation` | ArtifactRef | Replaces `--c4-foundation-file`. |
| `c4_live` | ArtifactRef | Replaces `--c4-live-file`. |
| `successor_route` | ArtifactRef | The successor's route (CR-I8-2; amendment 1). Replaces `--successor-route-file`. It references the exact bytes the harness retains create-only (CR-I8-2's addition 5), and must decode as a `control_state::Route` with no unknown fields. `byte_length` is at most 16384 (CR-I8-2's 16 KiB bound, inside the ArtifactRef's 1 MiB). The read is strict: UTF-8 JSON with no duplicate keys. A refusal names the field and never echoes the contents. |

Section 13's order is unchanged: connect, the held-transfer checks, B, the stage check, G, then the claim. Only the source of these values changes. CR-I8-2's checks 1-3 and its URL rules apply to `successor_route`'s bytes before the claim, where they applied to the flag's file.

**`successor_route`'s bytes (CR-I8-2's checks, for the harness).** The decoder is `serde_json::from_slice` into `control_state::Route`, which is `deny_unknown_fields`.
- Any key order and any whitespace are accepted. Refused: a BOM, a duplicate key, an unknown field, non-UTF-8, more than 16384 bytes.
- The bytes need not be canonical, and can't always be C(x). `lineage` is a random nonzero u64 (`format.rs:552`), usually above 2^53-1, so it's written as its exact decimal digits, never through a double.

Check 1: every field holds exactly, or `invocation_binding_mismatch`.

| Field | Value |
|---|---|
| `tenant` | the request's `tenant_id` |
| `kind` | `"dedicated"` |
| `writer` | check 2 |
| `reader` | absent |
| `audience` | a bootstrap: the successor writer's envelope audience (operator-trusted, CR-I8-2's residual); a routed tenant: check 3 |
| `lineage` | the authority record's lineage, as a u64. `connect` already requires it to equal the binding's `scope.lineage` (`trusted_invocation.rs:404-420`). For a routed tenant, also check 3. |
| `epoch` | T's landed epoch (E+1), which R's `target` and `startup.epoch` must equal |
| `authority_mode` | absent |
| `binding_generation` | `0` (disposable-v1) |
| `read_routing` | `"writer_only"` |

Check 2, `writer`:
- it is exactly `"https://"` plus the host, with nothing after the host (no `/`, userinfo, port, query or fragment);
- the host is ASCII lowercase and at most 253 characters;
- each label is 1-63 characters of `[a-z0-9-]`, and doesn't start or end with `-`;
- the first label equals the last segment of the transfer target's `app_resource_id`, compared ASCII-lowercase;
- at least two labels follow it. An `.internal.` FQDN is admitted.

Check 3: a routed tenant's `audience` and `lineage` equal those of the slot's anchored predecessor route, the record whose digest is `expected_route`.

## D. The trusted input for each envelope field

| Step | `tenant_id` | `run_id` | `binding_digest` |
|---|---|---|---|
| `d9` | `--tenant` = `candidate.binding.scope.tenant_id` | `candidate.binding.run_id` | the binding's tagged digest = `candidate.c4.binding_digest` = B's verified `binding_digest()` |
| `suffix` | `--tenant` = the operation's tenant = `binding.scope.tenant_id` | `binding.run_id` | the binding's tagged digest = B's verified `binding_digest()` |
| `xfer` | `--tenant` | form only (R-W6-1) | form only (R-W6-1) |
| `work`, `stage` | `--tenant` = the operation's tenant | form only (R-W6-1) | form only (R-W6-1) |

Every step checks `step` and `n` against its own step and flag.

## E. Consumption order (each verb)

1. Parse the fixed args, and `n`'s grammar.
2. Read the request at its fixed name: a bounded GET through the evidence pair. Decode it strictly and canonically. Check `schema`, `step`, `n` and `tenant_id`.
3. Check the values' form (section C). Then do the reads the anchors need: the candidate (`d9`), the binding (`suffix`). Check every anchor that needs only reads. `suffix` also reads `successor_route` here, bounded and strictly decoded. Its checks against the landed transfer run in step 5, before the claim.
4. Write the single-use marker (P6): create-only `{operations prefix}requests/v1/consumed/{step}/{n}.json`, holding the request's raw SHA-256, with an exact readback. It is written before the verb's first write: B's consumption record, a claim, or a submit. A restarted job finds the marker and refuses.
5. Run the verb's flow. The B-verified binding digest is compared once B has verified the stage's C4.

## F. Coordinator rulings (2026-12-04) and open points

1. **Binding-less steps: ACCEPTED, with the acceptance anchor deferred (not in P5).** `xfer`, `work` and `stage` have no trusted source for `run_id` or `binding_digest`, so v1 checks only their form. `d9` and `suffix` check every envelope field against trusted inputs (section D).
   - **Residual R-W6-1:** binding-less steps don't bind the campaign run. Their effects are anchored by the live state they act on (the tenant, the operation, the slot and the report digest), by the actor-only container and by the single-use marker. The suffix stays gated by G.
   - Reading the tenant's D9 acceptance, whose key derives from `run_id` and the live product half, is a post-S8 hardening item.
   - The coordinator amends W6's sentence in `dd009-d9-v1.md` to match.
2. **`--tenant` on `work`, `transfer-stage` and the staged run: ACCEPTED.** It is fixed in those job templates and admitted only with a request flag. The request's `tenant_id` must equal it (section A).
3. **The five steps: ACCEPTED** (section A). P6 (pool plan `a06055d1`) was briefed with four `STEPS`. P5 adds `"suffix"` to `drv_request::STEPS` when it wires P6.
4. **Scenario rows after the checkpoint: ACCEPTED.** They use the `xfer` shape, `{request: ArtifactRef}`:
   - ruling 3's second `transfer` is step `xfer` at another `n`, so `xfer` plans two uses and its pool is 3 (section A);
   - S8-09's `readers` would be step `rdrs`;
   - S8-14's verb is the CI child's to enumerate.

   P5 lands `xfer`. `rdrs` and S8-14's step land with their scenario rows, with no shape change.
5. **Answered by the CI child: the evidence store is per run.** The harness's evidence target is `{account: "vhas8<runId>", container: "s8-evidence", prefix: "s8/"}`: a plan-owned account named after the 12-hex run ID, with a dedicated container. A request of another run cannot be at a step's locator, so the form-only `run_id` of the binding-less steps is bounded by location, as R-W6-1 assumes. Every W6 and W1b locator (`requests/v1/…`, `receipts/v1/image.json`, `control/v1/…`) is relative to that prefix.
   - **Erratum (coordinator, 2026-12-04).** This answer first gave the prefix as `""`. Every verb that reads `--evidence-target-file` parses it with `Target::validate` (`trusted_invocation.rs` `parse_target`), which refuses an empty prefix (`cloud_backup.rs`, `Target::validate`). So the fixed prefix is `s8/`. Readers that also accept `""` (P1's `controls::check_prefix`, P4's `revocation_marker`, PE's `read_artifact`) keep accepting it. R-W6-1's bound by location is unchanged, because the account and the container are still per run.
6. **S8-14** runs no product verb of its own: what it refuses is w0's own scheduled collection. If its container inventories need a drv listing verb, the verb lands with the row, in the `{request}` shape.
7. **Amendment 1, `successor_route`: ACCEPTED** (section H).

## G. Golden vectors

**Fixture:**
- `run_id` `0123456789ab`;
- `tenant_id` `0123456789abcdef0123456789abcdef`;
- `binding_digest` value `b1` × 32;
- `operation_id` `fedcba9876543210fedcba9876543210`;
- `n` 0;
- every ArtifactRef is `{name: "objects/<sha>", raw_sha256: <sha>, byte_length, media_type: "application/json", retention_revision: "0x8DD0000000000001"}`, with these SHA-256 patterns and byte lengths:
  - `d9`: `c4_packet` `c4` × 32, 2048; `candidate` `ca` × 32, 16384; `expected_candidate_digest` value `cd` × 32; `idempotency_key` `1d` × 32;
  - `xfer`: `request` `7e` × 32, 1024;
  - `suffix`: `campaign_binding` `bd` × 32, 4096; `c4_foundation` `f0` × 32, 8192; `c4_live` `1e` × 32, 2048; `successor_route` `5e` × 32, 512; `suffix_attempt` `worker-0123456789abcdef0123456789abcdef`; `suffix_fence` 2.

The canonical envelopes, with their byte length and SHA-256, are in `dd009-d9-v1-values-vectors.txt` beside this file:

| Step | Bytes | SHA-256 |
|---|---|---|
| `d9` | 1071 | `42102318c87c45c2766d61f11f5b98b93a549b998b0e168014921c04e700d5b4` |
| `xfer` | 552 | `cda66f93e9ab57b530f20aad64c3240380b85120950e782989848a739d816a98` |
| `work` | 335 | `2b10ee17a5b2201ba06dd118cbfb9c9664fa8194f272345f6815f147134e0358` |
| `stage` | 336 | `d9e562d47b67e879a77f9d4df2fe645e8c81fb677afc5fdad9df53df028ee97f` |
| `suffix` | 1503 | `fafa5e559eed0b511c35e3d91b1380fb10122cfed0f6735a25521ca065e6e644` |
| `xfer`, quoted ETag (escaping) | 556 | `7ae8e30e42a340cfa7435eab7e088cb1a8ebf9e9a0e9fc5c0fb84293f369d563` |

The sixth vector is `xfer`'s with `retention_revision` `"\"0x8DD0000000000001\""`, a real quoted ETag: two encoders diverge in escaping, and the first five never exercise it (the CI child's case).

The vectors come from an encoder written to G's restricted profile. The CI child's harness encoder (`ConvertTo-VLiteS8C4Canonical`) reproduces all six byte for byte, on pwsh and on Windows PowerShell 5.1. P6's and P5's tests must reproduce them with the product's own encoder.

**The route vector** (section C's `successor_route` bytes; it's not an envelope, so it isn't in the vectors file). The CI child mirrored it byte for byte on pwsh 7 and Windows PowerShell 5.1, with `lineage` emitted as the exact decimal of a UInt64. Its fixture `lineage` is 0xfedcba9876543210, deliberately above 2^53-1. It's 300 bytes, sha256 `86ea844371be6f8676170a6c3765591a202db9b53e99cc3ccb13a5f1a3f06120`:

```text
{"audience":"backend-0123456789abcdef0123456789abcdef","binding_generation":0,"epoch":2,"kind":"dedicated","lineage":18364758544493064720,"read_routing":"writer_only","tenant":"0123456789abcdef0123456789abcdef","writer":"https://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io"}
```

CR-I8-2's tests must accept it with the product's decoder, and must accept a reordered, whitespace-padded copy of it.

**Negative vectors**, frozen together with the CI child: each refuses before any write.
- whitespace added, a BOM prefix, or a trailing LF;
- keys out of order;
- an unknown key in `values` and at the top level;
- a duplicate key;
- `n` of 10, -1, or `"0"` as a string;
- `step` not the verb's;
- a boolean or a null anywhere;
- each required field missing;
- a string of 4097 characters, a non-ASCII character (U+00E9), or a C0 control (U+001F);
- uppercase hex in `run_id`, `tenant_id` or `operation_id`;
- a `binding_digest.domain` other than `vlite.s8-c4-binding/1`, or an `expected_candidate_digest.domain` other than `vlite.dd009-d9-candidate/1`;
- `suffix_fence` 0;
- an ArtifactRef whose `name` is not its content address, or whose `byte_length` is 0 or 1 MiB + 1;
- a `successor_route` whose `byte_length` is 16 KiB + 1;
- a `d9` `idempotency_key` that is not the stem of `acceptance_key(candidate.binding)`;
- an envelope over 16 KiB.

## H. Amendment 1: `successor_route` (accepted 2026-12-04)

S5 proposed it (d162fba3) and the coordinator accepted it. The CI child mirrored the new `suffix` vector byte for byte, on pwsh 7 and Windows PowerShell 5.1. It is folded into sections A, C, E and G.

**Why.** CR-I8-2 (approved 2026-12-04) gives the staged run `--successor-route-file`. Its addition 5 had the harness bake that file into the job at creation. Decision 41 came later and conflicts with that:
- it fixes drv's projected files at four;
- it moves every value used after the checkpoint into W6's request.

Addition 5 already has the harness retain the route's exact bytes create-only in the evidence store. The request references those bytes, so the verb reads exactly the retained evidence, and no second copy can diverge from it.

**The ruling:**
- `suffix.values.successor_route` is an ArtifactRef to the exact bytes the harness retains create-only under CR-I8-2's addition 5. It is bounded at 16 KiB and strictly decoded. CR-I8-2's checks 1-3 and its URL rules run before the staged claim.
- `--suffix-request` excludes `--successor-route-file`.
- It supersedes addition 5's baked file for request-mode `suffix` jobs. drv stays at four projected files.

**What changed:** only the `suffix` vector, from 1229 bytes (`f2c3829f86d47a274109d983ec7233621f74466d5d0677fa7a5a97791ec97697`) to 1503 bytes (`fafa5e559eed0b511c35e3d91b1380fb10122cfed0f6735a25521ca065e6e644`). The other five vectors are unchanged.

**Harness side (the CI child):**
- The successor app is a plan-owned phase-2 create. Its `ingress.fqdn` comes from that ledgered ARM readback, never from an input.
- The run actor builds the route after T lands, from T's verified outcome (`epoch`), the binding's `scope.lineage`, the plan's audience for the successor writer, and `https://` plus that FQDN (`writer`). It applies check 2 itself before publishing.
- It publishes the route create-only (`If-None-Match: *`, an exact readback, and the PUT's ETag as `retention_revision`) and ledgers it before the first `suffix` request. The encoding is sorted keys, no whitespace, no BOM and no LF.
- Every `suffix` request, at any `n`, references the same ArtifactRef.

## I. Amendment 2: d9-accept's exit and stdout contract (sent 2026-12-04)

S5 sent it to the CI child on 2026-12-04, for `Read-VLiteS8StepOutput`. It landed with P5's d9-accept: `d9_accept::cli` implements it, and `d9_accept_tests.rs` pins both lines. It changes no envelope, vector or step.

**Exit status:**
- **0**: a confirmed acceptance, published now or adopted (section 1.8's "creation disposition unknown").
- **1**: every refusal, including `internal_error`. There is no other status.
- If the execution ends without the product exiting (killed, timeout), the outcome is unknown.

**stdout** uses the ruled marker channel, with campaign-binding's grammar:
- `<marker> <JSON>`, where the marker equals the JSON's `schema`;
- JCS, printable ASCII, at most 16384 bytes;
- the first stdout line, with nothing before it. The pretty report after it is outside the contract.

On exit 0, the line is:

```text
vlite.dd009-d9-accepted/1 {"accepted_at_unix_ms":…,"byte_length":…,"candidate_digest":{"algorithm":"sha256","domain":"vlite.dd009-d9-candidate/1","value":"<64 hex>"},"etag":"…","name":"<ops root>dd009-d9/acceptances/<idempotency_key>.json","raw_sha256":"<64 hex>","schema":"vlite.dd009-d9-accepted/1","tenant_id":"<32 hex>"}
```

- `name`, `etag`, `raw_sha256` and `byte_length` describe the acceptance object in the operations store. G reads it back once more after publication. Its bytes must equal the verified acceptance's, and it must have a native revision. On adoption, they are the original object's values.
- If writing the line fails, the verb exits 1 with `internal_error`. So exit 0 means the line was written.

On exit 1, the line is:

```text
vlite.dd009-d9-refused/1 {"code":"<code>","schema":"vlite.dd009-d9-refused/1","status":<409|503|…>}
```

- It is printed for every refusal, including argument parsing: d9-accept parses its own flags.
- It is not printed for a panic or a kill.

**stderr** is unchanged and works as for every `vlite-server` tool verb. On exit 1, its last line is `{"error":"<code>: <message>"}`: one string member, not `{"error":{"code","message"}}`. The code is the text before the first `": "`. The message is diagnostic only.

**Classification** (the harness's; S5 corrected three of its assumptions):
1. **`qualification_missing` is not always terminal.** In v1, G's storage failures stay 409 `qualification_missing` (`qualification.rs`, `store_error` to `missing`), so a transient store failure during publication carries the same code.
   - A retry is safe. Publication is create-only per acceptance key, and an existing acceptance for the same candidate and acceptor is adopted with its original bytes.
   - Retry it within a small bound (for example, 3 attempts in total), then stop as G-refused.
2. **`drv_request_unavailable` (503) is transient.** One of these was not confirmed: the request fetch, the candidate fetch, or the consumed-marker create or readback. Retry it.
   - Stop on the other `drv_request_*` codes, which are harness defects: `missing`, `invalid`, `mismatch` and `consumed`.
   - `consumed` can only mean a reused `n`, because the drv templates pin `replicaRetryLimit` to 0.
   - The product's message for an unconfirmed marker says so: "never reuse this n: a retry takes the step's next n".
3. **`invalid_arguments`** is a template defect, so stop. Retry, within a bound, on anything else: connect's or B's codes, `internal_error`, Failed with no marker line, or no exit.

**Every retry, whatever the cause:**
- **Use the next `n`.** The request is consumed after the read-only checks and before B (section E).
- **Use a fresh seed-preflight C4 live packet.** B consumes it.
- **Use the same candidate artifact, `expected_candidate_digest` and `idempotency_key`.** The acceptance key excludes the candidate. A regenerated candidate collides with any acceptance that an unknown-outcome attempt may have published, and is refused `qualification_missing` ("acceptance conflicts with the original candidate or acceptor").

**Flags** (section A): the common fixed args, `--tenant` and `--request <n>`, and no other. `--tenant` is 32 lowercase hex, and `n` is one ASCII digit. A bad or missing flag is refused 400 `invalid_arguments`, naming the flag and never echoing a value. The verb holds `--admin-dir`'s control-state lock throughout, as `tenant-deployment`'s other verbs do; while another verb holds it, the verb refuses 409 `admin_dir_busy`.

## J. Amendment A: the `work` drv line and the `transfer-report` line (2026-12-05)

The coordinator assigned it for batch 73. S5's `f723e5e3` implements it; it changes no envelope, vector or step.

**Why.**
- `tenant-deployment` prints its report as pretty multi-line JSON. The console channel cannot reassemble that, because rows with an equal `TimeGenerated` have no defined order.
- `work --suffix-request` exits 0 both when the transfer ended and when its suffix is pending, so the campaign could not read the suffix's state.
- The campaign's `xfer` builds its TransferRequest from `transfer-report`'s output (the coordinator's phase-2 `report` step, owned by S7a), and the driver could not read that either.

**Grammar** (section I's, campaign-binding's):
- `<marker> <JSON>`, where the marker equals the JSON's `schema`;
- JCS, printable ASCII, at most 16384 bytes;
- the first stdout line, with nothing before it. The pretty report after it is outside the contract.

**Which invocations write it:**
- `work` with `--request` or `--suffix-request` (the drv forms) writes `vlite.dd009-drv-work/1`.
- `transfer-report` writes `vlite.dd009-transfer-report/1`.
- No other verb, and not `work --operation`. Their first stdout line is the pretty report.

**When:**
- On every outcome of the verb, and for a refusal before the verb runs: an argument, a target file, the admin directory's lock, or a store connection. That early refusal's line carries only its `code`, the text before the first `": "` of stderr's error. Every other member is null.
- Not for a panic or a kill.
- **Exit 0 if and only if `code` is null.** If the line cannot be written, a success fails `internal_error` (exit 1), so exit 0 means it was written. A refusal keeps its own code.

**`vlite.dd009-drv-work/1`**, with the closed member set `{attempt, code, operation_id, outcome, schema, tenant_id, transfer}`:

```text
vlite.dd009-drv-work/1 {"attempt":"<attempt>","code":null|"<code>","operation_id":"<32 hex>","outcome":"transferred"|"blocked"|"unknown","schema":"vlite.dd009-drv-work/1","tenant_id":"<32 hex>","transfer":null|{"ended":<bool>,"epoch":<E+1>,"journal_recorded":<bool>,"phase_two_operation_id":"<id>","receipt_digest":"<64 hex>","suffix_pending":null|"<reason>"}}
```

| Member | Meaning |
|---|---|
| `operation_id` | The operation the run named: the `work` request's `operation_id`, or the staged run's. Null when the run refused before naming it: the request read, `drv_request_*`, the staged run's own refusals, or an early refusal. |
| `attempt` | This invocation's actuator attempt, which is fresh per run (`worker::attempt_id`). Present exactly when `operation_id` is. |
| `tenant_id`, `outcome` | Once the work read the operation: its tenant, and where T stands after the attempt, as audited. `transferred` means T landed and is sealed. `blocked` means T was not dispatched and none can follow. `unknown` means dispatched and unsettled, unreadable, or not dispatched while another attempt may still dispatch it. |
| `transfer` | Null until T landed. Then: `epoch` (T's landed epoch, E+1, a JSON number), `phase_two_operation_id`, `receipt_digest`, `journal_recorded` (the operation journal records T), `ended` (the transfer ended: sealed and released), and `suffix_pending` (null, or why this run's suffix is pending: `suffix evidence pending` or `suffix effect unresolved`). |

Reading it:
- **`work --request` (T).** T landed when `outcome` is `transferred` and `transfer.journal_recorded` is true.
  - A headless transfer of a never-routed tenant ends: `code` is null and `transfer.ended` is true.
  - A transfer with a head, such as S8's seeded bootstrap (decision 33(d)), keeps custody: `code` is `qualification_missing` (exit 1) and `transfer.ended` is false. The command line's T runs no suffix (`Unqualified`, ruling D9), so this exit 1 is T's success.
- **`work --suffix-request`.** Exit 0 either has `transfer.ended` true (the suffix completed and the transfer ended) or a non-null `transfer.suffix_pending` (custody stays, and a later staged run continues it).
- `drv_request_*` keep section I's classification. Every other `code` is the verb's own (S2's contract table).

**`vlite.dd009-transfer-report/1`**, with the closed member set `{acknowledgement, code, profile, report, schema, target, tenant, tenant_id}`:

```text
vlite.dd009-transfer-report/1 {"acknowledgement":{"expected_epoch":"<E>","expected_revision":"…","report_id":"…"},"code":null,"profile":"disposable-v1"|"legacy","report":{…},"schema":"vlite.dd009-transfer-report/1","target":{"authority_prefix":"…","authority_store_id":"…","installation_id":"…","lifecycle_generation":"<G>","lineage":"<16 hex>","scope_id":"…"},"tenant":{"reserved":<bool>,"routed":<bool>},"tenant_id":"<32 hex>"}
```

- **`acknowledgement`** is the report's own `report_id`, `epoch` and `revision`, in a TransferRequest's acknowledgement form (`TransferAcknowledgement`, canonical decimal strings). `xfer` copies it verbatim.
- **`target`** holds the six target fields the report fixes, from the same read and the published control state. `lifecycle_generation` is a canonical decimal string: the tenant's lifecycle entry's generation plus 1, or `"1"` without one.
- **The request's other four target fields** are campaign inputs: `target_id`, `app_resource_id`, `environment_resource_id` and `route_receipt_digest`. None is checked beyond its form before the suffix. CR-I8-2's check 2 binds `app_resource_id`'s leaf to the successor route's writer host. The coordinator ruled their S8 values.
- **`report`** is the loss report object, exactly as the pretty output's (`failover.rs` `LossReport`, whose `epoch` is a JSON number). Its member set belongs to `failover.rs`, not this contract.
- **A refusal** is `code` with every other member null.
- **S8's bootstrap:**
  - `profile` is `disposable-v1`;
  - `acknowledgement.expected_epoch` is `"1"` (the seed's E=1);
  - `target.lifecycle_generation` is `"1"`;
  - `tenant` is `{"reserved":false,"routed":false}`, since control's generation 1 has no tenant (`s8-driver-steps.ps1`, the `control` step).

**`transfer-report`'s flags** are campaign-binding's:
- `--tenant`, `--authority-target-file` [`--authority-shared-key-file`], `--target-file`, `--object` and `--admin-dir` [`--shared-key-file`].
- `--admin-dir` is required and must be an existing, writable directory: the verb takes `control-state.lock`, opens `audit.jsonl` and loads the tenants store. It writes nothing to any store.
- Phase 2's command: `tenant-deployment transfer-report --tenant <tenant> --authority-target-file /run/vlite/archive-target.json --target-file /run/vlite/control-target.json --object <object> --admin-dir /admin`.

**Drift pins at `f723e5e3`:**
- The markers: `transfer.rs:193` (`pub(super) const REPORT_MARKER: &str = "vlite.dd009-transfer-report/1";`) and `admin.rs:2116` (`pub(super) const DRV_WORK_MARKER: &str = "vlite.dd009-drv-work/1";`).
- The member names: `transfer.rs`'s `ReportLine` (:270), `ReportAcknowledgement` (:284), `ReportedTarget` (:235) and `ReportedTenant` (:246), and `admin.rs`'s `WorkLine` (:2135) and `TransferLine` (:2147).
- The early refusal: `Lined` (`admin.rs:2815`) and `Lined::refused` (:2841).

**Tests** (`cargo test --locked --features server --lib -- server::tenant_provisioning::admin::tests::transfer_verbs`):

| Test | Pins |
|---|---|
| `requests::dd009_a1_work_request_lines_every_outcome` | A request for another tenant's operation gets the code alone. The routed T's `qualification_missing` carries `outcome` `transferred` and `transfer` as audited, at E+1 = 2. |
| `requests::dd009_a1_work_request_line_of_a_transfer_that_ends` | A headless transfer ends: `code` null, `transfer.ended` true, equal to the returned report. |
| `dd009_w6_work_hands_a_requested_run_its_qualified_runner` | `--suffix-request`'s line through the M21 handoff: pending `evidence-2`, not ended, exit 0. |
| `requests::dd009_a1_transfer_report_prints_its_line_first` | The line equals the returned report, member by member. A request built from the report acknowledges and binds exactly what the line says. The bootstrap values hold; once reserved, generation `"2"`, reserved, epoch still `"1"`. A legacy target's line says `legacy`. |
| `requests::dd009_a1_a_refused_transfer_report_writes_its_code` | A refused report: its code, every other member null. |
| `requests::dd009_a1_a_line_that_cannot_be_written_fails_a_success` | A failing writer turns a report and an ended transfer into `internal_error`; the transfer still ended. A refusal keeps its code. |
| `requests::dd009_a1_a_refusal_before_the_verb_runs_writes_its_code` | From the command line: `invalid_arguments`, `invalid_target` and `admin_dir_busy` before the verb runs, for both forms of `work` and for `transfer-report`. `transfer --request`, `work --operation` and `work --aca-job --request` (a value, not a flag) write nothing. |

**Red.** The tests ran against the seam alone, as mutant A1-SEAM: `out` threaded through and the line types defined, but no line written, by `transfer_work`, by `transfer::report_to` or for an early refusal. All seven tests that read a line fail (115 passed, 7 failed): the six above and the M21 handoff test.

**Mutants** (`mutate-multi.ps1` with `a1-mutants-spec.ps1`, in the S5 session files; results in `a1-mutants.txt`, `a1-mutants-w6.txt` and `a1-mutants-rest.txt`). Each mutant is one or more exact, unique replacements, restored and hash-checked after its run. They ran on `f723e5e3`. The selectors are `server::tenant_provisioning::admin::tests::transfer_verbs`, `…::trusted_invocation::tests::w6`, `…::d9_accept` and `…::campaign_binding`, with a baseline of 122 passed, 0 failed.

| Id | Patch | Killed by |
|---|---|---|
| A1-SEAM | The seam alone: no line written (R) | all seven tests that read a line |
| A1-M1 | `transfer_work` writes no drv line | the two `work --request` tests, the unwritable-line test and the M21 handoff test |
| A1-M2 | The drv line drops where T stands (`transfer` is null) | the two `work --request` tests and the M21 handoff test |
| A1-M3 | The drv line names the attempt before the operation is named | `lines_every_outcome` and `a_refusal_before_the_verb_runs_writes_its_code` |
| A1-M4 | `work_transfer` does not record its outcome | the two `work --request` tests and the M21 handoff test |
| A1-M5 | The drv line is written only on success | `lines_every_outcome` |
| A1-M6 | A drv line that cannot be written leaves a success | the unwritable-line test (see below) |
| A1-M7 | A report line that cannot be written leaves a success | the unwritable-line test |
| A1-M8 | `transfer-report` writes no line | the unwritable-line test, the refused-report test and `prints_its_line_first` |
| A1-M9 | The acknowledgement's epoch follows the slot (the epoch plus 1 once reserved) | `prints_its_line_first` |
| A1-M10 | A refusal before the verb runs writes no line | `a_refusal_before_the_verb_runs_writes_its_code` |
| A1-M11 | `work --suffix-request` is not lined before it runs | `a_refusal_before_the_verb_runs_writes_its_code` |
| A1-M12 | Every argument is read as a flag, so a value `--request` lines `work` | `a_refusal_before_the_verb_runs_writes_its_code` |
| A1-M13 | A refusal before the verb runs is always `invalid_arguments` | `a_refusal_before_the_verb_runs_writes_its_code` |
| A1-M14 | The drv line drops the suffix's pending reason | the M21 handoff test |
| A1-M15 | The drv line says T never ended | `line_of_a_transfer_that_ends` |

The tests are named by their middle words, all but one under `admin::tests::transfer_verbs::requests::` with a `dd009_a1_` prefix:
- the two `work --request` tests are `work_request_lines_every_outcome` and `work_request_line_of_a_transfer_that_ends`;
- the unwritable-line test is `a_line_that_cannot_be_written_fails_a_success`;
- the refused-report test is `a_refused_transfer_report_writes_its_code`;
- the M21 handoff test is `admin::tests::transfer_verbs::dd009_w6_work_hands_a_requested_run_its_qualified_runner`.

All sixteen are killed. A1-M6's first verdict read "survived", though its run's result line said 1 failed. Another test's report line, printed to the real stdout, had split the failing test's status line, so the runner found no name. Its log names the unwritable-line test. The runner now also reads libtest's closing failures list and counts any failure as a kill. The test-output fix (`dd009-e7-scope.md` section 17) removes the cause. The W6 follow-ups' own mutants (W6-R1, W6b-M21, W6b-M21b, W6b-M19 and W6b-M19b) are in `dd009-e7-scope.md` section 17.
