# DD-009 D9 ports: design brief (pool report tasks A, B and C)

This is a scratch branch, not for merge.

**Base:** HA batch 53 candidate `7bd1345f`. It is HA `0f8e4572` plus batch 52 plus S5's item 8 slices 3 and 4.

## 0. Why this report exists

**What's required.** The E7 ACA-first minimum (PRD decision 34; design `d63743b7` section 6.1) needs G's `verify` (`src/server/failover_suffix/qualification.rs`, about lines 640-700) to pass on authentic evidence. Then the S8 bootstrap transfer publishes the successor's route, and its suffix stays Pending with custody held (decision 33(b)). An `Unqualified` runner, a stub or a fixture does not satisfy it.

**What exists at this base:**
- **Eight of the 13 `LiveBindings` readers refuse.** In `impl LiveBindings for TrustedInvocation` (`src/server/tenant_provisioning/trusted_invocation.rs:654-755`), these refuse 409 `qualification_missing`:
  - `runtime`
  - `capacity_file`
  - `acceptance_provenance`
  - `authorize`
  - `verify_prerequisite`
  - `verify_capacity`
  - `verify_s7`
  - `verify_wp_b1`

  `artifact`, `now_unix_ms`, `trusted_binding`, `operations_store` and `verify_target` are implemented. S5's section 12 in `dd009-e7-scope.md` describes them.
- **No D9 acceptance admin verb exists.** `publish_acceptance` (`qualification.rs:514`) has no production caller. Decision 35(f) assigns the verb to lane I as a product admin CLI verb: a hunk in `admin.rs` whose body is `publish_acceptance`.
- **The harness has no D9 pieces.** The S8 harness (`deploy/azure-container-apps/ha/*.ps1`) has no D9 candidate assembler and no D9-produce drv step, and no producer-policy document exists yet.

**Why it matters.** This is the longest remaining pole to S8 live. The coordinator needs one decision-ready design, rules on it once, and then dispatches parallel implementation packets.

## 1. Read first (all at the base)

- **The PRD** `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md`: decisions 33, 34 (especially 34(c), the D9 acceptance interface), 35 (a)-(h) and 36.
- **`dd009-e7-scope.md`:**
  - section 2, lane I's files and hunks (about line 71);
  - section 4, the D9 and C4 rulings (about lines 225-636);
  - sections 10-12: S5's `connect`, the staged claim, and the G view.
- **`dd009-e7-g.md`:** G's frozen wire, its behavioural contract, and the table "Finalized LiveBindings contract for lane I". That table is the bar: do not weaken a row.
- **`pool-briefs/report-879c99a7-c4-d9.md`** (on this branch): the adopted merge report.
  - Section 6: the D9 schema, the admin verb (6.2) and the every-invocation rules (6.3).
  - Section 7: the S8 drv-step ordering.
  - Decision 35(h) adopts section 7 with two changes: w1 is dropped, and the step-8 capability-witness stop applies only to a product-path witness, not to w0 or drv.
- **Product code:**
  - `failover_suffix/qualification.rs`: the wire at :225-380, `LiveBindings` at :394-449, and publish, read and verify at :514-700.
  - `tenant_provisioning/trusted_invocation.rs`: `connect`, the operations and evidence pairs, and the G view.
  - `tenant_provisioning/no_reader_sources.rs`: B's C4 packets and `verify_campaign_c4`.
  - `tenant_provisioning/seed/no_readers_authorization.rs:1106`: `verify_no_readers_authorization` (WP-B1).
  - `writer_authority/image/capacity.rs:93`: `CapacityFile::parse`. Also `writer_authority/image/probe.rs`, S2's probe.
  - `writer_authority/disposable.rs`, `writer_attempt.rs` and `src/bin/vlite-server.rs`: S2's startup, capacity check and claim receipt (`{prefix}writer-attempts/v1/e-{E:020}/claim.json`).
  - `writer_fence.rs`: S3's admission and first-head receipt.
  - `reader_apply/closure/production.rs`: K3 (CR-S4-1).
  - `tenant_provisioning/campaign_binding.rs`: the `campaign-binding` verb, which prints the binding's product half.
- **Harness:**
  - `deploy/azure-container-apps/ha/qualify-disposable-writer.ps1`, plus `s8-driver-steps.ps1`, `s8-plan-commands.ps1`, `s8-evidence-store.ps1`, `s8-capacity.ps1`, `s8-c4-evidence.ps1`, `s8-log-channel.ps1`, `s8-arm-transport.ps1` and `s8-secrets.ps1`;
  - `dd009-s8-readiness.md`, `dd009-s8-capacity.md`, `dd009-s8-c4-evidence.md`, `dd009-s8-protocol.md` and `dd009-s8-safety.md`.

