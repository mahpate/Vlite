# VLite 0.7.14 upgrade and rollback

VLite 0.7.14 adds dedicated tenant requests to the Tenants dashboard,
encrypted archive and recovery support, and an offline compaction option
that preserves database identity. Native REST TLS now supports HTTP/2
without the gRPC feature. Read-only token revocations survive restart
when the server retains its admin directory. Without an admin directory,
revocation lasts only for the running process.

**HA remains opt-in and experimental.** An administrator can request an
encrypted writer and a reader together, but an approved reader plan is
not a running reader. This release does not enable production HA, route
customer traffic to a new tenant, or deploy anything to Azure.

## What changed

### Dedicated tenant requests

On an explicitly configured Linux test controller, an administrator can
choose **Tenants > Create a dedicated tenant**, select a prepared profile,
and review the writer and reader app names before submitting. Shared
tenant creation remains available. See [Dedicated tenant profiles](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/HA-ACA.md#dedicated-tenant-profiles).

- The controller reserves both request IDs. Retry the original request
  with the same profile, name and quota after a lost response. Changing
  the catalog cannot replace a pair that has already been reserved.
  Keep the original profile configured through reader review.
- After separate operator approvals, the controller can start the private
  encrypted writer. If the ARM response is lost it observes the same
  deployment instead of resending the writer request.
- Signed Pending readiness allows the controller to record the first
  reader request for separate review. It does not grant a customer key,
  activate a route or authorize reader deployment. New admin actions
  include `seed-writer`, `deliver-writer-key`, `ready`, `reader-plan`
  and `approve-readers`. See the [REST API](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/API.md).

### Archive readers and permissions

At enrollment, strict readers with isolated pins check that they can
create, confirm and release a pin before replacing local files. They
retain the Blob version they acquired and use conditional deletion, so
releasing that version cannot delete a replacement. If the write response
is lost, the reader leaves the unconfirmed pin for recovery rather than
deleting a version it cannot identify. A failed follower stops confirming freshness.
Readiness fails immediately on that failure; direct reads expire at the
configured bound. On Linux, kernel-reported suspend counts toward that
bound. This is not a guarantee across host pauses or migration.

The normal reader grant still requires a data-only role. For an isolated
synthetic test when Azure's custom-role quota is exhausted,
`New-VLiteHaReaderStorageGrants -DisposableTestCoordinationScope` can
render an alternative without creating a role. **Never use it for
tenant or shared storage.** The built-in role can change or delete the
entire disposable container. See [reader setup and limits](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/HA-ACA.md#add-or-replace-a-reader).

In separate Azure trials, the dashboard started an encrypted Pending
writer and recorded the reader plan, and a private reader replayed an
unencrypted test checkpoint, refused stale reads and recovered after a
process restart. These were not an end-to-end encrypted managed pair or
a failover. Production reader permissions, fleet freshness, durable
storage and managed recovery remain unqualified.

### Storage and maintenance

- Encrypted HA archives can be restored and followed with the original
  key. The managed encrypted `disposable-v1` startup path is limited to
  the first approved Pending writer. `--archive-before-ack` is opt-in;
  do not assume ordinary asynchronous archiving protects every
  acknowledged write. See [HA operations](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/HA-ACA.md).
- `vlite-maintain compact-identity-preserving` creates a separate,
  verified candidate from a frozen format 5 file. It requires explicit
  acknowledgement of history truncation. Preserve the original and
  restart graph feed consumers from a fresh read. The Rust maintenance
  API also adds `compact_identity_preserving_with_key`,
  `inspect_detail_with_key` and `drill_with_key`. See
  [Storage features](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/STORAGE-FEATURES.md).
- `vlite-server maintenance` coordinates an offline writer handoff.
  The manual and scheduled ACA procedures are for isolated tests only.
  Online managed compaction of an encrypted database remains disabled.

## Upgrade

Verify `SHA256SUMS` and back up the database, admin directory, bindings,
keys and configuration before replacing any component. Retain the old
image digests. Stop the previous writer and confirm it has no replicas
before starting its replacement. Keep the API and dashboard at the same
version. Check authenticated readiness, record counts, reads and searches.
For containers see [Docker operations](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/DOCKER-OPERATIONS.md#upgrade).

Upgrade all readers and maintenance tools before creating a compacted
graph image that preserves earlier record revisions. Older builds reject
the new format 5 flag (128) with `UnsupportedFeature`. Upgrade every
writer and cleanup process on an archive before enabling isolated pins.
Keep the private `read-only-token-revocations.json` with the admin state.

## Rollback

Stop the new writer first. Do not downgrade during a maintenance handoff
or while tenant operations are outstanding. Older versions may reject
new HA records and graph images, ignore isolated pins, or accept a
previously revoked read-only token. Remove revoked credentials from the
old configuration before any restart. Never strip fields or edit
authority, pins or receipts to force a downgrade.

Where the older binary cannot use the new state, keep the newer binary
or restore a consistent pre-upgrade backup to a new path with the
matching keys and private configuration. Restoring a backup does not
merge later writes. Review the [previous release's rollback limits](https://github.com/mahpate/Vlite/blob/v0.7.13/docs/RELEASE-0.7.13.md#rollback)
before going back further.
