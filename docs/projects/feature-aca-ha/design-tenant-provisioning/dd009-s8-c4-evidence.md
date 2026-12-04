# DD-009 S8 C4 evidence wire contract

**Production C4: NOT PASSED.** This is an offline, synthetic-model collector and
packet builder, not campaign authorization. Decision 35's predicate,
`no-legitimate-unretained-reader/1`, covers product-issued or deployment-configured
reader paths in the exact S8 resource group. Protocol participants are w0, gw,
drv and the authenticated run actor. Inherited subscription, management-group
and root principals are bypass principals: enumerated, not exempted by omission,
but outside this trust boundary. Their raw enumeration stays outside the
repository. A synthetic CANDIDATE does not establish historical absence.

## Entry points

Dot-source `deploy/azure-container-apps/ha/s8-c4-evidence.ps1`. It imports the
existing qualification helpers without invoking the harness main block.
Every new function has the `VLiteS8C4` prefix.

`Invoke-VLiteS8C4Collect $State $Expected` returns `data`, ordered `scans`,
`artifacts` (raw-hash to byte-array), and UTC observation bounds.
`Test-VLiteS8C4 $Observations $Expected $LedgerRecords` returns
`@{ result; findings; bypass }`.

The explicit Expected map contains `runId`, `subscriptionId`, `resourceGroupId`,
`directoryId`, `accountId`, `archiveContainerId`, `evidenceContainerId`,
`containerIds`, `identities={w0,gw,drv}`, `apps={w0,gw}`, `jobs`, plan-shaped
`grants`, `imageDigest`, `binarySha256`, `candidateCommit`, `harnessCommit`,
`templates`, `runActorObjectId`, and baseline resource-ID array `originals`.
`templates` maps workload IDs to `Get-VLiteS8C4Projection` results. The image
repository and login server are derived from the existing pinned S8 helpers.
LedgerRecords are the latest records returned by `Read-VLiteS8Ledger`, not a
replacement for its validated, original JSONL bytes.

Builders take positional arguments:

```text
New-VLiteS8C4Foundation State Expected LedgerRecords LedgerBytes PolicyApproval
New-VLiteS8C4Live State Expected LedgerRecords LedgerBytes Foundation Stage
```

They return `Bytes`, raw `Sha256`, semantic `Digest`, and `Artifacts`, with
protected-only `Bypass` and local `RunResourceIds` bookkeeping. Live repeats
collection, compares the complete binding, requires an exact foundation ledger
byte prefix and a nondecreasing record count, and generates 16 CSPRNG bytes for
each invocation ID. PolicyApproval is an owner-supplied committed artifact ref.
Unavailable principal readback cannot produce a binding; building then throws
`s8_c4_refused: binding-identity` rather than inventing a principal.

## GET-only scans

Let RG be the exact `$script:VLiteS8Root`, SUB its pinned subscription,
A the exact account, C an exact expected container, U an exact UAMI, P its
principal GUID, W an app, J a job, and G a lowercase role-definition GUID.
IDs are validated before sending; role definitions are fetched once per G.
No Graph, data-plane, secrets, keys, SAS, execution or write call is made.

| Path before query | API | Purpose |
|---|---|---|
| `RG/resources` | 2021-04-01 | Resource superset, identities and w1 detection |
| `A` | 2023-05-01 | Required account posture |
| `A/blobServices/default/containers`, exact `C` | 2023-05-01 | Exact container set and public access |
| `C/providers/Microsoft.Authorization/roleAssignments` | 2022-04-01 | Container inheritance, `atScope()` filter |
| `RG/providers/Microsoft.Authorization/roleAssignments` | 2022-04-01 | Unfiltered assignments above, at and below RG |
| `RG/providers/Microsoft.Authorization/roleEligibilityScheduleInstances` | 2020-10-01 | Eligibility, `atScope()` filter |
| `A/localUsers` | 2023-05-01 | Empty local-user set |
| exact `U`, `U/federatedIdentityCredentials` | 2023-01-31 | Principal/client/directory and federation |
| `SUB/providers/Microsoft.Authorization/roleAssignments` | 2022-04-01 | `principalId eq 'P'`, each protocol UAMI |
| `RG/providers/Microsoft.App/containerApps`, `RG/providers/Microsoft.App/jobs` | 2024-03-01 | All RG workloads and identity attachments |
| `W/revisions`, `J/executions` | 2024-03-01 | Every retained template, not just current |
| `SUB/providers/Microsoft.Authorization/roleDefinitions/G` | 2022-04-01 | Permission expansion, never role-name inference |

