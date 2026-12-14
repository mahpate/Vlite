# Standalone ACA writer/reader maintenance fixture (TEST-ONLY)

Synthetic data only. This fixture runs the production templates
(`..\templates.ps1`, `..\maintenance-driver.ps1`) for one dedicated tenant
(gateway + writer + reader) and exercises a manual and a scheduled offline
maintenance cycle. It is not a production deployment path and must never name
production resources: `prepare.ps1` and `maintenance-driver.ps1` refuse
`asendme-rg`, `asendmeops96997023` and `vlite-app`.

| File | Role |
|---|---|
| `config.psd1` | Fixture config (test subscription/RG/environment, names, Blob prefixes, timings). |
| `prepare.ps1` | Offline render of every manifest plus the driver config. No Azure call. |
| `bootstrap.sh` | Bootstrap Job script (`init`, `route`); also used by the local runner. LF only. |
| `assert.ps1` | Data/credential assertions through the gateway (`seed`, `churn`, `verify`, `reader`). |
| `local-topology.py` | Complete local topology qualification (Linux + Azurite, real processes). |

Image is a parameter. Label every result with the image's source pin. For
example, `vlitehaq121346b476.azurecr.io/vlite-s8@sha256:24b8a020...e566` proves
`4809ede7` only.

## 1. Local complete-topology qualification (no Azure)

```
# WSL, as root; build the exact checkout under test
CARGO_TARGET_DIR=/root/<own-target> cargo build --features server --bin vlite-server
python3 deploy/azure-container-apps/ha/standalone-fixture/local-topology.py \
  --bin /root/<own-target>/debug/vlite-server --work /root/sa-topo \
  --result /mnt/q/Temp/<new-dir>/local-topology.json [--keep]
```

Requires docker (Azurite 3.38.0), pwsh 7.2+ and python3. Each run owns:

- one `sa-topo-azurite-<hex>` container;
- `<work>/run-<hex>`;
- the processes it spawned.

Cleanup stops and joins the writer restart loop, then removes exactly those.
`--keep` retains the run directory only. Exit code 0 and `"status": "passed"`
mean every check passed AND every cleanup flag is true (`writer_loop_stopped`,
`processes_stopped`, `azurite_removed` and, without `--keep`,
`run_dir_removed`); incomplete cleanup fails the run with exit 1. The result
JSON records:

- `bin_sha256`;
- every step and check;
- per-phase assertion summaries;
- the journals and reclaimed bytes;
- writer restarts;
- the cleanup outcome.

The runner starts `bootstrap.sh init`, then a writer under a restart loop (the
ACA restart stand-in), a reader and the gateway. All three use the production
arguments, with loopback and Azurite substitutions. It then runs:

1. `seed`, then `churn` (four overwrite passes of 300 × 256-dim vectors, then
   280 deletes), then `reader/1`.
2. **Manual cycle**:
   - `maintenance freeze` (expected epoch/revision), after which the writer
     exits;
   - `maintenance run --writer-stopped confirmed --window`, leaving the
     journal `ready`;
   - the writer restart claims the candidate (head epoch == authority epoch);
   - `maintenance finalize`.
   It then checks:
   - the journal step is `finalized`;
   - reclaimed bytes ≥ 64 KiB;
   - the epoch advanced and no handoff is left;
   - the route stays at epoch 1.
   Then `verify/1` and `reader/2` at the new epoch.
3. `churn/2`, which creates fresh dead bytes with the same final state.
4. **Scheduled cycle**: one `maintenance scheduled --window` execution must
   report `started`/`finalized`. The same journal checks apply, and an
   immediate rerun must be `skipped`/`recently_maintained`. Then `verify/2` and
   `reader/3`.
5. The reader and gateway processes were never restarted.

### Gateway continuity vs reader-backed evidence

The gateway sends reads to the reader only when the route has
`read_routing: "readers"` plus a reader URL (`bootstrap.sh route <writer>
<audience> <reader>`). Otherwise reads, and reader failures via fallback, are
served by the writer.

- **`seed`, `churn`, `verify`: gateway continuity only.** Any backend may
  answer. Because reads go to a reader that tails the archive, each read
  retries until it matches, for up to `-ConsistencySeconds` (default 60, longer
  than the reader staleness bound). The retries are recorded as
  `consistency_retries`.
- **`reader`: reader-backed evidence.** Every data read must carry the
  reader-only response headers:
  - `x-vlite-applied-sequence`;
  - `x-vlite-lineage` equal to the tenant lineage;
  - `x-vlite-epoch` ≥ the post-maintenance epoch.
  `--serve-mode reader` alone emits these, and the gateway forwards them only
  after its lineage, binding and epoch checks. The per-read evidence is saved
  in `reader-<round>.json`. The local runner also requires:
  - zero new `gateway_reader_fallback` events during the phase;
  - the same reader PID.
  No admission or freshness gate is bypassed: the route is the normal
  fixture route.

