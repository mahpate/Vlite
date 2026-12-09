# DD-009 S8 C4 evidence wire contract, v1

**Production C4: NOT PASSED.** This is the wire contract of the S8 C4 collector, `deploy/azure-container-apps/ha/s8-c4-evidence.ps1`. Version 1 conforms to decision 36 and its amendment 1, which fold in S5's item-0 amendment 2 (`20952d5d`). It also reads the lines of item-0 amendment 3 (`2100cd80`). Lane B's verifier is written against this text. Where this text and those decisions differ, the decisions win and this text is corrected.

The collector makes GET calls only and is tested offline against a synthetic ARM fake. Decision 35's predicate, `no-legitimate-unretained-reader/1`, covers product-issued or deployment-configured reader paths in the exact S8 resource group. The protocol participants are w0, gw, drv and the authenticated run actor. Inherited subscription, management-group and root principals are bypass principals: enumerated and retained, never exempted by omission, and never written to this repository. A CANDIDATE packet does not establish historical absence.

## Changes from v0

v0 is the pool's collector (`3ebfa0d3`, pool ec19e2c9). v1:
- binds item 0's `CampaignBinding`, built once from the product half, the identity incarnations and the run inputs, and shared with D9; v0 derived a binding from each scan;
- labels its four digests as `TaggedDigest`;
- records each request and response as a `Page`, with its status code and continuation;
- adds `seed_authorization` and `evidence_container_id` to the foundation;
- gives every `ArtifactRef` a `retention_revision`, from one create-only publisher;
- scans the run actor's role assignments, and keys every principal-filtered scan by the bound object ID;
- treats every incomplete scan as Pending, role definitions included;
- records an identity that differs from its bound incarnation as the finding `c4_binding_mismatch`;
- deduplicates and orders findings on `code|subject`, the parser's key. v0 used `code|subject|disposition`, so it refused a valid packet when one subject prefixed another, such as an account and its container;
- sends the same request bytes on Windows PowerShell 5.1 and PowerShell 7: v0's `EscapeDataString` left `( ) '` unescaped on 5.1;
- decodes ARM responses as strict UTF-8.

## Entry points

Dot-source `deploy/azure-container-apps/ha/s8-c4-evidence.ps1`. It imports the qualification helpers without invoking the harness. Every function has the `VLiteS8C4` prefix, and arguments are positional.

```text
ConvertFrom-VLiteS8C4ProductLines Lines                    -> {scope, archive, archive_target_digest, seed_authorization, seed_intent, seed_receipt}
ConvertFrom-VLiteS8C4StageLine Lines Binding OperationId   -> {operation_id, attempt_id, fence, reservation}
New-VLiteS8C4SeedPreflightStage Product Retention          -> the seed-preflight stage
New-VLiteS8C4SuffixLiveStage Stage Retention               -> the suffix-live stage
New-VLiteS8C4RefsCache                                     -> the run's refs cache (batch 80)
New-VLiteS8C4Retention Publish [Cache]                     -> a retention context
New-VLiteS8C4Artifact Bytes MediaType Retention            -> ArtifactRef
New-VLiteS8C4CampaignBinding Expected Product Incarnations -> CampaignBinding
Invoke-VLiteS8C4Collect State Expected                     -> observations
Test-VLiteS8C4 Observations Expected LedgerRecords         -> {result, findings, bypass}
New-VLiteS8C4Foundation State Expected LedgerRecords LedgerBytes PolicyApproval SeedAuthorization
New-VLiteS8C4Live State Expected LedgerRecords LedgerBytes Foundation Stage
Get-VLiteS8C4LiveCheck Bytes Now                           -> {observed_from, observed_to, checked_at, age_seconds, verdict}
Get-VLiteS8C4LiveStaleReason                               -> a live-packet consumer's stop reason
ConvertFrom-VLiteS8C4Packet Bytes [Binding]
Save-VLiteS8C4Evidence Evidence Directory
Format-VLiteS8C4Summary Evidence
```

- `State` is `@{ Send; Publish; Cache }`. `Send` is wrapped GET-only before any call: a non-GET refuses `non-GET` and is never sent. `Publish` is the create-only publisher described under Retention. Without one, collection refuses `retention`. `Cache` is optional: the run's refs cache, which the collection then shares (batch 80, below). A `Cache` that is not one refuses `retention`; without one, the collection keeps its own references, as before.
- A product object (`seed_authorization`, `seed_intent`, `seed_receipt`, `reservation`) is `{bytes, name, etag}`: the product object's exact bytes, and its product name and ETag, which never become a `retention_revision`.
- `Expected` holds `runId`, `subscriptionId`, `resourceGroupId`, `directoryId`, `accountId`, `evidenceContainerId`, `containerIds` (every run container, the evidence container included), `identities={w0,gw,drv}`, `apps={w0,gw}`, `jobs`, plan-shaped `grants`, `imageDigest`, `binarySha256`, `candidateCommit`, `harnessCommit`, `toolSha256`, `platform`, `phase1Plan`, `phase2Plan`, `templates` (workload ID to `Get-VLiteS8C4Projection`), `runActorObjectId`, the baseline resource IDs `originals`, `originalTemplates`, and `binding`. Every value the binding also carries must agree with it, or the call refuses `c4_binding_mismatch`. The archive container is never an input: it derives from the binding.
- `originalTemplates` maps each original app or job in `originals` to the lowercase 64-hex `Get-VLiteS8ArmProjection` of its template, as the phase-1 baseline recorded it (`safety.originalApp.template`), which phase 2 admitted at its start. IDs compare ignoring case. It has exactly one entry per original workload and nothing else, or the call refuses `expected` (the batch-62 audit, N2).
- `LedgerBytes` are the run ledger's exact JSONL bytes, as `New-VLiteS8LedgerWriter` appends them: at most 16 MiB of strict UTF-8, empty or LF-terminated, each line a JSON object with a string `resourceId`. `ledger_records` counts these lines, as packet B does. It is not the number of latest records, because a run appends a line for every state change.
- `LedgerRecords` must be exactly the latest line for each resource, in first-seen order: what `Read-VLiteS8Ledger` returns for those bytes. Otherwise the builder refuses `ledger`, so a packet is always evaluated over the ledger it retains.
- `New-VLiteS8C4Live` refuses `c4_ledger_rewritten` unless the live ledger starts with the foundation's exact ledger bytes, and those are exactly `foundation.ledger_records` lines.
- A builder returns `Bytes` (the packet's canonical bytes), `Sha256` (raw), `Digest` (the packet's `TaggedDigest`), `Ref` (the packet's own `ArtifactRef`, already published), `Binding`, `Artifacts` (raw hash to bytes), the protected `Bypass` rows and local `RunResourceIds`.
- `ConvertFrom-VLiteS8C4Packet` checks canonical bytes, closed shapes, the scan matrix, page chains, order, digests and result consistency. A live packet names no binding, so it is read against the trusted binding, the second argument; without one the parser refuses. It is a parser, not packet B's verifier.

Refusals throw `s8_c4_refused: <rule>`. The rules are `non-GET`, `retention`, `artifact-type`, `product-half`, `incarnation`, `binding`, `c4_binding_mismatch`, `foundation-input`, `ledger`, `foundation`, `foundation-time`, `stage`, `stage-line`, `c4_ledger_rewritten`, `packet-schema`, `canonical-profile`, `expected`, `live-window` (batch 80), and the scan-local rules an incomplete scan records.

## The product half and the binding

S5's read-only verb `vlite-server tenant-deployment campaign-binding` prints four lines first (item 0 amendments 2 and 3). Each is `<marker> <JCS>`, printable ASCII, at most 16 KiB:

```text
vlite.dd009-product-binding/1 {"archive":TrustedStoreScope,"archive_target_digest":ArchiveTargetDigest,"schema":"vlite.dd009-product-binding/1","scope":Scope}
vlite.dd009-seed-authorization/1 ProductObject
vlite.dd009-seed-intent/1 ProductObject
vlite.dd009-seed-receipt/1 ProductObject

