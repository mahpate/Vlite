# VLite 0.7.15 upgrade and rollback

VLite 0.7.15 reduces repeated reads and temporary copies during recovery,
replication, writes and record browsing. It also fixes how followers report
progress after a rejected segment. **Upgrading from 0.7.14 requires no
database conversion.** Existing durability settings and file formats stay
in effect.

## Recovery and replication

- The writer validates a selected unencrypted restore as it opens it,
  instead of replaying the whole file twice. An invalid selection, including
  a broken `next-startup` link, stops startup rather than silently opening
  the configured database.
- Local backup creation reuses the verified inspection for the response
  and manifest. Verification and compaction preview also avoid a separate
  inspection replay. The whole-file checksum still runs.
- Timestamp restore selects the last qualifying revision even when the
  wall clock moved backwards. The entire prefix is restored, including
  earlier revisions that may have later timestamps. Use a sequence for
  an exact cut.
- Before accepting the first webhook subscription, the server saves a
  durable starting position. If that fails, startup stops. A cursor from
  a different lineage, beyond the restored head or behind the retained
  history of a subscription blocks delivery and new registrations until
  [receivers are resynchronized](https://github.com/mahpate/Vlite/blob/v0.7.15/docs/WEBHOOKS.md#after-restoring-or-replacing-the-database).
- A caught-up webhook dispatcher skips log scans and cursor rewrites. It
  retries a failed cursor save even while idle. Shutdown interrupts retry
  waits without advancing past undelivered work. Receivers must still
  tolerate repeat deliveries.
- Rejected replication segments no longer change the reported primary
  head or lag. A new follower rejects incomplete bootstrap data. Reopening
  an existing follower can still discard an interrupted apply's partial
  tail. Retry from the follower's applied sequence.

## Storage and imports

- Change feeds and replica exports reuse verified plaintext frame bytes
  and read sequentially with at most 64 KiB of read-ahead. Compact images
  retain their prefix checks without reading ahead.
- Resumed feeds still validate earlier standalone puts and vector batch
  frames but no longer copy their vectors and payloads into discarded
  events. This optimization does not cover mutations inside graph frames.
- Record and batch writes encode directly into a pre-sized frame. The
  commit path avoids a redundant output copy, including for timestamped
  plaintext writes. Encrypted writes still seal each frame separately.
- Resumable imports compute retry identity incrementally, including skipped
  rows and the policy. Oversized chunks are refused before copying the
  accepted subset. The existing retry and conflict rules still apply.
- On Windows, closing the embedded Node.js worker no longer unloads the DLL
  while native indexing threads can still use it. Close still releases
  database locks. Stop the Node.js process before replacing the DLL.

## Record reads

- Embedded collection browsing seeks past the exclusive cursor. Both live
  and snapshot pages copy only returned records, not the next visible
  record used to decide whether to return a cursor. In the one-row
  [allocation regression test](https://github.com/mahpate/Vlite/blob/v0.7.15/src/compact/catalog/tests/peak.rs),
  a 1 MiB next record no longer requires a second 1 MiB allocation.
- REST record reads compute the same ETags incrementally and write vectors
  and base64 payloads directly into the JSON response. Metadata pages
  serialize each item once, counting escaped bytes against the existing
  response limit. Expired records no longer appear in REST metadata pages
  or cause spurious cursors. Follow `next_after` even for short pages.

## Preview compaction on a backup

In **Administration > Backup & recovery**, a super administrator can
[preview compaction](https://github.com/mahpate/Vlite/blob/v0.7.15/docs/API.md#preview-compaction-on-a-backup)
on a private copy of a verified local backup. The report includes measured
space savings and checks for key scopes and memory bindings. The preview
discards the copy and does not switch the live database or change its
history. Elapsed time is not a downtime estimate.

This requires an unencrypted standalone server with `VLITE_ADMIN_DIR` and
a supported format 5 backup of at most 1 GiB. Retained import state and
expiry deadlines are not supported. Allow temporary space as described
in the API guide. Compose uses a private, memory-backed `tmpfs` and Helm
uses a disk-backed `emptyDir`. Both keep scratch off the persistent volumes
and leave the root filesystem read-only.
Live compaction and HA remain experimental and opt-in.

## Upgrade

Verify `SHA256SUMS`. Back up the database and matching private admin
directory, keys and configuration, and retain the old image digests.
Stop the old writer before starting its replacement. Upgrade the API
and dashboard together. Check readiness, the selected database, record
counts, representative reads, and any follower and webhook cursors.
See [Docker upgrades](https://github.com/mahpate/Vlite/blob/v0.7.15/docs/DOCKER-OPERATIONS.md#upgrade).

## Rollback

Stop the new writer first. Restore the previous matching binaries or image
digests and configuration. The previous version has no backup preview.
If recovery requires a backup, restore a consistent database and admin
state to a separate path; later writes are not merged. Before downgrading
further, review the [0.7.14 rollback limits](https://github.com/mahpate/Vlite/blob/v0.7.14/docs/RELEASE-0.7.14.md#rollback).