### Result recorded at integration

Local Linux run, real processes plus Azurite, at the commit that added this
file. All checks passed:

| Item | Result |
|---|---|
| seed / churn / churn-2 | 11 / 44 / 44 checks |
| reader rounds 1 / 2 / 3 | 26 / 27 / 28 reader-backed reads at epochs 1 / 2 / 3, 0 fallbacks |
| manual cycle | finalized, epoch 1→2, reclaimed 1,231,573 bytes |
| scheduled cycle | started/finalized, epoch 2→3, reclaimed 1,253,171 bytes; rerun skipped |
| verify rounds 1 / 2 | 32 / 33 checks: same token valid, revoked token still 401, admin refused, deleted ids stay 404 |
| restarts | writer restarted only by maintenance; reader and gateway never restarted |

Fixture defects found and fixed by this run, which would also have failed on
ACA:

- the issued credential lacked the `search` operation (403 `forbidden_scope`);
- the seed value `0.7` is not exact in f32;
- read-after-write continuity reads did not tolerate reader lag.

## 2. Standalone ACA run (parent session executes every Azure mutation)

Target: subscription `82506e98-9fdb-41f5-ab67-031005041a26`, RG
`vlite-ha-delivery-1212-46b476`, environment `vlite-ha-env-46b476`.

### Owned inventory (the only things cleanup may delete)

| Kind | Names (from `<OutDir>\fixture.json`) |
|---|---|
| Apps | `ha-sa-w-46b476` (writer, NFS), `ha-sa-r-46b476` (reader, EmptyDir), `ha-sa-gw-46b476` (gateway, external ingress) |
| Jobs | `ha-sa-boot-init`, `ha-sa-boot-route`, `ha-sa-maint` (manual), `ha-sa-maint-sched` (cron `*/15 * * * *`, window `00:00-23:59`) |
| Blob | account `vlitehablob121346b476`, containers `maintenance-data` + `maintenance-coordination`, only under `ha/standalone/ha-sa-46b476/tenant/` and `ha/standalone/ha-sa-46b476/control/` |
| NFS | the fixture's OWN share (`-NfsShareName`) in `vlitehanfs121246b476` and its OWN environment storage mapping (`-NfsStorageName`) |
| Local | `<OutDir>`, the key directory, `tokens.txt`, evidence dir |

Retained and never modified:

- the environment;
- UAMI `ha-maint-live-46b476`;
- the ACR and storage accounts;
- the existing `maintenance-qualification` share and `maintenance-nfs` mapping
  (`prepare.ps1` refuses both);
- the completed `ha-maint-nfs-46b476` Job;
- all production resources.

Cleanup deletes the inventoried apps, Jobs, Blob prefixes, the owned mapping
and the owned share as resources. Never clear or repurpose share-root contents
of any other share.

### Prerequisites

1. `az containerapp env show`: `properties.defaultDomain`, `location`,
   `vnetConfiguration.infrastructureSubnetId`.
2. Parent provisions a NEW NFS share in `vlitehanfs121246b476` plus a NEW
   environment storage mapping. `bootstrap.sh init` refuses unless the share
   root is an empty directory writable by the image user (uid 10001). It does
   not check UID/GID ownership itself; making the root owned by `10001:10001`
   is the usual way to meet the writable requirement.
3. Fresh Blob prefixes. A rerun needs a new `DeploymentId`, new app/Job names
   and new prefixes in `config.psd1`. A second writer against an existing
   authority is refused (`writer_authority_claimed`), by design.
4. Private keys (never commit; delete after):
   `vlite-server gateway-keygen --kid ha-sa-k1 --generation 1 --signing-key-out <keys>\sk --public-bundle-out <keys>\pk.json`
5. Render (OutDir must not exist; it holds secret values):

```
pwsh -File prepare.ps1 -Image <registry/vlite-s8@sha256:...> -Location <loc> -SubnetId <subnetId> `
  -EnvironmentDomain <defaultDomain> -SigningKeyFile <keys>\sk -PublicKeyBundleFile <keys>\pk.json `
  -NfsShareName <owned share> -NfsStorageName <owned mapping> -OutDir <new private dir> [-RepoRoot <pinned checkout>]
```

Outputs:

- `driver.psd1`;
- `writer.json`, `reader.json`, `gateway.json`;
- `boot-init.json`, `boot-route.json`;
- `fixture.json` (inventory, URLs, prefixes, revision).