ProductObject = {"byte_length":SafeUInt,"bytes_base64":Base64,"etag":String,"name":String,"raw_sha256":Hash,"schema":<its marker>,"tenant_id":Hex32}
```

`ConvertFrom-VLiteS8C4ProductLines` reads only those four lines, in that order, and never the report after them.
- Each JSON must equal its own canonical form, carry its marker as `schema`, and have exactly its fields.
- `bytes_base64` is standard padded base64 that re-encodes to itself. The decoded bytes must match `raw_sha256` and `byte_length`, and `tenant_id` must equal `scope.tenant_id`.
- Each object's `name` must be WP-B1's (`60f0956b`): `{scope.authority.prefix}seed-origins/v1/{scope.tenant_id}/` followed by `no-readers-authorization.json`, `seed-intent.json` or `seed-receipt.json`. The verb reads them through the authority target whose coordination store and prefix are `scope.authority`.
- Anything else refuses `product-half`.
- The pinned vectors are S5's golden lines: the product line from `campaign_binding::tests::amendment2_the_two_lines_are_frozen` at `20952d5d`, and the seed intent, seed receipt and stage lines from `amendment3_the_stage_lines_are_frozen` at `2100cd80`. The suite checks them, and every shared type's fields, against S5's source whenever that source is in the checkout.

`New-VLiteS8C4CampaignBinding` builds item 0's `CampaignBinding` once:
- `scope`, `archive` and `archive_target_digest` are the first line's values, verbatim;
- each workload principal comes from its incarnation, the identity's exact ARM readback bytes published create-only, with their `ArtifactRef`. The bytes must hash to the reference, parse as strict UTF-8 JSON, name the expected identity, and carry the run's directory as `tenantId` and GUIDs as `principalId` and `clientId`. Otherwise it refuses `incarnation`;
- `run` is `{directory_id, object_id}` of the authenticated run actor;
- the rest are the run inputs. `tool_sha256` is the host tool's SHA-256 (report 879c99a7 §7, step 2).

The binding is canonicalized once and shared byte for byte with D9's candidate. The harness publishes the seed authorization's decoded bytes create-only and passes their `ArtifactRef` to the foundation as `seed_authorization`.

From the binding `B` (amendment 1(a)), ASCII-lowercased:

```text
account_id           = lower(B.resource_group_id + "/providers/Microsoft.Storage/storageAccounts/" + B.archive.account)
archive_container_id = lower(account_id + "/blobServices/default/containers/" + B.archive.container)
```

The archive container must be one of the run's containers, and is never the evidence container.

## Canonical bytes and types

`C(x)` is the ledger serializer's canonical JSON: UTF-8 with no BOM, no whitespace and no newline, object keys sorted ordinally, arrays in their order. The profile admits objects, arrays, printable-ASCII strings (keys included), Booleans, and integers in `[0, 9007199254740991]`. It admits no null, float, negative number, exponent or duplicate key. Wire bytes must equal `C(parse(bytes))`, and every object has exactly its listed fields.

`Time` is UTC to the second, exactly `YYYY-MM-DDTHH:MM:SSZ`: 20 characters, no fraction, no offset, truncated from the clock. Times compare bytewise, and `observed_from <= observed_to`.

```text
Hash = 64 lowercase hex     Commit = 40 lowercase hex     Hex32 = 32 lowercase hex     RunId = 12 lowercase hex
GUID = lowercase 8-4-4-4-12     SafeUInt = integer in [0, 2^53-1]     ArmId = lowercase ARM ID
ETag = 1 to 128 characters in 0x21-0x7E, exactly as the publisher's PUT returned it, Azure's quotes included
ArtifactRef = {name:"objects/"+raw_sha256, raw_sha256:Hash, byte_length:SafeUInt,
               media_type:"application/json"|"application/x-ndjson"|"text/plain", retention_revision:ETag}
Principal = {directory_id:GUID, object_id:GUID}
WorkloadPrincipal = {principal:Principal, client_id:GUID,
                     resource_id:ArmId of a user-assigned identity in the RG, incarnation:ArtifactRef (application/json)}
TrustedStoreScope = {resolver_id:"vlite.trusted-store/1", endpoint:"https://"+account+".blob.core.windows.net",
                     account:[a-z0-9]{3,24}, container:ContainerName, prefix:String}
Scope = {installation_id:non-empty String, scope_id:non-empty String, tenant_id:Hex32, lineage:16 lowercase hex,
         authority:TrustedStoreScope, operations:TrustedStoreScope}
ArchiveTargetDigest = {protocol:"vlite.archive-target-sha256/1", value:Hash}
TaggedDigest = {algorithm:"sha256", domain:String, value:Hash}
Platform = {os:"linux", architecture:"x86_64", filesystem:[a-z0-9][a-z0-9._-]{0,63}}
CampaignBinding = {domain:"s8-campaign", resource_group_id:the pinned RG (ArmId), directory_id:GUID,
  subscription_id:the pinned subscription, run_id:RunId, scope:Scope, archive:TrustedStoreScope,
  archive_target_digest:ArchiveTargetDigest, candidate_commit:Commit, harness_commit:Commit, tool_sha256:Hash,
  image_digest:"sha256:"+Hash, binary_sha256:Hash, platform:Platform, phase1_plan:ArtifactRef, phase2_plan:ArtifactRef,
  principals:{drv:WorkloadPrincipal, gw:WorkloadPrincipal, run:Principal, w0:WorkloadPrincipal}}
Page = {ordinal:SafeUInt, request:ArtifactRef, response:ArtifactRef, status_code:SafeUInt in [100, 599],
        continuation:{kind:"terminal"} | {kind:"next", request_sha256:Hash}}
Scan = {kind:String, request_sha256:Hash, pages:[Page], status:"complete"|"incomplete"}
Finding = {code:ClosedCode, disposition:"pending"|"refuse", subject:String}
Stage = {kind:"seed-preflight", seed_intent:ArtifactRef, seed_receipt:ArtifactRef}
      | {kind:"suffix-live", operation_id:[A-Za-z0-9._-]{1,128}, attempt_id:[A-Za-z0-9._-]{1,128},
         fence:SafeUInt >= 1, reservation:ArtifactRef}
Foundation = {schema:"vlite.s8-c4-foundation/1", predicate:"no-legitimate-unretained-reader/1",
  binding:CampaignBinding, binding_digest:TaggedDigest, seed_authorization:ArtifactRef,
  producer_policy_approval:ArtifactRef, evidence_container_id:ArmId, ledger:ArtifactRef, ledger_records:SafeUInt,
  scans:[Scan], bypass:{digest:TaggedDigest, nonempty:Boolean}, observed_from:Time, observed_to:Time,
  result:"CANDIDATE"|"REFUSED"|"INCOMPLETE", findings:[Finding]}
Live = {schema:"vlite.s8-c4-live/1", predicate:"no-legitimate-unretained-reader/1", foundation:ArtifactRef,
  foundation_digest:TaggedDigest, binding_digest:TaggedDigest, invocation_id:Hex32, stage:Stage,
  ledger:ArtifactRef, ledger_records:SafeUInt, scans:[Scan], bypass:{digest:TaggedDigest, nonempty:Boolean},
  observed_from:Time, observed_to:Time, result:"CANDIDATE"|"REFUSED"|"INCOMPLETE", findings:[Finding]}
