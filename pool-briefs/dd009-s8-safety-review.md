# DD-009 S8 adversarial pre-live safety review

**Reviewed commit:** `ee1d9ac7faeba625f84457b55ba7bbebea7a9a74` (HEAD verified).

**Verdict: NOT READY for authorization. Live safety validation remains INCOMPLETE.** The requested offline suites passed, but additional fake-ARM probes exposed three High and three Medium findings below. High means a non-run resource can be modified/deleted, or a run-owned object can remain undetected. The async finding establishes a missing operation-completion check, not an observed Azure leak. No Azure calls, token requests, remote builds, or live resource operations were made. Passing the existing suites is not a first-live safety approval.

The offline review and report are complete. Provider-specific conditional-request support, asynchronous deletion, child-resource disposal, and soft-deletion semantics were not live-validated; doing so here would violate the no-Azure instruction.

## Checks actually executed

Commands were run first, from `deploy\azure-container-apps\ha`, with PowerShell 7.6.10:

| Command | Actual result | Exit |
|---|---|---|
| `pwsh -NoProfile -File .\qualify-disposable-writer.test.ps1` | `qualify-disposable-writer: 2030 checks passed` | 0 |
| `pwsh -NoProfile -File .\s8-arm-transport.test.ps1` | `s8-arm-transport: 255 checks passed` | 0 |

Both suites use external temporary storage and cleaned up their scratch directories. No source was changed.

Additional probes ran in a standalone temporary PowerShell script outside the checkout, dot-sourcing the actual harness and `s8-arm-fake.test-helper.ps1`. They exercised actual create, resolve, cleanup, and postflight functions, with injected fake send/persist callbacks. These were **fixture-only executions**, not Azure validation and not additional passing regression tests. Persistence in these additional probes was an in-memory callback, except where a persistence failure was deliberately injected; disk durability is covered by the existing suites, not newly claimed here.

One initial inline probe failed because its dot-sourced functions were in a nested scriptblock scope and unavailable to transport closures. It produced no useful review result. Running the corrected standalone script succeeded; its final observations were:

```text
F1: foreign inserted=True; create result=Confirmed; final owner=ha-harness; PUTs=1
F2: foreign replacement=True; replacement still exists=False; cleanup=Confirmed
F3: added run-principal subscription grant survives=1; identity exists=False;
    postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}
F4 first: fixture persistence failure after DELETE
F4 rerun: pending/Unknown/unresolved or foreign ledger; refusing cleanup;
          actual exists=False; ledger=Confirmed/Unknown
F4 reconcile: Unknown/pending delete requires settled operation reconciliation
F5 phase2: ACCEPTED changed baseline NSG securityRules
F5 postflight: ACCEPTED changed baseline tags;
              {"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}
F6: receipt.status=Absent; receipt.settled=True; operation still pending=True;
    calls=DELETE exact-id; GET exact-id
GUARDS: refused 9/9 malformed run IDs/exact paths
CONFLICT 409: result=Unknown; PUTs=1; DELETEs=0
CONFLICT 412: result=Unknown; PUTs=1; DELETEs=0
```

The malformed values included `..`, `/`, `?`, percent-encoded separators, and uppercase run/exact IDs. Conflict probes used separate fresh fakes.

## Sources and interpretation

