# Opt-in Container Apps HA scaffolding (blocked, experimental)

**This is not a production deployment or a zero-downtime guarantee.**
The pure templates and mocked reconciliation are implemented, but actual rollout
always stops at `Assert-VLiteHaQualification`, before creating private state,
deactivating revisions or applying apps. The existing runtime has gateway/trust
configuration and `--reader-apply-file` enrollment: on the newest Published
set without writer authority, or only on the authority head or base set with
it. Readers keep two private follower slots under `/data`, cap capacity at 1 GiB
and staleness at 3,600,000 ms, and hold whole-set operation pins named
`reader-apply:<replica>` (at most 16 pins per set). A crashed replica's pin
stays until an admin removes it with the existing forced unpin, or the same
replica name re-enrolls. Forced unpin and serve-status are admin routes, which
a gateway-trusted backend does not have; trusted-mode pin removal is an open
qualification gap. The first cut stops applying and fails readiness when
a re-seed is needed, until restart. This is not ACA-qualified: GATE-003 still
requires MEAS-002/007 on the target tier.

There is no Boolean qualification bypass. The missing verifier must establish
digest-bound `linux/amd64` capabilities, complete route enumeration, effective
container-scoped identity grants, quota/storage headroom, writer-only control
routing, verified recovery, quiesce/flush/loss reporting, create-only authority
initialization, and expected-epoch CAS handoff after all old writer replicas stop.
Reader release additionally requires enrollment, two private follower
generations, whole-set retention pins, capacity and staleness enforcement,
binding generation/current authority checks and readiness integration.
Do not remove the gate merely because template tests pass.

## This does not change the singleton deployment

The parent deployment scripts, `vlite-app`, `vlite-env`, `vlite-data` and the
singleton's original `admin-token` remain unchanged. The HA script does not
dot-source the parent script, discover singleton resources or adopt existing
unowned resources. Protected singleton names are refused for HA apps,
environment, share and storage binding, even with HA approval. HA app names
must be distinct. Existing apps require exact `vliteHaDeployment=<DeploymentId>`
and `vliteHaRole=gateway|writer|reader`; the preexisting HA environment requires
the deployment tag, and the share requires matching ownership metadata.

`-EnableHa` is mandatory on the script command line, including when `-Config`
contains `EnableHa=true`. Omission refuses before any Azure call. Explicit
`-AllowUnqualifiedWriterStorage` is also required for isolated evaluation.
The selected subscription must match `SubscriptionId`; it is never switched.
Approval does not bypass the currently blocked capabilities.

## Prerequisites (provisioned and approved separately)

Use PowerShell 7.2+ on Windows; on Linux/macOS use PowerShell 7.3+ (.NET 7+),
which private state needs for atomic owner-only file modes. Older Unix runtimes
refuse before creating private state or secret files; permissions are never
downgraded or applied after writing. Use a pinned/recorded Azure CLI and Container Apps extension
whose JSON manifests, revision inventories and complete environment HTTP-route
listing have been qualified. The script does not install or upgrade tooling.
Have an existing colocated resource group and owned, ready, **zone-redundant
workload-profile environment**, with a `Consumption` profile and approved
existing delegated infrastructure subnet in the selected subscription.
Workload-profile subnet minimum is `/27`; actual zone/scale headroom must be
sized independently. Zone redundancy cannot be retrofitted into the singleton
environment. Dedicated profiles are refused pending measured approval.

Provide an existing colocated HTTPS-only ZRS storage account; isolated control
data/coordination and tenant data/coordination Blob containers; an owned,
separate writer Azure Files share; and an existing ReadWrite HA environment
storage binding to that exact account/share. No new Azure services, implicit
networking, storage-key lookup/renewal, account-setting changes or authority
object upload are performed. Control containers must not overlap tenant
containers. Prefixes are **not RBAC isolation**.

Provide existing user-assigned gateway/writer/reader identities in the selected
subscription with effective least-privilege container-scoped grants: gateway
read-only control; backends read-only control; writer immutable archive upload
and required coordination CAS; reader data read plus only the coordination
writes needed for retention pins. Broad container Contributor grants can exceed
authority-only requirements: isolate containers/use approved custom grants.
Unavailable scoped grants block deployment; shared-key target auth is refused.
The target client IDs must initially match gateway (control) and writer
(archive); backend projections use their own assigned client IDs.