```

- `ContainerName` is 3 to 63 lowercase letters, digits and single hyphens, starting and ending with a letter or digit.
- Every principal's `directory_id` equals the binding's, and each workload `resource_id` starts with `resource_group_id + "/"`.
- Request and response artifacts are `application/json`. A request artifact's bytes are `C({method:"GET", path:Path})`, where `Path` is the exact relative path and query sent.
- `evidence_container_id` is `account_id + "/blobservices/default/containers/" + name`, and is not the archive container.
- `invocation_id` is 16 CSPRNG bytes in lowercase hex, fresh for each live packet.

## Digests

```text
frame(b) = u64_big_endian(byte_length(b)) || b
H(d, b)  = lowercase_hex(SHA256(frame(UTF8(d)) || frame(b)))
binding_digest.value    = H("vlite.s8-c4-binding/1",    C(binding))
foundation_digest.value = H("vlite.s8-c4-foundation/1", the foundation packet's bytes)
live packet digest      = H("vlite.s8-c4-live/1",       the live packet's bytes)
bypass.digest.value     = H("vlite.s8-c4-bypass/1",     C(bypass rows))
raw_sha256              = lowercase_hex(SHA256(exact artifact bytes)), never framed
```

Each `TaggedDigest` carries `algorithm:"sha256"` and its domain. A raw SHA-256 and a `TaggedDigest` never substitute for each other. The framing vector: `frame("test") || frame("abc")` is `0000000000000004746573740000000000000003616263`, and its SHA-256 is `c47a230abe5a4fb0bb509492d2c8118a4991dc96dfde58dce8a3459621719552`.

## Scans

### Kinds and order

A scan's `kind` is a family name, or `family:key` with an ASCII-lowercased key. The static matrix derives from the binding (amendment 1(b)), and each static kind appears exactly once:
- `resources`, `account`, `containers`, `rg-assignments`, `eligibility`, `local-users`, `apps`, `jobs`;
- `container:` and `container-assignments:`, each followed by `archive_container_id`;
- for w0, gw and drv: `identity:` and `federation:`, each followed by lower(`principals.X.resource_id`);
- for w0, gw, drv and run: `principal-assignments:` followed by the bound object ID, `principals.X.principal.object_id` or `principals.run.object_id`.

The only other kinds are dynamic (amendment 1(c)), at most one scan per kind:
- `role-definition:` followed by `/subscriptions/{sub}/providers/microsoft.authorization/roledefinitions/{guid}` or `/providers/microsoft.authorization/roledefinitions/{guid}`;
- `container:` and `container-assignments:` for the run's other containers (authority, control and evidence);
- `identity:` and `federation:` for any other user-assigned identity the `resources` scan finds in the RG;
- `revisions:` followed by an app ID, and `executions:` followed by a job ID.

Every dynamic key except a role definition's starts with lower(`resource_group_id`) + `/` and names an ID of its family's resource type. Any other family, a malformed or out-of-RG key, or a duplicate kind refuses as a closed-shape violation.

**Order:** a packet's `scans` are sorted bytewise (ordinally) by `kind`, static and dynamic alike. Kinds are distinct, so the order is total. This one rule serves both producer and verifier. It replaces amendment 3 P2's proposed static-then-dynamic order.

### Requests

Let `RG` be the pinned resource group ID and `SUB` its subscription. `A` is the run's storage account ID, `C` a run container ID, `U` a user-assigned identity ID, `O` a bound object ID, `W` an app ID, `J` a job ID and `G` a role-definition GUID. Each is spelled as the harness's pinned ID helpers spell it, for example `/subscriptions/SUB/resourceGroups/vlite-ha-test-20261126`. A scan's first request is:

| Kind | Path and query of page 0 |
|---|---|
| `resources` | `RG/resources?api-version=2021-04-01` |
| `account` | `A?api-version=2023-05-01` |
| `containers` | `A/blobServices/default/containers?api-version=2023-05-01` |
| `container:` | `C?api-version=2023-05-01` |
| `container-assignments:` | `C/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&%24filter=atScope%28%29` |
| `rg-assignments` | `RG/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01` |
| `eligibility` | `RG/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?api-version=2020-10-01&%24filter=atScope%28%29` |
| `local-users` | `A/localUsers?api-version=2023-05-01` |
| `identity:` | `U?api-version=2023-01-31` |
| `federation:` | `U/federatedIdentityCredentials?api-version=2023-01-31` |
| `principal-assignments:` | `/subscriptions/SUB/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&%24filter=principalId%20eq%20%27O%27` |
| `apps` | `RG/providers/Microsoft.App/containerApps?api-version=2024-03-01` |
| `jobs` | `RG/providers/Microsoft.App/jobs?api-version=2024-03-01` |
| `revisions:` | `W/revisions?api-version=2024-03-01` |
| `executions:` | `J/executions?api-version=2024-03-01` |
| `role-definition:` | `/subscriptions/SUB/providers/Microsoft.Authorization/roleDefinitions/G?api-version=2022-04-01` |

`account`, `container:`, `identity:` and `role-definition:` are one exact GET each; the rest are lists.
- Each `$filter` value is percent-encoded with uppercase hex for every byte outside `A-Za-z0-9-._~`, the same on PowerShell 5.1 and 7; the table's paths are literal.
- A list's later pages request what the previous page's `nextLink` names: the `nextLink` without `https://management.azure.com`, its path and query exactly as returned.
- A continuation must keep the path, `api-version` and `$filter`, may add only `$skiptoken`, and may not repeat.
- Request paths are evidence, not something B recomputes: B reads them from the request artifacts.

**ARM's other spelling (the batch-62 audit).** ARM may list an ID with its group or provider segments in another case, such as `resourcegroups` or a lower-case namespace. Before the collector derives a type, a read path or a dynamic kind from a listed ID, it respells an identity, app or job ID directly inside `RG` to `RG`'s own spelling, keeping its name. So the requests are the same in either spelling. Any other ID is unchanged: one outside `RG` still makes its scan incomplete. The scans retain each response's bytes exactly as ARM sent them.

### Pages

Each request and its response form one `Page`:
- `ordinal` counts from 0 in request order;
- `request` is the request artifact, and page 0's `request.raw_sha256` is the scan's `request_sha256`;
- `response` holds the response body's exact bytes, and `status_code` is the HTTP status;
- `continuation` is `next` when a list page's body has a non-null `nextLink`. Its `request_sha256` is the SHA-256 of `C({method:"GET", path:<nextLink without scheme and host>})`. Otherwise, and always for an exact GET, it is `terminal`.

A complete scan has:
- 1 to 50 pages;
- `status_code` 200 on every page;
- every page but the last `next`, with `request_sha256` equal to the following page's `request.raw_sha256`;
- a `terminal` last page.

No kind has another terminal status in v1. An incomplete scan follows the same rules for the pages present, except that its last page may be `next` and any status may appear. If a scan's first request was never sent, it has no pages, and its `request_sha256` is still the hash of its canonical first request.

A scan is incomplete, and never stands for an empty list, after any of these:
- a non-200 status, 403 and 404 included;
- an unparseable or malformed body or item, or a duplicate item ID;
- a continuation that leaves the subscription, changes the list or repeats;
- more than 50 pages, or a response over 16 MiB;
- a body that is not valid UTF-8 (see Strict UTF-8);
- a broken page chain.

## Classification and findings

Capabilities (decision 35(c)):
- ARM wildcards are case-insensitive, and only `*` is a wildcard. Each permission block applies its own exclusions, and blocks are unioned.
- `Microsoft.Storage/storageAccounts/blobServices/containers/blobs/read` gives DirectRead; `.../blobs/write` sets `write:true`.
- Storage-account write, `listKeys`, `listAccountSas`, `listServiceSas`, the blob service's `generateUserDelegationKey`, or `Microsoft.Authorization/roleAssignments/write` give CanObtainRead.
- DirectRead beats CanObtainRead; otherwise None, or Unknown for a malformed or unresolved definition. A condition never lowers a capability.

The finding codes are closed:

| Disposition | Codes |
|---|---|
| pending | `c4_ledger_unsettled`, `c4_role_unknown`, `c4_scan_incomplete` |
| refuse | `c4_binding_mismatch`, `c4_evidence_writer`, `c4_grant_mismatch`, `c4_gw_archive_grant`, `c4_identity_attachment`, `c4_image_drift`, `c4_protocol_identity_extra_grant`, `c4_protocol_identity_federated`, `c4_reader_configuration`, `c4_storage_posture`, `c4_template_drift`, `c4_unadmitted_workload`, `c4_unledgered_assignment`, `c4_unledgered_eligibility`, `c4_w1_present` |

- A code's disposition is fixed by this table.
- `subject` is an ARM ID as observed, a GUID, or one of the packet's scan kinds, never a display name.
- `c4_scan_incomplete`'s subject is the scan's kind. Every incomplete scan, static or dynamic, has exactly one.
- `c4_binding_mismatch`'s subject is the identity's bound `resource_id`. It is recorded when a complete `identity:` scan's `principalId`, `clientId` or `tenantId` differs from the bound principal.
- **Order:** findings are unique by `(code, subject)` and sorted bytewise by code, then by subject. No code is a prefix of another, so this is also the bytewise order of `code + "|" + subject`.
- **Result:** REFUSED if any finding is `refuse`; otherwise INCOMPLETE if any is `pending`; otherwise CANDIDATE.
- **The operations container (decision 41 section 1.4, amending 35(b)).** `c4_unledgered_assignment` covers every assignment at the RG or below that isn't a ledgered, expected grant, whichever container it applies to. So an unledgered writer-capable assignment that applies to `s8-control`, where G's acceptance is published, refuses as an archive-applicable one does, whether it is at the container, its account or the RG. drv's Contributor there is the plan's own ledgered grant. An inherited writer (the subscription, a management group or `/`) stays a retained bypass row and is never refused: the bypass principals are provenance's recorded residual (decision 41 section 4).
- **The stage's census (the batch-62 audit, N3).** The workloads a packet requires are the retained ledger's at its stage. An admitted workload whose latest ledger line is `Absent`, such as a just-in-time step job deleted after its run, is not required: if the `resources`, `apps` or `jobs` scan still shows it, that is `c4_unadmitted_workload`. Every other admitted workload must be in its complete list, or it is `c4_template_drift`. The scans still read the whole RG.
- **Original workloads (the batch-62 audit, N2).** The baseline's apps and jobs (`originals`) keep their own images and history: `c4_image_drift` applies neither to them nor to their revisions and executions. An original app's or job's listed template must project to its `originalTemplates` entry, or it is `c4_template_drift`. `c4_reader_configuration` covers them and their history like every item.

## Bypass rows

An assignment or eligibility instance from any scan, scoped above the RG (its subscription, a management group, or `/`), is a bypass row:

```text
BypassRow = {principalId:GUID, principalType:String, roleDefinitionId:lowercase ARM ID, scope:lowercase scope,
             conditional:Boolean, conditionSha256:Hash or "",
             capability:"DirectRead"|"CanObtainRead"|"None"|"Unknown", write:Boolean}
```

- `conditionSha256` is the raw SHA-256 of the condition's exact UTF-8 bytes, or `""` when unconditional.
- A row's key is `lower(principalId) | lower(roleDefinitionId) | lower(scope) | conditionSha256 | lower(assignment or eligibility ID)`, the parts joined by `|`. A repeated key is one row; distinct assignments remain distinct rows.
- **Order and preimage:** rows are sorted bytewise by their key, and `bypass.digest.value = H("vlite.s8-c4-bypass/1", C(rows))`, the rows as one JSON array. `nonempty` says whether any row exists.
- The rows are retained only as protected `bypass.json` beside the packet: never in a packet, a summary, a log or this repository. B checks the digest's shape and domain; it cannot recompute the digest without the protected rows.

## Retention

- One injected publisher writes every artifact: request and response pages, ledgers, incarnations, plans, the seed authorization, the policy approval, any stage artifact the harness retains, and each packet.
- It is called as `Publish(name, bytes, media_type)`, where `name` is `objects/<raw_sha256>`, relative to the evidence target's prefix.
- It must PUT create-only (`If-None-Match: *`) and return the ETag exactly as the response gave it: that is `retention_revision`.
- Re-publishing identical bytes under the same name reads the existing blob, verifies its exact bytes, and returns its ETag. Different bytes under one name refuse.
- The collector refuses an empty or malformed ETag (`retention`). Within one collection it reuses its reference for identical bytes, and refuses a second media type for them (`artifact-type`). With the run's refs cache (batch 80, below), the same holds across every retention and collection that shares it.
- The parser checks each packet before it is published.
- `s8-evidence-store.ps1` is that publisher, `New-VLiteS8EvidencePublisher`. Phase 2 uses it (the h-wiring slice, `dd009-s8-readiness.md` section 1) once its readiness probe finds the run actor's grant in effect, for the LA preflight's buffered evidence, the binding read's query and response, and the checkpoint's objects. It sends a create-only Put Blob (`x-ms-version` 2023-11-03, with Content-MD5) under the run actor's Entra token, reads the blob back and returns the PUT's ETag only if the readback's bytes, ETag and media type match. An unknown outcome (no answer, 408, 429 or 5xx) is resolved by the same readback, within three PUTs. Its `Read-VLiteS8EvidenceObject` reads an `ArtifactRef` as P4 says B does: a bounded GET with no conditional header, then the name, length, raw SHA-256, ETag and media type, exactly.
- `Save-VLiteS8C4Evidence` also writes a local create-only copy outside the checkout: `packet.json`, protected `bypass.json` and `objects/<raw hash>`. It does not establish Azure retention.
- `Format-VLiteS8C4Summary` prints the result, the codes, run-resource subjects and the digests, never a bypass principal, type, role name or count.

## Batch 80: the refs cache, connection reuse and the live window

Run C (go-5's Run, `9cfe500109da`) stopped at D9: B refused both of its live packets as stale. Its collections each took about 600 s, so B read the packets 667 s and 675 s after their `observed_from`, past its 300 s (run C's finding, `dd009-s8-readiness.md`). The coordinator ruled three harness changes on 2026-12-09, and clarified the first two the same day. B's rule is unchanged, and so is every packet's form. Ruling 4, role-definition concurrency, is not needed: the CI child's replay (i) shows rulings 1 to 3 suffice at run C's latency.

**Ruling 1, the run's refs cache.**
- `New-VLiteS8C4RefsCache` makes one ordinal `Dictionary[string, object]`. Run makes one (`Invoke-VLiteS8RunMode`, `s8-run-mode.ps1`) and passes it as `-RetentionCache` to phase 2 (`Invoke-VLiteS8PhaseTwo`, `qualify-disposable-writer.ps1`) and to the composition (`Invoke-VLiteS8RunComposition`, `s8-run-composition.ps1`). Each builds its retention over it, `New-VLiteS8C4Retention Publish Cache`, and each C4 collection's state takes its retention's: the foundation's (`Invoke-VLiteS8Foundation`, `s8-foundation.ps1`) and the composition's live packets, for D9's attempts and the suffix.
- It is a retention's own lookup made run-wide, keyed by the raw SHA-256 alone (the coordinator's clarification):
  - a hit of the same media type returns a copy of the first retention's exact `ArtifactRef`, with no store call;
  - a hit of another media type refuses `artifact-type`, with no store call. Keyed with the type, it would be a miss: a create-only PUT on `objects/<hash>`, its readback, then the store's conflict;
  - a miss publishes as before, and only a publish that returned a valid revision is cached, never a failed or uncertain one.
- A retention built without one makes its own, and a collection whose state has none keeps its own references, as before. The rehearsal's collection (`Invoke-VLiteS8RehearsalC4`, `s8-rehearsal.ps1`) is such a collection.
- A packet's bytes are unchanged for the same store state. A cached reference is the first exact reference, and republishing the same bytes returns that same ETag (create-only 409, then the readback). In run C, 267 of a live packet's 282 artifacts repeated the foundation's.

**Ruling 2, connection reuse, opted into by the collector alone.**
- `Invoke-VLiteS8C4Collect` opens a connection scope (`Open-VLiteS8ConnectionScope`, `s8-arm-transport.ps1`) around its scans and closes it in a `finally`, so on a throw too. That is the scope's one call site.
- Inside the scope, the live ARM sender (`New-VLiteS8ArmSender`) and the live evidence sender (`New-VLiteS8EvidenceSender`, through `Invoke-VLiteS8EvidenceSend`) each take one lease (`Get-VLiteS8ConnectionLease`): one handler and `HttpClient`, made exactly as each makes its per-request ones (no redirects, its timeout, and the evidence sender's buffer cap). Every request of the collection goes over them, and the scope's close disposes them, the client then the handler. Status, retry, unknown-outcome, body-deadline and strict UTF-8 rules apply per request, as before.
- Outside a scope, the lease is null, and each sender makes and disposes its client per request, as before. That covers phase 1, phase 2's other calls, the evidence state, the export and cleanup.
- A sender opts in only through the lease its own state carries: `New-VLiteS8ArmSender`'s and `New-VLiteS8EvidenceSender`'s do. The evidence export's GET state (`New-VLiteS8EvidenceExportGetState`, `s8-evidence-export.ps1`) carries none, though its lowercase GETs go through `Invoke-VLiteS8EvidenceSend`, so it makes its client per request inside a scope too. S3's review before the push found that path leasing unconditionally, which would have refused every live export GET `send`; the executed evidence below has the fix.
- So reuse applies within exactly three collections: phase 2's foundation (`Invoke-VLiteS8Foundation` → `New-VLiteS8C4Foundation`), the composition's live packets (`New-VLiteS8C4Live`, for D9's attempts and the suffix), and the rehearsal's ruling-10 collection (`Invoke-VLiteS8RehearsalC4`).
- The evidence sender takes a `Handler` seam, as the ARM sender already does, so its suite can count the handlers it makes. T2-2 follows the ARM sender's rule: a sender without its token runner, or without both its exchange and its handler, is a live default, built only under the command line's live switch.

**Ruling 3, the live window.**
- A live-packet consumer checks its packet immediately before its request step, on its own clock: `Get-VLiteS8C4LiveCheck Bytes Now`, where Now is a UTC `DateTime` or a `DateTimeOffset`.
  - The packet's exact bytes are strict UTF-8, one JSON object whose `observed_from` and `observed_to`, under exactly those names, are B's time form, read field by field.
  - `observed_from <= observed_to <= Now`, in whole seconds. B also refuses a packet from the future; here one clock stamps a packet and checks it, so a packet observed after the check is not one of this run's.
  - Its age is Now's whole UTC seconds less `observed_from`'s, as B measures it (`now_ms / 1000`). It is fresh at most `$script:VLiteS8C4LiveFreshSeconds` = 180 s: B's 300 s less D = 120 s, since run C's request step took 46-49 s to reach B's check.
  - Anything else refuses `live-window`. It returns `observed_from`, `observed_to`, `checked_at` (Now), `age_seconds` and `verdict`.
- A stale packet is retained and recorded, then collected again with no n consumed: no request published and no job started. That happens at most `$script:VLiteS8C4LiveRecollections` = 2 more times, so a stale packet is never dispatched. Then the consumer stops (D9) or records its failure (the suffix, contained under F12), naming the product's window (`Get-VLiteS8C4LiveStaleReason`): "3 live C4 packets collected, none within 180 s of its observed_from at its request step; B consumes a live packet only within the product's 300 s window (no_reader_sources.rs), so none was dispatched".
- The consumers are D9's attempts (`s8-d9-step.ps1`, `dd009-s8-d9-step.md`) and the suffix's request (`s8-campaign.ps1`, `dd009-s8-campaign.md` section 15).
- The CI child's replays on run C's real bytes, in its run folder's `checks`:
  - `c4-replay-local.txt` (sha256 `180e2b9120e0f57a9ffea3f8ff3117832d14fbbfebd310f1acbf4144fc188b75`): a collection's local cost is about 30 s. At run C's latency, with rulings 1 and 2, a live collection spans about 62 s, so the guard would read about 78 s and B about 132 s.
  - `d9-offline-replay.txt` (sha256 `233e474b3f630ba1e48c65450779553a5591ec4ed690d7669cf7e132311e6e06`): B passes every check after freshness on both of run C's attempts. Its negative controls reproduce live 1's refusal and catch a flipped byte.

## Strict UTF-8

`New-VLiteS8ArmSender` decodes every ARM response as strict UTF-8, through `ConvertFrom-VLiteS8ArmBodyBytes`: invalid bytes refuse `ARM response is not valid UTF-8` instead of decoding to U+FFFD. The collector re-encodes each body strictly, so a lone surrogate also fails the scan and nothing altered is retained. For valid UTF-8, decoding then re-encoding is the identity, a BOM included, so response artifacts are the exact octets. This closes v0's documented decoding limitation.

## What packet B checks

Decision 36(f), as amendment 1 changes it. On every producer call B checks:
- **shape:** canonical bytes and the closed shapes above;
- **integrity:**
  - each referenced artifact, read through the evidence store under its prefix by a bounded GET, has the right name, `raw_sha256` and length, and the GET's returned ETag equals `retention_revision` exactly (decision 36 amendment 2; no conditional request header);
  - the tagged digests and their domains are right;
  - the foundation's binding equals the trusted `CampaignBinding`;
  - `live.binding_digest` equals `foundation.binding_digest`, and `live.foundation_digest` matches the foundation's bytes;
  - `foundation.evidence_container_id` equals the evidence target's container (amendment 3 P4);
- **ledger:** each ledger is exactly its `ledger_records` LF-terminated lines, each a JSON object, and the live ledger's first `foundation.ledger_records` lines are the foundation's ledger, byte for byte;
- **stage:** it equals the stage B derives from the product objects (P3, under Producer inputs);
- **freshness:** `now - live.observed_from <= 300 s`, `live.observed_to <= now + 30 s`, and `live.observed_from >= foundation.observed_to`;
- **single use:** the `invocation_id` journal;
- **scan matrix and pages:** as in Scans;
- **result:** both packets are CANDIDATE with no findings. REFUSED refuses `c4_reader_capable_credential`, naming the codes; INCOMPLETE, or any doubt, is Pending.

B does not re-run the classifier in v1.

## Worked vectors

`dd009-s8-c4-vectors/` holds one foundation packet and one live packet. The suite's fixture builds them with the clock and invocation ID fixed, and every dependent reference and digest recomputed. The suite regenerates them on every run and fails if any byte differs; `-WriteVectors` rewrites them. It also checks packet B's ledger rule on them. The fixture is synthetic: its principals are generated GUIDs and its ETags come from a fixture publisher. Its list bodies use fixed orders, never a hashtable's, so every run on either shell gives the same bytes. Its grants include an evidence-container Reader for w0, which decision 35(e) allowed. Decision 36's grants (item 6) give evidence access only to run (writer) and drv (reader), and the plan now issues exactly those two evidence grants (slice H1): drv's Storage Blob Data Reader and the run actor's Storage Blob Data Contributor on `s8-evidence`, and no other. An unledgered evidence grant refuses `c4_unledgered_assignment`. The fixture drops the plan's two and keeps its own three evidence grants, under its own IDs and with w0's Reader as test data (not policy), so the vectors stay byte-identical. Outside the vectors, the suite also checks the plan's real grants: drv's Reader and the run actor's Contributor under the plan's IDs, with no w0 Reader, evaluate as a candidate with both grants ledgered.

**Correction** (lane B round 2, pool c6963c78): the first v1 vectors retained a 16-byte placeholder ledger, `ledger-original\n`, under `ledger_records` 13, which B correctly held Pending. The fixture now retains its ledger records' exact JSONL, and the live ledger byte-extends the foundation's. The collector had also counted the latest records rather than lines. A real ledger, with a line per state change, would have exposed that, so the collector now counts lines and refuses records that are not the bytes' latest lines (`ledger`). Only the ledger references changed: in the live packet, also its foundation reference and digest.

| File | Content |
|---|---|
| `binding.json` | `C(CampaignBinding)` |
| `foundation.json` | the foundation packet: CANDIDATE, 35 scans, no findings, a 13-line ledger (one Confirmed line per grant), both times `2026-12-01T00:00:00Z` |
| `live.json` | the live packet: CANDIDATE, a suffix-live stage with fence 7, a 15-line ledger that byte-extends the foundation's with a step job's Planned and Confirmed lines (14 latest records), `invocation_id` `0123456789abcdef0123456789abcdef`, both times `2026-12-01T00:05:00Z` |
| `bypass.json` | `C(bypass rows)`: the fixture's four synthetic rows |
| `objects.json` | every artifact either packet references, as `[{bytes_base64, media_type, name, retention_revision}]` sorted by name: 76 objects |

| Value | Lowercase hex |
|---|---|
| `binding.json`, raw SHA-256 | `9686f6dd6f7028c7ef99fdc74d2f199c2963182b89872f0ca2c0cf336ab1d22a` |
| `binding_digest.value` | `f05979adb4e1d1064ccddfb51f88c106469587ac732da775b089f8447f0a1626` |
| `foundation.json` (36506 bytes), raw SHA-256 | `43cd854315bad1edc328640debbf32f297a9647880b566615af7b8d2097fb833` |
| foundation digest, `live.foundation_digest.value` | `fa8e0d3441a490a9f831195ed3a44c4114f6bbc87f00809438e6dae57f743784` |
| `live.json` (32393 bytes), raw SHA-256 | `8d39dba2665a8f1ab4846678ff0536b3ccc43d9b5a4c6f2d344a7475bc785169` |
| live packet digest | `df48a1d31608897b189086d0f4436441a67744c03646c156438f1050cc3ba8a9` |
| `bypass.json`, raw SHA-256 | `8a8db9bd87bfa076bc345b266879649bd3b6ca52eed9bf2d7b9b180531349065` |
| `bypass.digest.value` | `887c275dc98467884c5cff0a098b05de7f0fa1e78f3bfb502877fae59b937d19` |
| `objects.json`, raw SHA-256 | `327b826f32271f772c3c82c5aee9173182771470d45f648719b2f144adf98361` |

## Producer inputs (amendment 3)

- **P3, the stage's provenance.** The coordinator's ruling, which amends decision 36 for the stage's references; S5 fixes the exact line names and shapes in amendment 3:
  - each stage line carries the product object's exact bytes as standard padded base64, with its product name and product ETag, in the seed-authorization line's shape;
  - the harness republishes those bytes create-only as evidence objects, so the stage's `ArtifactRef`s are ordinary evidence references: `name` is `objects/<raw_sha256>` and `retention_revision` is the evidence ETag;
  - B derives the expected stage itself: it reads the product objects through its trusted store pairs and compares their exact bytes, `raw_sha256` and `byte_length` with the evidence references;
  - B never compares `retention_revision` with a product ETag. If a product ETag is ever needed, it gets its own field, `product_etag`.
  - The packet's `stage` shape is unchanged.
  - Amendment 3 (`2100cd80`, golden in `amendment3_the_stage_lines_are_frozen`) froze the lines. Each carries a product object, `{schema, tenant_id, name, etag, raw_sha256, byte_length, bytes_base64}`, as the seed-authorization line does:
    - for the seed-preflight stage, `campaign-binding` prints `vlite.dd009-seed-intent/1` and `vlite.dd009-seed-receipt/1` after its first two lines, which are unchanged;
    - for the suffix-live stage, the read-only `transfer-stage --operation <id>` prints `vlite.dd009-c4-stage/1`: the reservation claim's product object, read from the operations store, plus `operation_id`, `attempt_id` and `fence`. One stage serves exactly one `work` run, so each transfer collects a fresh one.
  - The collector reads the lines and builds both stages:
    - `New-VLiteS8C4SeedPreflightStage` takes the parsed `campaign-binding` lines and republishes the seed intent's and receipt's exact bytes;
    - `ConvertFrom-VLiteS8C4StageLine` reads only `transfer-stage`'s first line, checked like the product lines. Its `operation_id` must be the operation the harness asked about, its IDs and fence must be in the live packet's grammar, its `tenant_id` must be the binding's, and the reservation's `name` must be under the operations store's failover journal, `{scope.operations.prefix}failover/`. Anything else refuses `stage-line`;
    - `New-VLiteS8C4SuffixLiveStage` republishes the reservation's exact bytes with that operation, attempt and fence;
    - both builders check their input before any PUT, so a refused stage publishes nothing; they refuse `stage`.
  - Decision 35(h)'s driver steps wire them, with `work`'s suffix attempt and fence taken from the same stage: under decision 41 they are the `suffix` request's `suffix_attempt` and `suffix_fence` values, which the step's pre-created job reads from its fixed locator (W6), not flags baked into its body (`dd009-s8-readiness.md` section 8). The lines reach the harness through `s8-log-channel.ps1`'s `Read-VLiteS8StepOutput`, which reads a step job execution's marker lines from the environment's Log Analytics workspace with GET queries (decision 36 amendment 1, item 7) and retains the query text and the deciding response. Phase 2 reads campaign-binding's four lines that way and parses them with `ConvertFrom-VLiteS8C4ProductLines` (the h-wiring slice). It builds neither stage yet: the seed-preflight stage goes with the live packet, which is not wired, and `transfer-stage` and `work` wait for item 8.
- **P4, the evidence target: confirmed.** Names are `objects/<raw_sha256>`, relative to the evidence prefix. `retention_revision` is the create-only PUT's ETag exactly as returned, quotes included. B reads each object with a bounded GET and requires the returned ETag to equal it exactly (decision 36 amendment 2). The evidence container must be in the archive's account: the collector requires it, and B checks it too.

## Residuals

- bypass readers and their group members;
- denies are not consulted, and never clear an allow;
- limited execution-history retention, out-of-band copies, and other resource groups;
- mutation between and after snapshots, and a live packet precomputed within the 300 s window;
- no continuity controls;
- no in-product re-evaluation of the classifier;
- storage immutability is not provable without ARM;
- a product object over about 12 KiB, because each verb line is at most 16 KiB. WP-B1 allows 64 KiB per leaf, but today's leaves are small (amendment 3);
- an original workload is held to the template its `apps` or `jobs` list item carries, while the phase-1 baseline projected the template of its exact GET. That ARM returns the same template both ways is unverified offline; the rehearsal shows it.

No ARM listing proves historical credential absence. Production C4 stays NOT PASSED.

## Executed evidence

**v0** (pool ec19e2c9, `3ebfa0d3`): 128 checks on pwsh and on Windows PowerShell 5.1; mutants C01-C25 killed, with the control C00 surviving, on both shells.

**v1** (the conformance commit, on a merge of HA `8cf10798`), with pwsh 7.6 and Windows PowerShell 5.1:
- **green:** 459 checks on both shells with S5's item-0 sources present, as on HA. Where they are absent, 448: the drift guard then checks the pinned `20952d5d` line. The worked vectors regenerate byte for byte in separate processes on both shells, and the drift guard also passes against amendment 3's `2100cd80`. `s8-arm-transport.test.ps1` passes 472 checks on both shells, 14 of them new: the encoder's literals, and strict UTF-8 with a pin on the live sender.
- **red first,** with the final suites' assertions made non-fatal, the same on both shells:
  - against v0 with the base transport (`c9f0e67c`), the C4 suite evaluated 91 checks: 52 failed and 116 threw, from the first fixture on, which needs the create-only publisher that v0 lacks;
  - against the base transport, exactly the transport suite's 2 new safety blocks fail;
  - the base's requests differ by shell: 5.1 sends `principalId eq '…'` and `atScope()` with raw quotes and parentheses, where pwsh sends `%27` and `%28%29`.
- **mutants:** 45, each run in its own process by the suite's `-Mutants` harness on both shells, in parallel batches (`-MutantIds`). All are killed on both shells, and the control C00 survives:
  - C01-C25 again, with two retargeted. C21 now targets the live builder's binding-digest comparison. C11 now forges a 403 as an empty 200 before its page is recorded: at v0's target, after the recording, v1's page-chain self-check already makes the scan incomplete, so the old mutant is equivalent;
  - 20 new, D01-D20: the binding digest under the foundation's domain; every continuation terminal; every status code 200; a constant `retention_revision`; no scan of the run actor's assignments; a container key not lowercased; a non-canonical product line admitted; the evidence container admitted as the archive; an identity that differs from its incarnation admitted; a lossy re-encode; incarnation bytes not hashed against their reference; the parser's page-chain check dropped; its matrix check dropped; v0's role-definition exemption restored; the seed authorization's hash unchecked; the dynamic families opened; dynamic keys outside the resource group admitted; findings keyed by disposition too (the order bug fixed here); a case-insensitive family match; and the parser's binding-digest check dropped.
- **encoder and decoder mutants,** through the repository mutant runner, each file restored byte for byte after its run, on both shells:
  - 7 in the transport. T02-T06 are killed on both shells: lowercase hex, `~` escaped, a lossy decode, and the sender decoding without the helper, two ways. T01, `EscapeDataString` back in the principal filter, is equivalent on pwsh, where .NET escapes the same characters, and is killed on 5.1. T00 is the comment-only control;
  - 2 in the collector: E01, `EscapeDataString` back in `atScope()`, likewise survives pwsh and is killed on 5.1, by the worked vectors. E00 is the comment-only control.
- **fresh worktree** of the commit: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).

**The batch-62 audit** (C3, on `b22f9379`), with pwsh 7.6 and Windows PowerShell 5.1:
- **change:** the originals bound to the phase-1 baseline (N2, `Expected.originalTemplates`), the stage's census from the retained ledger (N3), and ARM's other spelling (`ConvertTo-VLiteS8C4Spelling`). The worked vectors are unchanged, byte for byte.
- **green:** 553 checks on both shells, with S5's item-0 sources present.
- **red first:** the final suite ran against `b22f9379`'s collector, with its assertions made non-fatal and the new respelling helper stubbed as the identity. Without S5's sources in the scratch copy, it evaluated 536 checks. Exactly the 12 new ones failed, and every older one passed. The failures were:
  - the original's own image;
  - its changed template;
  - the three `originalTemplates` refusals;
  - the deleted job still required;
  - the three surviving-job cases;
  - the two spelled-list cases;
  - the respelling check.
- **mutants:** 14, D54-D67, each in its own process through `-Mutants -MutantIds`, all killed on both shells:
  - D54: the image check applied to originals;
  - D55: the originals' template check dropped;
  - D56: every admitted workload required;
  - D57 and D67: the resources list's and the workload lists' unadmitted checks, each put back to every admitted workload;
  - D58: the required-presence loop over every admitted workload;
  - D59 and D60: the scan-shape checks without the respelling;
  - D61 and D66: the identity IDs and the child-scan IDs not respelled;
  - D62: a respelling beyond a direct child of the group;
  - D63: a case-sensitive respelling;
  - D64 and D65: `originalTemplates`' entry count and its values unchecked.

  Two cases were added to kill D57/D67 and D61 separately: one where a single list still shows the deleted job, and one where an extra identity appears in the other spelling. The comment-only control C00 survives on both shells, with 553 checks.

**The ledger correction** (lane B round 2, pool c6963c78), with pwsh 7.6 and Windows PowerShell 5.1:
- **green:** 475 checks with S5's item-0 sources present, in two separate processes on each shell, each regenerating the vectors byte for byte; 464 where the sources are absent;
- **red first,** with the final suite's assertions made non-fatal, the same on both shells: against `a58df27f` it evaluated 475 checks, and 17 failed with none throwing. They are the 9 `ledger` refusals, the forged foundation's `c4_ledger_rewritten`, the 15- and 26-line counts, the 16 MiB pin, B's ledger rule on the vectors, and the three vector files that change;
- **mutants:** 11 new, D21-D31, all killed on both shells, with C25 rechecked and the control C00 surviving. They count the latest records instead of lines; drop the record-count check or the per-record comparison; drop the torn-tail, object-line or string-`resourceId` check; decode lossily; drop, raise or include the 16 MiB bound; and leave the foundation's line count unchecked;
- **fresh worktree** of the commit: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).

**Amendment 3's lines and stages** (item 0 amendment 3, `2100cd80`, and the P3 ruling), with pwsh 7.6 and Windows PowerShell 5.1:
- **green:** 523 checks on both shells with S5's item-0 sources as on HA before batch 41, where `campaign_binding.rs` is still amendment 2's and the drift guard checks the pinned amendment 3 lines; 512 where the sources are absent. With amendment 3's `campaign_binding.rs` present (`2100cd80`; HA batch 41's `c0d7adad` carries the same file), 529: the drift guard reads the four golden lines from `amendment3_the_stage_lines_are_frozen` and requires the pinned lines to equal them byte for byte. With one byte of a pinned line changed, the suite fails with `drift: the pinned amendment 3 lines are S5's frozen lines`. The worked vectors are unchanged, and regenerate byte for byte on both shells;
- **red first,** with the final suite's assertions made non-fatal, the same on both shells: against `7a1fced6` it evaluated 439 checks; 48 failed and 16 threw. `7a1fced6` has neither the stage-line parser nor the builders, so the 17 stage-line refusals (16 cases and the 16 KiB bound), the 5 builder refusals, the 5 live packets built on a suffix stage and 5 decode and shape checks fail. Its two-line parser never reads the seed lines, so the 15 seed-object refusals and the authorization-name refusal pass there;
- **mutants:** 19 new, D32-D50, and the two whose targets moved into the shared object parser, D07 (a non-canonical line admitted) and D15 (an object's hash unchecked): all are killed on both shells, and the control C00 survives. The new ones drop the seed objects' exact names, the tenant check, the closed field set or the base64 round trip; accept a stage for another operation, a reservation outside the failover journal or the journal prefix itself, fence 0, or attempt and operation IDs outside the grammar; raise the 16 KiB bound by one byte; drop the marker or the `schema` check; put the product ETag in a seed or reservation reference's `retention_revision`; republish the intent's bytes as the receipt; publish before the suffix stage's grammar is checked; drop the seed builder's receipt check; and stop requiring the seed receipt line;
- **fresh worktree** of the pushed head, which also merges HA batch 41 and the w1 drop: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).