Offline refusals verified:

- the existing share or mapping name;
- invalid share or mapping names;
- an existing OutDir;
- unequal audiences;
- protected production names.

### Sequence

`$rg='vlite-ha-delivery-1212-46b476'; $o=<OutDir>; $ha=<repo>\deploy\azure-container-apps\ha`

1. **Bootstrap.** `az containerapp job create -g $rg -n ha-sa-boot-init --yaml $o\boot-init.json`, then
   start it and wait for Succeeded. Save the single `VLITE_FIXTURE_TOKENS {...}`
   log line to a private `tokens.txt`.
2. **Writer.** `az containerapp create -g $rg -n ha-sa-w-46b476 --yaml $o\writer.json`.
   It is ready when `maintenance-driver.ps1 -Step status` shows head epoch 1.
3. **Route.** Create and start `ha-sa-boot-route`; expect `VLITE_FIXTURE_ROUTED`
   with the reader URL (read_routing `readers`).
4. **Reader, then gateway.** Create both from `reader.json` and `gateway.json`. The reader log must
   show `reader_apply_enrolled`, then `reader_apply_applied`.
5. **Data.** `pwsh -File assert.ps1 -GatewayUrl <gatewayUrl> -TokensFile tokens.txt -StateDir <evidence>`
   with `-Phase seed`, then `-Phase churn`, then `-Phase reader -Round 1`.
6. **Manual maintenance.** Run `pwsh -File $ha\maintenance-driver.ps1 -ConfigPath $o\driver.psd1 -Execute -Step ...`,
   using one `-OperationId <32 lowercase hex>` for the whole cycle:
   - `status` (record epoch E and revision R);
   - `freeze -ExpectedEpoch E -ExpectedRevision R`;
   - `stop-writer`;
   - `run`;
   - `start-writer`;
   - `finalize`.
   Omit `-Execute` to print each command first. The abort path is `abort`,
   which resumes the original source after an aborted stop. Save the
   `finalize` output: its journal must be `finalized` with positive
   `reclaimed_bytes`.
7. **Verify.** Run `assert.ps1 -Phase verify -Round 1`, then `-Phase reader -Round 2 -MinReaderEpoch <new epoch>`.
   Also record:
   - reader `restartCount` unchanged;
   - reader log `reader_apply_rollover` (not `..._refused`);
   - `driver -Step observe`.
8. **Scheduled maintenance.**
   1. Run `assert.ps1 -Phase churn -Round 2`.
   2. Run `driver -Step schedule -Execute`, which creates `ha-sa-maint-sched`.
   3. Wait for one execution with `{"scheduled":"started","stage":"finalized"}`
      and positive reclaimed bytes.
   4. Run `verify -Round 2`, then `reader -Round 3 -MinReaderEpoch <new epoch>`.
   5. Run `driver -Step unschedule -Execute`. It deletes the owned Job once and
      then confirms absence with a read-only job list. A failed delete, failed
      readback or a Job still listed is reported as an unknown outcome and is
      never retried; run `driver -Step observe` before rerunning unschedule.

## RBAC boundary

- **Scheduled Job (`ha-sa-maint-sched`):** makes no ARM calls. It uses the
  Blob freeze/handoff, NFS file locking (`<db>.maintenance.lock`) and ACA's
  automatic restart of the frozen writer. Its UAMI needs only:
  - AcrPull;
  - Storage Blob Data Contributor on the archive/coordination containers;
  - the NFS mount.
  Do NOT grant it Container Apps or RG roles.
- **Manual cycle:** only the operator running `maintenance-driver.ps1` needs ARM
  actions:
  - `Microsoft.App/containerApps/read` and `write` (stop/start, revision
    deactivate/activate);
  - `Microsoft.App/jobs/read`, `write`, `start/action` and
    `executions/read`;
  - `Microsoft.App/managedEnvironments/join/action`.
  All of these are scoped to the fixture RG and given to the operator
  principal, not the workload UAMI. The parent alone grants any such role.

## Deviations (do not over-claim)

- **Shared identity:** one shared UAMI serves every role (writer, reader,
  gateway, Jobs).
- **Reader control access:** the reader's control access is the operator
  control target bound to the reader client. This is NOT DD-009 reader
  permission or a store-bound projection.
- **Not freshness proof:** this run is not production serving-freshness proof,
  and does not activate DD-009 tenant readiness.
- **Audience:** `ReaderAudience` must equal `WriterAudience`.
- **Restart stand-in:** local runs replace ACA's restart with a restart loop and
  use loopback http.
