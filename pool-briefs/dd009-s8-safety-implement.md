# DD-009 S8 harness safety fixes: implementation brief (coordinator, 2026-12-03)

Fix findings F1-F6 and the secret-error qualification from `pool-briefs/dd009-s8-safety-review.md`, applying the coordinator rulings below. That file is a verbatim copy of pool plan d5984d31's report (commit 28103c26), which reviewed HA `ee1d9ac7`. Base: this commit, which is HA `ee1d9ac7` plus the two brief files. Do not edit either brief file. The S8 owner reviews your result before it lands.

## Hard limits

- No Azure contact of any kind:
  - no `az`, no token request, no network;
  - no execution of the live sender (`s8-arm-transport.ps1`'s HttpClient path) except against a fake.
  Every test uses `s8-arm-fake.test-helper.ps1` or injected Send/Persist callbacks.
- Keep the live refusal gate intact (`Invoke-VLiteS8Qualification`, `qualify-disposable-writer.ps1:1714-1730`): `Image` and `Run` still refuse with `$script:VLiteS8LiveRefusal`. Nothing here enables provisioning.
- No new modules, dependencies or downloads.
- Everything must work on pwsh 7 and on Windows PowerShell 5.1.
- No secret value may appear in any ledger, evidence, exception, plan or output.

## Rulings

### F1 + F2 (same-ID adoption on create, DELETE not bound to ownership)

ACA ignores `If-None-Match: *`; a live probe recorded this at `secret-application.ps1:5`. So no header-only fix covers every type. Implement all three layers.

1. **Preconditions, always sent.**
   - A create PUT carries `If-None-Match: *`.
   - A DELETE carries `If-Match: <etag>` from the last ownership readback, when that readback returned an ETag.
   - The ARM readback projection must return the ETag, which it drops today. Persist it in the ledger's existing `etag` field (`qualify-disposable-writer.ps1:956`).
   - HTTP 409 or 412 on either verb makes the operation Unknown/foreign: no adoption, no retry, no DELETE. Existing 409/412 create behaviour stays.
   - Extend the fake with a per-type switch for whether it enforces each precondition. Test both the enforcing and the ignoring provider.
2. **Provider-agnostic ownership proof from ARM `systemData`.**
   - **Post-create readback.** When `systemData` is present, require `createdAt == lastModifiedAt` (as parsed instants), `createdBy == lastModifiedBy` and `createdByType == lastModifiedByType`. A PUT that updated an existing resource leaves `lastModifiedAt` after `createdAt`. A mismatch makes the operation Unknown/foreign: never Confirmed, never deleted later, and the run stops loudly. Record `createdAt` in the ledger.
   - **Pre-delete readback.** The current `systemData.createdAt` must equal the recorded one. A mismatch is a foreign replacement: refuse, never DELETE.
   - When a type returns no `systemData`, record `ownershipProof = 'markers-only'` for that operation instead of refusing. Evidence then shows which types lack this layer.
   - Extend the fake to maintain `systemData`: create sets both stamps, update moves only `lastModified*`, and replacement gets a new `createdAt`.
3. **Exclusive-use precondition.**
   - Document that the residual is closed only by exclusive write use of the resource group during a run. The residual is a race on a type that honours no precondition, or one between the pre-delete readback and the DELETE on such a type.
   - Add a required attestation input for live runs, e.g. a `-AttestExclusiveResourceGroup` switch. Record it in the ledger and evidence. Without it, a live path refuses before any write. Write the refusal test first. The input stays inert behind the live refusal gate.

### F3 (a surviving grant to a run principal outside the RG)

- For every run principal ID ever recorded in the ledger history, discover that principal's role assignments at all scopes. Use the subscription-scope list filtered by principal: `GET /subscriptions/{sub}/providers/Microsoft.Authorization/roleAssignments?api-version=<pinned>&$filter=principalId eq '{guid}'`.
- Validate the GUID strictly and add the exact path shape to the transport's allowlist.
- Postflight fails loudly, naming each surviving run-principal assignment by ID. Never delete one automatically outside the RG. Unrelated inherited grants (decision 20(e)) stay excluded and are never deleted.
- Extend the fake and add the review's regression test.

### F4 (no reconciliation after a DELETE whose outcome wasn't recorded)

Implement a durable delete reconciler for cleanup operations left at Dispatched or Unknown. An exact GET decides:
- absent, settled per F6 → record Absent/Confirmed and resume cleanup;
- present and owned (markers, plus `createdAt` equal to the recorded value) → re-dispatch the DELETE under F1/F2's rules;
- present and foreign → refuse.

Never treat a bare 404 as conclusive while an accepted operation is unsettled (F6). Use the review's regression test, with a second confirmed resource whose cleanup must resume.

### F5 (baseline drift)

- At phase-two start and at postflight, compare every field captured for each original and for the group against the saved snapshot, ordinary tags included.
- Before phase one, project the security-relevant configuration of every original: NSG `securityRules`; VNET address space and subnets (address prefixes, delegations, NSG association); the Log Analytics workspace's SKU and retention; both environments and the original app as today.
- Exclude volatile fields by an explicit, documented list (`etag`, `provisioningState`, `systemData.lastModified*`, timestamps) and nothing else.
- State the guarantee exactly in the doc. Add the review's two regression tests.

### F6 (an absence accepted while its operation is still running)

- The live sender must return the response headers.
- On 201 or 202, take `Azure-AsyncOperation`, or failing that `Location`. Validate it: https, the ARM host, under `/subscriptions/{our sub}/`, and no credentials or fragments. Journal it with the operation.
- Poll it to a terminal state, honouring `Retry-After` within fixed bounds, before the final exact-absence check. `Failed` or `Canceled` refuses. A URL on a foreign host refuses without sending a token.
- With no operation header (200 or 204), the exact GET decides as today.
- Give the fake an operation state independent of the resource. Add the review's regression test.

### Secret-error qualification

`s8-secrets.ps1:218-219` puts raw keygen stderr into an exception. Replace it with a bounded, structured error carrying the exit code and a fixed message, with no stderr content. Add a test whose fake keygen writes a synthetic secret to stderr, asserting the secret is absent from the exception and from every output.

## Exclusive write scope

- `deploy/azure-container-apps/ha/qualify-disposable-writer.ps1` and `qualify-disposable-writer.test.ps1`
- `deploy/azure-container-apps/ha/s8-arm-transport.ps1` and `s8-arm-transport.test.ps1`
- `deploy/azure-container-apps/ha/s8-arm-fake.test-helper.ps1`
- `deploy/azure-container-apps/ha/s8-secrets.ps1`
- `deploy/azure-container-apps/ha/s8-plan-commands.ps1`: the printed request list must include the new subscription-scope list and the operation polls.
- `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: only if a ledger or plan shape change breaks it. Say so.
- New file: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-safety.md`.
- Forbidden: every other path, including `dd009-s8-readiness.md` (its owner links your doc), `.github/**`, `src/**` and the other ha/*.ps1 files.

## Process

1. **Red first.** Add each regression test the review describes, plus the attestation refusal test, against the unfixed code. Record the red run: suite, failing check names and counts.
2. **Implement to green.**
3. **Suites.** Run from the checkout root, mirroring ci.yml's ha-powershell job:
   - every `deploy/azure-container-apps/ha/*.test.ps1` and `ha/test.ps1` under `pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`;
   - `qualify-disposable-writer.test.ps1`, `s8-disposable-writer-evidence.test.ps1`, `s8-arm-transport.test.ps1` and `s8-scenarios.test.ps1` also under `powershell.exe` (5.1).
   Report each suite's check count and exit code.
4. **Mutants.** Each runs in an isolated copy outside the checkout, and each must be killed by a named check:
   - M1: drop `If-None-Match`.
   - M2: drop `If-Match`.
   - M3: accept 412 as success.
   - M4: skip the createdAt/lastModifiedAt check.
   - M5: skip the pre-delete createdAt comparison.
   - M6: skip the principal-scoped discovery.
   - M7: auto-delete a subscription-scope run grant.
   - M8: the reconciler treats a bare 404 as settled during a running operation.
   - M9: the reconciler re-deletes a foreign object.
   - M10: drop NSG rules from the projection.
   - M11: stop comparing ordinary tags.
   - M12: accept a 404 while the operation is InProgress.
   - M13: follow an operation URL on a foreign host.
   - M14: put keygen stderr back into the error.
   - M15: skip the attestation.
   A survivor gets a killing check or a written equivalence argument.
5. **Doc.** In `dd009-s8-safety.md`, cover each finding: the ruling as implemented, the files, the red and green counts, the mutant table, the residual, and anything not run.
   Add a "Live verification still required" table with one row per ARM type the harness creates. Columns:
   - accepts the conditional headers without an error;
   - honours `If-None-Match`;
   - honours `If-Match`;
   - returns `systemData`;
   - `createdAt == lastModifiedAt` on a genuine create;
   - returns an operation header on DELETE.
   Every cell reads "unverified (offline)". The S8 owner's rehearsal fills them in.
6. **Commit** as `DD-009 S8 safety: ...`. Do not merge other branches.
