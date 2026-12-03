# DD-009 S6 slice E3: durable K3 closure replay

## Contract and design

This is the fake-port protocol selected by D6 option B, not a production
`ClosurePort`/CR-S4-1 adapter. No S5, authority, route publisher, dependency or
manifest changes are included.

Parent holds use SHA-256 of a JSON tuple containing the domain
`vlite.reader-reference-hold/1`, exact K3 `Binding`, role (`old` or
`replacement`), complete `ReferenceClosure`, and reason. JSON tuple boundaries
avoid concatenation ambiguity. `hold(id, closure, reason)` creates at that ID
or adopts identical content; different content refuses. Roles keep identical
old/replacement object closures under distinct protections.

`ClosureIndex` supplies a coherent append-only chain per binding and current
`Owner { owner_digest, fence }`. Entries carry schema, complete binding, owner,
previous-entry SHA-256, and a checkpoint/release event. Appends atomically
compare both owner and predecessor. The protocol reads back the *entire exact
expected chain*, including on an append error; a missing, different or unreadable
outcome cannot authorize progress. Payload bytes are persisted/read back before
their checkpoint event. Unindexed bytes are retained evidence, not checkpoints.
Both checkpoint bytes and encoded index history are bounded to 1 MiB; exhaustion
refuses rather than truncating.

Prepared -> Drained preserves the complete plan, pins, kind and deterministic
holds; only serving/drain evidence changes. Drained -> Closed preserves all
evidence except phase and requires settled history for every old hold.
Release intents and settlements bind the exact old hold ID and Drained digest,
in plan order. Replay preflights *all* old holds before any release: unexplained
absence refuses while retaining every remaining protection. An intent with a
present exact hold retries that release; an absent hold with an intent settles
by readback. A release error is not failure or success evidence by itself:
absent readback settles, present/unreadable readback stops.

`begin(port, index, sets, verified, expected, owner)` only starts an unindexed
plan; it adopts its deterministic holds after a pre-Prepared crash.
`finish(port, index, sets, verified)` retains the handle's owner, indexes Drained,
then uses the same release driver as replay. No `Drop` path releases anything.
`resume(port, index, sets, verified, expected, owner)` returns NotStarted,
Prepared(ParentHeld), Drained(ResolvedClosure), or Closed(ResolvedClosure).
Drained indicates the recovered phase; its result has completed releases and
indexed Closed. Prepared replay verifies protections without creating holds or
requiring the route already to have been applied; finish reads `port.route()`.
Closed always passes through fresh `reresolve`.

The bounded strict nonterminal decoder is separate from the Closed-only decoder.
Neither accepts the other's phases. `reresolve` now also requires the exact
indexed Closed checkpoint and release history, so a detached Closed payload
cannot bypass replay's release proof.

Owner takeover is outside this protocol. A trusted index may expose a newer
owner/fence while preserving historical entries; replay revalidates the frozen
plan before acting under that owner. A stale in-memory handle cannot append or
release. `ClosurePort::release` additionally receives binding and owner and
**must atomically fence the actual resource effect**, compare exact content,
and never recycle IDs. A preflight owner read alone is not a resource fence.
The fakes implement that resource check. Production takeover/CAS retirement,
closed inventories and cross-process qualification remain CR-S4-1 work.
Replacement holds and reader-owned pins are never release targets.

## RED and GREEN evidence

The original K3 baseline ran first: **8 passed, 0 failed**.
The compiling replay refusal scaffold then produced this behavioral RED:

```text
running 3 tests
test ...::restart_without_index_is_not_started ... FAILED
test ...::prepared_restart_takes_no_new_holds_and_missing_hold_refuses ... FAILED
test ...::closed_restart_reresolves_and_route_loss_refuses ... FAILED
called `Result::unwrap()` on an `Err` value: Invalid("RED replay scaffold")
test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 3278 filtered out
error: test failed, to rerun pass `--lib`
```

Exit code was 101, not a compilation failure. Subsequent coverage adds
pre-Prepared indexing failure/adoption, first/middle/last partial release,
unreadable unknown release readback, route loss in both nonterminal phases,
unsupported/corrupt/foreign/oversized/duplicate-field checkpoints, decoder
phase separation, ambiguous index acknowledgements, stale handles/owners,
exact-content collisions, takeover, unindexed Closed refusal and Drop retention.
The original eight tests retain their assertions and meaning; only fake ports
and API call plumbing changed.

## Mutants and validation

Each mutant was installed separately, compiled and exercised by the named
focused test, and restored before the next mutant. All six were **killed** by
behavioral assertions (exit 101, **0 passed / 1 failed**), not compiler errors.

| Mutant | Change installed | Killing test / observation |
|---|---|---|
| E3-M1 | If a deterministic ID already exists, create a fresh restart ID instead | `prepared_index_crash_adopts_holds_without_duplicates`: restarted begin rejected by deterministic hold validation |
| E3-M2 | Return checkpoint success when its index append/readback fails | `prepared_index_crash_adopts_holds_without_duplicates`: unindexed begin incorrectly succeeded |
| E3-M3 | Allow absent holds without intent in preflight and before appending intent | `unexplained_absence_and_stale_owner_never_release`: unexplained disappearance incorrectly completed |
| E3-M4 | Release replacement holds before persisting Closed | `drained_partial_releases_and_unknown_outcomes_settle_exactly`: fresh resolution found missing replacement protection |
| E3-M5 | Let the Closed decoder admit Prepared | `checkpoint_decoders_are_phase_specific_and_bounded`: Prepared incorrectly decoded as Closed |
| E3-M6 | Compare owner digest but ignore fence in protocol and fake append/release resource checks | `stale_prepared_handle_and_owner_mismatch_cannot_release`: stale handle incorrectly finished and released |

GREEN before mutation: **89/89 reader-apply tests**, including **22/22 closure
tests** (the original eight and fourteen replay cases). Strict Clippy initially
identified unused adapter-facing reexports and a large replay enum; reexports
now follow the existing reader-apply facade convention and the owned receipt is
boxed, rather than suppressing the enum-size lint.

Restored-source gates:

| Command | Result |
|---|---|
| `cargo fmt --check` | Passed |
| `cargo clippy --locked --offline --workspace --all-targets --all-features -- -D warnings` | Passed |
| `cargo test --locked --offline --features server --lib -- server::reader_apply` | **89 passed, 0 failed** |
| `cargo test --locked --offline --features server --lib` | **3282 passed, 0 failed, 10 ignored** |

All Cargo checks use `--locked`; `--offline` additionally prevents dependency
downloads. All requested gates ran. The ten repository-ignored tests were not
forced on. No cloud operations, production adapter, real process/alias
qualification or production release-fence implementation is claimed. Final
test logs are outside the checkout in the task-specific temporary log files
`vlite-e3-readerapply-822871af.log` and `vlite-e3-library-822871af.log`.
Only the six assigned paths changed; no commit, branch switch or push was made.