**Decision 41 section 1.4, the operations container** (on `be867b71`), with pwsh 7.6 and Windows PowerShell 5.1:
- **green:** 538 checks on both shells, with S5's item-0 sources present. The collector is unchanged: it already refused every unledgered assignment at the RG or below, whichever container it applies to. The new checks pin that for `s8-control`:
  - an unledgered Storage Blob Data Contributor at the container, at its account and at the RG each refuses `c4_unledgered_assignment`;
  - an inherited subscription-scope writer stays a bypass row, write-capable with `DirectRead`, and the result stays CANDIDATE.
- **mutants:** 3 new, D51-D53, all killed on both shells, and the control C00 survives. They refuse only archive-applicable assignments (D51), exempt assignments scoped to `s8-control` (D52), and refuse a write-capable bypass row (D53). Against HA's suite, D52 and D53 survive (517 checks, without S5's sources), so only the new checks kill them. HA's existing unledgered RG-assignment check already kills D51.

**Batch 73, the live shape probe's M5** (the coordinator's ruling of 2026-12-08), with pwsh 7.6 and Windows PowerShell 5.1:
- **change:** live, a job PUT with `"env": []` reads back with no `env` key, in the job's GET and in the jobs list. `Get-VLiteS8C4Projection` projected that as `[""]`, so C4 refused `c4_template_drift` for drv and for every admitted job with an empty `env`. It now drops nulls before projecting the names, so a missing `env` projects as `[]`, the admitted `env: []`'s projection. A non-empty `env` is unchanged, and executions still skip a missing `env`.
- **green:** 558 checks on both shells, with S5's item-0 sources present. The new checks use the live job container's bytes (`job-get-1.json`): a container without `env` projects `[]`, which equals the admitted `env: []`'s projection and differs from one with a name. A fixture job admitted with `env: []` and read back without it evaluates CANDIDATE.
- **red first,** the same on both shells: the final suite against the collector before the fix failed on its first new check, `M5: a live container without env projects env [""], not []`.
- **mutants:** 2 new, D68 (the null drop reverted) and D69 (every `env` projected `[]`), killed on both shells by `M5: a live container without env projects env [""], not []` and `M5: a readback without env equals an admitted env with a name`. The comment-only control C00 survives, with 558 checks.