## 2. Fixed constraints (coordinator rulings; do not reopen)

1. **No new dependencies.** `Cargo.toml` and `Cargo.lock` stay unchanged. The harness stays compatible with PowerShell 7.2+ and Windows PowerShell 5.1 wherever it is today, and uses no modules.
2. **No ARM or GitHub calls from the product** (35(e)). Its only remote I/O is the existing `ObjectStore` (Azure Blob or Azurite) and the Entra token acquisition it already does.
3. **Authenticity in v1 is protected create-only retention**, written only by the run actor (35(e)). There are no signatures and no self-issued keys.
4. **Policy is a canonical document committed at a landed HA SHA** (35(g)).
   - Ruling D4: the CI child drafts `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-producer-policy.json`, with schema `vlite.s8-producer-policy/1` in canonical RFC 8785/JCS form.
   - The coordinator approves it by landing it on HA, and the live run refuses without it.
   - D9 never approves its own producer.
5. **Domain.** Only `s8-campaign` plus the exact RG resource ID. Anything else refuses, so general production stays `qualification_missing`.
6. **G is the bar.** G's wire and its four functions are frozen, and G's finalized `LiveBindings` table is the standard.
   - If a row can't be met honestly in v1, say so, and propose the narrowest honest outcome: that reader keeps refusing, and S8 records Pending or NOT PASSED for it.
   - Never propose a weaker check, or a flag, environment variable, default or fixture that waives or grants qualification.
7. **Where the verbs run.** The `work` verb and the D9 verb run inside drv-step ACA jobs. These are separate containers from the successor writer w0, built from the same image `vlite-s8:<candidateSha>`. The product can't observe its own image digest from inside the container.
8. **Scope of this task.** Gates stay NOT PASSED. This task runs nothing on Azure and changes no code.

## 3. Task A: the product half (the eight readers and the D9 verb)

**For each of the eight refusing readers, give:**
- **(a) Its v1 authentic source.** Separate what the process observes now from what it reads from protected retention. Name the artifact, its schema and fields, and who writes it.
- **(b) The check,** with its refusal code and HTTP status.
- **(c) Code sites.**
  - The existing code to reuse, by file:line.
  - The new code sites. Prefer a new file, for example `tenant_provisioning/d9_readers/<reader>.rs`, with a one-line delegation in `trusted_invocation.rs`.
  - List every existing file you'd touch.
- **(d) Tests and mutants.** RED-first tests, and named mutants, each with its killing assertion.
- **(e) What it needs from the harness.** The harness-produced artifacts it depends on, by name and fields. This is the hand-off to Task B.

**Answer each of these explicitly:**
- **A1, `runtime()`.**
  - The image digest can't be observed inside the container, but `binary_sha256` can be (the SHA-256 of `std::env::current_exe()`).
  - Is this an honest reading of G's row: "the binary is observed; the image digest is bound through the run actor's retained phase-1 image receipt, which maps the image digest to the executable SHA-256 and the platform (report section 7, step 2)"?
  - In a drv job, what is `platform.filesystem` observed from?
- **A2, `capacity_file()` and `verify_capacity()`.**
  - `work` runs in a drv job, not in w0. Where can the drv job authentically get "the successor's admitted capacity file" and its "fresh actual-volume sample"? Candidates: S2's startup or claim evidence in the authority store (`writer-attempts/v1`), or the capacity file the run actor retained. Or is it neither?
  - If neither exists, what is the smallest S2-owned evidence that would make it so? It would be published create-only by w0 at startup.
- **A3, `acceptance_provenance()`.**
  - What does "authenticated publisher and protected create-only retention, including revocation" mean on Azure Blob in v1, with no new dependencies? Consider the ETag, create-only writes, the container ACL and RBAC that the run actor's grant ledger records, and an immutability policy.
  - What can the product actually verify itself?
- **A4, `authorize()`.**
  - How does the verb learn which principal actually authenticated? For example, the `oid` and `appid` claims of the managed-identity access token it obtained itself; self-observation needs no signature check.
  - How does the binary get the committed policy in a way that is "independently committed"? Options: `include_bytes!` of the policy file at build time, or a retained copy checked against a digest compiled into the binary.
    - Consider the Docker build-context allowlist: `.dockerignore` starts with `**`, and `tests/docker_build_inputs.py` checks the test stage.
    - Also consider the guard in `measure.test.ps1` that mirrors source-stage COPYs.
  - How are revocation and campaign status handled in v1?
