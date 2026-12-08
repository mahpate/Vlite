# DD-009 S7 disposable writer template

## Failing first (saved before template changes)

Command: `pwsh -NoLogo -NoProfile -File deploy\azure-container-apps\ha\disposable-writer-template.test.ps1`

```text
Legacy baseline SHA256: 717f14ad5152b2ca4a0d5d090ba3dc4b8c0d92ab9e28ebf36ce2636a69140e8f
Exception: deploy\azure-container-apps\ha\templates.ps1:61
Config.AllowUnqualifiedWriterStorage must be explicitly enabled.
Exit code: 1
```

This is a behavioral failure: the clean disposable fixture has no Files acknowledgement,
share or binding. The pre-change legacy renderer ran successfully first. Its fingerprint
uses sorted JSON keys and deterministic secret document serialization, not unordered
hashtable enumeration. No template implementation had changed at this point.

## Template contract and limits

The template-only opt-in is the case-sensitive scalar `WriterProfile = 'disposable-v1'`.
Absent or explicit `legacy` keeps the legacy rendered object unchanged, including the
Files acknowledgement and initialization flags. Disposable-only inputs on legacy,
including an omitted profile, refuse rather than falling back.

Disposable config requires `WriterImageRoot`, `AuthorityTarget`, `ArchiveTarget`,
`WriterMaxUnarchivedCommits`, and `WriterMaxUnarchivedBytes`. The two targets must
contain exactly the same six case-sensitive, nonempty managed-identity Blob fields
(`account`, `container`, `coordination_container`, `prefix`, `auth`, `client_id`).
`StorageAccount` remains valid for Blob and must agree when provided. `AuthorityTarget`
is an explicit template agreement input, **not** a substitute for the store-bound
`ArchiveAuthority` locator or its live verification in the deployment owner.

Both budget caps are required unsigned 64-bit integers, including explicit zero;
there are no defaults. The archive policy emits precisely
`disposable_writer.max_unarchived_commits` and `max_unarchived_bytes`, following
`3a03dfcb:src/server/backup_policy.rs` (`DisposableWriterPolicy`, both `u64`).
Legacy archive policy defaults outside that new object remain unchanged.
Disposable policy defaults `drill_every` to 0; explicit nonzero
`WriterBackupDrillEvery` refuses with the quoted server text
`'disposable_writer needs drill_every 0'`. Coordinator decision 12b prohibits
drills because their scratch would land on the image EmptyDir outside capacity
accounting. `WriterBackupRetentionEnabled = true` also refuses at render time,
quoting `'disposable_writer needs retention_enabled false'`; omitted or false
retention stays disabled. Legacy keeps retention support, the default drill
interval of 24, and all previously valid explicit drill values.

The root is explicitly configured, with no default, and must match
`^/data/[A-Za-z0-9_-]+$` with an absolute end-of-input check (no trailing newline).
`/data` itself, deeper paths, traversal, and anything outside `/data` refuse.
Its sole data backing is per-replica `vlite-data` `EmptyDir`, mounted at `/data`
exactly as for Reader, never at `WriterImageRoot`. The server creates the private
root beneath that mount; a root-owned or world-writable mount point itself would
fail S2 Linux root validation. The unchanged Secret projection is mounted at
`/run/vlite`. CLI flags are exactly the frozen S2 `--writer-profile disposable-v1`
and `--writer-image-root <root>`, without a positional database path or
`--create-if-missing`; the explicitly supplied root is passed unchanged.
Generic initialization is refused: this template does not
implement or invent a fresh-install receipt protocol.

Files/share/binding/key/path aliases refuse even when present as null or false.
The serializer emits neither a Files mount/binding nor mount options or key-bearing
environment variables. Full durability, 1/1 scaling, digest pinning, internal writer
ingress, revision traffic, writer-only read routing and probes remain enforced.
Tags say `vliteHaProduction=false` and `unqualified-disposable-local`, not qualified.

This is offline structural evidence only. EmptyDir and 1/1 scaling do not establish
writer exclusion, restart nonce isolation, restore correctness, first-head readiness,
capacity qualification or runtime flag support. No Azure service was contacted.

## Deployment owner handoff (deploy.ps1 unchanged)

| Base location | Required profile-aware integration |
|---|---|
| ~185-227 | Add exact profile/root/budget inputs; branch before Files-required input/name/acknowledgement checks. Reject mixed-profile aliases, preserve legacy acknowledgement, and validate the actual store-bound authority/archive relationship. Do not waive qualification. |
| ~512-530 | Skip Files share and environment storage-binding queries for disposable; keep Blob account and managed-identity checks. Never retrieve a key or create/adopt storage as a fallback. |
| ~579 | Make restart-state compatibility include immutable profile, image root and admission budget; refuse in-place legacy-to-disposable conversion or mismatched state. Do not weaken existing ownership checks. |
| ~618-620 | Stop requiring or comparing a Files share/binding in disposable state validation; revalidate store-derived archive identity and carry the explicit budget into secret-policy construction. |
| ~697-698 | Persist profile-specific identity/configuration, not an imaginary Files share. Preserve legacy state fields and restart behavior. |

