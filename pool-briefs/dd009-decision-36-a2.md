# Decision 36, amendment 2: P4's read semantics (exact version, not a request header)

**Context.** Lane B round 2 (pool c6963c78, replay 530ebbc4) left production C4 Pending because `cloud_backup::ObjectStore` has no conditional GET. Item-0 amendment 3 P4 and decision 36 say every `ArtifactRef` is read "with `If-Match: retention_revision`".

**Ruling (coordinator, under the user's standing approval).**
1. P4's requirement is a property of the observation, not of the request: the bytes B verifies must be exactly the version that `retention_revision` names.
2. **This is satisfied by an ordinary bounded `get` whose returned ETag equals `retention_revision` exactly**, compared as a string with no parsing or normalization, as D7 does. The response's ETag describes exactly the bytes in that response. If the object was rewritten, the ETag differs and the read refuses; if it was deleted, the read is `Missing`.
3. The existing checks still apply on top of it:
   - `raw_sha256` and `byte_length` over the returned bytes;
   - the name `objects/<raw_sha256>` under the evidence prefix;
   - the evidence-container checks.
4. No `If-Match` header is required. No `ObjectStore` change is made for this. A future conditional-GET port would be an optimization, not a correctness requirement.
5. **Applies equally to:**
   - lane B's `Evidence::read`;
   - G's `LiveBindings::artifact`, implemented by item 8 (amendment 3's G view);
   - every other reader of a retained `ArtifactRef`.
6. **Refusal mapping:**
   - an ETag mismatch is `Changed`, so Pending: the evidence moved, which is never acceptance;
   - an absent object is `Missing`;
   - a store failure is `Unreadable`.
7. The producer side is unchanged. The create-only publisher (`If-None-Match: *`) still writes every artifact, and `retention_revision` is still the create-only PUT's ETag exactly as returned.
