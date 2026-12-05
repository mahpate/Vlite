# DD-009 S8 offline safety hardening

Live qualification is **INCOMPLETE and unauthorized**. `Image` and `Run` still return
`S8_REFUSED` with `VLiteS8LiveRefusal`, including when the exclusive-use attestation is supplied.
This change neither provisions resources nor authorizes a rehearsal.

## Implemented rulings

Paths below are relative to `deploy/azure-container-apps/ha/`.

| Finding | Implementation and evidence |
|---|---|
| F1: same-ID adoption | `s8-arm-transport.ps1` sends `If-None-Match: *` on every create PUT. `qualify-disposable-writer.ps1` requires matching parsed `systemData.createdAt`/`lastModifiedAt`, creator/modifier and creator/modifier types on first confirmation. It records normalized UTC `createdAt` and `ownershipProof=systemData`. An update or create conflict becomes Unknown/foreign, cannot be reconciled into ownership, and is never deleted. No `systemData` means explicit `ownershipProof=markers-only`, not invented proof. |
| F2: replacement before DELETE | Exact readback returns the ETag (body or response header); the ledger saves the last ownership observation's ETag. DELETE sends that ETag as `If-Match` when available. Pre-delete ownership reads require the saved `createdAt` to match, as well as existing markers, tags and principal bindings. Missing previously observed `systemData` refuses. HTTP 409/412 on either write is not retried or adopted; a delete conflict remains Unknown/foreign. |
| Exclusive-use precondition | The CLI requires `-AttestExclusiveResourceGroup` for live modes in addition to the unchanged authorization gate. Refusal evidence prints `exclusiveResourceGroup`; every new ledger record carries that boolean from its plan, defaulting to false for unattested offline fixtures. It is immutable through ledger history. No live ledger can currently be produced: both live modes remain refused, with or without the switch. |
| F3: surviving principal grants | Postflight discovers assignments for every principal retained by ledger history, including after identity deletion. Principal bindings are set-once, so rebuilding latest records does not discard historical principals. It uses `GET /subscriptions/{sub}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId eq '{guid}'` (URL-encoded), following pages. Both request construction and transport validate the exact endpoint, pinned API and lowercase GUID filter. Postflight names all survivors and fails; it never broadens automatic deletion beyond owned IDs in the RG. Unrelated inherited grants remain excluded from the RG inventory and untouched. Decision 36 item 6 (slice H1) leaves the plan's run actor out of this scan: the authenticated deployer holds pre-existing, inherited assignments the run never made. Its run grant is read exact-absent with every planned grant, and the baseline's zero role assignments at or under the group cover the rest. |
| F4: interrupted deletion | Cleanup reconciles Dispatched/Unknown deletes before continuing in dependency order. A saved operation URL must settle first. Settled exact absence plus a durable accepted-delete receipt records Absent/Confirmed; a still-present owned incarnation may be re-deleted conditionally; a foreign incarnation refuses. Reconciliation never erases a pending cleanup state while persisting ownership readback. A regression fails the terminal append, reloads the durable journal, and verifies cleanup of a second resource resumes. Owner review S3: a saved delete operation that ended in a terminal failure no longer blocks reconciliation; the exact GET decides (below). |
| F5: baseline drift | Phase-two start, cleanup and postflight compare every saved original/group projection field, including ordinary tags. Inventory additionally reads both NSGs, the VNET and workspace configuration. Existing environment/app projections remain in force. See the exact projection guarantee below; owner review S4 narrows the VNET part to configuration fields. |
| F6: accepted async deletion | The live sender preserves response headers. A 201/202 operation header prefers `Azure-AsyncOperation` over `Location`. Before polling, the callback durably journals its validated URL, and since owner review S1 the header it came from (`operationKind`/`deleteOperationKind`). Each kind polls by its own contract (S1, below); Failed/Canceled (or Cancelled), a Location error status, a malformed response or deadline exhaustion refuse, except for the known Failed job-create amendment below. Retry-After seconds or dates are clamped to 1-300 seconds within the configured deadline. An accepted DELETE (201/202), or any 202, without an operation URL refuses. A create returning 201 without one must reach settled exact presence (never absence); 200/204 deletes use bounded exact-absence polling. |
| Secret-error qualification | `s8-secrets.ps1` replaces raw keygen stderr with a fixed refusal message and bounded integer exit code, an error ID `VLiteS8.GatewayKeygenFailed`, and structured exception `Data.ExitCode`. No stdout/stderr or result object is attached to the error. The fake keygen returns a synthetic secret in stderr; checks cover the formatted exception, all output streams and the structured exit code. |