- **Not proved here:** storage or host power loss, cross-host failover,
  constant gateway replica membership under ACA autoscaling, any image built
  from a later commit (including the final integrated image), and any
  production schedule (none is authorized). ACA restart semantics are proved
  only for the 7a3e78cb image below.
- **Dashboard sessions:** they do not survive a writer restart (documented, not
  asserted).

## Live ACA qualification record (7a3e78cb)

On 2026-12-14 the parent session ran this fixture once in the TEST
subscription `82506e98-9fdb-41f5-ab67-031005041a26`. The run used source
`7a3e78cbc3e0cd7a04b854c016a5b20f01da9a72` and image
`sha256:809de1f75550c959981256320b9678f7513e30a61b8e42f84c27ebcc0a02454b`
(binary SHA-256 `5f2f518e…dd34`). It is an isolated nonproduction record. It
does not qualify any later commit, the integrated image, or production.

Results:
- **Manual cycle:** epoch 1→2. The journal finalized `compacted` and
  reclaimed 1231573 bytes.
- **Scheduled cycle:** a real ACA cron execution (06:30Z, `Succeeded`) took
  epoch 2→3. It reclaimed 1253171 bytes. The writer replica was restarted by
  ACA exactly once (`restartCount` 0→1).
- **Lineage:** installation and lineage stayed unchanged across both cycles.
- **Seed and churn assertions:** they passed in every phase.
- **Reader rollover:** the reader answered every reader-phase read itself, at
  epochs 1, 2 and 3. That was 26, 27 and 28 responses, with zero gateway
  fallbacks. The reader never restarted.
- **Control state:** three Blob control-route readbacks showed it unchanged at
  generation 3.

Recorded failures, kept rather than replaced:
- **Gateway membership:** the strict post-cron check that the gateway replica
  identities were unchanged failed. ACA events show HTTP-metric scale-in 4→2
  before the cron and scale-out 2→4 after it. The accepted follow-up proves:
  - the reader and the two surviving gateway replicas did not restart;
  - the new gateway replicas had zero restarts.
  It does not prove constant gateway membership.
- **Unschedule:** the Job was deleted, but the CLI wrapper then falsely
  rejected the empty successful output. Absence was confirmed by an
  independent read. The wrapper is fixed in a later commit; that fix is
  covered by tests, not by this live run.

Cleanup passed:
- the fixture apps, Jobs, Blob prefixes, NFS share and mapping are removed;
- the private state is removed;
- the shared foundation (10 resources) is retained.

Limitations remain: a shared identity, the operator control projection for the
reader, Azure Files power-loss durability unqualified, and production
activation still `serving_freshness_unproven`.

## Local-topology record (7eec2a8d)

On 2026-12-14 the parent session built the Linux image of source
`7eec2a8d3f854d0a4d868cd9ff9884dfd1bcd49b` (binary SHA-256
`516602e41f11e002a9e90fdd976d327d96ad6467693723c698c4a189a7ed5f39`). It then
ran `local-topology.py` with the binary extracted from that image, as host
processes rather than in running containers (run `d274f503`). The run
passed 54 checks with 0 failures.

What the run showed:
- **Manual cycle:** epoch 1→2, finalized and `compacted`, reclaiming 1231573
  bytes.
- **Scheduled cycle:** epoch 2→3, finalized and `compacted`, reclaiming
  1253171 bytes.
- **Identity:** installation and lineage stayed unchanged.
- **Reader:** at epochs 1, 2 and 3 there were 26, 27 and 28 reader-backed
  reads. The reader process stayed the same and there were no gateway
  fallbacks.
- **Control route:** three live Blob readbacks showed it unchanged at
  generation 3 with `read_routing` set to `readers`.
- **Parent cleanup gates:** every cleanup flag was set. No owned processes,
  container or run directory remained.

An earlier attempt (run `422d72fb`) is preserved as `failed` with the error
`cleanup incomplete`. Every cleanup flag in that run was true. The parent's
own wrapper had dropped cleanup's boolean return; with the corrected wrapper,
a fresh retry passed.

The parent session also started the actual 7eec2a8d API container, with an
ephemeral token and no network (`--network none`). It returned HTTP 200, ran
as user 10001:10001, and the database was owned by 10001:10001. The binary
SHA-256 matched the one above, and the exact container was removed afterwards.
The evidence file is `ha-7eec2a8d-parent-container-smoke-authenticated.json`
(SHA-256 `bfd928c36077b90350e9d99354d7aaec149b1c85bf3eca935a014ee37b8f8307`).