Every query starts with `api-version`; filters use `&%24filter=` and one
`EscapeDataString` encoding. Collection follows table order, with each container's
exact GET followed by its assignment list; identities and child workloads expand
earlier results. Containers, identities, workloads and role GUIDs expand in
ordinal order. Existing account/container/principal path builders are called.
Every send, list and document passes through the existing transport helpers,
behind a plain GET-only `@{ Send = scriptblock }`; the write transport closure
is never constructed. The optional live sender is wrapped before any send.

Paging preserves endpoint, API and filter; only `$skiptoken` may be added.
Loops, changed queries, malformed bodies/items, duplicate IDs, non-200s
(including 403 and required 404), over 50 pages or a response over 16 MiB make
the scan incomplete. Failed scans retain their error in local observations;
absence is not inferred from them. An unresolved role definition is Unknown.
Only definitions needed exclusively for bypass enumeration may remain
unavailable without making the baseline incomplete; their scan still records
`incomplete` and their bypass row records `Unknown`.

Account Shared Key and public access must explicitly be Boolean false.
`isLocalUserEnabled`, `isSftpEnabled`, `isHnsEnabled` must be false or absent;
explicit null is not false. These three optional `2023-05-01` properties are
allowed to be omitted for an unconfigured account. The fixture omits all three;
no actual provider-default omission has been observed or claimed. Local users
must be empty, all expected containers must exist with `publicAccess:"None"`,
and no additional container is admitted.

## Classification and evaluation

ARM wildcards are case-insensitive, with only `*` interpreted as wildcard.
Each permission block applies its own exclusions; blocks are unioned.
Blob `.../containers/blobs/read` gives DirectRead, and `.../blobs/write`
independently sets `write:true`. Actions covering storage-account write,
listKeys, listAccountSas, listServiceSas, blob-service generateUserDelegationKey,
or roleAssignments/write give CanObtainRead. DirectRead takes precedence;
otherwise use CanObtainRead, None, or Unknown for malformed/unresolved roles.
Conditions never lower capability. Their exact UTF-8 bytes get a raw SHA-256;
the bypass row uses `conditionSha256:""` when unconditional.

Confirmed grants must match ID, scope, role and resolved principal, without a
condition. Protocol principal inventories must equal their ledger grants;
run's ledgered evidence-container Contributor grant is not a UAMI grant.
No federation, w1, reader configuration, extra identity attachment, unadmitted
workload or gw archive grant is admitted. Only run may write evidence among
protocol participants. Projections preserve init/main container order, name,
image, command, args, sorted env names, sorted `(name,path)` mounts and sorted
`(name,storageType)` volumes. Executions compare exposed fields only.

The finding-code set is closed:

| Disposition | Codes |
|---|---|
| pending | `c4_ledger_unsettled`, `c4_scan_incomplete`, `c4_role_unknown` |
| refuse | `c4_unledgered_assignment`, `c4_unledgered_eligibility`, `c4_grant_mismatch`, `c4_reader_configuration`, `c4_w1_present`, `c4_protocol_identity_extra_grant`, `c4_protocol_identity_federated`, `c4_identity_attachment`, `c4_gw_archive_grant`, `c4_template_drift`, `c4_image_drift`, `c4_unadmitted_workload`, `c4_storage_posture`, `c4_evidence_writer` |

A finding is `{code,disposition,subject}`. Subjects are ARM IDs, principal GUIDs
or scan kinds, never display names. Any refuse produces REFUSED; otherwise
any pending produces INCOMPLETE; otherwise CANDIDATE. Builder-only refusals
include `c4_binding_mismatch`, `c4_ledger_rewritten`, and `stage` (including a
missing/nonpositive suffix fence), prefixed by `s8_c4_refused: `.

## Canonical bytes and exact schemas

All shown fields are required; all objects recursively reject unknown,
duplicate and case-alias keys. Strings/keys are printable ASCII. SafeUInt is an
int/long in `[0,9007199254740991]`; Boolean is distinct. No null, float, decimal,
negative, exponent, BOM or noncanonical JSON spelling is admitted. Canonical
JSON is UTF-8 without newline, with ordinal keys, delegated to the ledger
serializer. Array order is significant. Hash is 64 lowercase hex; commits
are 40 lowercase hex; GUIDs and binding ARM IDs are lowercase; RunId is 12 hex.
Times are actual UTC `yyyy-MM-ddTHH:mm:ssZ` with from <= to.

