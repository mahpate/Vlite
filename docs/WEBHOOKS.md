# Change-feed webhooks

Webhooks are configured by bootstrap admin credentials and require a private
`VLITE_ADMIN_DIR` and format v4 or newer. `POST /v1/admin/webhooks` accepts:

```json
{
  "url": "https://consumer.example/hooks/vlite",
  "collections": ["documents"],
  "events": ["put", "delete", "metadata_update"],
  "secret": "use-a-random-secret-with-at-least-16-bytes"
}
```

`collections` and `events` are optional: omitted `collections` means every
collection and omitted `events` means every event type. Event names are
`put`, `delete`, `metadata_update`, `collection_created`, `collection_dropped`,
`settings_updated`, `vectors_updated` and the graph events `graph_created`,
`graph_dropped` and `graph_batch`. The optional `graphs` list (up to 64 names)
limits graph events to named graphs; `collections` filters only vector events.
Graph event shapes are in
[Change feed and webhooks](GRAPH.md#change-feed-and-webhooks). URLs must be
absolute HTTP(S) URLs without embedded credentials or fragments. Redirects are disabled so a
signature secret is not forwarded to a redirect target. Subscription secrets
are persisted in the private admin directory and are never returned by list,
status, or create responses. Restrict directory permissions and backup access.

The background dispatcher polls the durable log change feed on a separate
thread, so a slow or unavailable receiver does not block database writes. A
POST body is JSON with `subscription_id` and a `changes` array. The receiver
must verify `X-VLite-Signature: sha256=<lowercase-hex>` as HMAC-SHA256 over the
exact raw request body using the configured secret. It should durably accept a
request before returning any 2xx status.

Delivery is **at least once**. Each attempted request has a ten-second timeout;
non-2xx/network failures are retried with exponential waits of 1, 2, 4 and 8
seconds. Shutdown interrupts these waits, but lets an in-flight request finish.
If a feed batch is still undelivered, its durable cursor is not advanced;
a process restart resumes from the last saved cursor. Successful
subscriptions in a partially delivered batch can receive duplicate events on
retry. Consumers should deduplicate by `(sequence, ordinal, collection)`.
Status `GET /v1/admin/webhooks` and `GET /v1/admin/webhooks/{id}` reports
attempts, last success and last error. Remove subscriptions with
`DELETE /v1/admin/webhooks/{id}`.

The cursor is shared by all subscriptions. On first startup without a
`webhooks.cursor`, the server syncs the database and saves the current head
before accepting subscriptions. If that save fails, fix the admin directory
and retry startup. New subscriptions receive changes from the current
dispatcher position onward, not a replay of all historical records.
When both the lineage and sequence match the database head, the
dispatcher skips the log scan and leaves the cursor file untouched. It retries
a failed cursor advance even if no new commits arrive. Catching up still
scans the log from the beginning and returns
commit-boundary batches. This implementation is intended for moderate volumes,
not a high-throughput event-broker replacement. Events do not
include expiry actions (expiry is represented on the original put), and
`settings_updated`/`vectors_updated` are change notifications rather than full
snapshot payloads. There is no event-level dead-letter queue or per-subscription
cursor; monitor delivery status and provision consumer-side idempotency.

## After restoring or replacing the database

A cursor from another lineage, past the database head or older than
retained history blocks delivery. Existing subscriptions report the reason
in `last_error`; new registrations return 409 `cursor_compacted`,
`cursor_ahead` or `cursor_before_history`. The server never skips an
outstanding delivery to resume. If there are **no subscriptions** at
startup, a same-lineage checkpoint can advance an obsolete position to the
history floor, preserving all retained changes.

Stop writes and the server. Preserve the old database and admin state,
including the cursor. Reconcile each receiver with a fresh snapshot of the
selected database. Only then move `webhooks.cursor` out of the admin
directory while offline. Restart with the same subscriptions and verify a
new delivery before resuming writes. This establishes a new baseline, not
a replay of missed events.