The container's default refusal when no auth is configured is preserved as a
separate result, in `ha-7eec2a8d-parent-container-smoke.json` (SHA-256
`76fb9507de658f32d76d71c84a1d4b58e3643640a912c27e0a6cafa9a002f6a0`). It is not
reclassified as a pass.

This smoke test proves only that the container starts as non-root. It does not
qualify the HA container topology.

The parent session then ran a container-topology adapter,
`ha-container-topology.py` (SHA-256
`a113634743b03879861e56946812cf1feedecf471ee901a416fd5310d0288ad7`), with the
same 7eec2a8d image. The writer, reader, gateway, bootstrap and maintenance
steps all ran inside non-root containers. All 78 topology checks passed, and
all 7 parent gates passed.

What the run showed:
- **Manual cycle:** epoch 1→2 at sequence 18, reclaiming 1231573 bytes.
- **Scheduled cycle:** epoch 2→3 at sequence 32, reclaiming 1253171 bytes. An
  immediate retry was skipped.
- **Reader:** rounds 1, 2 and 3 produced 26, 27 and 28 reader-backed
  responses, with zero fallbacks.
- **Unchanged containers:** the actual reader and gateway container IDs,
  server PIDs and `StartedAt` times did not change.
- **Live Blob control:** generation 3, epoch 1 and the ETag were unchanged.
- **Cleanup:** all 19 API containers were removed, along with the exact
  Azurite container, the clients and the owned directory. The parent checked
  this independently.

The evidence is `ha-7eec2a8d-parent-container-topology.json` (SHA-256
`04b79e34ee06d6cc45664c60ec76f5ce4c3c81b4e42298dd004a4c2991b83d37`) and
`.parent-gates.json` (SHA-256
`668ea7715c0f098c13c38280caea2b3849b098b1b232edafe8e70a5c8b1d1261`).

This run used the host network, Azurite and a native bind directory. It does
not qualify ACA, NFS, a genuine cron trigger, the final image or production
freshness.

This is intermediate local evidence for 7eec2a8d only. It is not ACA
qualification, and it does not qualify the final image. The evidence is in
the parent session's files, as `ha-7eec2a8d-parent-retry-topology.json` and
`.parent-gates.json`.

## Container-topology record (2f1cdf61, merged image)

The parent session checked out published commit
`2f1cdf6138f43e6bf8bcc06e81283681db16fb7d` in a new, clean detached
directory and built the API image from it. That commit includes provisioning
checkpoint 6290a0c6.

Build identity:
- Image: `sha256:9ca80a3782c906cf9d9f94c44500ec85acc74f592188979a57b19044a6a4ba95`.
- OCI config, from the build output:
  `sha256:bc675992f9762ad9021ce93e52d61560652ad2c5f2a5b9ddac7b6e176add7baa`.
- Binary SHA-256:
  `0309096a30437809bc50efdb2fe9c25a90fbc48d49ec73d36ea8ec612a21cc72`.

The parent then ran the unchanged `ha-container-topology.py` adapter as run
`4caae1f4`, with every component in actual containers. All 78 checks and all
7 parent gates passed.

What the run showed:
- **Manual cycle:** epoch 1→2 at source and candidate sequence 18, reclaiming
  1231573 bytes.
- **Scheduled command:** epoch 2→3 at sequence 32, reclaiming 1253171 bytes.
  An immediate replay was skipped as `recently_maintained`.
- **Reader:** rounds 1, 2 and 3 produced 26, 27 and 28 reader-backed
  responses, with zero fallbacks.
- **Unchanged containers:** the actual reader and gateway container IDs,
  server PIDs and `StartedAt` times did not change.
- **Runtime identity:** UID 10001 and the binary were verified at every phase.
- **Live control:** generation 3, epoch 1 and the ETag were unchanged.
- **Cleanup:** all 19 API containers, Azurite, the clients and the owned
  directory were cleaned up. An independent check confirmed the API containers
  and directory were absent, and the checkout stayed clean.

Evidence files, in the parent session's files:

| File | SHA-256 |
| --- | --- |
| `ha-2f1cdf61-parent-container-topology.json` | `d914b2add7888ddb6cba3f8a794124d897de2bb303acb97f76c5dd59542436fc` |
| `.parent-gates.json` (companion) | `668ea7715c0f098c13c38280caea2b3849b098b1b232edafe8e70a5c8b1d1261` |
| `image-build.log` | `2c41f9c05ceafd3197af66f00bc4fb96cbbdd9de63991f17ca17ea3987e570f8` |

A run log (`.log`) is also kept.

This validates the merged image locally only. It does not cover pending
provisioning automation, the final image, ACA or NFS, a real cron trigger, or
production freshness. Existing production refusals remain in place.