**Azure Files remains experimental, not power-loss qualified.** The opt-in
does not certify actual-mount primitives, cross-host locking, crash durability,
recovery or latency. Actual-mount probing and qualification are still release
blockers; the HA template does not copy the singleton's Python init probe.
All generated apps are marked nonproduction/unqualified in tags and any
eventual successful evaluation emits a warning.

## Accepted parameters and configuration

`parameters.example.json` contains only deliberately invalid, nonsecret
placeholders. It is not runnable and proposes **no production defaults**.
Replace numeric placeholders with JSON numbers, not quoted numbers; measure and
approve every timing/resource input. Keep private material outside the checkout.
Load the edited file with `ConvertFrom-Json -AsHashtable`, then supply it through
`-Config`; individual named script parameters override corresponding keys.
Supply approval switches explicitly, not as JSON strings.

| Group | Accepted inputs and constraints |
|---|---|
| Approval | `EnableHa`, `AllowUnqualifiedWriterStorage`; optional `EnableReaders`, `InitializeTenant`. `Rotate` is accepted only to refuse automatic rotation. |
| Target | Required `SubscriptionId`, `ResourceGroup`, `Location`, `DeploymentId`, `Environment`, `SubnetId`, `GatewayName`, `WriterName`, `StorageAccount`, `ShareName`, `WriterStorageName`; `ReaderName` when readers enabled. Use short opaque lowercase identifiers; ACA names 3..32 characters, no consecutive/trailing hyphens. The orchestration currently limits share/binding names to 3..32 too. |
| Release | Required digest-pinned `Image` (`...@sha256:<64 hex>`); `WorkloadProfileName=Consumption`. No default image. Digest syntax alone is not capability evidence. |
| Identity/targets | Required `GatewayIdentityId`, `WriterIdentityId`, `ControlTarget`, `ArchiveTarget`, `ArchiveAuthority`; `ReaderIdentityId` when enabled. Targets contain exactly `account`, `container`, `coordination_container`, `prefix`, `auth=managed_identity`, `client_id`. |
| Key material | Positive `SecretGeneration`, lowercase `ActiveKid` (1..64 ASCII letters/digits/underscore/hyphen), exact `WriterAudience`; `ReaderAudience` when enabled. First initialization needs private offline `gateway-keygen` files via `SigningKeySourceFile`, `PublicKeyBundleSourceFile`. No implicit key generation. |
| Scaling | Required `GatewayMinReplicas` >=2, mandatory `GatewayMaxReplicas` >=min and <=1000, positive `GatewayHttpConcurrency`. Gateway config `max_replicas` must match scale max. Writer is fixed min=max=1 with no scale rules. |
| Resources | Required `GatewayCpu`, `GatewayMemory`, `WriterCpu`, `WriterMemory`; `ReaderCpu`, `ReaderMemory` when enabled. CPU 0.25..2 in 0.25 increments; explicit RAM is twice CPU in `Gi`. This validates supported pairs, not measured headroom. |
| Reader | When enabled: `ReaderMinReplicas` >=1, mandatory `ReaderMaxReplicas` >=min and <=1000, positive `ReaderHttpConcurrency`, `ReaderCapacityBytes` <=1073741824 (1 GiB), `ReaderStalenessBoundMs` <=3600000, `ReaderPollIntervalMs`. Reader poll must be below both `SCtlMs` and staleness bound. Disabled by default; enabling does not qualify reader routing. |
| Control/envelopes | Required positive `SCtlMs`, `PollIntervalMs`, `EnvelopeLifetimeMs`, `MaxLifetimeMs`, `UpstreamTimeoutMs`; explicit nonnegative `SkewMs`, `ReadinessPropagationMs`. Runtime timing bounds <=3,600,000 ms; poll < S_ctl; envelope lifetime <= backend max lifetime. Upstream timeout is per phase, not a total stream deadline. |
| Drain/startup | Required positive `DrainTimeoutMs`, explicit nonnegative `SafetyMarginMs`; required per-enabled-role `Gateway/Writer/ReaderTerminationGracePeriodSeconds` (1..3600) and `Gateway/Writer/ReaderStartupBudgetSeconds` (10..100, multiples of 10). Required `WriterStopBudgetMs`, plus `ReaderStopBudgetMs` if enabled (1..3,600,000). Every grace_ms must be strictly greater than readiness propagation + drain + margin; backend grace must also exceed readiness propagation + measured stop budget + margin. |
| Limits/wait | Required `MaxRequestBytes` 1..8,388,608; `MaxInFlight` 1..65,536; `MaxBuckets` 1..1,000,000; positive `TimeoutSeconds` for rollout waits. |
| Storage/maintenance | Optional legacy `WriterStorageType`: `AzureFile` (default, SMB) or `NfsAzureFile`. The offline maintenance Job (`New-VLiteHaMaintenanceJobTemplate`, driven by `maintenance-driver.ps1`, never applied by `deploy.ps1`) requires `NfsAzureFile`, `MaintenanceJobName`, `MaintenanceCpu`, `MaintenanceMemory`; optional `MaintenanceReplicaTimeoutSeconds` (default 3600) and `MaintenanceWindow` (`HH:MM-HH:MM` UTC); `MaintenanceSchedule` (five-field UTC cron, with `MaintenanceWindow`) enables the driver's `schedule`/`unschedule` steps for a `Schedule`-triggered Job named `<MaintenanceJobName>-sched` (so `MaintenanceJobName` is at most 26 characters), separate from the manual Job; the read-only `observe` step records writer (and enabled reader) replica restart/readiness and both Jobs' latest executions as JSON acceptance evidence. Optional `WriterEncrypted` (`[bool]`, default plaintext): `run`/`abort`/`schedule` copy the writer's `VLITE_ENCRYPTION_KEY_HEX` or `VLITE_ENCRYPTION_KEY` secretRef value into Job secret `encryption-key-g<SecretGeneration>`, projected as the same variable (never argv); other steps get no key. See [HA-ACA.md](../../../docs/HA-ACA.md) "Offline compaction with an authority handoff". TEST only, unqualified on ACA. |
| Initialization only | With `InitializeTenant`, explicit `Dimensions` 1..65,536 and `CreateFormat` 4 or 5 (writer authority needs a format-4+ lineage). Omit both otherwise. Initialization requires brand-new apps, empty-scope/create-only authority proof and no previous initialization attempt. It is never a missing-database recovery strategy. |