Use the authoritative deployment-to-tenant binding to construct both target inputs;
operator equality alone is not authority. Initialization needs the independently
approved S2 receipt flow. Keep every infrastructure/actuator refusal and
`Assert-VLiteHaQualification` closed until its independent qualification work lands.
The suite checks that the real production entry still refuses clean disposable
input at its existing `Required HA input: ShareName` gate, before any dispatch,
and separately that the real qualification function still unconditionally throws.
It does not bypass earlier gates to claim a successful end-to-end deployment.

## Initial implementation checks (before the bd2698f6 follow-up)

Commands used `-NoLogo -NoProfile -File` and repository-relative script paths.
PowerShell Core was `pwsh` 7.6.10; Windows PowerShell was 5.1.26100.9711.

| Check | Result |
|---|---|
| New `disposable-writer-template.test.ps1`, pwsh | Exit 0; 153 refusal assertions; zero Azure dispatches. |
| Existing `ha\test.ps1`, pwsh | Exit 0; native assertions and recording-mock deployment safety tests passed; no Azure access. |
| New suite, powershell.exe 5.1 | Exit 1 before execution: `ScriptRequiresUnmatchedPSVersion`, requires PowerShell 7.2. |
| Existing `ha\test.ps1`, powershell.exe 5.1 | Exit 1 before execution: same existing PowerShell 7.2 requirement. |
| `measure-gateway.test.ps1`, pwsh | Exit 0. |
| `measure.test.ps1`, pwsh | Exit 0. |
| `qualification-protocol.test.ps1`, pwsh | Exit 0. |
| `qualify-disposable-writer.test.ps1`, pwsh | Exit 0; 155 checks passed. |
| `route-inventory-collection.test.ps1`, pwsh | Exit 0. |
| `runtime-capability-help.test.ps1`, pwsh | Exit 0. |
| `s8-disposable-writer-evidence.test.ps1`, pwsh | Exit 0; 42 checks passed. |
| `secret-materialization.test.ps1`, pwsh | Exit 0. |
| `secret-observation.test.ps1`, pwsh | Exit 0. |
| `secret-projection-collection.test.ps1`, pwsh | Exit 0. |
| `secret-projection.test.ps1`, pwsh | Exit 0. |
| `git diff --check` | Exit 0. |

The two 5.1 behavioral runs **could not execute**. Removing version guards would
not add support: the existing builders/deployer use PowerShell 7 JSON APIs.
No out-of-scope compatibility edits or modules were introduced.

## Initial implementation mutation checks

Eight independent source mutations ran against copies of the final suite and its
three dependencies in a uniquely named OS-temp directory outside the checkout.
Every mutant exited 1 on a behavioral assertion (not a parse/import error); all
temporary copies were deleted. No live source mutation was left behind.

| Mutation | Result / observed failure |
|---|---|
| Replace EmptyDir with AzureFile | Killed: forbidden serialized material. |
| Rename `--writer-image-root` to `--image-root` | Killed: frozen CLI mismatch. |
| Make profile comparison case-insensitive | Killed: malformed-profile refusal expected `WriterProfile`, got legacy acknowledgement refusal. |
| Remove required budget validation (implicit null-to-zero) | Killed: missing-budget refusal absent. |
| Ignore forbidden Files input | Killed: ShareName refusal absent. |
| Remove authority/archive agreement | Killed: target mismatch refusal absent. |
| Retain positional legacy database argument | Killed: forbidden serialized legacy path. |
| Replace unconditional qualification throw with output | Killed: production qualification refusal absent. |

**Killed: 8. Survived: 0.** Legacy baseline fingerprint remains the pre-change value
above; explicit-legacy and omitted-profile canonical serialized renderings are equal.

## Follow-up to bd2698f6: test-first evidence

The regression tests changed before `templates.ps1`. Command:
`pwsh -NoProfile -File deploy\azure-container-apps\ha\disposable-writer-template.test.ps1`.
Red output (checkout prefix omitted):

```text
Legacy baseline SHA256: 717f14ad5152b2ca4a0d5d090ba3dc4b8c0d92ab9e28ebf36ce2636a69140e8f
Exception: deploy\azure-container-apps\ha\disposable-writer-template.test.ps1:6
Line |
   6 |      if (-not $Condition) { throw $Message }
     |                             ~~~~~~~~~~~~~~
     | Disposable EmptyDir must mount at /data, not WriterImageRoot.
Exit code: 1
```