## Integration record: provisioning checkpoint 6ff41680

This branch merges provisioning checkpoint
`6ff41680c9b356acaa0d309619dc2b4ff7eb9ec8` without conflicts. After the merge,
`src`, `tests`, `site` and the Cargo files are byte-identical to that
checkpoint.

What the checkpoint changes:
- **Encrypted creates:** `ready` now refuses an encrypted create unless both
  of these hold:
  - writer-key delivery provenance is bound to that operation's own verified
    published seed;
  - a launch of the writer that carries that provenance is observed.
- **Unencrypted creates:** they must carry no provenance.

What it does not prove: seed installation in the writer, runtime receipt of
the key, or production freshness.

The parent session independently ran Linux tests on a clean checkout of
`6ff41680`:

| Test selectors | Passed / failed / ignored | Log | Log SHA-256 |
| --- | --- | --- | --- |
| custody and ready | 23 / 0 / 0 | `ha-6ff41680-parent-custody-ready-linux.log` | `ebf2e533ec3bd815cfb2579caca77377f751b286971ee3fbbe7e48766aec6f14` |
| ready composition, activation, runtime lock and REST ready | 13 / 0 / 0 | `ha-6ff41680-parent-ready-composition-linux.log` | `93b7b51047d73d1d72a96eb83d27a7897bc92a82df5b0b8416c6a98ab610f6f0` |

These are intermediate results. No new image or ACA qualification was run.

These checks ran on the merged tree `4ac5ccc4`, which is published as
`8ded994e` with these docs added. All of them passed:

