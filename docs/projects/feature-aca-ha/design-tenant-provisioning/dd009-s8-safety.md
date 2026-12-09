# DD-009 S8 offline safety hardening

Live qualification is **INCOMPLETE and unauthorized**. When this hardening landed, `Image` and `Run` returned
`S8_REFUSED` with `VLiteS8LiveRefusal`, including when the exclusive-use attestation was supplied. Since then `Image`
and `Rehearsal` (R2) and `Run` (batch 74, S3's `Invoke-VLiteS8RunMode`) are wired, and each refuses before any Azure
call until the go for its mode ([`dd009-s8-readiness.md`](dd009-s8-readiness.md), section 2).
This change neither provisions resources nor authorizes a rehearsal.

## Implemented rulings

Paths below are relative to `deploy/azure-container-apps/ha/`.

| Finding | Implementation and evidence |
|---|---|
| F1: same-ID adoption | `s8-arm-transport.ps1` sends `If-None-Match: *` on every create PUT. `qualify-disposable-writer.ps1` requires matching parsed `systemData.createdAt`/`lastModifiedAt`, creator/modifier and creator/modifier types on first confirmation. It records normalized UTC `createdAt` and `ownershipProof=systemData`. Microsoft.App writes these times with no offset; since batch 73 that form reads as UTC, parsed exactly ("Live shape probe fixes", M3). An update or create conflict becomes Unknown/foreign, cannot be reconciled into ownership, and is never deleted. No `systemData` means explicit `ownershipProof=markers-only`, not invented proof. |
| F2: replacement before DELETE | Exact readback returns the ETag (body or response header); the ledger saves the last ownership observation's ETag. DELETE sends that ETag as `If-Match` when available. Pre-delete ownership reads require the saved `createdAt` to match, as well as existing markers, tags and principal bindings. Missing previously observed `systemData` refuses. HTTP 409/412 on either write is not retried or adopted; a delete conflict remains Unknown/foreign. |
| Exclusive-use precondition | The CLI requires `-AttestExclusiveResourceGroup` for live modes in addition to the unchanged authorization gate. Refusal evidence prints `exclusiveResourceGroup`; every new ledger record carries that boolean from its plan, defaulting to false for unattested offline fixtures. It is immutable through ledger history. No live ledger can currently be produced: both live modes remain refused, with or without the switch. |
| F3: surviving principal grants | Postflight discovers assignments for every principal retained by ledger history, including after identity deletion. Principal bindings are set-once, so rebuilding latest records does not discard historical principals. It uses `GET /subscriptions/{sub}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId eq '{guid}'` (URL-encoded), following pages. Both request construction and transport validate the exact endpoint, pinned API and lowercase GUID filter. Postflight names all survivors and fails; it never broadens automatic deletion beyond owned IDs in the RG. Unrelated inherited grants remain excluded from the RG inventory and untouched. Decision 36 item 6 (slice H1) leaves the plan's run actor out of this scan: the authenticated deployer holds pre-existing, inherited assignments the run never made. Its run grant is read exact-absent with every planned grant, and the baseline's zero role assignments at or under the group cover the rest. |
| F4: interrupted deletion | Cleanup reconciles Dispatched/Unknown deletes before continuing in dependency order. A saved operation URL must settle first. Settled exact absence plus a durable accepted-delete receipt records Absent/Confirmed; a still-present owned incarnation may be re-deleted conditionally; a foreign incarnation refuses. Reconciliation never erases a pending cleanup state while persisting ownership readback. A regression fails the terminal append, reloads the durable journal, and verifies cleanup of a second resource resumes. Owner review S3: a saved delete operation that ended in a terminal failure no longer blocks reconciliation; the exact GET decides (below). |
| F5: baseline drift | Phase-two start, cleanup and postflight compare every saved original/group projection field, including ordinary tags. Inventory additionally reads both NSGs, the VNET and workspace configuration. Existing environment/app projections remain in force. See the exact projection guarantee below; owner review S4 narrows the VNET part to configuration fields. |
| F6: accepted async deletion | The live sender preserves response headers. A 201/202 operation header prefers `Azure-AsyncOperation` over `Location`; since batch 73 a 200 or 201 polls only its `Azure-AsyncOperation`, and a DeleteExact 201 or any 202 still takes either ("Live shape probe fixes", M2). Before polling, the callback durably journals its validated URL, and since owner review S1 the header it came from (`operationKind`/`deleteOperationKind`). Each kind polls by its own contract (S1, below); Failed/Canceled (or Cancelled), a Location error status, a malformed response or deadline exhaustion refuse, except for the known Failed job-create amendment below. Retry-After seconds or dates are clamped to 1-300 seconds within the configured deadline. An accepted DELETE (201/202), or any 202, without an operation URL refuses. A create returning 201 without one must reach settled exact presence (never absence); 200/204 deletes use bounded exact-absence polling. |
| Secret-error qualification | `s8-secrets.ps1` replaces raw keygen stderr with a fixed refusal message and bounded integer exit code, an error ID `VLiteS8.GatewayKeygenFailed`, and structured exception `Data.ExitCode`. No stdout/stderr or result object is attached to the error. The fake keygen returns a synthetic secret in stderr; checks cover the formatted exception, all output streams and the structured exit code. |

`s8-arm-fake.test-helper.ps1` independently models per-type conditional-header enforcement,
versioned ETags, systemData create/update/replacement stamps, principal-filtered paged lists,
and operation state separate from resource existence. Both header-enforcing and
header-ignoring behavior are exercised. Since batch 73 its defaults are the shapes the
coordinator's live shape probe read ("Live shape probe fixes", below). `s8-plan-commands.ps1` prints conditional headers,
seven original projections, runtime-bound operation polls and the principal-scoped lists.
Request-list comparisons normalize only the explicit runtime placeholders/conditional polls;
separate safety checks verify those polls, request guards and filtered lists.

Regressions live in `s8-arm-transport.test.ps1` and `qualify-disposable-writer.test.ps1`.
`s8-scenarios.test.ps1` needed no change; neither evidence schema implementation nor readiness
documentation was edited. Newly required ledger safety fields deliberately make older ledgers
fail schema validation rather than silently fabricate ownership/settlement.

## Exact baseline guarantee and residual

The guarantee is equality of **all captured projection fields**, not equality of every ARM
property. Each original saves ID, type, name, location and all tags; both target and managed
groups save ID, name, location and all tags. Configuration hashes cover:

- both NSGs' complete `securityRules`;
- VNET `addressSpace` and, per subnet (owner review S4), exactly: name, `addressPrefix` and
  `addressPrefixes`, delegation `serviceName`s, the NSG, route table and NAT gateway IDs,
  `serviceEndpoints`, `privateEndpointNetworkPolicies`, `privateLinkServiceNetworkPolicies` and
  `defaultOutboundAccess`. Subnets, delegations and endpoints are compared in ordinal order.
  Derived back-references (`ipConfigurations`, `ipConfigurationProfiles`,
  `serviceAssociationLinks`, `resourceNavigationLinks`, `privateEndpoints`) are not projected: they
  follow other resources, the run's own environment scale-out among them;
- workspace `sku` and `retentionInDays`;
- the existing environments' location, infrastructure group, VNET configuration, workload
  profile names/types, logs, zone redundancy and peer authentication;
- the original app's environment, latest revision, template and configuration;
- the reused environment's storage/Dapr attachment configuration.

Hash projections recursively exclude only this explicit volatile-key list:
`etag`, `provisioningState`, `lastModifiedAt`, `lastModifiedBy`, `lastModifiedByType`,
`createdAt`, `createdTime`, `modifiedTime`, `lastModifiedTime`, `timeCreated`.
No wildcard timestamp/property exclusion is used. Incarnation `createdAt` in the ownership
ledger is separate and is **not** excluded from ownership checks.

**Exclusive write use of the resource group throughout the run is required.** Headers are
always sent, but providers may ignore them. A PUT can already modify a foreign object before
systemData detects that it was an update; detection cannot undo that write. Marker-only types
lack that detection layer. A replacement can also race the final ownership read and DELETE
where conditional deletion is ignored. Random names, ETags merely stored without provider
enforcement, and another GET do not close these races. The attestation records this operational
precondition; it is not a lock or proof that another controller is excluded.

A crash between dispatch and durable receipt capture cannot establish whether an unseen
operation header existed. In that case a bare 404 remains insufficient, and cleanup refuses
for manual operation reconciliation rather than claiming success. Once the receipt is durable,
the supported reconciler handles the interrupted terminal append and resumes remaining cleanup.

Operation URLs must be HTTPS on `management.azure.com`, under the pinned subscription,
with no credentials, fragments, encoded path escapes or path traversal. Invalid/foreign URLs
refuse before a credentialed request; the sender also fixes the host and disables redirects.
Operation polling and final absence checking each have a fixed configured bound.

## Red-first record

Before production changes, `pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File`
ran each modified suite from the checkout root; both exited 1.

| Suite | New named checks at red | Failing checks |
|---|---:|---|
| `s8-arm-transport.test.ps1` | 14: 12 fail, 2 pass | F1 same-ID create enforce=True/False; F2 conditional DELETE retains replacement; F2 incarnation blocks marker-preserving replacement; F3 surviving subscription run grant is reported, not deleted; F4 durable interrupted delete resumes remaining cleanup; F5 phase two rejects NSG rule drift; F5 postflight rejects ordinary resource/group tag drift; F6 running DELETE cannot settle on 404 reconcile=False/True; F6 foreign operation URL refuses before credentialed GET |
| `qualify-disposable-writer.test.ps1` | 3: all fail | Exclusive RG attestation Image; Exclusive RG attestation Run; Secret-error qualification |

The already-passing red checks were F4 foreign-object refusal and F1 create-412 refusal.
The 412 regression was subsequently strengthened with a matching-marker collision so a
mutant accepting that status cannot hide behind an unrelated missing-marker failure.
Additional green edge cases cover receipt loss, durable pending state, pagination, missing
systemData, ignored DELETE preconditions, conflict non-replay, URI/filter guards and Retry-After.

## Green suites

Commands were run from the checkout root, with
`-NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`.
All paths in this table are under `deploy/azure-container-apps/ha/`.
Where a suite has no aggregate assertion counter, its check count is explicitly not reported
rather than inferred from source or invented. Counts are at the owner-review commit (below); the
pool result had 323 transport checks on both shells and the same counts elsewhere.

| Suite | pwsh checks / exit | Windows PowerShell 5.1 checks / exit |
|---|---|---|
| `disposable-writer-template.test.ps1` | 171 refusal cases; other assertions not counted / 0 | not required |
| `measure-gateway.test.ps1` | count not reported / 0 | not required |
| `measure.test.ps1` | count not reported / 0 | not required |
| `qualification-protocol.test.ps1` | count not reported / 0 | not required |
| `qualify-disposable-writer.test.ps1` | 2053 / 0 | 2053 / 0 |
| `route-inventory-collection.test.ps1` | count not reported / 0 | not required |
| `runtime-capability-help.test.ps1` | count not reported / 0 | not required |
| `s8-arm-transport.test.ps1` | 385 / 0 | 385 / 0 |
| `s8-disposable-writer-evidence.test.ps1` | 173 / 0 | 173 / 0 |
| `s8-scenarios.test.ps1` | 568 / 0 | 568 / 0 |
| `secret-materialization.test.ps1` | count not reported / 0 | not required |
| `secret-observation.test.ps1` | count not reported / 0 | not required |
| `secret-projection-collection.test.ps1` | count not reported / 0 | not required |
| `secret-projection.test.ps1` | count not reported / 0 | not required |
| `test.ps1` | count not reported / 0 | not required |

## Mutation checks

Each mutant ran under pwsh in its own generated temporary copy outside the checkout.
M1-M13 ran the named safety-regression block with the suite's normal fake/plan setup;
M14-M15 ran focused versions of the same secret-error/attestation checks. No mutant changed
the working checkout. Each exited 1; there were no survivors or equivalence waivers.

| Mutant | Change | Named killing check |
|---|---|---|
| M1 | Drop If-None-Match | F1 same-ID create enforce=True/False (missing create precondition) |
| M2 | Drop If-Match | F2 conditional DELETE retains replacement |
| M3 | Accept create 412 as success | F1 create 412 never confirms |
| M4 | Skip createdAt/lastModifiedAt equality | F1 same-ID create enforce=False |
| M5 | Skip pre-delete createdAt equality | F2 incarnation blocks marker-preserving replacement |
| M6 | Skip principal discovery | F3 surviving subscription run grant is reported, not deleted |
| M7 | Attempt automatic deletion of foreign-scope run grant | F3 surviving subscription run grant is reported, not deleted; the independent exact-RG write guard also refuses the attempted delete |
| M8 | Drop saved operation URL during reconciliation | F6 running DELETE cannot settle on 404 reconcile=True |
| M9 | Skip ownership validation before re-delete | F4 reconciler refuses foreign object |
| M10 | Omit NSG securityRules projection | F5 phase two rejects NSG rule drift |
| M11 | Compare baseline projections without ordinary tags | F5 postflight rejects ordinary resource/group tag drift |
| M12 | Skip accepted-operation polling | F6 running DELETE cannot settle on 404 reconcile=False; F6 successful operation is polled before exact absence and honors Retry-After |
| M13 | Accept operation URL without host/subscription validation | F6 foreign operation URL refuses before credentialed GET; F6 operation URL guards and principal GUID guards do not send |
| M14 | Restore raw keygen stderr to exception | Secret-error qualification |
| M15 | Skip attestation requirement | Exclusive RG attestation Image |

## Owner review (S8 owner, 2026-12-03)

The S8 owner reviewed this result as `9d39abab` (pool result `0bba9ea9` replayed onto batch 34's
`58f63004`) on pwsh and Windows PowerShell 5.1:

- All 19 suite runs passed: qualify 2053, transport 323, evidence 173 and scenarios 568 checks on
  both shells.
- Red against `58f63004`, with the pool's tests placed on the base: 20 of the 23 named transport
  checks failed, and all 3 qualify checks failed. The three that pass at red (F4 reconciler
  refuses foreign object; F2 ignoring DELETE precondition retains documented residual; F2
  precondition conflicts never replay or adopt) accept a refusal pattern that the base's own
  refusal also matches. M9 and X11 show that the first and third are load-bearing; the residual
  check records the exclusive-use residual and is not claimed as a regression pin.
- M1-M6 and M8-M15 were re-run, and each was killed. M7 is as its row says: the exact-RG write
  guard refuses the attempted delete before ARM.
- Of thirteen extra mutants, X01, X04, X06 and X09-X12 were killed; X02, X03, X05, X07, X08 and
  X13 survived.

Offline fixture probes then found four problems (S1-S4); S5 is the surviving extra mutants. The
coordinator ruled on all five on 2026-12-03, and the owner commit fixes them test-first.

| Finding | Ruling and fix | Checks |
|---|---|---|
| S1 (High): Location operations were polled by the Azure-AsyncOperation contract. A storage create (202 with Location) and a Container Apps app or job DELETE (202 with Location and Retry-After) refused with "malformed ARM operation body". | The accepted callback journals the header kind with the URL (`operationKind`, `deleteOperationKind`); a ledger record refuses a URL without a kind, a kind without a URL, and any other kind. A Location URL answers 202 while running, with any or no body (Retry-After is honoured within the bounds), then 200 or 204 when done, and the exact GET decides; any other answer refuses. An Azure-AsyncOperation status of Succeeded, Failed or Canceled (or Cancelled), compared without case, is terminal; every other status means running until the deadline. | S1 Location create polls 202 then 200 and confirms; S1 Location delete polls 202 then 204 and confirms absence; S1 Location error status refuses and stays pending; S1 any other AsyncOperation status runs until a terminal one; S1 ledger operation kinds pair with their URLs; F6 successful operation is polled before exact absence and honors Retry-After (now also asserts the kind) |
| S2: a confirmed create's operation URL was polled again by every later readback, so an expired URL (404) blocked cleanup for good. | The transport remembers, in process, each operation it saw succeed and does not poll it again. Resolve clears `operationUrl` and `operationKind` when it confirms the create, so a later process never polls it either; the append-only ledger keeps the URL in the earlier records. | S2 a confirmed create does not re-poll its operation |
| S3: a delete operation that ended Failed, with the resource still present, never re-dispatched, so the reconciler was stuck. | In delete reconciliation only, a terminal failure status, or a 4xx other than 408 and 429 (the operation's own failure, or an operation the provider no longer knows), returns Failed instead of refusing, and the exact GET decides. Present and owned (Resolve) re-dispatches the conditional DELETE; absent after a failure is ambiguous and refuses. 408, 429 and 5xx stay transient: they refuse without any write, and a later run retries. A 409 or 412 on the DELETE itself is still marked foreign. Batch 74 (M9): a transient answer, or no answer, is now first read again within the poll's own deadline, then refuses as not settled, still without any write ("ARM transient answers and codeless 404s"). | S3 a failed delete operation re-dispatches a present owned resource; S3 a failed delete operation with the resource absent refuses; S3 reconciliation refuses transient poll errors and lets an unknown operation reach the exact GET |
| S4: the VNET projection hashed whole subnet objects, so derived back-references, the run's own environment scale-out among them, caused false drift. | The per-subnet field list under "Exact baseline guarantee" above. | S4 subnet back-references are not drift; twelve "S4 subnet ... drift refuses" checks (name, addressPrefix, addressPrefixes, delegation serviceName, NSG, route table, NAT gateway, serviceEndpoints, both network policies, defaultOutboundAccess, VNET addressSpace) |
| S5: the surviving extra mutants X02, X03, X05, X07 and X08 were coverage gaps. | A killing check for each (the mutant table below). | The S4 drift checks (X02); S5 workspace retentionInDays and sku drift refuses (X03); S5 cleanup refuses ordinary tag drift before any delete (X05); the S1 Location checks, which assert the journal before the first poll (X07); S5 create 202 without an operation header refuses (X08) |

**X13 correction.** The review first classed X13, which drops the whole-cleanup foreign guard in
`Remove-VLiteS8Run`, as equivalent, because `Resolve-VLiteS8Operation` refuses a foreign record
before any write to it. That misses one reachable path: a 409 from a delete's operation poll
marks the record foreign while its accepted-delete receipt is durable, and without the guard the
next cleanup's reconciler would confirm that record once the operation reads Succeeded. "S5 a
record marked foreign by a conflicting delete operation blocks the next cleanup" kills X13, so no
equivalence waiver remains.

### Owner-review red, green and mutants

Red: with only the final `s8-arm-transport.test.ps1` placed on `9d39abab`, the suite exits 1 on
both shells with 11 failing checks: F6 successful operation is polled before exact absence and
honors Retry-After; the four S1 Location and status checks; S1 ledger operation kinds pair with
their URLs; S2 a confirmed create does not re-poll its operation; the three S3 checks; and S4
subnet back-references are not drift. The other 17 new checks pass at red: they pin behaviour
that already worked, and the mutants below show that each is load-bearing.

Green: all 19 suite runs pass on the owner commit; the counts are in the table above.

Mutants: 34, each run under pwsh with the final transport suite in a scratch copy of the owner
tree, outside the checkout. Every find matched exactly once. The control survives with 385
checks; the other 33 are killed.

| Mutant | Change | Killed by |
|---|---|---|
| N00 | Control: comment text only | survives (385 checks passed) |
| N01 | Location 202 treated as done | the lifecycle cleanup (the fake deletes apps and the job through Location): "Absent state not settled before the deadline" |
| N02 | Location 200 refused, only 204 done | S1 Location create polls 202 then 200 and confirms |
| N03 | AsyncOperation running statuses as an allowlist | S1 any other AsyncOperation status runs until a terminal one |
| N04 | Canceled treated as running | S3 a failed delete operation with the resource absent refuses |
| N05 | Kind not passed to the accepted callback | the ledger writer: "deleteOperationKind malformed" |
| N06 | Location journaled and polled as Azure-AsyncOperation | the lifecycle cleanup: "malformed ARM operation body" |
| N07 | Confirmed create keeps its operation URL | S1 Location create; S2 |
| N08 | In-process settled set disabled | S1 Location create; S2 |
| N09 | Reconciler polls without reconcile | the three S3 checks |
| N10 | Failed delete with the resource absent accepted | F6 running DELETE cannot settle on 404 reconcile=True; S3 absent |
| N11 | 5xx counted as Failed in reconciliation | S3 reconciliation refuses transient poll errors |
| N12 | 429 counted as Failed | S3 reconciliation refuses transient poll errors |
| N13 | 408 counted as Failed | S3 reconciliation refuses transient poll errors |
| N14 | Unknown operation (4xx) refuses instead of reaching the GET | S3 reconciliation refuses transient poll errors |
| N15 | Terminal failure status refuses in reconciliation | S3 re-dispatch; S3 absent |
| N16-N18, N20-N22 | Subnet routeTable, defaultOutboundAccess, delegations, serviceEndpoints, natGateway, privateLinkServiceNetworkPolicies dropped | the matching S4 drift check |
| N19 | Back-reference `ipConfigurations` projected | S4 subnet back-references are not drift |
| N23 | Kind validation removed | S1 ledger operation kinds pair with their URLs |
| N24 | URL/kind pairing removed | S1 ledger operation kinds pair with their URLs |
| N25 | Any other Location status treated as running | S1 Location error status refuses and stays pending; S3 reconciliation refuses transient poll errors |
| N26 | Retry-After seconds ignored | F6 successful operation is polled before exact absence and honors Retry-After |
| N27 | Operation outcome dropped from the readback | F6 running DELETE cannot settle on 404 reconcile=True; S3 absent |
| X02r | VNET projection emptied | all twelve S4 drift checks |
| X03r | Workspace projection emptied | S5 workspace retentionInDays and sku drift refuses |
| X05r | Cleanup's baseline comparison removed | S5 cleanup refuses ordinary tag drift before any delete |
| X07r | Journal after polling | S1 Location create, delete and error checks; S3 re-dispatch; S5 foreign record |
| X08r | Create skips the operation | S1 Location create; S5 create 202 without an operation header refuses; S2 |
| X13r | Whole-cleanup foreign guard removed | S5 a record marked foreign by a conflicting delete operation blocks the next cleanup |

## Driver step jobs (F2g, rebased on this result)

F2g's per-command driver step jobs (readiness section 8) create through `Invoke-VLiteS8Create`
and delete through `Remove-VLiteS8LedgeredResource`, which since this result is the safety
delete path. So, as the coordinator ruled for the rebase, a step job carries F1, F2 and F6
exactly as the main path does, with F4's reconciler. `qualify-disposable-writer.test.ps1`
checks each on a step job:

- the conditional PUT and DELETE, and the headers its command list prints;
- a same-ID job before the create: refused with 412, or detected by `systemData` when the
  provider ignores `If-None-Match`, then never started or deleted;
- a replacement before the DELETE (412, marked foreign, kept), and a new incarnation (refused
  before any DELETE);
- the delete's Location URL, journaled before its first poll and polled to its end;
- a crash before or after the accepted DELETE, reconciled by the next process's cleanup with
  one DELETE in all.

Residual, as for every type: a DELETE carries `If-Match` only when the ownership readback
returned an ETag. F2g read the Jobs API (2026-07-01) as giving a Job no `etag`. If the live
readback confirms that, a step job's DELETE goes without `If-Match`, and only the `createdAt`
readback and the exclusive-use attestation guard the window before it. The `Microsoft.App/jobs`
row below records what the rehearsal observes.

## Job-create retry (coordinator ruling 2, 2026-12-04)

Only `Microsoft.App/jobs` participates: drv and every per-command step job. The async operation's
terminal status decides. `Azure-AsyncOperation` must explicitly report `Failed`; `Unknown`,
cancellation, an HTTP error, malformed status or an expired deadline never qualifies. A Location's
terminal HTTP answer delegates the outcome to the exact resource GET, as does a synchronous
create without an operation header. An async `Succeeded` followed by a failed resource stops
without retry. Container app creates keep their existing behavior.

Each attempt has its own immutable ledger identity: the existing operation ID, then `-retry1`,
then `-retry2`. The reader permits reuse of an exact resource ID only after that immediately
preceding, known Failed attempt has retained both bodies and is `Absent/Confirmed` with a deletion
receipt. It refuses a fourth attempt, another operation name and any later change to a superseded
attempt. The exact-absence GET precedes each new `Planned` record, and `Planned` and `Dispatched`
are flushed before its conditional PUT.

The in-memory run ledger retains every operation's latest record. Consumers requiring the latest
record per resource, including the not-yet-wired C4 collector, select the final attempt without
rewriting or truncating the raw append-only ledger.

The optional job-only `jobCreate` object leaves existing ledger records and C4 vectors unchanged.
It retains the terminal operation body and the failed GET body as received, their UTF-8 SHA-256,
the known outcome, readback provisioning state and the successful projection-match flag. Terminal
evidence is flushed before the next resource read; failed readback evidence is flushed before
ownership reconciliation. Recorded evidence cannot subsequently change or disappear. Secret
objects carrying a `value` refuse retention, and the creating process also checks terminal bodies
against its in-memory secret values; the suites check the durable ledger contains none of those
values. GETs return secret names only.

A known failed job is ownership-confirmed, not treated as foreign merely because its template is
the provider's failed skeleton. Its retry DELETE requires its ETag, uses the cleanup ledger,
conditional request and operation polling, then confirms exact settled absence. Only then can
the next attempt open. Live, a job carries no ETag in a PUT, GET or list (batch 73, the shape
probe's M7), so this retry never runs live: a job create that ends `Failed` stops the run with
`job retry requires the failed job ETag; no re-create`, and cleanup deletes the job by exact ID
with a DELETE that carries no `If-Match`. Successful creates compare both settled resource readbacks against the
admitted PUT's existing job projection; a mismatch remains owned for cleanup, never started.
`StartJob` separately requires the latest same-ID ledger create to be Confirmed, provisioned
Succeeded and readback-matched, with the existing flushed one-start record.

| Last durable boundary before a crash | What a restarted process does |
|---|---|
| Planned, before PUT dispatch | Never issues that PUT; exact ownership reconciliation may remain Unknown. A bare 404 never authorizes replay. |
| Dispatched, before/after PUT | Never replays. Resolve only reads/polls; a settled owned incarnation may be confirmed for cleanup. |
| Accepted create URL and kind | Polls that saved operation, retaining a terminal Failed body and its exact failed GET for cleanup. Never re-creates or starts it. |
| Terminal body, failed GET body, or ownership Confirmed | Retains the immutable evidence and reconciles ownership for cleanup only. No retry loop is resumed. |
| Retry DELETE Dispatched, before its accepted receipt | Reads only. Bare absence without durable acceptance is ambiguous; present state stops for manual reconciliation. |
| Retry DELETE accepted URL/kind | Polls and reads only. Durable acceptance plus settled exact absence confirms deletion; a still-present job is not re-deleted automatically. |
| Absent/Confirmed, before the next Planned | Does not open the next retry. A new run and new key material are required. |
| Retry Planned/Dispatched, or successful readback matched | Same no-replay rule applies to every attempt and start. Cleanup may dispose of the owned incarnation. |

The no-delete-replay rule for interrupted failed-job deletion is deliberately stricter than
general cleanup's existing F4/S3 re-dispatch rule: when the failed job still exists, operator
reconciliation is required. The third Failed create stops with the pinned message
`job create Failed after three attempts; the run stops and normal cleanup deletes it by exact ID`;
normal cleanup deletes that final incarnation. A successfully reconciled prior retry deletion is
never replayed.

The qualification suite covers drv Failed once, step Failed twice, three failures and cleanup,
both successful-readback mismatch paths, unknown HTTP and operation outcomes, missing 404, app
failure, every durable record prefix for drv/step/Unknown, and a fresh-transport restart from an
accepted create record. The ARM suite covers async, Location and synchronous outcomes, canceled
spellings and an indefinitely Unknown status. Red first on both shells, before module edits:
`Job retry: wrong attempt count`, exit 1.

The following mutants run in scratch copies outside the checkout, against focused cases extracted
from the qualification suite. Each is killed on pwsh 7 and Windows PowerShell 5.1; the comment-only
control passes on both. No checkout file is replaced or restored during mutation runs.

| Mutant | Killing check on both shells |
|---|---|
| Three re-creates allowed | Third-failure pinned stop; deterministic ledger successor gate rejects retry3. |
| Skip the post-delete 404 check | Missing-404 case expects `cleanup absence not confirmed`; the next absence preflight also refuses. |
| Re-create without deleting | Retained predecessor must already be Absent/Confirmed; drv's retry cannot open. |
| Start a Failed job | Direct StartJob gate case: `Failed job reached StartJob` must never be reached. |
| Do not retain the failed operation body | `Job retry: failed operation body not retained with its hash`. |
| Do not retain the failed GET body | `Job retry: failed GET body not retained with its hash`. |
| Skip successful readback equality | Mismatched drv must refuse with `differs from the admitted body`. |
| Treat Unknown operation status as Failed | Unknown operation must expire without a second create or a start. |
| Apply retry to an app | Failed app must retain `provisioned Failed; the run stops`, not attempt another create. |
| Replay an interrupted failed-job DELETE | Still-present reconciliation must refuse with `no delete replay or re-create`. |
| Start without successful provisioning | Direct provisioning-state gate case must refuse before transport. |
| Start without a readback match | Direct match-flag gate case must refuse before transport. |
| Comment-only control | Survives, with the complete focused retry cases green. |

## Live verification still required

No Azure command, token request, network request, live sender execution, provisioning,
provider rehearsal, real async deletion, or provider-specific soft-delete/child-disposal
verification was run. Those checks were prohibited, not passed. No dependencies were installed.
No commit or push was made, per the peer task's explicit collection instructions.
The live rehearsal fills this table with one probe per ARM type, on run-owned resources only.

| ARM type created by the harness | accepts the conditional headers without an error | honours If-None-Match | honours If-Match | returns systemData | createdAt == lastModifiedAt on a genuine create | returns an operation header on DELETE | operation header kind on create and DELETE (S1) |
|---|---|---|---|---|---|---|---|
| Microsoft.ContainerRegistry/registries | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.ManagedIdentity/userAssignedIdentities | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.Storage/storageAccounts | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.Storage/storageAccounts/blobServices/containers | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.Authorization/roleAssignments | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.App/containerApps | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.App/jobs | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |

### The rehearsal's safety probes (slice R1)

`s8-safety-probes.ps1` holds the probes that fill this table; `s8-safety-probes.test.ps1` checks
it offline, against a fake ARM, through its seams only (`ArmGet`, `ArmList`, `ArmCreation`,
`ArmProbePut`, `Persist`, `TargetGate`). R2b wires the first four to the ARM transport; the
rehearsal caller supplies persistence and its step gate. The probes run at the planned stop,
before cleanup, and only under an eligibility issued there. After an unplanned stop no probe
runs: the run goes straight to export, cleanup and postflight (coordinator ruling 3). The R2b
live-safety review changed the body, the ownership check, the outcomes and the stops; "R2b
live-safety fixes" below records it.

- Eligibility (`New-VLiteS8ProbeEligibility -Plan -StopMessage -C4`): issued only at phase 2's
  planned stop with a clean C4 verdict (rulings 3 and 15). That is the checkpoint stop with no
  producer policy approval (`$script:VLiteS8NoPolicyCheckpoint`) and the GET-only C4
  collection's result, which must have scanned (`scans`, an integer of at least 1) and found
  nothing (`codes`, an empty array); or the foundation stop (`$script:VLiteS8AfterFoundation`)
  with its packet `CANDIDATE`. Any other stop message, verdict or plan refuses
  (`s8_probe_refused: eligibility`). It holds `schema` (`vlite.s8-probe-eligibility/1`), `runId`,
  `planSha256`, `stop` and a random 128-bit `nonce`, which only this process holds, bound to
  that run, plan and stop.
- Targets (`Get-VLiteS8SafetyProbeTargets`): one per type, in this table's row order, the first
  planned resource of the type in plan order (resources, then grants), never a driver step job:
  the registry, identity `w0`, the account, container `s8-data`, the first grant (`w0`'s AcrPull
  on the registry), app `w0` and job `drv`. Its latest ledger record must be this run's
  `Confirmed` create with cleanup `NotStarted`, its ownership proved by `systemData` or markers,
  never foreign. Otherwise the module refuses (`s8_probe_refused: target`); it probes no other
  resource of the type instead. Each target also carries, from that record, what cleanup's
  `Resolve-VLiteS8Operation` checks again: a planned resource's expected tags, an identity's
  principal and client, and a grant's principal, role and scope.
- Body: the probe's PUT carries the target's own creation bytes, which only the transport holds;
  this module never sees them. `ArmCreation` gives the creation's markers (its operation, plan
  and body hash), or nothing. Nothing is recorded as not sent, `inconclusive`, and the probes go
  on: this is always the registry, which phase 1 created in another process. Markers naming
  another operation, plan or body hash than the target's ledger record refuse
  (`s8_probe_refused: creation`) before anything is read.
- Probe (`Invoke-VLiteS8SafetyProbe`): the exact GET before (with an app's revisions or a job's
  executions) must show the target's own resource as cleanup would judge it: its markers, its
  ledgered `systemData.createdAt` (with none ledgered, any `systemData` must prove a genuine
  create: N2, below), every expected tag (the name without case, the value exact), an
  identity's principal and client, a grant's principal (exact), role and scope (without case).
  Otherwise nothing is sent (`s8_probe_refused: readback`). The probe runs only under the
  eligibility its runner claimed, checks it before any call and again just before its PUT, and
  from the PUT on spends it on any exception (N1): one PUT with `If-None-Match: *`
  (kind `IfNoneMatch`) or `If-Match: "vlite-s8-probe-mismatch"` (kind `IfMatch`), then the same
  reads after it. The two readbacks compare in canonical JSON without their provider's stamps
  (`systemData` and `etag`, and since batch 73 the few each provider writes on any accepted PUT:
  "Live shape probe fixes", M6; M10 extends M6's job rule for a container's `ephemeralStorage`,
  `""`, null and no key being one value, to an app's containers), and by `systemData.createdAt`;
  an app's also by `latestRevisionName` and its revision count, a job's by its execution count,
  since a job has no revisions (its record says so).
- Outcomes: `honoured` (412), `ignored` (2xx, nothing changed beyond the stamps; `not honoured`
  until batch 73) and `inconclusive` (any other answer, no answer, or not sent); for a role
  assignment, `answer`: the provider's real HTTP answer, as it is. A change beyond the stamps, or
  a readback after that can't be read, is `not honoured with effect`, a role assignment's included.
- The record (`vlite.s8-safety-probe/4`) holds the kind and header, the creation's operation and
  body hash, why it was not sent, the answer's status, error code and hash, a 2xx's operation
  (kind, outcome and error), whether the outcome is unknown and the PUT's exception message, the
  hashes of both readbacks, the counts, the changes, the changed paths and the outcome. The record
  is written before anything else happens. Then the first of these that applies stops the probes,
  and no PUT follows: an effect (the pinned effect stop, and the run stops); the PUT's own
  exception, whatever it says, passed on as it was; and an unknown outcome, meaning no status, a
  5xx, or a 2xx whose operation is not known to have succeeded (the pinned unknown stop). An
  `ignored` probe stops nothing: the probing goes on (batch 73, M6). Each pinned stop's message
  starts `s8_probe_stop:`.
- The changed paths (`changedPaths`, M10) say where the two readbacks' comparables differ, and
  never a value. Each is a JSONPath from `$` (`.name`, or `["name"]` for a name that is no
  identifier, and `[i]` for an index) with its kind, `added`, `removed` or `changed`; they are
  sorted by ordinal path, each once. Arrays compare by index, so a length change lists the extra
  indices. The list is `[]` when the comparables are equal, and null, as is
  `changedPathsTruncated`, when no readback after was read (one that can't be read, or a probe not
  sent). At most 1024 are listed; past that, `changedPathsTruncated` is true. The bound is above
  the w0 app's 341 `outboundIpAddresses`, whose index paths sort before `runningStatus` and
  `template`.
- Rows (`ConvertTo-VLiteS8SafetyTableRows`): the ledgers give the first column (the create PUT
  with `If-None-Match: *` was confirmed, or answered with an operation header), `systemData`
  (each resolved readback's ownership proof), `createdAt == lastModifiedAt` (a create proved by
  `systemData`) and the last two columns (each accepted DELETE's operation header, and the
  headers' kinds); the probe records give the two `honours` columns. A cell reads
  `rehearsal: <value>`, for example `rehearsal: yes (HTTP 412 PreconditionFailed)`,
  `rehearsal: no, ignored (HTTP 200)` or `rehearsal: inconclusive (not sent)`, and what the run
  did not observe stays
  `unverified (offline)`. A create's operation header shows only in the ledger's own records:
  owner review S2 clears it from the operation's latest record. These cells count toward no gate
  or row.

#### Wiring (R2b)

`New-VLiteS8SafetyProbeSeams -Transport -Persist -TargetGate` (each required) binds `ArmGet` to
`ReadRaw`, `ArmList` to `ProbeList`, `ArmCreation` to `ProbeCreation` and `ArmProbePut` to
`ProbePut`, and passes the gate on. Every request carries the pinned subscription and resource
group.

`ProbePut` takes an ID, an operation ID and a header, and no bytes. It admits only an exact
owned target of the seven probe types, never an original or driver step job, one of the two
exact conditional header/value pairs, and an ID whose `CreateExact` this transport saw confirmed
in this process (present and settled; a job's only with the outcome `Succeeded` and a readback
that settled present, the F1 note below), naming that
creation's operation. It sends that creation's body, the same string again, at the pinned API
version. The transport keeps the body in memory only, never writes, logs or hashes it (an app's
or job's body carries secret values), and forgets it once a `DeleteExact` of the ID is
attempted. It returns the exact response octets, status and ARM `error.code`, through the
sender's byte cap and deadline. One exchange, never retried. A 2xx that names an operation
(`Azure-AsyncOperation`, else `Location`) is waited out with GETs only before `ProbePut`
returns, by `Wait-VLiteS8ArmOperation`, which refuses a foreign or malformed operation URL
before any GET; a 202 naming none, or a wait that fails, returns the operation's outcome as
unknown, with the reason. `ProbeCreation` is local: the creation's markers, never its body, or
nothing, and it sends nothing. `ProbeList` reads only an owned app's revisions or job's
executions, following next links only on that same endpoint and pinned API version.

`Invoke-VLiteS8SafetyProbes -Plan -Ledger -Seams -Eligibility` refuses before any request unless
the eligibility is this process's, unclaimed and bound to the plan's run and hash
(`s8_probe_refused: eligibility`), and unless the seams have a target gate
(`s8_probe_refused: seams`). It claims the eligibility, so nothing else runs under it, and spends
it when it returns, whatever happens; `Revoke-VLiteS8ProbeEligibility` withdraws one the caller
won't use. It selects all seven targets and probes them in the table's order, but the role
assignment last (`$script:VLiteS8SafetyProbeLast`, the coordinator's ruling on call 4): the
registry, identity, account, container, app, job, then the grant. Before each target's first
call it calls `TargetGate` with `[ordered]@{ index; type; id }` (the index from 1, in that
order), the rehearsal's step gate (lane 1, L1-F6), ignoring its output; a throw stops the probes
there, passed on as it was, with nothing more sent or written. Then it runs `IfNoneMatch` then
`IfMatch` on the target and returns the records in that order. The caller's create-only `Persist` writes each record in its
private evidence directory. Any stop, refusal or persistence failure ends the runner without a
later probe; pre-read and target refusals send no PUT and write no record. A single probe
(`Invoke-VLiteS8SafetyProbe`) refuses, before any call, an eligibility its runner hasn't claimed,
and from its PUT on any exception spends the eligibility before it propagates, so no PUT follows a
stop even in a caller of its own that catches it (N1).

`-Mode Plan` lists each probe's requests in its `rehearsal=` list (R2c, [`dd009-s8-rehearsal-mode.md`](dd009-s8-rehearsal-mode.md)),
on the same targets, in the run order (the grant last): `Get-VLiteS8SafetyProbePlanTargets` applies this choice at plan
time. The imported registry has no
requests there, since the run never sends it any. Each PUT names its body as the target's creation and that creation's
operation (a job's may be a retry's, as the ledger shows), and each is followed by the operation polls a 2xx would
start. The qualify suite runs the probes on a phase-2 run's resources and checks that they send exactly the listed
requests, less those polls, which its fake never starts.

Residuals.
- A provider that applies the PUT and stamps a field of its own besides the ones batch 73 reads
  as stamps (a container's `lastModifiedTime`, a role assignment's `updatedOn` and a job
  container's `ephemeralStorage` dropped from `""`, each seen live) reads as an effect and
  stops the run: the probe errs toward stopping.
- An update a provider applies later without naming an operation goes unseen by the probe; one
  it names is waited out first. A wait that fails stops the probes with an unknown outcome, and
  that operation may still be running when cleanup resolves the resource again.
- The transport's `ProbePut` does not check the eligibility: the runner enforces it (finding 4,
  runner side). A direct call still needs the creation binding, so it can only send a creation's
  own bytes again, to that creation's ID, from the process that created it.
- The registry is never probed: its two `honours` cells read `rehearsal: inconclusive (not sent)`.
- Until batch 73 any 2xx stopped the probing, so the role assignment, the likeliest to answer
  one, ran last. Live, every provider answered 2xx (M6), so an `ignored` 2xx now stops nothing
  and every target is probed unless an effect, an exception or an unknown outcome stops it. The
  role assignment still runs last.

### R2b live-safety fixes (review df86af61, batch 72)

The pool's live-safety review of R2b's probes (plan 2b84a589, report df86af61, at `47e74809`)
found one HIGH, three MEDIUM and one LOW finding. The coordinator added a residual, and lane 1
(report 58f8d5a7) asked for a per-target step gate (L1-F6). This change is on `41d89c72`, the
CI child's integrated R2 line, and lands through that line in batch 72. Only these files change:
`s8-safety-probes.ps1` and its suite; in `s8-arm-transport.ps1`, the probe region and the
creation bookkeeping of `CreateExact` and `DeleteExact`, with their suite cases; this document;
step 7 of `dd009-s8-rehearsal.md`; and W1a (`s8-producer-policy.json`), regenerated with
`-WritePolicy` only, which changed exactly the two modules' blobs.

| Finding | Fix |
|---|---|
| 1, HIGH: a raw `ProbePut` sent caller bytes to any owned ID, created or not | `ProbePut` takes no bytes: only an ID the transport saw created and confirmed in this process, naming that creation's operation, with that creation's own body (`Register-VLiteS8ArmCreation`, `Invoke-VLiteS8ArmProbePut`) |
| 2, MEDIUM: the body was rebuilt from the readback (secrets dropped), and the ownership check was weaker than cleanup's | the creation's own bytes, which the transport alone holds; the readback before must pass cleanup's tag, identity and grant predicates (`Test-VLiteS8SafetyProbeOwned`; QDW :1820-1837) |
| 3, MEDIUM: an exception without the `s8_probe_refused` prefix was swallowed, and probing went on | any PUT exception is recorded `inconclusive` with an unknown outcome, then passed on as it was; no PUT follows |
| 4, MEDIUM: no planned-stop or C4 guard | the eligibility, required by the runner before any request, single-use, and checked again before each PUT |
| 5, LOW: a role assignment's refusal was recorded as `answer` | `answer` needs a real HTTP status; otherwise `inconclusive` |
| Residual (coordinator): a 2xx means the conditional was ignored | any 2xx ends the probing after its record; an operation it names is waited out with GETs only first, and recorded. Batch 73 replaced this (the shape probe's M6): a 2xx that changed nothing beyond its provider's stamps is recorded `ignored`, and the probing goes on |
| L1-F6 (lane 1): one step gate per probe target | `TargetGate`, before each target's first call |

Judgment calls. The coordinator confirmed each of these but the fourth, which it overruled, and
accepted both residuals as recorded:
- The imported registry is not probed. Phase 1 created it in another process, so its bytes are
  not here, and the brief allowed skipping it as inconclusive. Regenerating them from phase 1's
  plan was the other option; it would need a second body builder for one row.
- A 5xx is recorded as the answer it is, with an unknown outcome, then the unknown stop: a
  gateway error can follow a write that took effect.
- When several stops apply, the order is effect, the PUT's exception, unknown, ignored. A PUT
  exception with an observed effect is recorded `not honoured with effect`, with its message and
  an unknown outcome, and stops as an effect. Since batch 73 (M6) an `ignored` probe stops nothing.
- Any 2xx stops the probing. It was proposed in the table's order, and overruled: the runner
  probes the role assignment last. Its identical re-PUT is the likeliest to answer 2xx, and in
  table order that stop would leave the app's and the job's `honours` cells unverified every time
  ("Run order", below). Since batch 73 (M6) an ignored 2xx stops nothing, and the grant still
  runs last.
- `TargetGate` has no default. Its throw spends the eligibility, and the gated target has no
  record. The registry is gated too.
- The eligibility lives in this process's memory, so a restarted process needs a new one, at a
  new planned stop. The transport keeps no eligibility state.
- The record schema is now `vlite.s8-safety-probe/2`, and the row builder refuses `/1` records.
  Batch 73 (M6) made it `/3`, and the row builder refuses `/2`.

#### Red first

Before the module edits, the new suites ran against the modules at `41d89c72`, on pwsh 7 and
Windows PowerShell 5.1, with identical output. The probe suite needed a scaffold appended to the
old module, never committed: `New-VLiteS8ProbeEligibility` returning a fixed eligibility and an
empty `Revoke-VLiteS8ProbeEligibility`.

- `s8-arm-transport.test.ps1`, exit 1: `probe binding: 6 of 6 failed`. Finding 1's own case
  failed on its first request, the review's raw one: `F1: a raw ProbePut to a planned ID this
  process never created reaches no sender, in either request shape : Expected \As8_probe_refused:
  request fields\z, got ''`. The other five failed on the new interface (`request fields`, and
  `unsupported transport request` for `ProbeCreation`).
- `s8-safety-probes.test.ps1`, exit 1: `35 of 45 cases failed (325 checks passed)`. The old
  runner made calls with no eligibility (`the runner refuses before any call…: s8_probe_refused:
  no creation in this process`) and never called a gate (`a target gate that is null: expected
  s8_probe_refused: seams, got 's8_probe_refused: no creation in this process'`). A PUT exception
  lost its unknown outcome (`the refusal invented an ARM answer or lost its unknown outcome`). It
  went past ownership to the PUT (`the registry with an expected tag altered: expected
  s8_probe_refused: readback, got 's8_probe_refused: no creation in this process'`), PUT the
  registry, and lost the effect stop (`runner lost stop`). The single-probe cases, two target
  cases, two table cases and the seams case failed on the new interface (`s8_probe_refused:
  target`, `s8_probe_refused: records`, no `ArmCreation`). Ten cases passed on the old code, so
  they are not failing-first: the doc table, three target refusals, both readback parsers, the
  table's "seven rows" and "refuses", the R2b refusal propagation and the R2b ordinal case.
  Five assertions came after the red run, to kill mutants, so they are no failing-first evidence:
  a plan listing a target twice, and the four marked in the mutant table below.

#### Green

From the checkout, with `-NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`, all
exit 0, on the final tree: the run order and the review fixes below included. The checks at
`41d89c72` are in brackets.

| Suite | pwsh 7 | Windows PowerShell 5.1 |
|---|---|---|
| `s8-safety-probes.test.ps1` | 3753 checks, 50 cases [2066, 32] | 3753 checks, 50 cases |
| `s8-arm-transport.test.ps1` | 997 [911] | 997 |
| `s8-ordinal.test.ps1` | 67 [67] | 67 |
| `s8-rehearsal.test.ps1` | 153 [153] | 153 |
| `s8-producer-policy.test.ps1` | 271 [271] | 271 |
| `qualify-disposable-writer.test.ps1` | 3731 [3731] | 3731 |

#### Mutants

Each probe-suite mutant ran in its own copy outside the checkout (`-Mutants -Scratch`, split into
six lanes with `-MutantIds`), on both shells; each transport mutant ran in memory
(`s8-arm-transport.test.ps1 -Mutants`). Both comment-only controls survived, and both harnesses
found the checkout unchanged.

Probe suite: 188 mutants and the control. At `ca5e4277` the table had 173. On pwsh the first pass
killed 169. Four survived (C06, G07, E10 and O13), each a guard no case exercised; E10 showed that
nothing pinned a spent eligibility refusing a single probe. Four test-only additions kill them
(marked below), and those four and the control then ran again on that suite. On Windows
PowerShell 5.1 the whole table ran on that suite. All 173 were killed on both shells, each by the
same case. The run order and the review fixes below added Q01-Q03 and N01-N12, and re-anchored
E13 and W15; the whole table then ran again on both shells: all 188 killed, each by the same case on both shells. The table lost
the mutants of code this fix removed: the readback body builder's (B01-B08, B14, B15 and P46), the
record's probe body hash (P39) and the prefix-retention rethrow (W18). P07 is now equivalent
(below).

Transport: 61 mutants and the control, all killed on both shells, each by the same case.
B01-B10, C01-C04 and W01-W06 are new (B10 for the F1 note below, which re-anchored B02); P03, P18, P19, P23 and P24 are re-anchored on the creation's body; P13-P16, the
caller-bytes checks, went with that code. After this document's last edit before the commit, D01
and D02 (which alter the safety table above) and the control ran again on both shells: both
killed, the control survived.

The fix's own mutants, each killed on both shells by the case named:

| Mutant | Change | Killing case |
|---|---|---|
| Transport B01 | return a non-job create's readback before keeping its creation | F2: ProbePut sends the creation's own bytes, its secret value included, and only those |
| Transport B02 | keep a job's creation whatever its outcome | F1: a failed job create is no creation, a Succeeded retry is, and any delete attempt forgets one |
| Transport B03 | keep the creation after a delete attempt | the same |
| Transport B04 | keep no markers with the creation | F2: ProbePut sends the creation's own bytes… |
| Transport B05 | send a placeholder body when there is no creation | F1: a raw ProbePut to a planned ID this process never created reaches no sender, in either request shape |
| Transport B06, B07 | ignore the creation's operation, or a non-text one | F1: only the creation's own operation; another, none, a non-text one or caller bytes refuse, unsent |
| Transport B08 | take the caller's `bodyBytes` again | F1: a raw ProbePut… |
| Transport B09 | answer some other creation for an unknown ID | F1: a failed job create… (a deleted resource is still a creation) |
| Transport B10 | keep a `Succeeded` job's creation though its readback settled absent | F1 note: a job create whose operation Succeeded but whose readback settled Absent holds no creation |
| Transport C01 | `ProbeCreation` answers the whole creation, its body included | F2: ProbeCreation answers each creation's markers, never its bytes, nothing for an ID never created, and sends nothing |
| Transport C02, C03 | `ProbeCreation` without its request-shape or target check | the same |
| Transport C04 | the local request needs a method | F1: a failed job create… (`s8_probe_refused: method`) |
| Transport W01, W02, W03, W06 | no wait for a 2xx's operation; a wait for 200 and 201 only; a 202 naming none is done; `Location` ignored | Residual: a 2xx naming an operation is waited out with GETs only; one that can't be, or a 202 naming none, is unknown |
| Transport W04, W05 | a failed operation answers `Failed` rather than unknown with its reason; a failed wait throws instead | the same |
| Transport P18, P19 | another API version; the creation's body without its secret value | F2: ProbePut sends the creation's own bytes… |
| Transport P23, P24 | a second PUT; the answer completed as a create's would be | F2: … (2 exchanges, not one); Residual: … |
| S01 | record schema `/1` | probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed |
| C01, C05 | no `skipped` on a record not sent; a missing creation treated as present | creation: a target whose creation this process does not hold is recorded not sent, and the run goes on (F1) |
| C02, C03, C04 | ignore the creation's operation, plan or body hash | creation: one naming another operation, plan or body refuses before anything is read (F1) |
| C06 | accept a creation that is no dictionary | the same, after adding a row holding the right markers |
| O01, O02, O06 | no expected-tag check; no identity principal or client check; tag names compared with case | probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2) |
| O03, O04, O05, P30 | no grant principal, role or scope check; no incarnation check | the same |
| O07, O08, O09 | no expected tags carried; the identity's client or the grant's scope taken from the wrong field | targets: the first planned resource of each type, in the table's order, bound to its latest ledger record |
| O10, O11, O12, O14, O15 | a principal or client that is no GUID; a field the type lacks; tags on a grant; non-text tag values; an empty role or scope | probe: refuses a kind, target, seams or eligibility that are not one, before any call |
| O13 | expected tags that are no dictionary | the same, after adding a target holding its own tags in a `NameValueCollection` |
| F01, F02, F03, F07 | the PUT's exception escapes before its record, or is swallowed after it; no message recorded; a role assignment's no-answer is `answer` | probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5) |
| F04, F06 | a 5xx's outcome is known; no unknown stop | probe: a 5xx is an answer whose outcome is unknown: the record, then the unknown stop |
| F05, G02, G03, G04, G05, G06, G09 | an unsettled operation's outcome is known; any operation is settled; its kind, outcome or error unrecorded; the answer's operation ignored; one that is no dictionary counts as settled | probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown (residual) |
| G07 | read an operation that is no dictionary | the same, after adding a row naming `Succeeded` |
| G01, P40 | no stop after a 2xx; the readback after recorded as the one before | probe: a 2xx that changed nothing beyond systemData and etag is not honoured: the record, then the stop (residual) |
| G08, P41, P42, E16 | an answer with no operation is unsettled; no answer hash; no error code; the issued eligibility never registered | probe: every type, both kinds, honoured (412)… |
| G10, G11, G16 | no gate call; the gate always sees index 1; the index never advances | eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4) |
| G12 | the runner accepts seams without a gate | runner: refuses seams without a target gate, before any call (L1-F6) |
| G13, G14, W12, W24, W25 | the seams builder needs no gate; its gate does nothing; the PUT names another operation; `ProbeCreation` asks about another ID; the answer's operation dropped | R2b seams preserve requests and exact answers, and pass the gate on |
| G15 | the gate's output leaks into the runner's | eligibility: the runner refuses before any call without this run's live, unclaimed one (F4) |
| E01, E02, E03, E04, E05, E17, E18, E19 | issue with no scan, with findings, without `CANDIDATE`, at any stop, for a malformed run ID or plan hash, or for scans that are no integer; the foundation stop read as the checkpoint | eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4) |
| E06, E07, E11, E12 | ignore the binding, the shape, the run ID or the plan hash | eligibility: the runner refuses before any call without this run's live, unclaimed one (F4) |
| E08, E09 | ignore the claim; never claim | eligibility: single use… |
| E10 | never spend the eligibility when the runner returns | the same, after adding a single probe under the spent eligibility |
| E13, E15 | the single probe's first check (its claim check since N1) skipped; an all-zero nonce, which a forged one matches | probe: refuses a kind, target, seams or eligibility that are not one, before any call |
| E14 | the single probe's check before its PUT skipped | eligibility: every probe checks it again just before its PUT (F4) |
| P13 | the effect stop before the record is written | probe: no answer is inconclusive… |
| P38 | no seam checks in the single probe | probe: refuses a kind, target, seams or eligibility… |
| R16 | two records of one type and kind | table: refuses a ledger record or probe record that is not one |
| W17 | the runner swallows a probe's exception | probe: any PUT exception, whatever it says, is recorded with an unknown outcome and passed on as it is (F3) |
| Q01 | the runner in the table's order | runner: the target gate runs before each target's first call, in the run order: the table's, the grant last (L1-F6, call 4) |
| Q02 | the job last instead of the grant | runner: the target gate runs before each target's first call, in the run order: the table's, the grant last (L1-F6, call 4) |
| Q03 | the grant never probed | eligibility: the runner refuses before any call without this run's live, unclaimed one (F4) |
| N01 | the single probe keeps its eligibility after an exception that follows its PUT | eligibility: any exception after a single probe's PUT spends its eligibility first; a return or an earlier refusal leaves it (N1) |
| N02 | the single probe swallows an exception that follows its PUT | probe: a 2xx that changed nothing beyond systemData and etag is not honoured: the record, then the stop (residual) |
| N03 | the single probe takes an eligibility its runner hasn't claimed | eligibility: a single probe refuses one its runner hasn't claimed, before any call (N1) |
| N04 | no genuine-create check of a markers-only readback's `systemData` | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N05 | the genuine-create check with `createdAt` ledgered too | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N06 | `lastModifiedAt` not read | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N07 | `createdAt` not compared with `lastModifiedAt` | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N08 | the creator not compared | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N09 | the creator's type not compared | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N10 | a creator or type that is no text compared | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N11 | the creator compared without case | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |
| N12 | the readback's `systemData` not kept | probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2) |

Equivalent, so not in the table: initialising the probe's answer to a fake one (P07), since only
a PUT without an exception reads it; target selection's check that a planned resource's ledgered
expected tags are a dictionary, which `Assert-VLiteS8LedgerRecord` already requires; and, in the
transport, requiring a method field on `ProbeCreation`, since a missing method compares equal to
the empty one (replaced by a polarity mutant, C04).

#### Run order (the coordinator's ruling on call 4)

The coordinator kept "any 2xx stops" and overruled table order: the runner probes the role
assignment last, and every other target in the table's order. The rendered table keeps its row
order; only the execution order changed. `$script:VLiteS8SafetyProbeLast` names the type, and
`Invoke-VLiteS8SafetyProbes` runs the other targets first. Batch 73's M6 replaced "any 2xx
stops" ("Live shape probe fixes", below); the grant still runs last.

- Red first, the new tests against `ca5e4277`'s module, identical on both shells:
  `3 of 46 cases failed (3714 checks passed)`. The new case, a fake whose grant alone ignores its
  conditional and answers 200, stopped after nine records: the registry, identity, account and
  container (two each), then the grant; the app and the job were never probed. The gate-order
  case failed at gate 5 (`TargetGate 5 Microsoft.Authorization/roleAssignments …`) and the
  record-order case at record 8 (the grant).
- Green on both shells then: 3746 checks, 46 cases; the final counts are in "Green", above. W1a
  was regenerated with `-WritePolicy`.
- Mutants: Q01-Q03 (in the table above), killed on both shells. W15, the runner probing only
  its first target, is re-anchored on the new target list.

#### Review of `ca5e4277`: N1, N2 and the F1 note

The coordinator's early review of `ca5e4277` (a local code-review agent, offline, both shells)
found F1, F2, F3, F5 and the residual fixed: no path PUTs a protected resource, or anything this
process didn't create. It found F4 and L1-F6 partial, through N1 below and the CI child's N3 (the
rehearsal's default probe seam passes no eligibility or gate, in their batch-72 wiring). This
commit fixes N1, N2 and the F1 note, with the run order.

| Finding | Fix |
|---|---|
| N1, LOW: `Invoke-VLiteS8SafetyProbe` took any issued eligibility, claimed or not, and never spent it: a caller of its own that caught each stop kept PUTting | the single probe refuses, before any call, an eligibility its runner hasn't claimed; from its PUT on, any exception (a pinned stop, the PUT's own, a failed readback after or record) spends the eligibility before it propagates |
| N2, LOW, latent: with no `createdAt` ledgered (ownership proved by markers only), a readback whose `systemData` cleanup refuses as a foreign update passed the probe's ownership check | cleanup's genuine-create check (`Resolve-VLiteS8Operation`, QDW :2172-2181): `createdAt` equal to `lastModifiedAt`, and the creator and its type equal to the last modifier and its type |
| F1 note, LOW: a job whose create operation ended `Succeeded` but whose readback settled absent kept its creation, so a direct `ProbePut` could target that absent ID | `CreateExact` keeps a job's creation only when its outcome is `Succeeded` and its readback settled present |

Judgment calls:
- N1: a refusal before the PUT (the creation, the readback before, or the eligibility checked
  again) leaves the eligibility, as the review asked: nothing was sent, and the runner stops on
  the refusal and spends it anyway. Only the runner claims; there is no claim function.
- N2: the probe is at least as strict as cleanup, never less. Cleanup compares the creator and
  its type with `-cne`; the probe requires text on both sides and compares them ordinally, so a
  value cleanup might accept by conversion (a number) refuses the probe, never the reverse. With
  `createdAt` ledgered, only it is compared, as before.
- The test helper `New-Probe` claims each single probe's eligibility, as its runner does.

Red first, the new cases against the modules before these fixes (`ca5e4277` with the run order),
identical on both shells:
- `s8-arm-transport.test.ps1 -ProbeOnly`, exit 1: `probe binding: 1 of 7 failed: F1 note: a job
  create whose operation Succeeded but whose readback settled Absent holds no creation : a job
  that reads absent is a creation`. Its precondition held: the create read `Absent` with the
  outcome `Succeeded`.
- `s8-safety-probes.test.ps1`, exit 1: `4 of 50 cases failed (3750 checks passed)`.
  - N2: each of the eleven markers-only variants (modified later, by another, by its creator in
    capitals, or by another kind of principal; no creator, a creator that is no text, no last
    modifier, no creator type, no last modifier type, no last modification time, or one that is
    no time) was sent: `'', 1 PUTs`.
  - N1, an unclaimed eligibility: `expected s8_probe_refused: eligibility, got ''`.
  - N1, each of the five exceptions after a PUT (the effect, unknown and ignored stops, the PUT's
    own exception, a record that could not be written): `the eligibility outlived it`, and the
    next probe was sent.
  - N1, the review's loop over every target and kind under one eligibility, every PUT answered
    2xx: `a caller's own loop sent 12 PUTs under one eligibility`; fixed, it sends one.
  The controls in those cases passed before the fixes, so they are no failing-first evidence: a
  probe that returns, or refuses before its PUT, keeps its eligibility; genuine creates, and every
  variant with `createdAt` ledgered, are sent.

Green is in "Green", above. W1a was regenerated with `-WritePolicy` only: exactly the two modules'
blobs changed (`s8-safety-probes.ps1` 478e78aa to f466c964, `s8-arm-transport.ps1` 4bfe37d6 to
90efe738). N01-N12 and B10 are new mutants, and E13 and B02 are re-anchored; each is killed on
both shells by the case named in the tables above.

### Live shape probe fixes (batch 73)

Before go-2, the coordinator probed ARM's live response shapes (2026-12-08). The probe made
read-only GETs, plus a gated throwaway identity, storage account, container, grant and two jobs
(one with an execution). It replayed each live response through the harness's own functions
(`Q:\Temp\shape-probe-report.md`, with the raw samples). Afterwards the resource group was back to
its seven baseline resources. Seven mismatches came out of it, and the coordinator ruled on each:

| Finding | Fix |
|---|---|
| M1: `ManagedEnvironmentUsages_List` items carry no `unit` | Batch 73's capacity fix (`dd009-s8-readiness.md`, section 1) |
| M2: an identity's create answers 201 with a `Location` that is its own path, relative (`/subscriptions/.../resourcegroups/...`), with no `Azure-AsyncOperation` and its final body. `Complete-VLiteS8ArmResponse` validated it as an operation URL and threw, at phase 2's first create | A 200 or 201 polls only its `Azure-AsyncOperation`, validated as before. Its `Location` is never polled, and such a create settles by its exact readback. A 202, and a DeleteExact 201, keep the old rule: they need an absolute `Azure-AsyncOperation` or `Location` that `Get-VLiteS8ArmOperationPath` admits. A job's 201 with `Azure-AsyncOperation` is still polled |
| M3: Microsoft.App writes `systemData` times with no offset (`2026-12-08T01:36:08.2306127`, an environment's `...05.359022`); ACR writes `Z` or `+00:00`. `ConvertTo-VLiteS8OwnershipTime` refused them, the create was marked foreign, and cleanup refused the whole run | The offset-less ISO 8601 round trip, with 0 to 7 fractional digits, reads as UTC (ARM documents these times as UTC). The parse is exact, in the invariant culture, with no other format, so a malformed value still refuses. Its callers are `Resolve-VLiteS8Operation` (two of them), `Read-VLiteS8SafetyProbeState` and `Assert-VLiteS8LedgerRecord`. A fresh job's genuine-create rule (`createdAt` equal to `lastModifiedAt`, by the same creator and type) holds on the live sample |
| M4: after a job's DELETE (202, polled to 204), the first GET answers 404 `ContainerAppsJobNotFound`. `ResourceNotFound` comes only 10 to 30 seconds later | Absence codes are per type (`Test-VLiteS8ArmAbsentCode`). Every type keeps the four generic codes. A job also takes `ContainerAppsJobNotFound`, and an app `ContainerAppNotFound` (the same provider's convention; apps were not sampled). Each code is compared ordinally, and any other code still refuses |
| M5: a job PUT with `"env": []` reads back with no `env` key, so C4 projected `[""]` and refused `c4_template_drift` | The projection drops nulls first ([`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md)) |
| M6: no provider honoured `If-None-Match: *` or `If-Match` on a PUT, so the probes stopped at their first PUT (the identity's 200), and the rehearsal could never succeed | Below |
| M7: jobs carry no ETag (PUT, GET or list) | No code change. A job create that ends `Failed` stops the run with `job retry requires the failed job ETag; no re-create`, and cleanup deletes it by exact ID with a DELETE that carries no `If-Match` (202 live) |

What the probe saw live, per type. These are the coordinator's observations outside the harness, not
rehearsal cells: the table in "Live verification still required" stays the rehearsal's to fill.

| Type | Create | Identical re-PUT, `If-None-Match: *` / `If-Match` | `systemData` | DELETE |
|---|---|---|---|---|
| Identity | 201, `Location` its own relative path, final body | 200 / 200, the readback unchanged | none | 200 |
| Storage account | 202, an absolute `Location` (polled 202, 202, 200) | 200 / 200, the readback unchanged | none | 200 |
| Blob container | 201 with an ETag | 200 / 200; `properties.lastModifiedTime` and the ETag change | none | 200, `If-Match` accepted |
| Role assignment | 201, no `Location` | 201 / 201; `properties.updatedOn` changes (the 201 answer also shows a new `createdOn` and a null `createdBy`, but the readback after keeps both) | none | 200 with a body |
| Job | 201, `Azure-AsyncOperation` (polled to `Succeeded` within about 6 s) | 201 / 201, each naming an `Azure-AsyncOperation`; a container's `resources.ephemeralStorage`, `""` when created, is gone from the readback after (the report's "null" was PowerShell reading a missing member) | no offset; a genuine create's `createdAt == lastModifiedAt` | 202, `Location` (polled 202, then 204), then 404 `ContainerAppsJobNotFound` |
| Container app | not created (an existing app's `systemData` has no offset) | not probed | no offset | not sampled |
| Registry | not created by the probe (go-1b's Image created it; its times carry `Z` or `+00:00`) | not probed | `Z` or `+00:00` | not sampled by the probe. go-2's first cleanup (run `924665f42d3a`): 202 with a `Location`, polled to 200, then a 404 with no `error.code`, then `ResourceNotFound` (M8, batch 74) |

#### The probes after M6

The coordinator's ruling amends call 4's "any 2xx ends the probing", whose aim was to leave no type
unprobed:
- An identical re-PUT answered 2xx, whose readback after differs from the one before only in its
  provider's stamps, is that type's recorded outcome `ignored`, and the probing goes on.
- Any material change still throws the run-stop (`not honoured with effect`), and an unknown
  outcome still stops the probing.
- The stamps are exactly these (`Get-VLiteS8SafetyProbeComparable`): every type's `systemData`
  and `etag`; a blob container's `properties.lastModifiedTime`; a role assignment's
  `properties.updatedOn`; and a job container's
  `properties.template.containers[].resources.ephemeralStorage`, where `""`, null and no key are
  one value, the provider's default. The comparison removes the key when it is `""` or null, and
  any other value compares exactly, so `""` or no key to `1Gi`, and `2Gi` to `""`, null or no
  key, are effects. Each member is matched by its exact spelling, and nothing broader is a stamp.
- The coordinator's amendment of M6 (from the review of `6b82a7a4`, below) set that job rule.
  M6 first read "between `""` and null", from the report's wording, but live the re-PUT removes
  the key: `job-get-1.json` reads `{"cpu":0.25,"memory":"0.5Gi","ephemeralStorage":""}`, and
  `job-probe-inm.json`, `job-probe-im.json` and `job-predelete.json` read
  `{"cpu":0.25,"memory":"0.5Gi"}`. No sample holds null. Nothing else widened: an app's
  container (live, an app reads back a derived, non-empty value, `1Gi` or `4Gi`), a job's init
  containers and a grant's `createdOn` stay exact. M10 (coordinator ruling, 2026-12-08) later
  extended the job rule to an app's containers, by the same code path, since app readbacks show
  `"ephemeralStorage":""` too; init containers and non-empty values stay exact.
- The grant stays last. `probes = 'done'` keeps its meaning: every target probed, none with an
  effect. The safety table then records each type's live outcome.

Judgment calls:
- `ignored` replaces `not honoured`, with the label `no, ignored`, so a cell reads
  `rehearsal: no, ignored (HTTP 200)`. The record's schema is `vlite.s8-safety-probe/3`. The row
  builder refuses a `/2` record and the outcome `not honoured`.
- A role assignment's 2xx stays `answer`, its real answer recorded as it is, as before. Its
  `updatedOn` is still a stamp, so a re-PUT that changed nothing else is no effect.
- "The probing goes on" covers both kinds: an ignored `IfNoneMatch` is followed by the same
  target's `IfMatch`, then the next target.
- A 2xx whose operation is not known to have succeeded now stops with the unknown stop. Probing
  goes on after a 2xx now, so a write still settling must not be followed by another PUT. The
  unknown stop's message names that case. The effect stop's now reads "beyond its provider's
  stamps".
- A job's init containers are not normalized: the live job had none (`initContainers: null`).
- A grant's `createdOn` moving in its readback is a re-created grant, so it is an effect. Live,
  only the 201 answer showed a new `createdOn` (`ra-probe-im.json`); the readback after kept the
  first (`ra-predelete.json`).

#### The fake ARM's defaults

`s8-arm-fake.test-helper.ps1` now answers as the probe saw, so every phase-2, rehearsal and
cleanup case runs on the live shapes:
- Microsoft.App `systemData` times carry no offset;
- an identity's create answers 201 with its own relative path as `Location`;
- a job's create answers 201 with an `Azure-AsyncOperation`, its body `InProgress`, and that
  operation's first poll answers its end (`job-put.json`, `job-op-poll1.json`);
- a job carries no ETag, reads back without an `env` it was created with empty (its executions
  too, as job 1's did live), and its first GET after its delete answers 404
  `ContainerAppsJobNotFound`;
- usages carry no `unit`.

Knobs give back the other spellings for the cases that pin them: `AppTimeSuffix` (`Z` or
`+00:00`), `IdentityCreateLocation` (none, or an absolute URL), `JobCreateAsync` (a job create
with no operation header), `JobEtag` and `JobDeletedNotFound`. The F2g job-retry cases set
`JobEtag`, and so does F2's 412 case on the step path, which pins the DELETE's exact `If-Match`;
the end-to-end step case runs on the live shape, its DELETE with no `If-Match`. The live PUT
answers' `Z` spelling for Microsoft.App is not modelled: the harness reads ownership only from
readbacks.

#### Evidence

Red first, on both shells, each suite against the code before its fix. Every failure was the same
on both shells:
- M2 and M4: `Test-ShapeProbeTransport` (`s8-arm-transport.test.ps1`) failed 8 assertions. M4's
  four: a job's `ContainerAppsJobNotFound` and an app's `ContainerAppNotFound` were no settled
  absence, a job's `DeleteExact` did not settle on the first, and a DELETE answered with it did
  not read absent once. M2's four: an identity's 201 with its live relative `Location`, or with an
  absolute operation `Location`, did not settle by its readback alone; a 200 naming an
  `Azure-AsyncOperation` was not polled; and a 200 naming a relative one was not refused as an
  invalid operation URL.
- M3: 11 assertions. Five were reads of offset-less times: the three live ones, a whole second and
  one fractional digit. Six were on a drv job carrying the live job's `systemData`: its genuine
  create, its ledger read back with `createdAt`, the same incarnation, another one, a last
  modification spelled with `Z`, and a modification a second after the create.
- M5: `s8-c4-evidence.test.ps1` stopped at `M5: a live container without env projects env [""], not []`.
- M6: `s8-safety-probes.test.ps1` failed 24 of 55 cases (704 checks passed). The live-provider
  cases stopped at `s8_probe_stop: a safety probe's conditional PUT was answered 2xx, so the
  provider ignored it`.
- The coordinator's amendment of M6 (from the review of `6b82a7a4`): the probe suite, its live
  provider now removing a job container's `ephemeralStorage` as live, failed 4 of 56 cases (4298
  checks passed). The runner cases on the live providers stopped at the effect stop on the job,
  and the new case fed the live job's properties before and after (`job-get-1.json` and
  `job-predelete.json`'s) read them as an effect.

Green, on both shells:
- transport: 1074 checks after M2 and M4, 1110 after M3, 1111 on the new fake, and 1114 with the
  review's pins: a job create answered 201 with an `Azure-AsyncOperation` (polled once, the
  operation journaled first, `onTerminal` handed the operation's body), and `20261208T013608` and
  `2026-12-08 01:36:08` refused;
- C4: 558;
- probes: 4355 checks in 55 cases, and 4501 in 56 after the amendment;
- cleanup: 339 checks in 20 cases, on the new fake, its job creates answered as live.

The rehearsal (254 on pwsh) and every other suite ran again at batch 73's final commit
([`dd009-s8-readiness.md`](dd009-s8-readiness.md), section 4).

Mutants:
- The transport's shape mutants (`s8-arm-transport.test.ps1 -ShapeMutants`, in memory): S01-S21
  were each killed on its own `SHAPE:` assertion, by the same one on both shells. The
  comment-only control S00 survived.
  - S01-S04 bend M2's rule: a 201's or a 200's `Location` polled, a 200 kept out of the
    `Azure-AsyncOperation` branch, and a DeleteExact 201's `Location` no longer validated.
  - S05-S10 bend M4's: any type's code taken, the job's or the app's code dropped, codes compared
    without case, and the GET's or the DELETE's check blind to the type.
  - S11-S16 bend M3's parse: no parse, local time, the lenient `TryParse`, minutes or a space
    admitted, and the format list untyped (it binds the one-format overload).
  - S17 compares the genuine create's times as raw strings.
  - S18 and S19 (the review's T7 and T9) admit the basic form `yyyyMMdd'T'HHmmss` and a space for
    the `T`; S20 and S21 (T6) never hand a job create's operation body to `onTerminal`, and never
    wait a job create's operation.
- C4: D68 (the null drop reverted) and D69 (env always `[]`) were killed on both shells, each by
  the same case, and C00 survived ([`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md)).
- The probe suite's table, 203 mutants and the comment-only control, each in its own copy outside
  the checkout (`-Mutants -Scratch`), at `6bbdd5ea` (the amendment), through the evidence brief
  `89976180`. Batch 73 retired G01 (no stop after a 2xx, now the rule), moved S01 to the schema
  before `/3`, and added M01-M16:
  - M01-M05, M07 and M14 widen a stamp: a container's `lastModifiedTime` or a grant's `updatedOn`
    on every type, any `ephemeralStorage` value, the job's rule on every type, init containers
    too, a stamp matched without case, and a grant's `createdOn` (the review's P6). M06 keeps the
    key, as null (the shipped bug); M15 and M16 keep a null or a `""` one. M08 stops again on an
    ignored outcome, M09 records it `inconclusive`, M10 lets an unsettled operation's 2xx through,
    M11 compares blind to the type, M12 drops the `ignored` label from the cell, and M13 removes
    M3's offset-less parse.
  - pwsh: all 203 killed, each on an assertion, in three lanes on three pool machines, and S00
    survived on each, with the checkout unchanged and an empty `AZURE_CONFIG_DIR`. M01-M05, M07
    and M14 die on "only each type's own stamps"; M06, M11, M15 and M16 on "as the live providers
    answered"; M08 and M09 on "a 2xx that changed nothing beyond its provider's stamps is
    ignored"; M10 on the unknown stop of a 2xx whose operation was not known to have succeeded;
    M12 on the table's columns; and M13 on Microsoft.App's offset-less times.
  - Windows PowerShell 5.1: batch 73's own and every older mutant whose killing case batch 73
    changed. M01-M16 were all killed, by the same cases as on pwsh, and S00 survived. The 17
    older ones (P11, P15-P17, P32, P40, F04-F06, G02-G07, G09 and N02) were all killed, each by
    the same case as on pwsh, in two lanes on a pool machine, and S00 survived in each.
  - After this document's last edit, the suite (4501 checks, 56 cases), D01, D02 and the control
    ran again against it on both shells: D01 and D02 were killed by the safety table's case, and
    the control survived.

Residuals:
- The probe path's `Wait-VLiteS8ArmProbeOperation` still waits out a 2xx's `Location`. M2 changed
  the create path's rule, not the probe's, and no live re-PUT named a `Location`.
- `s8-plan-commands.ps1`'s probe comment said any 2xx stops the probing; batch 73's remainder
  didn't edit that file (S3 owns it). Batch 74 (S3's B2, `991640cf`) restates it, and the poll's
  `when` that Plan prints in its `rehearsal=` line is now:
  `"when":"only after a 2xx naming an operation (the conditional ignored): Azure-AsyncOperation by status, else Location, waited out with GETs only (residual R-PROBE-LOCATION); then the reads after. A 2xx whose reads after differ from those before only in the provider's stamps is recorded ignored, and the probing goes on; a change beyond the stamps, or an unknown outcome, stops the run"`
  - An app's `ContainerAppNotFound` was not sampled live.
  - R1, the seed's wait for w0, is N/A by structure (the coordinator's ruling of 2026-12-08): a
    gateway-trusted backend reads the control state before the writer's authority, so w0 can't print
    `writer_authority_missing` before the seed (R-W0-CONTROL-FIRST). The refusal stays covered offline.

### ARM transient answers and codeless 404s (batch 74)

go-2's first two runs were each stopped by a different transient platform answer, and its first cleanup by a 404 with
no error code. The coordinator ruled on each (R-429, M8 and M9, with CR-R429-1 and CR-R429-2):
- Run `924665f42d3a` stopped at phase 2's third write. The `create-id-gw` PUT (`If-None-Match: *`) was answered 429
  (`{"error":{"code":"429","message":"Request is temporarily throttled because tenant … has issued too many
  requests. Retry after 3 seconds."}}`). The Activity Log shows Started, then Failed 429, with no Succeeded or Accepted
  write, and a later GET answered 404, so ARM never applied it. `Invoke-VLiteS8ArmCreate` refused any non-2xx, so the
  create went Unknown and the run stopped.
- That run's first cleanup: the registry's delete was accepted (202 with a `Location`). The `Location` answered 200, and
  the exact GET right after it answered 404 with no parseable `error.code` (18:44:00.6Z), so the cleanup refused
  `GetExact 404 is not an absence ()`. The Activity Log records the delete Succeeded at 18:44:01.4Z, and a later GET
  answered 404 `ResourceNotFound`: the registry's counterpart of M4's job window.
- Run `3811aab4ccce`: the `s8-data` container's PUT was Created (19:25:34.3Z, Activity Log), its `GetExact` then
  answered 503, and the run stopped: `create of …/containers/s8-data is Unknown; no retry: GetExact failed: HTTP 503`.

What `s8-arm-transport.ps1` does now:
- **Transient answers (R-429 and M9).** `Invoke-VLiteS8Arm`, the one sender every request goes through, sends the
  identical request again: the same method, path, headers (`If-None-Match` and `If-Match` included) and body. It does
  so when:
  - any request is answered 429;
  - a GET is answered 408, 429, 500, 502, 503 or 504;
  - a GET has no answer (M9 (B)). Its body passed its deadline, or it failed with an `HttpRequestException`, an
    `IOException`, an `OperationCanceledException`, or a type derived from one of them, thrown as itself or as a .NET
    call's inner error. These are F1's types (`Test-VLiteS8CampaignSeamNoAnswer`), decided as F1 decides them: a file
    or an assembly that didn't load (`FileNotFoundException`, `FileLoadException`, or a type derived from one) is
    decided first, whatever its text, and is never no answer; the deadline's text is compared ordinally.
  - Nothing else is sent again. A write (a PUT, POST or DELETE; the transport sends no PATCH) answered 5xx or with no
    answer stays Unknown, for its readback or cleanup to resolve. An answer that came but can't be used (malformed,
    undecodable or oversized) is never sent again.
- **One budget per request**, shared by every cause: at most 6 re-sends and 300 s.
  - Each wait is the answer's `Retry-After` (delta-seconds or an HTTP-date, by the operation poll's own parser), or
    10 s when it is absent or invalid. Each wait is clamped to 1..60 s, so 0 or a past date waits 1 s.
  - No re-send is made that would take the budget past 300 s. An answered transient spends only its waits. A GET with
    no answer also spends its exchanges' own elapsed time, by a monotonic clock seam (`-Clock`; a Stopwatch of the
    transport's own by default).
  - After the bound, the caller gets the last answer, or the last failure, exactly as before (CreateExact: Unknown,
    then the stop).
- **A 412 after a re-sent conditional create** is not assumed to be ours: it fails as it would without a re-send.
- **Operation polls** (`Wait-VLiteS8ArmOperation`). A poll whose GET still ends, after the sender's re-sends, on a
  transient answer or no answer is read again at the poll interval, within the poll's own deadline. It is never the
  operation's outcome. A settle wait, an execution wait and a single read take that last answer as before.
- **M8, a codeless 404 inside a settle wait.** The settle waits are Present after a create, Absent after a delete, a
  settle readback, and the exact read after a journaled operation (`Read-VLiteS8ArmAfterOperation`, a cleanup
  reconciliation's read after its `Location` poll). Inside one, a 404 whose body has no parseable `error.code` means
  not settled yet: it is read again at the poll interval, within the wait's existing bound.
  - It is never an absence. Absence still needs a coded 404: `ResourceNotFound`, or the type's M4 code.
  - A bound that ends on codeless 404s refuses as before (`GetExact 404 is not an absence ()`).
  - A single `GetExact` outside a settle wait keeps today's rule. This applies to every type.
- **The transport's record.** Every re-send, and every codeless 404 a settle wait reads again, is an entry. Its fields
  are `kind` (`resent`, `no-answer` or `codeless-404`), `method`, `path`, `status` (the HTTP status, the no-answer
  class, or 404), `attempt`, `retryAfter` (as sent) and `wait`. The local action `TransportRecord` answers the record
  entry by entry, each a copy, and sends nothing. `azureCalls` keeps its meaning (ruling 1): the transport's
  requests, not HTTP sends.
- **CR-R429-1: Run's run.json.** `Invoke-VLiteS8RunMode` keeps that record as `transportRecord`. It reads it once at
  R14, from the ARM transport itself, past Run's counter, so the read is no request. A record that can't be read, or
  that holds anything but dictionaries of strings, whole numbers and nulls, is named in `transportRecordError`
  instead. That is never a stop and never a reason, and run.json is still written.
- **CR-R429-2: C4.** Every C4 read is the transport's `ReadRaw`: `New-VLiteS8FoundationSend` over
  `New-VLiteS8RawReader` over QDW's gate (`Invoke-VLiteS8Transport`, which admits `ReadRaw` by
  `Assert-VLiteS8ArmReadPath`), then `Read-VLiteS8ArmRaw`, then `Invoke-VLiteS8Arm`. So C4's inner source sends again
  inside the transport, recorded there, and C4's own states never do, with no C4 change. A page answered 503, then
  200, is recorded once, as the 200; a 429 past the bound is sent 7 times, not 49.
- **The capture's loads.** `s8-github-capture.ps1` dot-sources the transport and the evidence reader only when the
  function it calls from each is missing (`Read-VLiteS8BoundedBody`, `ConvertFrom-VLiteS8Json`), as `s8-capacity.ps1`
  tests `ConvertFrom-VLiteS8Json`. QDW reaches the capture through `s8-run-composition`, `s8-d9-step`,
  `s8-d9-candidate`, `s8-d9-prerequisites` and `s8-s7-provenance`, and its load now runs each module once, so a
  module's `$script:` state is never reset.

Judgment calls:
- The transport and F1 share one decision. The transport first decided the deadline's text before a load failure, so a
  `FileLoadException` carrying that text would have been sent again. F1 decides the load failure first, and so does
  the transport now (mutant T32). Every F1 refusal kind is tried once by the real transport, and never sent again.
- A GET with no answer has no `Retry-After` to read, so it waits the default 10 s.
- These pins changed with the rulings: each was a stop, and is now a re-send, or a read again within the same bound.
  - The probe list: a 429 or a 503 page is sent again; a 409 still refuses.
  - `GetExact`: a 429, 500 or 503 refuses after exactly 7 GETs, each fault consumed; a 501 is the non-transient
    5xx pin.
  - A job execution's 500 and the inventory's 500 are sent 7 times.
  - S1: a poll's 500 ends at the poll's deadline; a 409 still refuses at once.
  - S3: the reconciliation's transient poll answers end at the poll's deadline. The first cleanup's 500 does too,
    leaving the accepted delete Unknown and not foreign (a 409 would have marked it foreign).
  - R5: a wait whose every GET stalls reads each GET 7 times, 10 s apart, and still ends at its own bound.
  - ReadRaw: a late read is sent again 6 times, 10 s apart.
  - QDW's suite (CR-M9-3, the coordinator's ruling): "cannot be read" is now no answer through the transport's whole
    bound, 7 sends. D6's case `w0's body past its deadline` passes its deadline on all 7 (`times = 7`, was 1), and
    still stops phase 2 at w0's fresh read with 35 evidence items. The LA preflight's case `the workspace read's body
    passes its deadline` does too, and reads the workspace 8 times (the inventory's read, then the failed read's 7;
    was 2), its last request still that read.
- The campaign-seams world's transports take a fake `Sleep` (the coordinator's impact 1). A lost list, a list answered
  500, and a lost replicas or executions read are each sent 7 times and recorded, and the last answer still reaches
  the seam: the 500 as its status, so the list names no revision.
- The seams table's T25 (RunFaultTargets takes no other field) was anchored on its field check's text, which
  `TransportRecord`'s own check now repeats, so the anchor was no longer unique. T25 now shadows that check inside
  `Get-VLiteS8ArmRunFaultTargets` alone: the same mutant, killed by the same case.

#### Red first

Each suite's final version ran against HA's modules (`f1ffed9c`). Every failure was the same on both shells.
- Transport: through a statement-by-statement driver (so one failure doesn't hide the next), 15 failing statements,
  with 1003 checks counted. Six fail on their own: the probe list; `GetExact`'s 7 sends; every R-429, M8, M9 and
  C4 case (`Test-ThrottleTransport`); S1, S3 and the five R5 cases; and ReadRaw's two. The other nine fail only
  because HA consumes one of the 7 faults the `GetExact` pin queues, and later reads meet the rest.
- Seams (`-Sections`, each section to its end): Test-SeamsArm, Test-SeamsReplicas, Test-SeamsReviewFixes (2 of 10
  cases) and Test-SeamsExecutions failed, with 764 checks passing. The F1 refusal case's `1 try` already holds at HA;
  it fails there only because HA keeps no record.
- Run mode (`-ModulePath` HA's `s8-run-mode.ps1`, through the driver): 4 failing statements, 691 checks: the record
  read once (`got '0 6 6'`), run.json's record (`got 'null []'`), a record that throws (no error named), and an
  empty record. The `6 6` half already holds at HA. A suite run stops at the first: `got '0 6 6', wanted '1 6 6'`.
- Capture: `LOAD: loading the capture again ran the transport, the evidence reader (runs 1,1, not 0,0) || QDW's load
  did not run the transport and the evidence reader once each, then none again for the capture (load-pin 2,2;3,3 /
  exit=0)`.
- QDW's suite, over the new transport before CR-M9-3's edits (W1a regenerated and committed in a scratch worktree): D6's
  deadline case failed first, `got 'no producer policy approval: the foundation is not produced'`, since w0's read
  answered when sent again. A run with every assertion soft found one more, the same on both shells: the LA
  preflight's deadline case. It read on past the preflight to `driver step 'seed' is not in the plan's catalog`,
  failing all five of its checks.

#### Green

On both shells: transport 1202 checks (HA's suite: 1115); campaign-seams 1317; run mode 699; capture 295. With
CR-M9-3's edits and W1a regenerated in a scratch worktree, QDW's suite passes 5897 checks on pwsh and 5893 on
Windows PowerShell 5.1, and every other HA suite passes on both shells (the CI lists).

#### Mutants

On both shells, each killed on an assertion, and each control survives:
- `-ThrottleMutants` (in memory): T01-T33 killed, T00 survives. T01-T19 are R-429's, M8's and C4's (T04 now sends a
  write again on a 5xx). The rest are M9's:
  - T20-T22: 503, 500 or 504 out of the set.
  - T23: a budget per cause.
  - T24: no record for a 5xx.
  - T25: a poll that doesn't read again.
  - T26 and T27: a GET with no answer not sent again; a write with no answer sent again.
  - T28: the no-answer exchanges' time out of the budget. It sends 7 times where the budget stops at 3.
  - T29, T31 and T32: a load failure counted as no answer; no unwrapping of a .NET call's error; the deadline's text
    decided before a load failure.
  - T30: the poll's catch narrowed to the deadline's text.
  - T33: the deadline's text compared without case.
- Run mode (`-Mutants`, each in its own process): its whole table, 105 mutants, each killed on an assertion, and
  `control` survives. The new four: `transportRecordRead`, `transportRecordError`, `transportRecordEntry` and
  `transportRecordField`, killed by the record read once, a record that throws, an entry that is no dictionary, and
  run.json still written.
- Capture (`-Mutation`, each in its own process): all 26 are killed, `guardTransport` and `guardEvidence` by the load
  pin (`runs 1,0` and `runs 0,1`), and `control` survives.
- Campaign-seams (`-Mutants`, in memory): its whole table, 223 mutants killed, the same line on both shells; S00 and
  T00 survive.
- The transport's other tables: `-Mutants` (the probe mutants) 62 killed and `-ShapeMutants` 22 killed, each control
  surviving. The safety probes' L01 and L02, which change the transport, are killed by the R2b case over the real
  transport, with S00 surviving.
- Every mutant anchor a suite holds in the three changed modules is still found exactly once, checked by counting
  every string of every suite in each module at `f1ffed9c` and now: T25's was the only one that wasn't.

#### Residuals

- **R-ARM-429, transient ARM answers** (R-429 and M9):
  - It relies on ARM rejecting a throttled request before applying it, as the Activity Log showed for `create-id-gw`.
    A 412 after a re-sent conditional create stops the run: it is never assumed to be ours. A write answered 5xx, or
    with no answer, is never sent again; it stays Unknown, for its readback or cleanup.
  - What F1 doesn't class as no answer is never sent again: an `AggregateException` around an
    `HttpRequestException`, for one. So R-ARM-READ-NOANSWER is not needed.
  - The worst case per request. E is one live exchange: the live sender's 60 s timeout to the headers, then 60 s
    for the body, so 120 s. Before batch 74, one request took at most E. Now:
    - A request answered transiently can wait up to 300 s more. Its re-sent exchanges don't count against the
      budget, so in theory each of its 6 re-sends can take up to E: W ≤ 300 + 7E = 1140 s. A throttle's or a 5xx's
      answer is normally immediate, and then W is about 300 s.
    - A GET with no answer spends its exchanges' time from the same 300 s, so W ≤ 300 + E = 420 s.
  - Callers that retry above the sender keep their retries in batch 74 (the coordinator's impact 2). Each one's worst
    case, with W per GET:

    | Caller | Its own bound | Before (each GET ≤ E) | Now (each GET ≤ W) |
    |---|---|---|---|
    | The successor route (`Read-VLiteS8RunCompositionSuccessor`) | 3 GETs, 15 s apart | 3E + 30 = 390 s | 3W + 30: 930 s answered at once, 1290 s with no answer, 3450 s in theory |
    | S2's replica polls (`s8-campaign.ps1`): w0 settling and its deactivate (10 s apart, 600 s), the window after the fault (10 s, 600 s), readiness sampling (2 s, 900 s) | checked by the clock after each read | the bound + E | the bound + W: only the last read can overrun it |
    | The transport's settle waits (Present, Absent, a settle readback, the read after an operation) and the executions list after a start | ⌈D/P⌉ + 1 reads, P apart; D = 1800 s, P = 10 s live, so 181 | 181E + 1800 = 23,520 s | 181W + 1800: 56,100 s answered at once, 77,820 s with no answer, 208,140 s in theory |
    | A job execution's wait (`Wait-VLiteS8ArmExecution`) | ⌈D'/P⌉ + 1 reads for its own deadline D' (≤ 7200 s) | (⌈D'/P⌉ + 1)E + D' | (⌈D'/P⌉ + 1)W + D' |
    | An operation poll (`Wait-VLiteS8ArmOperation`), the probes' waits included | n polls, their intervals summed to D: 180 at P = 10 s, up to 1800 if the operation's own answers name a 1 s `Retry-After` (a transient read waits P) | nE + 1800: 23,400 s at 180 | nW + 1800: at 180 polls, 55,800 s answered at once, 77,400 s with no answer, 207,000 s in theory |
    | C4's scans, the probes' reads and every single read | one GET a page or read | E | W |
    | The log channel's polls (60 × 15 s; its access preflight 3 × 15 s) and the evidence store's readiness | not ARM | unchanged | unchanged |

    A settle wait or an operation poll counts its intervals, not its reads' own time, so a read's worst case
    multiplies there. A settle read whose answers stay transient past the sender's bound still ends its wait at once,
    as before; an operation poll reads again. The gate still bounds Run's window (Q13) at its steps: it admits no new
    step once the window is spent, so an overrun is at most the step in progress, by the figures above.
  - Deferred to after the campaign (CR-M9-1, the coordinator's ruling of 2026-12-08): measure each transport wait's
    deadline in elapsed time by the same `-Clock` seam, so a settle wait, an execution wait or an operation poll ends
    within D plus one read's W.
- **R-ARM-429-RECORD.** Run's run.json keeps the transport's record (CR-R429-1). Rehearsal, cleanup and QDW's printout
  don't yet. After the campaign.
- **M8.** A codeless 404 only delays the decision, within the wait's bound. If ARM answers only codeless 404s to the
  bound, the outcome is Unknown and the cleanup refuses as before, for a later cleanup to settle.
