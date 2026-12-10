# VLite 0.7.13 upgrade and rollback

VLite 0.7.13 adds the opt-in **DD-009 disposable-writer profile** for managed
tenants on Azure Container Apps, with offline seed publication, a read-only
image-volume probe and a command-line transfer of a managed target's writer
authority. Managed tenant deployments gain credential delivery, cancel
recovery and dashboard forms. It builds on the opt-in HA features of
[0.7.12](RELEASE-0.7.12.md). Check
[published releases](https://github.com/mahpate/Vlite/releases) for
downloadable artifacts; a Git tag alone does not publish them.

The database, admin-state, `memory-bindings-v1` and recovery-bundle formats are
unchanged from 0.7.12. No data migration is required. The HA authority record,
control-state object and tenant-operation records gain optional fields that
0.7.12 refuses; see [Rollback](#rollback). With none of the HA commands, flags
or files, a server runs as 0.7.12 does, apart from the small changes listed
under [Compatibility and known limits](#compatibility-and-known-limits). No
benchmark campaign was run for this patch; earlier measurements do not
measure 0.7.13.

This is not production HA. The DD-009 work reached the project's "HA
delivered" milestone, a technical milestone set by coordinator decision 1
under the owner's delegation. It is not a production release, qualification,
gate acceptance or activation. GATE-002, GATE-003, GATE-004, GATE-005 and
GATE-007 are **NOT PASSED**, and GATE-006 (existing-tenant migration) is
excluded. The S8 live campaign ran only in one isolated test resource group
of a designated test subscription, with exact-ID cleanup; its run F was
accepted as the delivered S8 live campaign. Nothing in this release
provisions, starts, stops or routes an Azure resource in production. Read
[Opt-in HA operations on Azure Container Apps](HA-ACA.md) and the
[delivery record](projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md#delivery-record-final-at-ha-c3314d01)
before trying any of it, and only in an isolated environment.

## What is new

### Disposable writers (DD-009, opt-in, not ACA-qualified)

`--writer-profile disposable-v1` (or `VLITE_WRITER_PROFILE`) starts a writer
without a database path. With `--serve-mode writer`,
`--authority-target-file`, `--archive-policy-file`,
`--writer-image-root <dir>` and `--writer-image-capacity-file <json>`, it
restores the authority's archived base into a fresh attempt on its image
volume, claims the authority and serves. It refuses `VLITE_ADMIN_DIR`,
`--create-if-missing` and memory bindings; a legacy writer refuses a
`disposable-v1` target (`writer_profile_mismatch`).

- **Archive admission.** Writes answer 503 until the attempt's first archive
  baseline is confirmed (`writer_archive_not_ready`), past the policy's
  `disposable_writer` budget of unarchived commits and bytes
  (`writer_unarchived_budget_exceeded`), and while the archived position is
  unknown (`writer_archive_position_unknown`). See the
  [refusal codes](HA-ACA.md#writer-and-reader-refusal-codes).
- **Image volume.** The capacity file is built from a read-only, Linux-only
  [`vlite-server writer-image-probe`](HA-ACA.md#measure-a-disposable-writers-image-volume-dd-009-read-only)
  measurement of this exact binary and volume. Failed attempts are
  quarantined and kept for inventory.
- Collection of a managed archive, and drills and set restores on a
  disposable writer, are refused (`cloud_backup_collection_disabled`,
  `cloud_backup_drill_disabled`, `cloud_backup_restore_disabled`).

### Writer authority: profiles, seeds and failover

- `authority init --writer-profile legacy|disposable-v1` records a target's
  writer profile permanently; `init` and `show` also print the record's
  `etag`.
- `authority seed-publish` gives a new `disposable-v1` target its first head
  without a writer process: an unencrypted, empty V5 seed, one claim at epoch
  1 and a create-only receipt. A rerun resumes and never overwrites. See
  [Publish a disposable writer's seed](HA-ACA.md#publish-a-disposable-writers-seed-dd-009-offline).
- `failover report|execute` and the automatic-failover supervisor refuse or
  hold on a managed target (`failover_managed_target`, or
  `failover_profile_unavailable` when its classification read fails).
- With authority configured and no restore admitted, a missing database
  answers `writer_authority_lineage_mismatch` before `--create-if-missing`
  creates one, and a collection pass that cannot read a valid authority
  record now changes nothing.

### Managed writer transfer (DD-009, command line only)

`vlite-server tenant-deployment transfer-report` prints a managed target's
loss report and the bindings a transfer must quote; `transfer` submits it.
`work --operation <id>` then moves the authority to the next epoch (T),
which fences the old writer whether or not it still runs. These verbs and a
transfer's `cancel` (refused once T is dispatched) take the target's
`--authority-target-file`; they start, stop and route nothing. A headless
transfer of a never-routed tenant ends at T. Any other stays reserved,
because the steps after T refuse `qualification_missing` in production.
Reserving a transfer marks the tenant as managed permanently:
`control-state update` may then only restrict it, and a server started with
`--tenant-deployments-file` refuses to delete it (`lifecycle_managed_tenant`).
See [Transfer a managed target's writer](HA-ACA.md#transfer-a-managed-targets-writer-dd-009-command-line-only).

### Managed tenant deployments (intent only, off by default)

Changes to the opt-in [runbook](HA-ACA.md#managed-tenant-deployments-local-intent-only-not-aca-qualified)
surface and its [routes](API.md#managed-tenant-deployments-intent-only-opt-in-off-by-default):

- **Credential delivery (DD-002).** The actions `issue-credentials`,
  `acknowledge-delivery` and `replace-credentials` deliver a reserved,
  seeded create's first API key once, over HTTPS only. Production has no
  seed recorder yet, so issue answers `seed_unrecorded`.
- **Cancel recovery.** If the release after a sealed cancel fails, status
  shows `observed.release_pending: true`; an exact resend or a new cancel
  with the current tokens finishes it, and `work` first finishes such
  releases (`tenant_deployment_release_recovered`).
- **Requests.** A `create`'s writer profile is screened for recognizable
  credentials (422 `operation_request_invalid`), and a `create` may bind the
  tenant's writer archive (`archive_target`). The list's `next_after` is now
  an opaque cursor; pass it back unchanged.
- **Worker.** The ARM adapter is wired, but `work` builds it only past every
  gate, so production still refuses by `qualification_missing` at the
  latest. `--aca-job` labels an attempt with its ACA execution.
- **Route epochs.** A published authority-enabled `dedicated` route's epoch
  is a permanent floor (409 `route_epoch_regression`).

### Dashboard

The Tenant deployments panel (**Administration → Users & access → Tenant
deployments**) can now record `create`, `readers` and `retire` requests,
check status, cancel, and deliver a create's first API key through an
opt-in form. Each submission asks for confirmation and only records the
request. Only a super administrator signed in to the server directly can use
it: the panel stays locked unless `features.tenant_deployments` is `true` in
`GET /v1/capabilities`, with open development access, for every other
sign-in and through a gateway.

### Readers, secret projection and HA tooling

- A reader with a strict `vlite.reader-enrollment/2` target refuses a
  memory-bindings file (`reader_memory_bindings_unsupported`), and writer
  and reader app IDs are compared case-insensitively (`reader_app_mismatch`).
- With the `VLITE_HA_PROJECTION_*` variables the HA template sets, writer and
  reader `/ready` report a value-free `secret_projection` digest of the
  role's `/run/vlite` files and answer 503 for a missing or extra file. The
  container images also ship `vlite-ready-probe`, which prints that digest
  from inside one replica. This is not qualification evidence.
- The HA scaffolding's `deploy.ps1` now requires `ArchiveAuthority` (where
  to read the archive binding the tenant's create recorded), accepts
  `IsolatedReaderPins`, needs PowerShell 7.3 or later on Linux and macOS,
  and gives each backend a per-generation startup token, refusing existing
  generation material without one. It still stops at its qualification
  gate; the [singleton deployment](../deploy/azure-container-apps/README.md)
  is unchanged.
- `qualify-disposable-writer.ps1` and its `s8-*.ps1` modules form the S8
  live-campaign harness, fixed to one isolated test resource group with
  exact-ID cleanup. The new offline verifier `qualification-protocol.ps1`
  returns at best `EvidenceCompleteAwaitingGateOwner`, never a qualification.
- MEAS-004 and MEAS-005 can run in the one pre-authorized test resource
  group (`-TargetResourceGroup`); MEAS-004 gains an opt-in scale trial and
  MEAS-005 an optional clock reference. New MEAS-004 pilots qualify nothing.

## Upgrade

Verify release checksums and back up the database, private bindings file and
admin state. Stop 0.7.12 before starting 0.7.13; keep one writer per database
file. Preserve existing authentication, durability, proxy, storage and memory
settings. No HA feature is enabled by the upgrade. Keep a separate dashboard
image at the same version as the API.

With an HA control state, 0.7.13 refuses a control-state `object` named
`authority.json`, `auto-failover.json` or `lifecycle-guard.json`, or under
`reader-pins/` or `tenant-operations/`; move such a configuration to another
object offline before upgrading, since renaming alone does not copy the state
([details](API.md#keys-control-state-and-the-tenant-directory)). Upgrade
every gateway and gateway-trusted backend before a 0.7.13 `control-state`
command or `--tenant-deployments-file` server writes the object: once it
holds a `dedicated` route with an `epoch`, a 0.7.13 write adds
`route_epoch_floors`, and 0.7.12 replicas refuse the object with 503
`control_state_invalid`.

When upgrading from 0.7.8 or earlier, also read the
[0.7.9 upgrade notes](RELEASE-0.7.9.md#upgrade).

## Rollback

As before any planned writer restart, turn the automatic-failover switch off
with `vlite-server failover policy disable` and stop every supervisor. Then
stop 0.7.13 before starting 0.7.12. The database, admin-state, bindings and
recovery-bundle formats are compatible; no reverse migration is required.

0.7.12 refuses fields it does not know, so it fails closed on HA state that
0.7.13 wrote: an authority record with `writer_profile` (from
`authority init --writer-profile disposable-v1` or `authority seed-publish`),
a control-state object with `route_epoch_floors` (any 0.7.13 write once a
`dedicated` route is published), `writer_profiles`, `candidates`,
`transfer_provenance` or `suffix_fences`, and the operation records of a
`transfer` or of a `create` that bound an `archive_target`. Where any of
these exist, roll the binary forward instead. Never strip fields, marks,
floors, receipts or records to make an older binary start. 0.7.12 also
ignores the managed-archive markers, so never run cloud-backup collection on
a DD-009 managed prefix from it. For earlier rollback targets, follow the
[0.7.12 rollback guidance](RELEASE-0.7.12.md#rollback).

## Compatibility and known limits

The [0.7.12 limits](RELEASE-0.7.12.md#compatibility-and-known-limits) apply,
except where the changes above amend them. In addition:

- The milestone accepts no gate: GATE-002 to GATE-005 and GATE-007 stay NOT
  PASSED, with their remaining evidence in the delivery record, and GATE-006
  (existing-tenant migration) is excluded. No ACA-qualified deployment
  exists; the [HA measurement summary](HA-ACA.md#what-has-been-measured) is
  unchanged.
- On Container Apps, at most one completed failover per tenant
  ([Decision 33](HA-ACA.md#aca-old-volume-closure-limitation-decision-33)).
  No source can prove an old volume closed, so a seeded tenant's bootstrap
  custody stays Pending and its next `transfer` is refused with
  `lifecycle_reserved`; second-transfer S8 rows are BLOCKED / NOT EXECUTED.
- On any restart or transfer, acknowledged commits beyond the verified
  archive may be lost; the archive interval is not an RPO.
- Readers refuse encrypted databases, seeds are unencrypted only
  (`seed_configuration_unsupported`), and an encrypted managed create still
  refuses (`seed_key_provenance_unproven`).
- The delivery record lists recorded residuals, among them run F's two
  fail-closed findings: the route publication after T was refused because
  the campaign's control state held no tenant record, and an ACA revision
  restart of a disposable writer adds a replica that the fence refuses
  (`writer_authority_claimed`) while the old one keeps serving.
- On Linux, `cloud-restore` and an authority-enabled writer's base restore
  refuse a directory on SMB/CIFS, or of a type that cannot be determined
  (`restore_publication_unsupported`, `writer_authority_unavailable`): the
  Linux SMB client cannot guarantee no replacement against another client.
- Without HA options: `vlite-server --help` as the only argument prints usage
  and exits, a database named `writer-image-probe` needs a `./` prefix,
  `GET /v1/capabilities` adds `features.tenant_deployments`, and the
  dashboard now ends its session on any HTTP 401, even with a non-JSON body.