**Batch 80, run C's live window** (the coordinator's rulings of 2026-12-09, section "Batch 80" above), on batch 79's `dd3d933b`, whose modules are batch 78's landed `0a93895b`'s, with pwsh 7.6.11 and Windows PowerShell 5.1. Every suite and mutant ran with an empty `AZURE_CONFIG_DIR`, and 5.1 was started with the call operator.
- **green**, on both shells:

  | Suite | Checks | Batch 80's checks |
  |---|---|---|
  | `s8-c4-evidence.test.ps1` | 675 | the run's cache across a foundation and a live collection over one store (the live packet's repeated artifacts are the foundation's exact references, none sent to the store again, and the packet is the one a collection without the cache builds); a type mismatch across collections, refused `artifact-type` with no store call; the same type, the first exact reference with no store call; a failed publish never cached; the connection scope around every send, one client per sender per collection, disposed at its end and on a throw; the live window at 180 s, 181 s and 180.9999999 s, a `DateTimeOffset` clock, a check at `observed_to`, and every `live-window` refusal |
  | `s8-arm-transport.test.ps1` | 1205 | outside a scope a client per request, disposed; inside one, one client with the sender's timeout for the whole collection, disposed at its end; the sender holds the process's one scope |
  | `s8-evidence-store.test.ps1` | 503 | the `Handler` seam under T2-2; outside a scope a client per request, disposed; inside one, one client with the sender's timeout and cap, a failed request leaving it to the scope, disposed at its end; the evidence export's GET state, which carries no lease, a client per request, disposed, inside a scope too |
  | `s8-d9-step.test.ps1` | 821 | `dd009-s8-d9-step.md`, batch 80 |
  | `s8-campaign.test.ps1` | 1646 | `dd009-s8-campaign.md` section 15 |
  | `s8-run-composition.test.ps1` | 362 | the composition's retention and its live collector take Run's cache, or share their own; the suffix's `CollectLive` answers `Bytes` and `Ref` |
  | `s8-run-mode.test.ps1` | 702 | phase 2 and the composition take Run's one cache |
  | `s8-foundation.test.ps1` | 131 | the foundation's collection takes its retention's cache |

  Also green on both shells: `s8-ordinal.test.ps1` (232; the scanned modules batch 80 changes have no violations), `s8-producer-policy.test.ps1` (275, against the re-pinned W1a) and `s8-rehearsal.test.ps1` (254).
