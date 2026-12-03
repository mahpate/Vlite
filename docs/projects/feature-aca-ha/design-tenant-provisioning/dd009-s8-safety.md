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
| F3: surviving principal grants | Postflight discovers assignments for every principal retained by ledger history, including after identity deletion. Principal bindings are set-once, so rebuilding latest records does not discard historical principals. It uses `GET /subscriptions/{sub}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId eq '{guid}'` (URL-encoded), following pages. Both request construction and transport validate the exact endpoint, pinned API and lowercase GUID filter. Postflight names all survivors and fails; it never broadens automatic deletion beyond owned IDs in the RG. Unrelated inherited grants remain excluded from the RG inventory and untouched. |
| F4: interrupted deletion | Cleanup reconciles Dispatched/Unknown deletes before continuing in dependency order. A saved operation URL must settle first. Settled exact absence plus a durable accepted-delete receipt records Absent/Confirmed; a still-present owned incarnation may be re-deleted conditionally; a foreign incarnation refuses. Reconciliation never erases a pending cleanup state while persisting ownership readback. A regression fails the terminal append, reloads the durable journal, and verifies cleanup of a second resource resumes. |
| F5: baseline drift | Phase-two start, cleanup and postflight compare every saved original/group projection field, including ordinary tags. Inventory additionally reads both NSGs, the VNET and workspace configuration. Existing environment/app projections remain in force. See the exact projection guarantee below. |
| F6: accepted async deletion | The live sender preserves response headers. A 201/202 operation header prefers `Azure-AsyncOperation` over `Location`. Before polling, the callback durably journals its validated URL. Polling requires terminal Succeeded before exact resource absence; Failed/Canceled/Cancelled, unknown status, malformed response or deadline exhaustion refuse. Retry-After seconds or dates are clamped to 1-300 seconds within the configured deadline. An accepted DELETE (201/202), or any 202, without an operation URL refuses. A create returning 201 without one must reach settled exact presence (never absence); 200/204 deletes use bounded exact-absence polling. |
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
- VNET `addressSpace` and complete `subnets`, including prefixes, delegations and NSG associations;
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
rather than inferred from source or invented.

| Suite | pwsh checks / exit | Windows PowerShell 5.1 checks / exit |
|---|---|---|
| `disposable-writer-template.test.ps1` | 171 refusal cases; other assertions not counted / 0 | not required |
| `measure-gateway.test.ps1` | count not reported / 0 | not required |
| `measure.test.ps1` | count not reported / 0 | not required |
| `qualification-protocol.test.ps1` | count not reported / 0 | not required |
| `qualify-disposable-writer.test.ps1` | 2053 / 0 | 2053 / 0 |
| `route-inventory-collection.test.ps1` | count not reported / 0 | not required |
| `runtime-capability-help.test.ps1` | count not reported / 0 | not required |
| `s8-arm-transport.test.ps1` | 323 / 0 | 323 / 0 |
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

## Live verification still required

No Azure command, token request, network request, live sender execution, provisioning,
provider rehearsal, real async deletion, or provider-specific soft-delete/child-disposal
verification was run. Those checks were prohibited, not passed. No dependencies were installed.
No commit or push was made, per the peer task's explicit collection instructions.

| ARM type created by the harness | accepts the conditional headers without an error | honours If-None-Match | honours If-Match | returns systemData | createdAt == lastModifiedAt on a genuine create | returns an operation header on DELETE |
|---|---|---|---|---|---|---|
| Microsoft.ContainerRegistry/registries | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.ManagedIdentity/userAssignedIdentities | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.Storage/storageAccounts | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.Storage/storageAccounts/blobServices/containers | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.Authorization/roleAssignments | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.App/containerApps | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
| Microsoft.App/jobs | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) | unverified (offline) |