```text
ArtifactRef = {name:"objects/"+raw_sha256, raw_sha256:Hash,
 byte_length:SafeUInt, media_type:"application/json"|"application/x-ndjson"|"text/plain"}
Principal = {directory_id:GUID, object_id:GUID}
WorkloadPrincipal = {principal:Principal, client_id:GUID, resource_id:ArmId}
Binding = {domain:"s8-campaign", resource_group_id:ArmId, subscription_id:GUID,
 directory_id:GUID, run_id:RunId, account_id:ArmId, archive_container_id:ArmId,
 evidence_container_id:ArmId, image_digest:"sha256:"+Hash, binary_sha256:Hash,
 candidate_commit:Commit, harness_commit:Commit,
 principals:{drv:WorkloadPrincipal, gw:WorkloadPrincipal, run:Principal, w0:WorkloadPrincipal}}
Scan = {kind:String, request_sha256:Hash, pages:[ArtifactRef],
 status:"complete"|"incomplete"}
Finding = {code:ClosedCode, disposition:"refuse"|"pending", subject:Subject}
BypassSummary = {digest:Hash, nonempty:Boolean}
Stage = {kind:"seed-preflight", seed_intent:ArtifactRef, seed_receipt:ArtifactRef}
      | {kind:"suffix-live", operation_id:String, attempt_id:String,
         fence:SafeUIntPositive, reservation:ArtifactRef}
Foundation = {schema:"vlite.s8-c4-foundation/1",
 predicate:"no-legitimate-unretained-reader/1", binding:Binding, binding_digest:Hash,
 producer_policy_approval:ArtifactRef, ledger:ArtifactRef, ledger_records:SafeUInt,
 scans:[Scan], bypass:BypassSummary, observed_from:Time, observed_to:Time,
 result:"CANDIDATE"|"REFUSED"|"INCOMPLETE", findings:[Finding]}
Live = {schema:"vlite.s8-c4-live/1", predicate:"no-legitimate-unretained-reader/1",
 foundation:ArtifactRef, foundation_digest:Hash, binding_digest:Hash,
 invocation_id:Hex32, stage:Stage, ledger:ArtifactRef, ledger_records:SafeUInt,
 scans:[Scan], bypass:BypassSummary, observed_from:Time, observed_to:Time,
 result:"CANDIDATE"|"REFUSED"|"INCOMPLETE", findings:[Finding]}
```

Stage operation/attempt strings match `[A-Za-z0-9._-]{1,128}`. Scan kinds are
`resources`, `account`, `containers`, `rg-assignments`, `eligibility`,
`local-users`, `apps`, `jobs`, or `container:ID`, `container-assignments:ID`,
`identity:ID`, `federation:ID`, `principal-assignments:ID`, `revisions:ID`,
`executions:ID`, `role-definition:ID`, with lowercase subscription ARM IDs.
Scans sort by kind; findings by `(code,subject)`; pages retain ordinal request
order. A request artifact is canonical `{method:"GET",path:ExactRelativePath}`;
`request_sha256` names the first request. Every page request and response is
also in the artifact map. `ConvertFrom-VLiteS8C4Packet` checks canonical bytes,
closed shapes, ordering, foundation binding digest and result consistency.
It is a parser, not packet B's authenticity/coverage verifier.

```text
frame(b) = u64_big_endian(byte_length(b)) || b
H(domain,b) = lowercase_hex(SHA256(frame(UTF8(domain)) || frame(b)))
binding_digest = H("vlite.s8-c4-binding/1", C(binding))
foundation Digest = H("vlite.s8-c4-foundation/1", C(foundation))
live Digest = H("vlite.s8-c4-live/1", C(live))
bypass.digest = H("vlite.s8-c4-bypass/1", C(bypass_rows))
Sha256/raw_sha256 = SHA256(exact artifact bytes), without domain/framing
```

The independent .NET test vector frames `test` and `abc` with lengths 4 and 3:
`0000000000000004746573740000000000000003616263`.
Its SHA-256 is
`c47a230abe5a4fb0bb509492d2c8118a4991dc96dfde58dce8a3459621719552`.
The test pins that literal and computes SHA-256 directly over the explicit bytes,
independently of the production framing routine.

Protected bypass rows are `{principalId,principalType,roleDefinitionId,scope,
conditional,conditionSha256,capability,write}`, sorted by
`(principalId,roleDefinitionId,scope)` with condition hash/assignment ID tie
breakers. Duplicate source scans collapse by assignment ID; distinct assignments
and eligibility instances retain separate rows. No bypass row is in a packet.

## Retention and packet B

`Save-VLiteS8C4Evidence Evidence Directory` writes create-only `packet.json`,
`objects/<raw hash>` and protected `bypass.json`, flushes and checks exact
readback hashes. The directory must be outside the checkout, without reparse
ancestors. The owner must publish create-only with exact readback in protected
storage; this local writer does not establish Azure retention.
`Format-VLiteS8C4Summary Evidence` emits result, finding codes, run-resource ARM
subjects, raw/semantic/binding/bypass digests and bypass nonempty, never a bypass
principal, principal type, role name or count.