`ReaderCapacityBytes` and the managed reader profile's `CapacityBytes` cap
**one** database file. Neither input reserves disk or memory. Before enabling
readers, budget each replica for both slots, staging, the recovery bundle,
the 64 MiB free-space margin and other ephemeral files. A 0.5-vCPU replica's
2 GiB total cannot cover even the initial space check for a full 1 GiB
baseline. Rollover also keeps the old serving copy. See
[reader sizing](../../../docs/HA-ACA.md#add-or-replace-a-reader) for the checks at each step.

`-Config` is a hashtable of these inputs. The pure template API additionally uses
fixed runtime paths: `ControlTargetFile=/run/vlite/control-target.json`,
`ControlObject=control.json`, `SigningKeyFile=/run/vlite/signing-key`,
`PublicKeyBundleFile=/run/vlite/public-keys.json`,
`ReaderTargetFile=/run/vlite/archive-target.json`, `FollowerDir=/data`.
Deployment sets these internally; they are not local key-source paths or
named script parameters. Trust builders receive role-specific `Audience`.
The optional Config-only `ReadRouting` must be `writer_only`;
`ReaderSharedKeyFile` is refused. No authority/epoch/lineage or capability
attestation parameter is invented where an operational protocol is missing.

`ArchiveAuthority` is a hashtable containing `ServerPath`, `TargetFile`,
`Object`, `AdminDir`, and optionally `SharedKeyFile`. It locates the existing
`vlite-server` control-store read; do not add `OperationId`, `TenantId`, or
`DeploymentId`. The deployment resolves its own ID through the create-time
store link and requires `ArchiveTarget` and the writer identity to match that
record before rollout checks. Every archive-target secret (`archive-target-gN`,
`writer-archive-target-gN`, `reader-archive-target-gN`) is rendered from that
store binding, not from `ArchiveTarget`. The reader copy must name exactly the
bound location under the reader identity, never a writer identity. This lookup
does not bypass the qualification gate or apply a secret-materialization plan.
With `EnableReaders`, the reader control target (`reader-control-target-gN`)
is rendered from that same record's `control_projection` under the reader
identity, not from `ControlTarget`. The projection must be bound
(`secret_materialization_archive_projection_unbound`), in `StorageAccount`,
and share no container with `ControlTarget`
(`secret_materialization_archive_projection_mismatch`). A malformed one is
`secret_materialization_archive_unverified`, and a moved one is restart drift.
Its containers must already exist. Deployment grants no role on them and does
not publish or check the reader control object (`ControlObject`) in them.
Writers and the gateway keep `ControlTarget`, and a writer-only deployment
does not require a projection. State recorded before the store reported a
projection is refused as drift.

The private deployment record also pins the store locator and, for deployments
with readers, the client ID returned by the reader identity lookup. Both
backend materialization plans require `ArchiveAuthority`; a gateway plan
rejects it. Before writing an intent, resolving it, building an application
body or collecting a projection report, the backend re-reads the original
store and checks its record against private deployment state. A reader must
match **both** the archive and the control projection under the pinned reader
identity. A changed locator or older state missing the binding is refused;
do not reconstruct it from generation secrets. This check grants no access.

`IsolatedReaderPins` is an optional Boolean in `-Config` or an explicit
`-IsolatedReaderPins` switch. It requires `EnableReaders` and adds
`isolated_pins: true` to the immutable reader config secret. Omission preserves
legacy pin behavior. It does not grant Blob permissions, qualify reader pin
isolation, bypass the deployment refusal, or enable reader routing.

Startup/readiness probes use `/ready`, liveness `/health`, port 8080.
Probe periods are fixed at 10/5/30 seconds, timeouts at 3 seconds, success
thresholds at 1; readiness/liveness failure thresholds are 3. Startup failure
threshold is the explicit startup budget divided by 10. A measured budget
outside the supported range blocks rather than silently extending it.

## Private material and intended reconciliation

Native ACA app secrets have immutable generation-suffixed names (for example
`gw-seed-g7`, `verify-g7`, `gateway-config-g7`, `backend-trust-g7`).
Explicit `storageType: Secret` `secretRef`/`path` entries project only the
role's files under `/run/vlite`; never mount all secrets. Gateway receives seed,
public bundle, gateway config and control target only, **never an admin token**.
Backends receive trust/control/public bundle; reader additionally receives
archive target and reader config. Each backend, writer and reader, also
receives its inert startup token, `backend-token-gN`: 32 random bytes as 64
lowercase hexadecimal characters, drawn once per generation and kept in
`generation-gN.json` beside the seed. A second Secret volume, `vlite-token`,
projects it alone as `/run/vlite-token/backend.token`, outside `/run/vlite`
(whose `/ready` witness refuses unplanned files), and the backend reads it with
`--token-file`. The server starts only with exactly one admin token source,
and `--gateway-trust-file` refuses `--insecure-local`. The token satisfies only
that argument check: a gateway-trusted backend still makes one confirmed
control-state read before it opens its database. Under gateway trust only
the gateway's envelope authenticates a request, so this token grants nothing.
It is never an environment variable and never reaches the gateway. A rerun
reuses it byte for byte, and refuses generation material that lacks it or
holds a malformed one. Writer additionally receives
`archive-target-gN` and `archive-policy-gN`, mounted as
`/run/vlite/archive-target.json` and `/run/vlite/archive-policy.json`.
Its arguments include `--authority-target-file` and `--archive-policy-file`;
both projections use the writer identity's `client_id`. The private generation
material names are `writer-archive-target-gN` and `writer-archive-policy-gN`;
the flagless replacement writer inherits the same secrets. There is no admin
directory or REST configuration step for this writer. Initialize authority
first with a chosen 16-character lowercase hexadecimal installation id and
the database lineage, as described in `docs/HA-ACA.md`; startup seeds that id
into `/data/vectors.vlite.cloud-backup/` and attempts the initial backup.
The live qualification check still always refuses rollout.

Optional policy config keys and defaults are `WriterBackupIntervalSecs=3600`
(300..604800), `WriterBackupKeepSets=3` (3..1000),
`WriterBackupKeepDays=30` (30..3650), `WriterBackupOrphanGraceHours=24`
(1..720), `WriterBackupDrillEvery=24` (0..100), and
`WriterArchiveIntervalSecs=300` (60..86400).
`WriterBackupRetentionEnabled` defaults to false; backup and archive are
always enabled in the projected policy. Reader `/data` is private
`EmptyDir`, never the writer share; gateway has no database volume.

After qualification, state would live privately under
`$HOME\.vlite\azure-ha\<subscription>\<resource-group>\<deployment>`.
`deployment.json` pins bindings/initialization and `generation-gN.json` pins
original material and exact configuration. Back up these files securely.
Missing originals on rerun cause hard refusal, not regeneration or rotation.
Changing generation/configuration under immutable names is refused.
Manifests are CreateNew private temporary JSON files serialized at depth 30
and removed in `finally`, including failed CLI requests and writer-stop errors.
Only their paths reach `containerapp create|update --yaml`; secrets are never
argv, tags or normal output. Disable transcripts, debug/verbose native tracing
and payload capture. Verify secret projection UID 10001 readability/permissions
on the actual platform; do not assume hot-reload behavior or unknown ACA limits.
Config/public-bundle UTF-8 limits (64 KiB) and seed limit (1 KiB) are runtime
bounds, not proof of ACA secret-count/size or overlapping-generation capacity.

Intended order is **writer -> enabled readers -> gateway last**, with exact
revision/container readiness and isolation checks between each stage. Existing
owned apps use update; new apps use create, internally from their first manifest.
Writer update enumerates/deactivates **all active revisions**, checks every
revision (including inactive ones) has zero replicas, and re-enumerates for
drift before the separate authority handoff gate and update. Timeout or failed
handoff leaves old revisions stopped: no update, automatic rollback or old
revision reactivation. Single mode and replicas=1 are not fencing.

`Wait-VLiteHaReady` lists replicas only after both `latestRevisionName` and
`latestReadyRevisionName` match the requested revision. `WriterName` requires
**exactly one** replica. The first list showing multiple writer replicas fails
immediately, even if some are not ready. Readers and gateway need at least
their configured minimum. Every listed replica must have exactly one `vlite`
container with JSON booleans `ready` and `started` both true.

The check polls until `TimeoutSeconds` for missing, null or older revision
names, too few replicas, missing or null replica `properties` or `containers`,
empty container arrays, or missing, null or false `vlite` readiness flags.
Malformed evidence fails immediately: the app, its `properties`, each replica
and each container must be JSON objects. Non-null replica `properties` must
be an object and `containers` an array. A nonempty array with no `vlite` or
multiple `vlite` containers fails. All container names must be strings and
all non-null flags must be booleans, including on sidecars. Revision names
must be strings when present and non-null. Names compare ordinally.

The check is read-only. Failure **does not undo** an earlier deployment or
the maintenance driver's `start-writer` activation. Do not assume the writer
is stopped. A replica list cannot rule out owners outside that revision or
later restarts; it is not fencing.

With `InitializeTenant`, the first writer revision carries `--create-if-missing`
and `--create-format`; if it restarted against an empty or unmounted share it
would silently create an empty database. The same run therefore, once that
revision is ready and before any reader or gateway stage, applies a replacement
writer revision without create flags through the same stop/handoff procedure
(deactivate all writer revisions, wait for zero replicas, gate, update, wait
ready). If that replacement fails, deployment stops with an error naming the
initialization revision; never reactivate it, and rerun without
`InitializeTenant` to replace it.

The environment HTTP-route inventory must be a complete JSON array of length
zero. Null/malformed/error/nonempty results refuse. Expected backends must be
owned in the exact environment, explicitly internal, HTTPS-only HTTP on 8080
with no extra ports; unknown tagged backends refuse. These point-in-time checks
are not a network kill switch. Restrict ingress/route-write RBAC, repeat drift
checks and serialize deployments across machines: the local lock is not a
distributed mutex. Never automatically delete someone else's routes.

## Manual staged overlap rotation (not automated)

`-Rotate` refuses, and changing `SecretGeneration` on a rerun is not a rotation
implementation. The following is the required reviewed operational sequence,
**not an executable workaround for the qualification gates**. A future approved
runbook must preserve all original generations and exact ready revision IDs.

1. Generate new material privately with the real `gateway-keygen`, validate
   bundle/key IDs and peak overlap secret byte/count capacity. Use fresh,
   immutable app-secret names; retain old pinned material. Never blindly PUT
   the combined `authority.json`/head object.
2. Roll backends with public bundles accepting old+new verification keys.
   Complete writer quiesce/recovery/expected-epoch CAS and reader qualification
   separately; verify exact ready revisions and replicas before proceeding.
3. Roll gateway to the new active signing key and corresponding bundle/config.
   Explicitly verify readiness; changing an app-scoped secret alone is not a
   rollout. Bundles are read at process start.
4. Confirm **all old signing replicas are stopped**, then wait for the maximum
   old envelope lifetime + skew + applicable in-flight/drain allowance. Only
   then roll verification-only bundles dropping the old key.
5. Deactivate every revision referencing retired material and verify no
   references/replicas remain before deleting obsolete app secrets. Retain
   private audit/recovery material under the approved retention policy.

A failed stage stops later stages; never remove old verification keys midway.
Emergency compromise revocation can deliberately interrupt requests.
Audience/lineage/binding changes require coordinated control-directory CAS.

## Availability boundary and offline checks

Keep control-directory routing **writer-only** until replication qualification.
One warm reader still has an outage window on zone loss, reseed or staleness;
writer fallback/manual recovery must preserve readiness, authority and auth.
Writer replacement deliberately sacrifices write availability. There is no
zero-downtime claim, automatic geo-failover or production durability guarantee.

These commands use synthetic fixtures and replace `Invoke-VLiteAz` with a
recording mock that rejects unexpected calls; they do not access subscriptions:

```powershell
pwsh -NoProfile -File deploy/azure-container-apps/ha/test.ps1
pwsh -NoProfile -File deploy/azure-container-apps/test.ps1
```

HA orchestration tests bypass the blocked verifier only inside the test process
to exercise ordering/cleanup. They do not qualify an image, Azure storage,
effective grants, platform manifests or live routing. On Linux/macOS with
PowerShell older than 7.3, the HA test verifies the private-state refusal and
then fails explicitly because its recording-mock deployment cases need private state.

## Managed tenant provisioning (offline contract only)

The managed tenant-provisioning code (`src/server/tenant_provisioning/aca.rs`)
does not use or replace this scaffold. A production ARM adapter is wired, but
the worker constructs it only after its fail-closed proof and preflight gates;
missing qualification, profile, quota, budget, freshness, credential, pin-scope
or actuator-fence evidence still prevents real execution. Its fixtures describe
the intended contract:

- **Verified prerequisites** (for example the managed environment) are only
  read. A missing one, one with another configuration or one owned by another
  tenant is refused.
- **Provisioned resources** carry the owner tag `vlite-tenant:{tenant}`. A
  resource that exists before the first dispatch is refused, even with that
  tag. There is no singleton adoption.
- Cancellation deletes only the apps the operation created. Retirement removes
  the route and stops the apps, keeping databases, archives and storage.
- Both refusals here are unchanged pending protocol acceptance: the blocked HA
  verifier, and the managed paths (`profile_unsupported`,
  `projection_freshness_unproven`, `credential_view_unpublished`).
- The `vlite-server tenant-deployment` CLI and the opt-in
  `--tenant-deployments-file` routes only record intents. `create` reserves an
  unrouted tenant. Reader changes and retirement are recorded without a
  reservation. A `migrate` request is recorded as an unreserved intent that
  nothing runs; migration is not implemented, and `rollback` and `release`
  answer `transition_unavailable`. Nothing here calls Azure. See the
  [operator runbook](../../../docs/HA-ACA.md#managed-tenant-deployments-local-intent-only-not-aca-qualified).

Local checks for this contract (no Azure access; fake ARM and test-only
proofs):

```powershell
cargo test --features server --lib tenant_provisioning
cargo test --features server --test server_cli tenant_deployment
python tests/openapi_contract.py
python tests/admin_route_coverage.py
```

They exercise the contract against fakes, including the refusals of every
unproven step. They do not prove real ARM/ACA
behavior, effective RBAC, mount isolation (OD-006), replica clocks (OD-005),
stop proofs (OD-002), reader routing (ITEM-021), MEAS-005/006 or GATE-005,
and they are not qualification evidence.