After the implementation change, the same command produced:

```text
Legacy baseline SHA256: 717f14ad5152b2ca4a0d5d090ba3dc4b8c0d92ab9e28ebf36ce2636a69140e8f
Disposable writer template tests passed (171 refusals; zero Azure dispatches).
Exit code: 0
```

The new cases cover the `/data` mount independently of the unchanged root CLI
argument, custom valid roots, each prohibited root shape, disposable retention
and drill refusals (both policy and template rendering), explicit false/0 policy
projection, omitted disposable policy defaults, and legacy retention with drill
values 0, 5, 24 and 100 for both omitted and explicit legacy profiles. The original
legacy rendering fingerprint assertion remains unchanged.

### Follow-up checks

All commands used `pwsh -NoProfile -File deploy\azure-container-apps\ha\<script>`
on PowerShell 7.6.10, offline with the suites' recording/fixture transports.

| Script | Exact result |
|---|---|
| `disposable-writer-template.test.ps1` | Exit 0; 171 refusals; zero Azure dispatches; legacy SHA256 unchanged as above. |
| `test.ps1` | Exit 0; HA native assertions and recording-mock deployment safety tests passed; no Azure access. |
| `measure-gateway.test.ps1` | Exit 0; Gateway measurement orchestration offline tests passed. |
| `measure.test.ps1` | Exit 0; Measurement harness offline tests passed. |
| `qualification-protocol.test.ps1` | Exit 0; qualification-protocol tests passed. |
| `qualify-disposable-writer.test.ps1` | Exit 0; 155 checks passed. |
| `route-inventory-collection.test.ps1` | Exit 0; HA route-inventory collection tests passed. |
| `runtime-capability-help.test.ps1` | Exit 0; runtime-capability-help tests passed. |
| `s8-disposable-writer-evidence.test.ps1` | Exit 0; 42 checks passed. |
| `secret-materialization.test.ps1` | Exit 0; secret-materialization tests passed. |
| `secret-observation.test.ps1` | Exit 0; All ACA secret observation tests passed. |
| `secret-projection-collection.test.ps1` | Exit 0; All secret projection collection tests passed. |
| `secret-projection.test.ps1` | Exit 0; All secret projection witness tests passed. |

**13 scripts passed; 0 failed. No requested check was unavailable.** No Azure
service was contacted. Measurement warnings about retained resources, unavailable
console evidence and AcrPull retries are simulated fixture output, not live operations.

**2026-12-07:** the 171 refusals above are this slice's result, kept as recorded. At HA
`45bec5b3`, `disposable-writer-template.test.ps1` exits 0 with 175 refusals, as
[`dd009-s8-readiness.md`](dd009-s8-readiness.md) section 4 records (line 437 at that
commit). `113451db` alone added the 4: the suite gives 171 at its parent `fa2dd8b9` and
175 at `113451db`, at `55aeefd2`'s parent and at `55aeefd2`, which adds none (attribution
corrected after the review of `4b4b8443`).

### Follow-up mutation checks

Four independent mutations ran under `pwsh -NoProfile -File` against copies of
the final suite, `deploy.ps1`, `templates.ps1` and `secret-materialization.ps1` in
a unique OS-temp directory outside the checkout. All exited 1 on the expected
behavioral assertion, not a parse/import error; temporary copies were removed.

| Mutation | Result / observed failure |
|---|---|
| Disable the strict root-shape guard | Killed: `Expected refusal /WriterImageRoot/; received:` (no refusal). |
| Disable the disposable retention guard | Killed: `Expected refusal /'disposable_writer needs retention_enabled false'/; received:` (no refusal). |
| Disable the disposable nonzero-drill guard | Killed: `Expected refusal /'disposable_writer needs drill_every 0'/; received:` (no refusal). |
| Mount disposable EmptyDir at `WriterImageRoot` | Killed: `Disposable EmptyDir must mount at /data, not WriterImageRoot.` |

**Killed: 4. Survived: 0.**

### S2 owner handoff

Before any intent, S2 must create `WriterImageRoot` if absent beneath `/data`,
with mode `0700` and no symlink following, then validate it. On Linux validation
must open with `O_NOFOLLOW|O_DIRECTORY|O_CLOEXEC`, require owner `== geteuid()`
and `mode & 0o077 == 0`, and reject SMB/CIFS/NFS as specified in S2 sections 4-5.
Do not treat the EmptyDir mount point as the private root or silently relax
ownership, permission or filesystem checks. This template-only follow-up neither
implements server directory creation nor claims runtime/production qualification.