All following `file:line` citations are at the reviewed commit. Unless otherwise qualified, file names are relative to `deploy\azure-container-apps\ha\`. The design source is `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-readiness.md`, sections 1-2, particularly Boundary, Inventory, Ledger, Cleanup and postflight, and the live-authorization prerequisites.

There are two important differences between the stronger review requirement and the current design:

* Decision 20(e) intentionally excludes inherited subscription/management-group grants. That is not equivalent to detecting every leftover grant belonging to a run principal.
* The baseline is an inventory plus a selected safety projection, not a complete configuration snapshot of all seven originals.

These are called out explicitly rather than attributing accidental implementation regressions to deliberate design choices.

## Findings

### F1 — High: absence preflight followed by unconditional PUT can adopt a foreign resource

**Locations:** `qualify-disposable-writer.ps1:1161-1163`, `:1397-1404`; `s8-arm-transport.ps1:311-318`, `:387-395`.

**Scenario:** The exact absence GET succeeds. While the harness flushes Planned/Dispatched, another controller creates an untagged resource with the same run-derived name. The harness then sends an unconditional ARM PUT to that ID. A create-or-update provider can return 200 and update the foreign resource, including replacing its ownership tags with the harness's markers. Readback verifies the markers the harness just wrote and marks the operation Confirmed. Subsequent cleanup is therefore also authorized to delete it.

The ID is inside the RG and syntactically plan-owned; that proves namespace containment, not that this run created the resource. Random-looking names reduce collision probability but do not close this race. Existing collisions present before the absence GET are correctly refused.

**Confirmed by executed fake:** An untagged foreign UAMI was inserted by the persist callback on the Dispatched transition, after absence preflight. `Invoke-VLiteS8Create` overwrote/adopted it and returned Confirmed. The stock fake explicitly implements existing-name PUT as 200/update (`s8-arm-fake.test-helper.ps1:243-264`). Azure UAMI principal preservation is not modeled exactly by that fake; the safety defect is the unconditional foreign-resource update and ownership-tag overwrite, not an assertion that Azure changes the principal on update.

**Smallest failing offline regression:** Use one planned UAMI and an empty ledger. In the Dispatched persist callback, add that ID to `Arm.Items` with `owner=foreign` and no measurement markers; then execute `Invoke-VLiteS8Create`. Assert that the foreign document remains unchanged and that the operation is not Confirmed. Both safety expectations fail today. To test a future precondition implementation, extend the fake send contract to enforce the provider's create-only condition.

**Recommendation/trade-off:** Require provider-supported, server-enforced create-only semantics and handle 409/412 as collision/unknown without adoption. A second GET or rejecting HTTP 200 after PUT is insufficient: the unsafe write has already happened. Verify each resource provider's support rather than assuming `If-None-Match: *` works universally. Where unavailable, require an enforceable exclusive provisioning boundary/coordination mechanism; the shared RG alone is not one.

### F2 — High: ownership readback is not atomically bound to DELETE

**Locations:** `qualify-disposable-writer.ps1:1585-1592`; `s8-arm-transport.ps1:288-291`, `:321-328`, `:387-395`.

**Scenario:** Cleanup reads the run resource, verifies tags/markers/principal, and persists cleanup Dispatched. Before DELETE reaches ARM, another controller deletes/replaces the object under the same ID with an untagged foreign resource. DELETE only carries the URL; neither an ETag nor another incarnation precondition is used. It deletes the foreign replacement and accepts the resulting absence.

The ledger has an `etag` field, but the ARM readback projection does not return it and DELETE does not use it. More exact-ID checks or another ownership GET merely move the race window.

**Confirmed by executed fake:** Created/confirmed a run UAMI normally, then wrapped Send to install an untagged foreign UAMI at the same ID immediately before forwarding DELETE. `Remove-VLiteS8Run` removed the replacement and recorded cleanup Confirmed.

**Smallest failing offline regression:** Start with one confirmed run UAMI and a clean baseline. Replace the object with `owner=foreign` in the DELETE send hook. Execute cleanup; assert the replacement survives and cleanup refuses. Today the replacement is removed and cleanup succeeds.

**Recommendation/trade-off:** Capture a provider-backed version/incarnation token and use a supported conditional DELETE tied to the last ownership observation. Treat precondition failure as foreign/drift, not a retry. If the provider cannot enforce such a condition, an exclusive mutation boundary is necessary to promise that foreign replacements are never touched. Merely storing an ETag without sending/enforcing it does not help.

### F3 — High: postflight can report 7/0/1/0 with a surviving subscription grant to the run principal

**Locations:** `s8-arm-transport.ps1:74-82`, `:184-193`; `qualify-disposable-writer.ps1:894-899`, `:1498-1504`, `:1627-1643`.

**Scenario:** After baseline capture, a controller/operator adds a subscription-scope role assignment to a run identity. Cleanup checks planned grants and the filtered RG/descendant inventory, then deletes the identity. The subscription assignment remains as an orphan, but the inventory discards it solely because of its scope. Postflight checks only planned exact grant IDs plus that same filtered inventory and reports zero role assignments.

This is a **coverage/design mismatch**, not a demonstrated subscription-write escape: the harness's planned create path cannot itself construct this assignment. Nonetheless the requested detection of leftover run grants at other scopes is absent. Existing unrelated inherited assignments should not be deleted or required to be globally zero.

**Confirmed by executed fake:** Captured the baseline, actually created a run UAMI, added a subscription grant for the principal recorded in its ledger, executed normal cleanup, then executed postflight using that now-Absent ledger. The identity was absent, the new subscription assignment survived, and postflight returned the expected four clean counts. The fake already exposes inherited assignments in its RG assignment list (`s8-arm-fake.test-helper.ps1:96-104`, `:186`), so the probe demonstrated explicit filtering, not merely a missing fake endpoint.

**Smallest failing offline regression:** The lifecycle above needs only one identity and one extra subscription assignment. Add the latter to `Arm.Inherited` after baseline capture with `principalId=$ledger[0].principalId`. After cleanup, assert postflight throws for the surviving run-principal grant. Today it returns clean.

**Recommendation/trade-off:** Retain all run principal IDs from ledger history and perform complete, scope-aware assignment discovery for those principals, including subscription and resource scopes. Preserve unrelated inherited grants. Report foreign-scope run grants loudly for reconciliation; never broaden automatic deletion beyond explicitly proven ownership. Subscription-level enumeration may require additional read privileges and command-plan allowlisting.

### F4 — Medium: a crash/failure after DELETE has no supported idempotent reconciliation path

**Locations:** `qualify-disposable-writer.ps1:1192-1194`, `:1517-1522`, `:1587-1609`.

**Scenario:** Cleanup durably records Dispatched, successfully deletes an object, then crashes before durably recording Absent/Confirmed. On restart the ledger is Dispatched; a caught persistence/transport failure instead leaves Unknown. `Remove-VLiteS8Run` rejects either state before trying recovery. `Resolve-VLiteS8Operation` also rejects either state even after reading a settled absence. There is no implemented delete-operation reconciler to fulfill its instruction to reconcile first.

One interrupted early deletion can therefore strand all later run resources indefinitely until manual intervention. This fails the requested crash-rerun/idempotency property, but is fail-closed and detectable, so it is not High under the supplied severity rule.

**Confirmed by executed fake:** The Absent persist callback threw after a UAMI was deleted. Cleanup retained `Confirmed/Unknown`; an ordinary cleanup rerun refused, and calling the resolver also refused despite the object being absent. The process-kill variant was not executed; the Dispatched crash path follows directly from the same unconditional guards.

**Smallest failing offline regression:** Create one UAMI, then have Persist throw once on the post-delete Absent transition. Retry cleanup with a working Persist callback and a fake proving the deletion terminal and the exact ID absent. Assert that recovery records Absent/Confirmed without recreating anything. Today it throws. Add a second confirmed resource to assert remaining cleanup resumes afterward.

**Recommendation/trade-off:** Implement a durable delete reconciler using recorded provider operation identity, terminal operation evidence, and exact-resource absence/ownership. Only then allow cleanup to resume. Do not solve this by treating every 404 as conclusive or blindly replaying DELETE: those shortcuts conflict with F2 and F6.

### F5 — Medium: baseline immutability does not imply full drift detection

**Locations:** `s8-arm-transport.ps1:169-177`, `:211-240`; `qualify-disposable-writer.ps1:1098-1103`, `:1532-1540`, `:1634-1643`.

**Scenario A:** Between phases, a baseline NSG's security rules change while its ID/type/name/tags remain unchanged. The generic resources inventory projects only those identity/tag fields, and safety reads only two environments, the original app, and reused-environment attachments. Neither baseline NSG, the VNET, nor the workspace gets a configuration projection. Phase two accepts the change.

**Scenario B:** After phase start, an original's ordinary tags change, or group tags change without adding `vliteMeasurement`. Cleanup/postflight do not compare the complete original resource/group projections to the saved snapshot. They validate identity, absence of the measurement tag, selected group invariants, and safety. Postflight can return clean with different baseline tags.

**Confirmed by executed fake:** Modified an original NSG's `securityRules`, added the one run-tagged ACR required by the start check, and observed `Assert-VLiteS8PhaseTwoStart` return normally. Then removed the ACR, changed the original NSG's `owner` tag, and observed postflight return 7/0/1/0.

**Smallest failing offline regressions:** (1) Capture baseline; modify `Arm.Items[$nsgId].doc.properties.securityRules`; add the phase-one ACR; assert phase-two start refuses. (2) Capture baseline; change one original's ordinary tag; assert postflight refuses. Both assertions fail today.

**Recommendation/trade-off:** Compare all captured resource/group fields at postflight and project the security-relevant configuration of every original before phase one. Normalize/exclude documented volatile server fields to avoid false drift. If full drift detection is intentionally not required, narrow the stated guarantee to the enumerated safety projection and obtain explicit acceptance; it does not satisfy "phase 2 refuses on any drift."

### F6 — Medium: resource absence is labeled settled without checking the accepted async operation

**Locations:** `s8-arm-transport.ps1:269-271`, `:294-301`, `:321-328`, `:410`; `qualify-disposable-writer.ps1:1592-1604`.

**Scenario:** DELETE returns 202 with an operation-status URL. The resource GET returns `ResourceNotFound` while the accepted provider operation is still InProgress, or eventually fails after an early disappearance. The transport immediately labels that GET `Absent/settled=true` and never polls the operation. Cleanup's following exact GET and postflight use the same interpretation. The live sender drops response headers entirely, so operation URLs cannot be recovered or persisted by its callers.

**Confirmed mechanism by executed fixture; Azure impact unconfirmed:** A Send fake returned 202 with `Azure-AsyncOperation`, then 404/ResourceNotFound for the resource while the operation remained pending. DeleteExact returned a settled absence after exactly DELETE + GET, without querying the operation. This proves it does not implement terminal operation polling. It does **not** prove that a particular Azure provider will restore a deleted object or retain children after that response sequence; such a live leak must not be inferred from this fixture.

**Smallest failing offline regression:** Fake 202 + operation URL; return resource 404; have the operation return InProgress and then Failed. Assert DeleteExact cannot return settled absence until terminal success plus exact absence, and must fail on terminal failure. Today it returns before either operation response is requested. The stock fake needs an independent operation state: it currently advances deletion through resource GETs and recursively removes children (`s8-arm-fake.test-helper.ps1:146-149`, `:233-239`), which assumes away this distinction.

**Recommendation/trade-off:** Preserve validated operation headers/request IDs, journal the accepted operation URL, and poll a provider-supported terminal-operation endpoint with bounded retries before final absence checks. Validate any operation URL against the ARM host/subscription before sending credentials. If resource polling alone is the documented completion contract for a provider, document and test that exception explicitly. This needs provider-specific contract evidence; indiscriminately following every returned URL would introduce a new safety problem.

## Coverage of the requested safety properties

| Property | Evidence and result |
|---|---|
| Baseline IDs, outside-RG/subscription writes, path injection, casing | Static inspection plus existing suites and nine extra malformed-value probes found no input-driven write escape. Constants bind subscription/RG/originals; run IDs are exactly 12 lowercase hex (`qualify-disposable-writer.ps1:237-256`); exact ARM type regexes reject separators, queries, percent encodings, and case variants (`s8-arm-transport.ps1:46-63`). Transport rejects PATCH and unowned IDs. F1/F2 remain same-ID ownership races, not path escapes. |
| Pre-existing/adopted names; 409/412 | A name already present at the absence GET is refused. Both extra 409 and 412 probes produced one PUT, Unknown, and no DELETE; no conflict retry/adoption was observed. F1 concerns a successful update racing after the GET, not a conflict response. |
| PUT succeeds before confirmation is ledgered | Planned and Dispatched are flushed before PUT (`qualify-disposable-writer.ps1:1178-1182`, `:1397-1404`). Unknown creates are not replayed; marker-matching readback can confirm them. Every planned ID is checked even with an empty ledger (`:1627-1632`); existing harness tests `:758-774` cover unledgered leftovers. Persistent/torn/unknown ledger failures stop postflight loudly, rather than producing a clean result. No additional unledgered top-level leak was established beyond the scope/completion gaps above. |
| Cleanup order and dependencies | Static inspection and executed existing lifecycle tests support grants before jobs/apps before identities/registry/account (`:1483-1506`, `:1570-1583`). Planned dependents are exact-GET checked, including unledgered planned dependents. Fully recorded completed deletes are skipped on rerun; an in-flight interruption is blocked as in F4. |
| 404 versus wrong path | Exact type/path validation plus provider-code allowlisting avoids treating arbitrary 404/ResourceGroupNotFound as absence. Existing transport tests cover these refusals. A valid ResourceNotFound is still treated as settled independently of accepted operations: F6. |
| Role assignments at resource/RG/subscription scopes | Planned resource-scoped grants get exact GETs, and RG/descendant inventory detects additional grants if the provider list is complete. Subscription run-principal grants are explicitly filtered: F3. No live verification of actual list completeness was performed. |
| ACA secrets, revisions, job executions | Planned app/job parents must be absent, even if unledgered; Present/Deleting normally fails or keeps polling. There is no separate secret/revision/execution inventory or terminal execution reconciliation in the reviewed ARM transport. Child removal depends on real parent-deletion semantics, not an independently proven child inventory. The fake recursively deletes children; it cannot establish the real service guarantee. No confirmed independent ACA-child leak is claimed. |
| ACR images/build output | Phase one builds only in the derived registry and verifies one output image/digest (`s8-image.ps1:79-92`, `:112-147`). Postflight proves registry ARM absence, not individual manifest/tag absence, task-run termination, or soft-deleted repository/image absence. No ACR data-plane/soft-deleted inventory is implemented. No actual residual image was demonstrated. Parent deletion and provider retention semantics remain unvalidated. |
| Soft-deleted or still-deleting resources | Present/Deleting top-level resources do not satisfy normal app/account/registry polling. Soft-deleted inventories are not queried; 404 is considered absent. Consequently 7/0/1/0 is an active ARM inventory claim, not a verified purge/retention claim. F6 further limits terminal-operation assurance. |
| Baseline written once | `Save-VLiteS8Baseline` uses CreateNew plus flush (`qualify-disposable-writer.ps1:1049-1058`), and phase one refuses existing outputs (`s8-image.ps1:170-176`). Phase two verifies the receipt-bound baseline bytes/hash (`qualify-disposable-writer.ps1:1076-1081`). Existing tests exercise replacement/edited-baseline refusal. No replacement bypass was found; projection coverage is F5. |
| Secrets in plans/logs/ledger/evidence | No generated-seed leak was found in the reviewed normal/ARM-error paths. Bodies admit secret names only (`qualify-disposable-writer.ps1:421-427`); injection separates redacted/full bodies (`:1291-1316`); the live sender keeps body values in memory; evidence carries only metadata/public-bundle hash (`s8-secrets.ps1:282-291`). Existing executed harness tests (`qualify-disposable-writer.test.ps1:1561-1567`, `:1583-1594`) check ledger/evidence/output/ARM-error echoes for seed leakage. Printed create commands contain hashes/names, not injected values (`s8-plan-commands.ps1:59-77`). |

**Secret-error qualification:** `s8-secrets.ps1:218-219` interpolates raw keygen stderr into an exception. Static inspection of the pinned implementation (`src\server\gateway_mode.rs:1319-1367`) found errors based on argument/output status rather than seed contents, so this is not reported as a confirmed seed disclosure. A changed tool/runtime could invalidate that assumption. Prefer bounded structured keygen errors and a synthetic-secret stderr regression test. The real keygen binary was not built/executed by this review; the existing suite uses its fake runner.

## Required follow-through and limits

Keep the current Run/Image refusal gate intact (`qualify-disposable-writer.ps1:1712-1730`; readiness sections 1-2). That gate currently prevents the public CLI from performing provisioning at this commit; the findings concern the implemented injectable live paths and must be addressed before enabling them.

Before authorization, fix or explicitly resolve F1-F3, add supported crash/delete reconciliation for F4/F6, and define the promised baseline coverage for F5. Add the small failing fake regressions above; extend fakes to represent conditional writes, independent long-running operations, orphaned assignments, and retention rather than assuming parent deletion is instantaneous and complete.

**Not run:** Azure APIs/CLI authentication, ACR builds, real ACA executions, provider conditional-request experiments, provider soft-delete/purge checks, Windows PowerShell 5.1, unrelated PowerShell suites, and Rust build/tests. The two specifically requested suites both ran successfully. No live-clean end state or provider behavior is claimed. In particular, literal zero assignments throughout the subscription is neither tested nor recommended: the required additional check is zero surviving run-owned/run-principal assignments while preserving pre-existing foreign grants.

The only checkout artifact created by this review is this report. The external probe script and its task-specific temporary directory were removed after use; no processes were left running.
