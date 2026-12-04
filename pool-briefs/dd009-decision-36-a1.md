# Decision 36, amendment 1: the binding's product half, scan keys, pages and producer rules

**Context.** S5's item-0 amendment 2 (`mahpate-ha-s5-e7-seam` 20952d5d) changed `CampaignBinding`'s product half. The CI child's conformance of the collector needs exact scan keys before lane B derives its matrix. This amendment changes decision 36(a), (c), (f) and (g). Where it differs from decision 36, this amendment wins.

**(a) The binding's product half (amends 36(a)).**
- `Scope = {installation_id, scope_id, tenant_id, lineage, authority, operations}`. There is no incarnation: the product has none, and every seed genesis mints a random lineage. The D9 acceptance key drops it too.
- `TrustedStoreScope = {resolver_id, endpoint, account, container, prefix}`, used for `scope.authority`, `scope.operations` and `archive`.
  - `resolver_id` is the closed literal `vlite.trusted-store/1`.
  - `endpoint` is decision 23(a)'s canonical form (`failover_lifecycle::canonical_store`).
  - `account` is the validated storage account name.
- `archive_target_digest = ArchiveTargetDigest {protocol: "vlite.archive-target-sha256/1", value}`.
  - `protocol` is a closed literal.
  - `value` is the SHA-256 of drv's exact archive-target file bytes. It is never K1's claim-scoped `target_sha256`.
- Only one source supplies the product half (`scope`, `archive`, `archive_target_digest`) and the exact `seed_authorization` bytes: the read-only verb `vlite-server tenant-deployment campaign-binding`. It prints two stdout lines:
  - `vlite.dd009-product-binding/1 <JCS>`;
  - `vlite.dd009-seed-authorization/1 <JCS>`.

  The lines are pinned by `campaign_binding::tests::amendment2_the_two_lines_are_frozen`. The harness copies them verbatim and never re-derives them.
- The harness runs seed-publish, campaign-binding and every transfer verb with drv's one byte-exact archive-target file.
- This replaces 36(a)'s third bullet. With `B = binding`:
  - `account_id = {B.resource_group_id}/providers/Microsoft.Storage/storageAccounts/{B.archive.account}`;
  - `archive_container_id = {account_id}/blobServices/default/containers/{B.archive.container}`.

**(b) Scan keys (amends 36(f), the scan matrix).**
- A scan's `kind` is either a family name, or `family:key`. Each key is the ASCII-lowercased value given below.
- B derives the static matrix exactly. Each static kind appears exactly once.
  - Unkeyed: `resources`, `account`, `containers`, `rg-assignments`, `eligibility`, `local-users`, `apps`, `jobs`.
  - `container:` and `container-assignments:`, each followed by lower(`archive_container_id`).
  - For each X in w0, gw and drv: `identity:` and `federation:`, each followed by lower(`principals.X.resource_id`).
  - For each X in w0, gw, drv and run: `principal-assignments:` followed by lower(object ID).
    - The object ID is `principals.X.principal.object_id` for w0, gw and drv, and `principals.run.object_id` for run.
    - Principal-filtered scans use these bound object IDs, never a live identity read.

**(c) Dynamic scans (amends 36(f)).**
- Besides the static matrix, a packet may carry only the keyed families below, with at most one scan per kind. Each must be complete; an incomplete dynamic scan is Pending.
  - `role-definition:`, followed by a lowercased role-definition ID: `/subscriptions/{sub}/providers/microsoft.authorization/roledefinitions/{guid}` or `/providers/microsoft.authorization/roledefinitions/{guid}`.
  - `revisions:` and `executions:`, followed by a lowercased app or job ARM ID.
  - `container:` and `container-assignments:`, followed by a lowercased container ARM ID. These are the run's other containers: authority, control and evidence.
  - `identity:` and `federation:`, followed by a lowercased user-assigned identity ARM ID. These are other user-assigned identities found in the RG.
- Every key except a role definition's must start with lower(`binding.resource_group_id`) + `/`.
- Any of the following refuses as a closed-shape violation:
  - any other family;
  - a malformed or out-of-RG key;
  - a duplicate kind.

**(d) Pages (amends 36(c)).**
- `next.request_sha256` is the SHA-256 of the exact canonical bytes of the next request artifact, `{method:"GET", path}`.
  - `path` is the page's `nextLink` with its scheme and host removed: the path and query exactly as returned.
  - It must equal the next page's `request.raw_sha256`.
- A scan of one exact GET is a single terminal page.
- In v1 no kind has a terminal status other than 200. Every page of a complete scan has `status_code` 200, and 36(c)'s kind-specific exception is unused, so B accepts only 200.
- An incomplete scan's last page may be `next`. Every other chain rule still applies to the pages present.

**(e) The producer (amends 36(g)).**
- The binding is a run input, built once and shared byte for byte with D9. It is built from:
  - the verb's product half;
  - each identity's incarnation, which is the exact ARM readback bytes of the identity, retained create-only;
  - the run inputs: `tool_sha256` (the host tool's SHA-256, report §7 step 2), the platform, and the phase-1 and phase-2 plan refs.
- The foundation and live collections take the binding as input. When a complete `identity:` scan's principalId, clientId or tenantId differs from the bound principal, the classifier records finding `c4_binding_mismatch`, and the result is REFUSED.
- **Retention.** One injected create-only publisher (`If-None-Match: *`) writes every `ArtifactRef`: request and response pages, ledgers, incarnations and packets.
  - `retention_revision` is exactly the ETag the PUT returns.
  - Re-publishing identical content-addressed bytes reads the existing blob, verifies its exact bytes, and reuses its ETag. Different bytes refuse.
- **Strict UTF-8** lives in `New-VLiteS8ArmSender`, so every ARM response decode fails closed. The collector also re-encodes strictly.

**(f) The lanes.**
- Lane B's v1 round (pool 512445d7) started on the pre-amendment shapes. A lane B follow-up applies (a)-(d).
- Lane G's round (pool 150ceb93) is reconciled in S5's owner review if the delta is only fixtures and constructors. Otherwise a lane G follow-up applies.

The residuals are unchanged, and production C4 stays NOT PASSED.