- **red first:** each final suite against `dd3d933b`'s modules, with its assertions made non-fatal, a script-level trap that counts a throw and goes on, and stand-ins with the old behaviour for the names batch 80 adds (`New-VLiteS8C4RefsCache`, and the connection scope's state, open, close and lease: no lease). The two shells printed the same lines, except that 5.1 words PowerShell's own command-not-found message differently. Every failure and throw is a batch-80 check, and every older check passed:

  | Suite | Evaluated | Failed | Threw |
  |---|---|---|---|
  | `s8-c4-evidence.test.ps1` | 670 | 33 | 11 |
  | `s8-arm-transport.test.ps1` | 579 | 0 | 1 |
  | `s8-evidence-store.test.ps1` | 502 | 4 | 1 |
  | `s8-d9-step.test.ps1` | 818 | 23 | 3 |
  | `s8-campaign.test.ps1` | 1646 | 8 | 1 |
  | `s8-run-composition.test.ps1` | 362 | 4 | 0 |
  | `s8-run-mode.test.ps1` | 700 | 1 | 0 |
  | `s8-foundation.test.ps1` | 131 | 1 | 0 |

  The transport's throw is its reuse block's, which reports its two failed checks together (the sender's scope, and one client per collection) and ends that block, so its later checks were not evaluated. Elsewhere a throw skips the rest of its case (the C4 suite's 11 are its calls of the missing `Get-VLiteS8C4LiveCheck` and `Get-VLiteS8C4LiveStaleReason`, and their follow-ons), and run-mode's 700 is 702 less the two parameters batch 80 adds to its wiring lists. The store suite's 503rd check, the export's GET state, came with the review fix below and is not in this run: `dd3d933b`'s sender has no `Handler` seam, so there the check would reach the network, and that sender made the export's client per request, which is what the check pins.
