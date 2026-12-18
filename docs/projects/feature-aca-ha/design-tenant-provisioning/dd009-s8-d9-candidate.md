# DD-009 S8 D9 candidate (B-D9 assembler)

Implements the first half of decision 41's packet B-D9, `deploy/azure-container-apps/ha/s8-d9-candidate.ps1`. It
composes the `vlite.dd009-d9-candidate/1` record (G's `D9Candidate`, `qualification.rs`) from the harness producers'
outputs. It checks every rule G checks without a live read, and returns the candidate's canonical bytes, G's
candidate digest and G's acceptance key. The key's hex stem is the `d9` request's `idempotency_key`
([`dd009-d9-v1-values.md`](dd009-d9-v1-values.md), section C). It reads and retains nothing: the D9 step retains the
bytes, publishes the request and starts the job.

## Contract

- **`Get-VLiteS8D9FramedHash -Fields <byte arrays>`** is G's `framed_hash`: the SHA-256 over each field's length as
  a big-endian u64, then its bytes.
- **`Get-VLiteS8D9AcceptanceKey -Binding <binding>`** is G's `acceptance_key`: `dd009-d9/acceptances/<hex>.json`,
  framing the key's domain (`vlite.dd009-d9-acceptance-key/1`), `s8-campaign`, the RG, the run, the installation,
  scope, tenant and lineage, then the authority and operations roots as canonical bytes. The candidate, its evidence
  and its build are not in it. G frames each string's UTF-8 bytes, so a field that isn't a printable-ASCII string is
  refused here rather than given a key with `?` in its place (the roots' canonical bytes refuse such text already).
- **`New-VLiteS8D9Candidate`** takes the binding, the archive target's reference, the capacity references, the S7
  evidence, the three prerequisites, WP-B1's evidence, the C4 references, the acceptor policy's reference with W1b's
  bytes, W1a's bytes, the validity window and a clock. Before it builds anything, it checks:
  - **W1b:** as the producers read it (C(policy), the three capabilities in G's order with their compiled
    protocols), with its `resource_group_id`; and as G decodes it, its closed `AcceptorPolicy` (`policy.rs`,
    `deny_unknown_fields`): exactly its 12 members (`schema`, `status`, `domain`, `repository`, `resource_group_id`,
    `run_actor`, `acceptor`, `capacity`, `s7`, `capabilities`, `controls`, `locators`), each under its exact name,
    compared ordinally over the decoded map's own keys (`acceptor policy members`);
  - **the binding:** C4's closed shape and formats, with the harness's own subscription and RG, which is W1b's;
    G's restricted profile (strings of at most 4096 printable-ASCII characters); and G's store prefixes (ending in
    `/`, not absolute, no `\`, `.` or `..` segment);
  - **every artifact reference:** G's `check_artifact_ref` (`objects/<raw SHA-256>`, 1 byte to 1 MiB, a media type
    and a revision): the plans, the incarnations, the archive target, the capacity triple, S7's result, the
    prerequisites' W2s, WP-B1, the foundation and both policies;
  - **the archive target** is the binding's: its `raw_sha256` is the binding's archive-target digest (G's
    `verify_target`);
  - **S7:** G's checks (the repository, `success`, expected = passed > 0, none failed or ignored, nonzero IDs), with
    W1b's S7 job and required-case digest, and the candidate commit as its implementation commit (P3's
    `verify_s7_result` holds W2's `head_sha` to both). The harness also requires `workflow_commit` to be the
    candidate commit, its own rule: G checks only that it is 40 hex characters, and P3 compares it with W2's workflow
    commit. S7 is dispatched at the candidate commit, so both are that commit;
  - **the prerequisites:** G's three kinds in G's order at the candidate commit, with the compiled protocols and
    evidence that is a W2 reference alone (P4 ruling 1);
  - **WP-B1:** the approval digest `vlite.wp-b1-approval/1`;
  - **C4:** the foundation's labelled digests, the binding digest recomputed over this exact binding (B's
    `vlite.s8-c4-binding/1`), and W1a's exact bytes as `producer_policy_approval`;
  - **the acceptor policy:** W1b's exact bytes, as `application/json`;
  - **the validity window:** `valid_from <= now < expires`, as safe integers.

  It returns the candidate (decoded from its bytes), `bytes`, `digest` (`{algorithm: "sha256", domain:
  "vlite.dd009-d9-candidate/1", value}`), `acceptance_key` and `idempotency_key`.

W1b's `status` is not checked: a draft policy still assembles, and G refuses it at D9 (`policy status`). That is how
a rehearsal under a draft policy reaches G. W1b's members must all be there, but the values of `capacity`,
`run_actor`, `acceptor`, `controls` and `locators` are G's checks. Refusals throw `s8_d9_candidate_refused: <rule>`.

## The cross-implementation vectors

[`candidate_vectors.json`](../../../../src/server/tenant_provisioning/d9_readers/candidate_vectors.json), beside the
product's readers, holds two vectors originally computed at HA batch 57 (`92be4e32`). ITEM-035 refreshed the
harness fixture only:
- **`product_fixture`:** G's own `scoped_candidate()`, its canonical bytes, `candidate_digest`, `acceptance_key` and
  B's binding digest. The suite recomputes all three from the bytes with the harness's functions.
- **`harness_fixture`:** the suite's own candidate, assembled by the harness, with its exact bytes (`candidate`). The
  product decoded those bytes with `decode::<D9Candidate>` (strict, canonical), passed them through `check_binding`,
  and computed the digest, the key and B's binding digest that the suite pins. The suite compares its bytes with
  `candidate` exactly. `-WriteVectors` writes `candidate` only when the bytes hash to the product's `raw_sha256` at
  its `byte_length`; it never writes the product's values.
  - The old 856-byte, six-member synthetic policy is now a refusal case. The replacement is 1,436 bytes.
    A scratch Rust test on `ad2c8872` decoded the new 9,037-byte candidate with `decode_candidate`, checked
    that only the `acceptor_policy` reference changed and verified the same `acceptance_key`. It computed
    the length, raw SHA-256 and framed digest before `-WriteVectors` wrote the assembler's unmodified bytes.

S3's Rust test, which lands separately, reads the file with `include_str!` and runs both fixtures through G's real
`decode_candidate` and `acceptance_key`.

## Executed offline evidence (2026-12-04)

Pwsh 7.6 and Windows PowerShell 5.1, on `9523333a` with W3's residual check, then with S3's review (the committed
bytes, the vectors beside their reader and the key's printable-ASCII fields):
- **`s8-d9-candidate.test.ps1`: 160 checks on both shells.**
  - G's own fixture (`product_fixture`): its canonical bytes re-encode exactly, and the harness's framed hash gives
    the product's candidate digest, acceptance key and binding digest. The framed hash's empty field and its u64
    big-endian lengths are pinned directly.
  - The fixture candidate (`harness_fixture`): its exact bytes, equal to the committed `candidate`, its length, G's
    candidate digest, acceptance key and B's binding digest, all as the product computed them; the idempotency key
    is the key's stem, from the binding alone too; the closed literals; every part is its input, unchanged and in
    order; the validity window's edges.
  - G's acceptance key: unchanged by the build, the plans or the evidence (while the candidate digest changes), and
    changed by each of the tenant, run, lineage, installation, scope, authority root and operations root; a
    character moved between the installation and the scope changes it. A key field that isn't a printable-ASCII
    string refuses: an accented letter, U+200B, a tab or a number in the installation, and an accented letter in the
    scope, tenant, lineage, RG and run.
  - W1b: absent, with a trailing LF, without its RG, with its capabilities out of G's order, for another RG, and an
    acceptor-policy reference naming other bytes, another media type or another length.
  - The binding: a member missing or extra, another domain, RG or subscription, an uppercase run, a short tenant, a
    lineage that isn't hex, an empty installation, a principal in another directory, an identity in another RG, a
    client ID that isn't a GUID, another endpoint, an image digest without `sha256:`, another OS, another target
    digest protocol, a string past 4096 characters, a non-ASCII character; each store's prefix without `/`,
    absolute, with `..`, `.` or `\`, or `..` alone; a plan of 0 bytes or past 1 MiB, an incarnation past 1 MiB.
  - The archive target and capacity: another target, a target off its content address, none; capacity with a
    reference missing or extra, an empty file, a record without its revision, an uppercase digest.
  - S7: another repository, a failed job, no case, a case not passed, a failed or ignored case, run or attempt 0, a
    job ID that is text, a run past 2^53-1, an extra member, no or an empty result, a member under another case;
    another implementation or workflow commit; another job or other cases than W1b's.
  - The prerequisites: two, four or none; s3-b2 first; cr-s4-1 before s3-b2; another implementation or protocol; a
    `semantic_digest`; an extra member; an empty W2; another kind in s2-c's place with s2-c's protocol; a record
    that isn't an object.
  - WP-B1: another protocol, an uppercase digest, no approval digest, an extra member or digest member, an invalid
    authorization reference.
  - C4: no or an empty foundation, a foundation digest of another domain, a binding digest of another algorithm or
    domain, an extra member; another binding's digest, and a binding changed after its foundation; another producer
    policy, W1a as text, and no W1a.
  - The validity window: now before it starts or when it expires, an empty window, a negative or fractional start,
    an end given as text or past 2^53-1; a clock that throws, returns two values, returns 0 or returns text.
  - The committed W1b assembles as the acceptor policy, whatever its status (the draft when this was written; approved
    since HA batch 73), with the S7 job and required-case digest it names,
    and the policy is not in the key.
- **Red:** against a stub module whose functions return nothing, both shells fail at
  `product fixture: G's acceptance key`.
- **Mutants:** 31 and a comment-only control, each run in its own process by `-Mutants`. All are killed on both
  shells, and the control survives. They break the framed hash's byte order, the key's domain, field order, stem or
  printable-ASCII fields, the closed-member check or its ordinal names, each artifact rule, the policy's bytes and
  media type, the store prefixes, the binding's profile, RG and artifacts, the target digest, each S7 rule, the
  prerequisites' order, commit and evidence, WP-B1's protocol, the C4 binding digest and foundation domain, and the
  window's edges.
  - The count half of the closed-member check was tried too and is equivalent, so it is not in the table: every
    member is also checked by its own rule, so a missing one refuses either way.

## Executed offline evidence: ITEM-035, W1b's closed shape (2026-12-18)

The old assembler accepted the six-member fixture. With the fix, both pwsh 7.6.11 and Windows PowerShell 5.1
passed 192 checks, including the unchanged compiled W1b, a draft, every missing member, an extra member,
same-count substitutions, case changes, shadowing names and the single key `controls,domain`. That last key
would match a comma-joined list of sorted names. The test compares the expected names against `AcceptorPolicy`
in `policy.rs`. Neither the synthetic policy nor the draft grants approval.

Both shells also passed D9 step (821), ordinal (232), composition with the complete fixture (475), producer
policy (275), acceptor policy (90) and plan commands (114). The 101 Rust D9 reader tests included both
cross-language vectors. Regenerating W1a changed only the campaign and D9 assembler blob IDs; a live run
still requires the corresponding approved policy.

## Not in it

- **The D9 step (`s8-d9-step.ps1`):** the candidate's retention, the `d9` request (W6), the pre-created job's start
  and the outcome. It waits for B-HW's pre-created jobs.
- **The live checks:** G's `runtime`, `capacity_file`, `verify_capacity`, `verify_s7`, `verify_prerequisite`,
  `verify_wp_b1`, `authorize` and the controls read the store and the running binary.