Packet B never calls ARM. It must derive the expected domain and complete scan
matrix independently, resolve and authenticate protected artifacts/policy,
check raw hashes/lengths and semantic domains, replay pages and ledger facts,
compare foundation/live bindings and exact ledger prefix, validate the actual
stage/fence, enforce trusted freshness and journal single use of invocation_id.
It re-checks custody, routes, WP-B1 and the B3 reload itself on every producer
call. A parsed CANDIDATE, a self-issued signature, or an empty B3 scan is not C4.
There is no SignedC4 envelope in this version.

Residuals remain: bypass readers and their group members, denies not consulted
(never used to clear an allow), limited execution-history retention, out-of-band
copies, other RGs, and later mutation between/after snapshots. No ARM listing
proves historical credential absence, no hostile binary/process, atomic IAM
exclusion or inaccessible old-volume closure.

## Executed evidence and deviations

Red first: both requested shells failed at test line 3 because
`s8-c4-evidence.ps1` did not exist, exit 1. No commit was made: the peer's explicit
no-commit instruction overrides the brief's request to commit the red tests.

Green: `pwsh -NoProfile -File deploy\azure-container-apps\ha\s8-c4-evidence.test.ps1`
and `powershell.exe -NoProfile -ExecutionPolicy Bypass -File
deploy\azure-container-apps\ha\s8-c4-evidence.test.ps1` each passed **128 checks**.
Both shells passed the unchanged transport (323), scenarios (584) and writer
qualification (2053) checks. The writer suite initially failed an existing
checkout-alias assertion: Git reported the Q: checkout while PSScriptRoot used
the C: alias. Invoking the unchanged suite through Git's canonical checkout
path passed on both shells; no existing file was edited.

`python tests\release_docs.py` passed (15 pages/READMEs);
`python tests\agent_docs.py` passed; `python tests\content_budget.py` passed
(all 10 budgets); `git diff --check` passed.

Mutation mode is reproducible with either shell's normal suite command plus
`-Mutants`. It copies PowerShell fixtures into a unique external scratch tree,
applies one named source mutation per copy, rejects parser-error kills, and
removes the tree in finally. C00 is the unchanged control.
Both shells produced **26/26 expected outcomes: 25 mutants killed, one control
survived**. The Windows PowerShell campaign began with 123 base checks; the
PowerShell 7 hardening replay began with 127. The final normal runs above include
the additional scalar-type and malformed-source assertions (128 each).

| Mutant | Killing check |
|---|---|
| C00 | Control survives the full suite |
| C01 | `non-GET` refusal and zero sends |
| C02 | Missing `c4_unledgered_assignment/refuse` |
| C03 | Baseline must remain CANDIDATE despite inherited readers |
| C04 | Earlier revision reader configuration is inspected |
| C05 | Execution override yields `c4_template_drift/refuse` |
| C06 | Second w0 attachment yields `c4_identity_attachment/refuse` |
| C07 | Null Shared Key yields `c4_storage_posture/refuse` |
| C08 | Local user yields `c4_storage_posture/refuse` |
| C09 | Public container yields `c4_storage_posture/refuse` |
| C10 | All four bypass rows, including later pages, are retained |
| C11 | HTTP 403 yields `c4_scan_incomplete/pending` |
| C12 | w1 yields `c4_w1_present/refuse` |
| C13 | Wrong image yields `c4_image_drift/refuse` |
| C14 | Conditional inherited Reader remains DirectRead |
| C15 | Unresolved inherited role remains Unknown |
| C16 | Exclusions are local to their permission block |
| C17 | Explicit framed .NET digest vector |
| C18 | Canonical keys must be ordinal sorted |
| C19 | Double canonicalization must refuse |
| C20 | Summary contains no bypass principal ID |
| C21 | Different live binary binding must refuse |
| C22 | Extra subscription grant yields `c4_protocol_identity_extra_grant/refuse` |
| C23 | Federation yields `c4_protocol_identity_federated/refuse` |
| C24 | drv evidence write yields `c4_evidence_writer/refuse` |
| C25 | Equal-length changed ledger prefix must refuse |

The existing sender returns a decoded Body string, not raw HTTP octets.
Consequently artifacts preserve that response text's UTF-8 bytes exactly,
without re-canonicalization; original invalid-UTF-8 octets cannot be recovered
through this unchanged interface. Request artifacts are the exact safe logical
method/path, not HTTP headers or credentials. This transport limitation must be
resolved or explicitly accepted before real packet B qualification.