- **review fix**, found in S3's own review before the push: `Invoke-VLiteS8EvidenceSend` took a lease whatever its state, and the evidence export's GET state carries none, so on the live path (no exchange) every lowercase export GET would have refused `s8_evidence_export_refused: send`. Every suite gives the export an exchange, so none reached that path. The sender now takes a lease only when its state carries one.
  - red first, against `1af46286` (this branch before the fix), the same on both shells: the new check, over the real `New-VLiteS8EvidenceExportGetState` with the `Handler` seam for the live handler inside an open scope, failed with `(s8_evidence_export_refused: send,s8_evidence_export_refused: send; 0 made, 0 leased)`, ending the run;
  - green: 503 checks on both shells, and `s8-evidence-export.test.ps1` 31159 on both;
  - mutants on both shells: E65 (a lease taken whatever the state) dies on that check's `send`, E66 (the export's GET state carries a lease) on its `(404,404; 1 made, 1 leased)`, E62 still dies, and E00 survives.
- **mutants**, each in its own process, each killed on an assertion or the module's own refusal, on both shells, with every control surviving:
  - `s8-c4-evidence.test.ps1 -Mutants`, K01-K17 and C00: a collection's own cache instead of its state's (K01) and a retention's own cache always (K02); the cache keyed with the media type, so a mismatch is a miss and publishes (K03), and the mismatch check dropped (K17); a publish cached before its revision is checked (K04); the scope never opened (K05), closed outside `finally` (K06), a lease never found, so a client per request (K07), and nothing disposed (K08); every packet fresh (K09); 180 s stale (K10) and 181 s fresh (K11); age from `observed_to` (K12); a packet observed after the clock admitted (K13); a clock that is not UTC admitted (K14); age rounded, not truncated (K15); the exact-name check dropped, so a time under another case is read (K16);
  - `s8-arm-transport.test.ps1 -ReuseMutants`, R01-R06 and R00: no lease (R01), a leased client disposed per request (R02), another timeout (R03), a sender with its own scope state (R04), a lease outside any scope (R05), and the outermost close returning before it disposes (R06);
  - `s8-evidence-store.test.ps1 -Mutants`, E61-E66 and E00: T2-2 refusing a sender with its token runner and `Handler` seam (E61) or refusing only a missing token runner (E64), no lease (E62), a leased client disposed per request (E63), a lease taken whatever the state (E65), and the export's GET state carrying a lease (E66);
  - the D9 step's, the campaign's, the composition's, run-mode's and the foundation's, in their documents' batch 80 entries.