- **A5, `verify_prerequisite()`.**
  - What is "an accepted S2 C, S3 B2 or CR-S4-1 capability with protected approval provenance" in v1?
  - The binary embeds no commit SHA today: there is no `env!` of a git SHA, though `build.rs` exists.
  - Options:
    - the policy lists accepted capabilities (kind, protocol, implementation commit, evidence digest);
    - protocol constants are compiled into the binary;
    - an ancestry check on `candidate_commit`.
  - Recommend one.
- **A6, `verify_s7()`.**
  - The product can't call GitHub. What does it check over the retained S7 result?
  - How is `required_cases_sha256` defined, and where does the required case list live (compiled in, or in the policy)?
- **A7, `verify_wp_b1()`.** Give the exact call into `verify_no_readers_authorization`, and its inputs from the authentic seed-origin chain.
- **A8, the D9 acceptance verb.**
  - Its CLI name and flags. Match the existing `tenant-deployment` verbs in `tenant_provisioning/admin.rs` and `src/bin/vlite-server.rs`.
  - The ordered transaction from report section 6.2, mapped onto `publish_acceptance`.
  - Its outcomes and status codes.
  - How the `publication_verification` receipt is produced.
  - The minimal `admin.rs` hunk, with the body in a new file.
- **A9, packets.**
  - At most 5 implementation packets, each with an exclusive write scope. No two packets write the same file, except that each may own one named delegation line in `trusted_invocation.rs`, which S5 integrates.
  - Give the dependency order and inferred hours.

## 4. Task B: the harness half (candidate production)

- **B1, every field's producer.** This covers every `D9Candidate` field (`qualification.rs:328-345`) and the nested types: `CampaignBinding` (:235-253), `CapacityEvidence`, `S7Evidence`, `Prerequisite` and `C4Reference`. For each field, give:
  - the harness step that produces it, and the existing function it comes from (name and file);
  - the retained artifact's name and schema;
  - when it happens in the S8 sequence (report section 7, as amended by 35(h));
  - how the run actor retains it create-only in the evidence container.
- **B2, the D9-produce drv step.**
  - The job is pre-created. Per the h-wiring rulings, runtime values go only in the start's override arguments, never in the job body.
  - Specify:
    - the job;
    - its fixed request locator;
    - how it invokes Task A's verb;
    - what it retains: the response, the acceptance bytes and revision, and `publication_verification`.
- **B3, S7 evidence.**
  - How the run actor obtains immutable CI provenance for the ha-azurite and lib jobs at `candidateSha`. Use the gh API for the run, attempt, job, conclusion, `head_sha`, and the workflow path and commit; also capture the per-target test result lines and the ignored counts.
  - What is retained.
  - The required case list.
- **B4, the producer-policy document** (`vlite.s8-producer-policy/1`).
  - Propose its content:
    - the producers: script blob SHAs at a landed HA SHA;
    - the acceptor policy: principal, verb, RG and run;
    - the accepted prerequisite capabilities;
    - the required S7 cases.
  - Or argue for splitting it.
  - Keep "D9 never approves its own producer".
- **B5, sequencing with the CI child's queue.**
  - The current queue: h-wiring HW1 and HW2, then the rehearsal slice, then the producer-policy document, then the rehearsal (live, labelled a rehearsal, never evidence), then S8 live.
  - Where do the D9 step and the candidate assembly slot in?
  - What must the rehearsal exercise, and what must exist before S8 live?
- **B6, packets for the harness.**
  - Exclusive files, order, and inferred hours.
  - Mutants per packet, in the style of the `s8-*.test.ps1` suites (pwsh and 5.1).

## 5. Task C: integration (depends on A and B)

- **C1.** One table: candidate field → producer (B) → reader or check (A) → the refusal if it is absent.
- **C2.** Every contradiction between A and B, each resolved, with the reason.
- **C3.** A numbered decision list for the coordinator: each decision with its options, a recommendation and the consequences. Mark which ones block implementation.
- **C4.** A dispatch plan:
  - the product and harness packets, with exclusive scopes and their order;
  - what can start immediately on this base, and what waits.
- **C5.** Honest residuals: which S8 rows and gates stay NOT PASSED or Pending even after all of this.

## 6. Report rules

- Cite file:line at the base for every code claim, and label inferences as inferences.
- No code changes, no Azure, and no network beyond reading this repository.
- Keep each report under about 6,000 words. Prefer tables.