`s8-arm-fake.test-helper.ps1` independently models per-type conditional-header enforcement,
versioned ETags, systemData create/update/replacement stamps, principal-filtered paged lists,
and operation state separate from resource existence. Both header-enforcing and
header-ignoring behavior are exercised. `s8-plan-commands.ps1` prints conditional headers,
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
| S3: a delete operation that ended Failed, with the resource still present, never re-dispatched, so the reconciler was stuck. | In delete reconciliation only, a terminal failure status, or a 4xx other than 408 and 429 (the operation's own failure, or an operation the provider no longer knows), returns Failed instead of refusing, and the exact GET decides. Present and owned (Resolve) re-dispatches the conditional DELETE; absent after a failure is ambiguous and refuses. 408, 429 and 5xx stay transient: they refuse without any write, and a later run retries. A 409 or 412 on the DELETE itself is still marked foreign. | S3 a failed delete operation re-dispatches a present owned resource; S3 a failed delete operation with the resource absent refuses; S3 reconciliation refuses transient poll errors and lets an unknown operation reach the exact GET |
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
the next attempt open. Successful creates compare both settled resource readbacks against the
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
it offline, against a fake ARM, through its seams only (`ArmGet`, `ArmList`, `ArmProbePut`,
`Persist`). R2b wires these seams to the ARM transport; the rehearsal caller supplies persistence.
The probes run after the planned stop and before cleanup. After an unplanned stop no probe runs:
the run goes straight to export, cleanup and postflight (coordinator ruling 3).

- Targets (`Get-VLiteS8SafetyProbeTargets`): one per type, in this table's row order, the first
  planned resource of the type in plan order (resources, then grants), never a driver step job:
  the registry, identity `w0`, the account, container `s8-data`, the first grant (`w0`'s AcrPull
  on the registry), app `w0` and job `drv`. Its latest ledger record must be this run's
  `Confirmed` create with cleanup `NotStarted`, its ownership proved by `systemData` or markers,
  never foreign. Otherwise the module refuses (`s8_probe_refused: target`); it probes no other
  resource of the type instead.
- Body (`Get-VLiteS8SafetyProbeBody`): the identical body comes from the exact bytes of the
  target's readback (strict UTF-8, one JSON object of the target's type). It drops exactly the
  top-level `id`, `name`, `type`, `etag` and `systemData` and `properties.provisioningState`,
  each spelled so, and keeps every other member and value as read back, in canonical JSON. A
  secret the readback lacks stays absent.
- Probe (`Invoke-VLiteS8SafetyProbe`): the exact GET before (with an app's revisions or a job's
  executions) must carry the target's markers and its ledgered `systemData.createdAt`, or
  nothing is sent. Then one PUT of the body with `If-None-Match: *` (kind `IfNoneMatch`) or
  `If-Match: "vlite-s8-probe-mismatch"` (kind `IfMatch`), and the same reads after it. The two
  readbacks compare in canonical JSON without `systemData` and `etag`, and by
  `systemData.createdAt`; an app's also by `latestRevisionName` and its revision count, a job's
  by its execution count, since a job has no revisions (its record says so).
- Outcomes: `honoured` (412), `not honoured` (2xx, nothing else changed) and `inconclusive` (any
  other answer, or none), each recorded as answered; for a role assignment, `answer`: the
  provider's answer as it is. A change beyond `systemData` and `etag`, or a readback after that
  can't be read, is `not honoured with effect`, a role assignment's included: the probe's record
  (`vlite.s8-safety-probe/1`: kind and header, the answer's status and error code, the hashes of
  the body, the answer and both readbacks, the counts, the changes and the outcome) is written
  first, then the run stops (`s8_probe_stop`).
- Rows (`ConvertTo-VLiteS8SafetyTableRows`): the ledgers give the first column (the create PUT
  with `If-None-Match: *` was confirmed, or answered with an operation header), `systemData`
  (each resolved readback's ownership proof), `createdAt == lastModifiedAt` (a create proved by
  `systemData`) and the last two columns (each accepted DELETE's operation header, and the
  headers' kinds); the probe records give the two `honours` columns. A cell reads
  `rehearsal: <value>`, for example `rehearsal: yes (HTTP 412 PreconditionFailed)`, and what the
  run did not observe stays `unverified (offline)`. A create's operation header shows only in
  the ledger's own records: owner review S2 clears it from the operation's latest record. These
  cells count toward no gate or row.

#### Wiring (R2b)

`New-VLiteS8SafetyProbeSeams -Transport -Persist` binds `ArmGet` to `ReadRaw`, `ArmList`
to `ProbeList`, and `ArmProbePut` to `ProbePut`. Every request carries the pinned subscription
and resource group. `ProbePut` admits only an exact owned target of the seven probe types,
never an original or driver step job, one of the two exact conditional header/value pairs,
the pinned API version and the caller's JSON bytes. It returns exact response octets, status
and ARM `error.code`, through the sender's byte cap and deadline; it neither retries nor follows
operation headers. `ProbeList` reads only an owned app's revisions or job's executions,
following next links only on that same endpoint and pinned API version.

`Invoke-VLiteS8SafetyProbes -Plan -Ledger -Seams` selects all seven targets in the table's
order, runs `IfNoneMatch` then `IfMatch` on each, and returns records in that order.
The caller's create-only `Persist` writes each record in its private evidence directory.
An effect stop follows its persisted record; a PUT refusal is recorded without inventing an ARM
answer and then propagated. Any refusal or persistence failure stops the runner without a later
probe. Pre-read/target refusals send no PUT and produce no probe record.

`-Mode Plan` lists each probe's requests in its `rehearsal=` list (R2c, [`dd009-s8-rehearsal-mode.md`](dd009-s8-rehearsal-mode.md)),
on the same targets: `Get-VLiteS8SafetyProbePlanTargets` applies this choice at plan time. The qualify suite runs the
probes on a phase-2 run's resources and checks that they send exactly the listed requests.

Residuals. An effect that lands after the readback after (a 202 still running, say) goes unseen
by the probe. A provider that applies the PUT and stamps a field of its own besides `systemData`
and `etag` (a container's `lastModifiedTime`, a role assignment's `updatedOn`) reads as an effect
and stops the run: the probe errs toward stopping.