| Check | Result |
| --- | --- |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::gateway server::credentials` | 1469 passed, 0 failed, 4 ignored |
| `cargo test --locked --features server,mcp --test graph_surface_parity` | 7 passed, 0 failed |
| `cargo clippy --locked --features server --all-targets -- -D warnings` | clean |
| `maintenance-driver.test.ps1` | passed |
| `test.ps1` | passed |
| `disposable-writer-template.test.ps1` | 196 refusals |
| `s8-ordinal.test.ps1` | 232 checks |
| `qualify-disposable-writer.test.ps1` | 5976 checks |
| `build_site_docs.py` | 44 docs rendered |
| `tests/api_reference.py` | 954 items |

Limitations:
- **Evidence form:** the results are filtered console output, not retained
  full logs. The parent session recovered the commands and results into
  `ha-8ded994e-integration-execution.json` (SHA-256
  `424a185ff70dc3d7d89196c96d6d9b9d92c4a58c25faf3d73593b3d56d4f2ec3`). That
  file is not an independent rerun.
- **Not run:**
  - the full Linux lib suite and Windows cargo tests
  - the Azurite tests
  - the dashboard, site-link and diagram checks; those files are unchanged
    from `6ff41680`
  - any image build or container, topology or ACA run

## Control/seed baseline record (2f1cdf61 image, fixture 9a2132cd)

The parent session ran an actual-container control and Azurite fixture
(run `9a2132cd`) on the accepted `2f1cdf61` image
`sha256:9ca80a3782c906cf9d9f94c44500ec85acc74f592188979a57b19044a6a4ba95`.
All 26 checks passed.

What it showed:
- **Control container:**
  - It served with native, verified TLS and ran as UID 10001.
  - A REST create and its replay, authenticated with `admin_token`, succeeded
    and were audited.
  - The private original state stayed unchanged.
- **Seed CLI while control runs:** a separate seed CLI run was refused with
  `admin_dir_busy`. The control container ID, server PID and start time
  stayed unchanged.
- **Seed CLI after control is explicitly stopped:**
  - Seed publication and its replay succeeded identically.
  - The CLI audit actor was `cli:tenant-deployment`.
  - The OD-002 and activation refusals were retained.
  - No checked response or audit entry contained the original key or token.

This demonstrates the restart-free gap at baseline: seeding currently requires
control to be stopped. It does **not** close that gap.

The run's first attempt failed an unauthenticated OpenAPI assertion because of
fixture setup. That evidence is preserved as baseline-a, and the corrected
authenticated read passed.

All 7 containers and the owned work directory were removed, and the parent
independently verified their absence. There was no Azure work and no new image.

The parent session's files are in
`C:\Users\mahpate\.copilot\session-state\46b47623-8544-48a4-a35e-453a8af167f1\files`:

| File | SHA-256 |
| --- | --- |
| `ha-2f1-control-seed-baseline-c.json` | `cf618ae877a733c6d1a649dc51b5d29b707123a6be03837fa568547eae1c5929` |
| matching `.log` | `a97c3d62035d89e756253ed4ec4d3f326a73dcd6f7b047760ddaff083ff545e6` |
| `ha-control-seed-baseline-c-2f1.py` (the preserved script for this run; the working runtime script has since changed) | `3d227214fd35f8b563a8e4355907ef63d00ef39e18e4318b8efd89b4c2a495b5` |

## Integration record: provisioning checkpoint 257fa324 (in-process seed/key routes)

This branch merges provisioning checkpoint
`257fa324dd5112b827081d510625b3c4da6ed249` as merge commit `c83fc95e`, with
no conflicts. After the merge, `src`, `tests`, `site`, `docs/API.md` and the
Cargo files are byte-identical to that checkpoint.

The checkpoint adds two admin routes:

- `POST /v1/admin/tenant-deployment-operations/{operation}/seed-writer`
- `POST /v1/admin/tenant-deployment-operations/{operation}/deliver-writer-key`

They do the same work as the CLI verbs, in the serving process and under the
admin directory that process already holds locked:

- **No restart:** a second process is not needed, so control does not stop.
- **Request binding:** the body is `{"deployment_id"}` only. A deployment
  that does not link the create named in the path gets 409
  `deployment_operation_mismatch` before anything changes.
- **Audit:** the audited actor is the authenticated administrator.
- **Key delivery:** it authenticates as the server's control target
  identity. It is still refused (`create_primitive_unproven`) unless there is
  a qualified isolation boundary.
- **Refusals kept:** `install` (OD-002) and `activation` are always refused.

The checkpoint also adds a positive encrypted `ready_create` composition
case, on the delivered, operation-bound writer. The parent session ran it as
part of its acceptance; see the record below.

The CLI verbs are still refused `admin_dir_busy` while a server holds the
admin directory.

This closes the restart-free seeding gap from the 9a2132cd baseline **in
source only**. The parent's runtime gate for it is recorded separately, in
"Parent acceptance record: restart-free seed publication" below.

My checks ran on `c83fc95e`. Each command wrote a full log to my session files
`ha-c83fc95e-checks/`, and its exit status was printed separately. The
wrappers were **not** fail-fast:

- The bash wrapper used `set -o pipefail` but not `set -e`, and chained the
  checks with `;`.
- The PowerShell loop printed `$LASTEXITCODE` without throwing or exiting.

Every printed status was 0:

| Check | Result | Log SHA-256 |
| --- | --- | --- |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::gateway server::credentials` (`pipefail`) | 1471 passed, 0 failed, 4 ignored; exit 0 | `2fefe9ca6f99212cec086e517e8e7a882a4b71840596293cf8f21bdcc8bbbcaf` |
| `cargo test --locked --features server,mcp --test graph_surface_parity` | 7 passed, 0 failed; exit 0 | `db5ef930cea02ee7a1df43fdadd766e2e3f1aed330f9fa11443ea3456026300b` |
| `cargo clippy --locked --features server --all-targets -- -D warnings` | exit 0 | `3b8f44e3cd8b5a9c7895ca4ec121d866c5d688f09c3aeeef804c82158014e76d` |
| `cargo fmt --check` | exit 0 (empty log) | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `tests/openapi_contract.py` | OK; exit 0 | `c3fec1f077fd8e740901ee0135f259cea1b28e3bfced9e79ed94d571d7d88dc7` |
| `tests/admin_route_coverage.py` | 72 method/actions across 61 paths; exit 0 | `2995c539b316ddbbb0b407ba5232270a93e7618d27f367bf28b8cc80ea7c00de` |
| `tests/api_reference.py` | 956 items (REST 192); exit 0 | `d5ac807c20e5d01177fd2948c25f24abd5bbc41abd8383fc3394ea6c733fd0ed` |
| `build_site_docs.py` | 44 docs rendered; exit 0 | `8199321dd55f4aaaea90ac5a337bd066a6ba48e3b9d9470be2ba1d4640f14d18` |
| `maintenance-driver.test.ps1` | passed; exit 0 | `04fa238d43ab394fe64ac935fc17f73d52ff70a86e1120600ae766dab920da2c` |
| `test.ps1` | passed; exit 0 | `92e10473a658d3f913853072d81010c523cde15e921a3ac5407c33713c56431e` |

The provisioning owner reported these results for `257fa324`. They are the
owner's evidence, and I did not rerun them:

- QDW: 5976 checks passed, exit 0
- Windows: 1442 passed, 0 failed, 4 ignored
- WSL: 1466 passed, 0 failed, 4 ignored
- parity: 7 passed
- clippy and fmt: clean
- four Python checks
- 956 API items

Not run on the merge:

- QDW (the source is identical to `257fa324`)
- the full Linux lib suite and Windows cargo tests
- the Azurite tests
- the dashboard, site-link and diagram checks
- any image build or container, topology or ACA run

Still unproven or refused: seed installation (OD-002), runtime receipt of the
key, reader secret delivery, and production activation and freshness
(`serving_freshness_unproven`).

## Parent acceptance record: restart-free seed publication (257fa324, run b73cd8c9)

The parent session qualified checkpoint
`257fa324dd5112b827081d510625b3c4da6ed249` on its own. This record is copied
from the parent handover section "December 14: restart-free seed publication
independently qualified". I did not rerun any of it, and the files listed are
in the parent session's files.

**Source tests.** These ran on a clean detached Q: checkout of exactly
257fa324:

- 39 focused Linux tests passed, 0 failed, 0 ignored.
- They cover custody, both new Linux tests, readiness and activation
  composition, and runtime lock and authentication.
- Full output: `ha-257fa324-parent-runtime-readiness-linux.log`, SHA-256
  `ff5402160f63137dcd4e27aca4464a44eb85244dd6af57935bc884ceecc482ac`.

The owner's report, including QDW 5976 with exit 0, is kept separately in
`ha-257fa324-owner-report.json`, SHA-256
`a1206f6be1269e04400a179a98b0e34db73379af39f3bb210de01eb15be421c9`. That
report is not an independent rerun, and it is not full logs.

**Image.** The repository Dockerfile built target `api` with these settings:

- `VLITE_IMAGE_TESTS=0`
- `VLITE_IMAGE_BINS=shipped`
- the full source revision label

These settings mean the image-build test suite did not run. Pins:

- Image/index: `sha256:908970f51f7e9d3f86692f2a8d1ef4328954919c872e731fd815de1c07c9bcdf`
- Runtime manifest: `sha256:d7a784c86ed7b77dcd3a6aaebb2ae647e958a5637672fea66b1bde4a4166d9c2`
- OCI config: `sha256:69eee016bbb567c3baf647cf58caaa84e1ca43df468a1900baf8cd2d5e8c2699`
- Server binary: `f990eb01df7338e4bb5092dc171cc2e1dbdd0bd29f2741234bfd60de691bea15`
- Build artifacts: `ha-257fa324-parent-image-build.log` (SHA-256
  `3db1d3473e3dd8be5a46b20a0a857a61c3b3caf7a86530a1f01565a4891eae02`),
  `ha-257fa324-parent-image-inspect.json`, `ha-257fa324-parent-image.id` and
  `ha-257fa324-parent-binary.sha256`.

**Runtime run.** The unchanged isolated runtime fixture passed 47 of 47
checks in run `b73cd8c9`. It is not a weakened harness: the fixture hash
(`66e05a79...`) and the imported plumbing hash
(`eef5a9b874feb858705d882a9f8807671b0e334cd198273622625813d02f7103`) are the
same as in the 2f1 runtime run that failed first.

What the run showed:

- **Seed publication:** the real authenticated `seed-writer` POST succeeded,
  and a replay gave the same result.
- **No restart:** the control container's ID, PID and start time stayed the
  same at four points: before create, after a refused CLI call, after REST
  publication, and after the replay.
- **Request refusals:** both stage routes refused unauthenticated, read-only,
  unknown-field and operation-mismatch requests.
- **Key delivery:** without a qualified isolation boundary, it stays refused
  `create_primitive_unproven`.
- **CLI:** both standalone CLI verbs still return `admin_dir_busy`.
- **Secrets:** the original key is retained, and the audit records the
  authenticated actor. Captured responses, CLI output and the audit contain no
  key material or bearer tokens.

Evidence:

- `ha-257fa324-control-isolated-runtime.json`: SHA-256
  `eeeb2a7dccb28b05ac17df9af0704328da4da0f35911f19d077a33e98163ded5`
- the matching `.log`: SHA-256
  `85f4f4b4f086d0b769ced39c6a6ca2c8f45299577367b481a008788c4c08e17f`

Cleanup succeeded. The parent checked separately that all session-labelled
containers and networks, and `/tmp/ha-control-runtime-257fa324-46b476`, are
gone. No Azure operations were done.

**Scope.** This closes, locally, the restart-free seeding gap shown by the
9a2132cd baseline. It qualifies only local restart-free seed publication and
the refusal behavior.

It does not qualify:

- live ARM key delivery
- validator trust bootstrap
- reader lifecycle or reader secret delivery
- writer-mount installation
- ACA operation
- the final integrated image

OD-002 and `serving_freshness_unproven` are still enforced.