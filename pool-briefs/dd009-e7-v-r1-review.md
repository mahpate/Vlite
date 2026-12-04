# Lane V round 1 (e80a899b): owner review (S2)

**Verdict:** land round 1 as a PARTIAL; what it implements is sound. It does not meet the ACA-first minimum, because `rounds` is an unconditional `Pending(Missing)`. Round 2 needs producer 1 and the test gaps closed.

## What holds (read against S2 and S6)

- **Fence and append.** The head carries `owner`, and `append` refuses unless the installed owner equals its record's owner.
  - The ETag and owner are read together, before the final `ownership.check`, and that same ETag goes into the head CAS.
  - A takeover therefore retires an admitted old-owner request at the store, whatever its callback said.
  - A conflict is `Changed`, and is never retried.
- **Takeover.** `take_over` reads back on Ok and on Unknown.
- **Legacy compatibility.**
  - An old head `{"commit":[..]}` decodes as `Some`, and an ownerless head re-encodes to identical bytes.
  - An older binary that reads an owner-bearing head fails closed (`deny_unknown_fields`, so `Persistence`) and cannot append past a fence.
  - `new` is `cfg(test)` only.
- **`read_exact`.** It checks the owner before and after, the exact lifecycle and dependencies, and the current boundary. Orphan payloads stay invisible.
- **Pending at the roster.** Item 0's 409 at the roster becomes `SuffixResult::Pending` after `ReaderClosed`. That is unreachable in production: suffix `run` still refuses on HA, and G's gate is closed.

## Findings

### V-1 (Medium): 5 of 10 single-edit mutants of the resource fence survive

S2 ran them on Windows, in a copy outside the checkout, with the selector `server::image_quarantine` (baseline 46/0/1). Every log shows the copy rebuilt.

- **Killed:**
  - VM1: append skips the installed-owner check;
  - VM2: append retries a head conflict with a refreshed ETag (D2's property);
  - VM4: `take_over` trusts its put without reading back;
  - VM6: `read_exact` skips the boundary;
  - VM9: an ownerless head admits any append.
- **Survived:**
  - **VM3:** `take_over` accepts an *equal* fence from another owner (`<=` changed to `<`). Two owners can then alternate at one fence until one commits.
  - **VM5:** `read_exact` drops its final installed-owner check. No test takes over during `read_exact`, so a receipt read could straddle a takeover (V12's property).
  - **VM7:** `state()` no longer checks the installed owner against the newest commit.
  - **VM8:** a head owner with empty or zero fields is accepted.
  - **VM10:** `take_over` skips its pre-write check against the newest commit. The readback still refuses, but only after the inconsistent head is written, and every later `state()` then fails: a permanently wedged ledger. Suggested test: with the newest commit at fence 5, `take_over` at fence 3 gives `Changed` and leaves the head's bytes unchanged.

### V-2 (Low): the D2 test never runs in CI

It is a lib `#[ignore]` test that needs `VLITE_AZURITE_QUARANTINE_CONTAINER`, and ha-azurite runs only the integration targets in `HA_AZURITE_TARGETS`. The coordinator's ruling: make it self-provisioning, and S7a adds it to a reusable lib-Azurite step.

### V-3 (Low): Pending is visible only in a debug log

`outcome()` logs the specific reason ("authoritative closed operation volume membership") only at `log::debug!`. The operator sees just "suffix evidence pending". Round 2 should name the missing producer.

### V-4 (doc)

`fenced()` installs nothing, so the caller must call `take_over` first. The trait's `read_back` is unfenced, so round 2's Committed path must use `read_exact`, never `read_back`.
