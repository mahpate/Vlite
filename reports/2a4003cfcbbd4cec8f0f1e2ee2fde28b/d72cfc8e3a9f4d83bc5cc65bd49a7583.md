# Task A: DD-009 slice E0 correctness review

## Verdict and scope

**Review completed with findings; this is not a suffix-only validation pass.** The generic journal CAS writers are protected, but the stronger statement that every generic operation/slot path refuses `operation_suffix_only` is not established. Generic cancellation can still change a suffix-owned reservation, and the generic seal returns the wrong refusal on the ordinary landed-with-head transfer shape. Neither observation establishes an E0 production data-loss regression: E0 deliberately has no suffix claim or production setter. They are conditional-on-persisted-suffix contract gaps to resolve before E1/E6 integration.

Reviewed checkout: `e53f7c78069c2be908c858dd0f8122341d87a562`; reviewed change: `80565cb5c0b714401c5cc1b77bc64bb83b6ba9f1`, parent `61dfa9b2`. Paths/lines below refer to the supplied checkout. `git diff 80565cb5 HEAD` over the E0 source inputs showed only the later, unrelated `SeedPublication` addition below the E0 module declarations in `tenant_provisioning.rs`; the reviewed journal/lifecycle code is unchanged. Task B was not reviewed.

Normative sources:

- `pool-briefs/dd009-review-e0-seed.md:15-50`: Task A, central writer inventory, severity definitions and reporting requirements.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md:2276-2405`: E0 scope and published future interfaces; especially the blanket refusal promise at 2292, claim requirements at 2339-2350, and transfer-only seal at 2403-2405.
- `pool-briefs/dd009-slice-e-design.md:112-194`: suffix journal, Pending, ownership/resource checks and release ordering.
- `pool-briefs/dd009-slice-e-design.md:298-307`, using the supplied coordinator rulings **D1 C, D2 B, D3 B, D4 B, D5 B, D6 B, D7 C, D8 A, D9 B, D10 B**, not the earlier provisional D7 recommendation in that document.

## Findings

### A1 - Major: generic cancellation still mutates a suffix-owned slot

**Location:** `src/server/tenant_provisioning.rs:1771-1820`, especially the unguarded `lifecycle_cas` at 1789 and `request_cancel_readers` call at 1803. The actual slot assignment is `src/server/control_state.rs:1487`.

`request_cancel` does not test `Journal.suffix`. For a Transfer it does not read the journal at all: only SetReaders takes the journal-read branch at 1784-1786. It can therefore set `cancellation_requested = true` in a reservation whose operation journal is already suffix-only. No `operation_suffix_only` is returned.

**Concrete scenario:** use the real CLI-core transfer fixture with a managed authority that has a head, submit its Transfer request, and run `work` to sealed T/handoff. This legitimately leaves an uncancelled Transfer slot held and no lifecycle terminal. Persist the four-field suffix state in its actual `journal.json`, using that run's phase-two ID/receipt and L=1 (the same raw-persistence technique E0 itself uses). Call `request_cancel(&ops, &objects, &intent, now)`. It succeeds and rewrites control state, while the journal is suffix-owned.

**Failing test:** `review_e0_suffix_transfer_cancel_refused`, added only to an external temporary source copy, checks that control bytes stay identical and the helper returns `operation_suffix_only`. Execution result is recorded in the validation section.

**Reachability qualification:** a fresh CLI cancel after a correctly persisted landed T is *already* stopped by `transfer::check_cancellable` (`transfer.rs:619-627`, called by `admin.rs:1117-1118` and `transfer.rs:659-661`); HTTPS cancel is stopped by `transfer_cli_only` (`admin.rs:1056-1060`). This finding is a missing helper-level ownership boundary, not a claim that those guards are absent. An invocation that passed its pre-T cancellation check and is delayed before the cancellation CAS is also the kind of residual race D5 explicitly anticipates. D5 requires retaining Pending/custody in that residual case; it does not justify describing all generic slot writers as suffix-refusing.

**Recommendation/trade-off:** either make generic cancellation refuse suffix ownership using a reviewed resource-side race protocol, or explicitly document cancellation as an exception to the central invariant and test the D5 residual with suffix state present. A journal read before a control-state write alone does not close the cross-object race (D2); do not claim it does. Never clear a raced cancellation flag or turn it into terminal Cancelled after T.

### A2 - Major: generic seal returns `operation_not_terminal`, not `operation_suffix_only`, on the normal suffix transfer shape

**Location:** `src/server/tenant_provisioning.rs:1498-1542` and `1559-1564`; public entry `release` at 1610-1625.

The suffix guard is inside the closing journal CAS, *after* outcome derivation. For the ordinary E0 suffix candidate (T landed with a head, no route receipt, no lifecycle terminal), the headless-only branch does not admit an outcome and returns `operation_not_terminal` at 1539. The suffix guard at 1562 is never evaluated. A routed Transfer with no receipt similarly returns at 1542, before that guard.

**Concrete scenario:** the same real landed-with-head Transfer and persisted suffix as A1, without cancellation; call `ops.release(&objects, &intent, now)`. It refuses without writing, but with `operation_not_terminal`, not the E0 promised `operation_suffix_only`.

**Failing test:** `review_e0_suffix_transfer_seal_refused`, in the external temporary copy, asserts the error code from this call is `operation_suffix_only`. Execution result is recorded below.

The existing E0 refusal test does not expose this: `src/server/tenant_provisioning/tests.rs:1701-1713` creates and activates a **Create** fixture, then injects suffix state. Its Succeeded receipt lets `seal` reach the suffix guard. It does not exercise a valid Transfer reservation/T/receipt combination.

**Recommendation:** give suffix ownership the documented refusal precedence on valid unsealed Transfer states, while retaining the closing-CAS check to prevent a race. Explicitly decide/document the precedence for already-closed/stale/corrupt states and terminal replay; do not remove the CAS guard after adding an early read.

### A3 - Major (coverage): the claimed exact-byte regression test checks keys, not exact bytes

**Location:** `src/server/tenant_provisioning/tests.rs:1779-1807`; exact-byte claim at `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md:2291` and 2408-2410.

The test parses serialized bytes into a JSON `Value`, sorts the top-level keys, and compares only that key set. It does not pin key order, encoded values, whitespace, zero-fence/absent-attempt omission, or exact old bytes. Thus it cannot establish its named exact-byte property.

**Concrete regression scenario:** move the existing `closed` field ahead of `steps` in `Journal` without changing any types, values or key names. Serde changes the exact serialized bytes for ordinary non-suffix journals, but the E0 key-list test cannot observe it. A digest over those bytes changes despite semantic JSON equivalence.

**Test that fails today:** a mutation-sensitivity check requiring the existing E0 tests to kill that field-order mutant. A direct exact-byte comparison against the pre-E0 struct is the appropriate new regression assertion; it should pass on today's implementation and fail on this mutant. This is a missing-test finding, not a claim that today's field order is already wrong.

**Independently reproduced:** in the external temporary copy, moving `steps` from immediately before `closed` to immediately after it left **all 931 existing provisioning/failover tests passing** (the three added review tests were explicitly excluded). The new exact-byte legacy-DTO test then failed, as expected, because `"closed":false,"steps":[]` is not the legacy `"steps":[],"closed":false`. This is a demonstrated surviving mutant, not just a suggested mutation.

**Recommendation:** compare `serde_json::to_vec` output directly with fixed pre-E0 goldens or a frozen legacy DTO for absent attempt/zero fence and claimed/nonempty-step journals. Also decode a suffix-bearing payload with the legacy DTO and assert refusal. Do not normalize through `Value` for byte compatibility.

## Complete writer inventory

Here, "refuses" means an explicit suffix test or a path through `owned`; "other refusal" is not silently counted as `operation_suffix_only`. The operation journal is `{prefix}/operations/{id}/journal.json`. Other operation-namespace objects are distinguished from it.

### Operation journal, fence high-water and terminal

| Function and source | Writes/effect | Suffix behavior |
|---|---|---|
| `Operations::update_journal`, `update_journal_at`, `tenant_provisioning.rs:1166-1209` | Sole production CAS serialization/write of the operation journal; increments journal generation | **No independent suffix guard.** Private shared primitive. Its five current mutation callers are enumerated below; suffix methods are intended to reuse it. On conflict it rereads and reruns the closure, so a suffix landed before the conflicting CAS is checked on retry. |
| `claim`, `tenant_provisioning.rs:1219-1252` | Attempt/fence and then high-water mark | **Yes**, suffix arm at 1234 precedes same-owner reuse, free acquisition and proven takeover. No `raise_mark` follows a refused claim. |
| `holds`, `tenant_provisioning.rs:1262-1268` | Read-only admission, not a writer | **Yes** through `owned` at 1267/679-682, for an open journal at the current mark. `closed`/high-water errors can precede this refusal. |
| `record`, `record_fenced`, `record_at`, `tenant_provisioning.rs:1272-1337` | Append uncertain action | **Yes**, shared `owned` at 1309, before uncertain-action reconciliation, settled-action reuse or append. Input errors/closed/high-water can precede it. |
| `observe`, `observe_fenced`, `observe_at`, `tenant_provisioning.rs:1342-1399` | Store ARM operation ID on a step | **Yes**, shared `owned` at 1382, including the unfenced `observe` omitted from the E0 test's direct call list. |
| `settle`, `settle_fenced`, `settle_at`, `tenant_provisioning.rs:1405-1462` | Settle an uncertain action | **Yes**, shared `owned` at 1445, before idempotent settled-step return. |
| `seal`, `tenant_provisioning.rs:1485-1602` | Close journal, create/read back immutable terminal | **Yes at the closing CAS** (1562), preventing journal/terminal creation from that path. **Not universal error precedence**: outcome rejection precedes it (A2). Existing terminal replay returns at 1502 without reading suffix. |
| `release`, `tenant_provisioning.rs:1610-1640` | Calls seal; then writes released slot | **Indirect only** through seal, no own suffix check. Fresh suffix closure cannot pass the CAS; ordinary head-bearing transfer gets A2. Existing terminal replay bypasses the journal check; see terminal-replay qualification below. |
| `raise_mark`, `tenant_provisioning.rs:1133-1157` | Separate `fence.json` high-water CAS, monotonically raises only | No independent suffix guard. Current production caller is `claim` after its successful guarded journal operation; not a path to change `journal.json` or the slot. Future suffix claim must reuse it with its own checks. |
| `record_seed`, `tenant_provisioning.rs:2045-2069` | Generic seed step | **Yes indirectly**, `record_fenced` and `settle_fenced`. |
| `transfer::record`, `tenant_provisioning/transfer.rs:388-405` | Generic settled T step | **Yes indirectly**, `record_fenced` then `settle_fenced`; no T step can be added under suffix ownership. |
| ACA driver dispatch/observe/settle, `tenant_provisioning/aca.rs:2000-2059`, `2140`, `2359-2377`, `2610`, `2696` | Generic action writers used by provision/cleanup/retire/readers | Journal changes pass the generic fenced methods above; they do not supply a second operation-journal writer. Resource-side late-effect races are a distinct D2 issue, not solved by these journal checks. |

Search evidence: repository `src/**/*.rs` search for `update_journal`, `"journal.json"`, `"fence.json"` and `"terminal.json"` found the production writes only in `tenant_provisioning.rs` as listed. The remaining occurrences were tests. Five non-helper callers of `update_journal[_at]` are claim, record_at, observe_at, settle_at and seal.

**Terminal replay qualification:** `seal`'s existing-terminal shortcut can feed generic `release` without consulting suffix; `Snapshot::release_lifecycle` (`control_state.rs:1801-1861`) validates terminal/receipt/slot, not suffix. E0 cannot legitimately create the combination "suffix plus lifecycle terminal" itself; no production suffix setter/seal exists. Therefore I do **not** report this as an independently demonstrated reachable E0 Blocker. Before E6 writes real suffix terminals, generic release must either be excluded or made to enforce suffix completion and D8 guard-before-slot recovery. Merely returning an old Sealed object is not proof of that ordering.

### Reservation/control-state writers and their wrappers

| Function and source | Slot/control action | Does it refuse suffix? |
|---|---|---|
| `reserve` (test-only), `reserve_after`, `reserve_with`, `tenant_provisioning.rs:1705-1765` | Reserve slot | **No suffix read.** Terminal check, same-holder no-op, otherwise `Snapshot::reserve[_after]`. A correctly held suffix Transfer cannot be replaced: `control_state.rs:1325-1345` rejects held/ended slots and 1384-1409 binds predecessor/route. |
| `admin::reserve_for`, `tenant_provisioning/admin.rs:402-428` | Create reservation/tenant metadata | **No**, but Create-only production dispatch; same-holder replay does not write. Not an alternative way to mutate a correctly held Transfer slot. |
| `transfer::reserve`, `tenant_provisioning/transfer.rs:270-309` | Transfer slot/profile twin in one CAS | **No suffix guard**; existing matching holder is an immediate no-op. Another holder is refused by `Snapshot::reserve`. Correctly persisted suffix state presupposes this reservation. |
| `request_cancel`, `tenant_provisioning.rs:1771-1820` | Set cancellation flag or withdraw | **No; actual slot mutation possible**, A1. |
| `Snapshot::request_cancel[_readers]`, `control_state.rs:1415-1490` | Primitive cancellation flag/revocations | **No journal access**. Transfer is not excluded; receipt prevents cancellation, but normal pending suffix has no receipt. |
| `Snapshot::withdraw`, `control_state.rs:1515-1549` | Durable unreserved withdrawal | **No journal access**; cannot withdraw a correctly held same-operation reservation. Generic helper chooses cancellation instead when held. |
| `activate` (test-only), `activate_checked`, `activate_create`, `tenant_provisioning.rs:1824-1868`, `2795-2865` | Create route and slot receipt | **No suffix guard**; checks terminal/credentials/proof and `Snapshot::activate` requires Create at `control_state.rs:1630-1638`. A genuine Transfer slot cannot use it. A raw suffix attached to a Create is not a legal E1 state, even though E0's refusal test uses one. |
| `publish_readers`, `publish_readers_validated`, `withdraw_readers`, `tenant_provisioning.rs:1876-1983` | Reader route/receipt | **No intrinsic suffix check**; caller validation optional for publication. `reader_slot` (`control_state.rs:1662-1699`) requires SetReaders, so a genuine Transfer slot is excluded by kind. |
| `Snapshot::readers_route`, `withdraw_reader`, `control_state.rs:1709-1785` | Reader route, possible slot receipt | **No journal access**; require reader_slot's SetReaders/current-route checks. |
| ACA `reserve_retirement` / `reserve_planned` / `retire`, `tenant_provisioning/aca.rs:2430-2456`, `2497-2514`, `2522-2575` | Plan-anchored reservation, route withdrawal, eventual release | Generic plan steps go through fenced journal writes; route removal requires Retire (`control_state.rs:1579-1588`). Not Transfer-capable; final release has the seal/replay behavior above. |
| `Snapshot::retire_route`, `control_state.rs:1556-1592` | Route removal, not slot replacement | **No journal access**; Retire-only. |
| `Operations::release` / `Snapshot::release_lifecycle`, `tenant_provisioning.rs:1610-1640`, `control_state.rs:1801-1861` | Replace Reserved with Released | No direct suffix test; fresh generic seal guarded as above. Primitive validates receipt or cancellation/retirement/headless landed proof and exact L for Transferred. |
| `transfer::end`, `tenant_provisioning/transfer.rs:574-597` | Terminal, guard release, slot release | Calls generic seal first, so suffix closing CAS refuses; A2 can precede it. It cannot reach guard release on that refusal. Existing terminal replay qualification applies. |
| `transfer::cancel`, `tenant_provisioning/transfer.rs:643-675` | Request cancellation, fence guard, seal/release | **No suffix test**. Correct landed T refuses `transfer_dispatched` before a new request; pre-T race is covered by D5 qualification in A1. |
| `worker::release_cancelled`, `tenant_provisioning/worker.rs:282-347` | Recover sealed Cancelled releases | **No suffix test**. Requires held cancelled/no-receipt slot and an already sealed Cancelled terminal, then calls generic release. No legitimate E0 suffix+Cancelled producer; future E1/E6 must not create one. |
| `admin::act`, `tenant_provisioning/admin.rs:1022-1235` | Resume/cancel/credential verbs; action records | **No blanket suffix refusal.** Transfer Cancel requires CLI authority and the T checks; Resume does not mutate slot/journal. Generic cancel calls request_cancel/release for other kinds. It can write `actions/*.json`, not `journal.json`. |
| `admin::work_with` / `work_transfer`, `tenant_provisioning/admin.rs:1672-1795`, `1853-1945` | Cancellation sweep then transfer end/prefix work/journal T | Sweep behavior above. Prefix work enters generic `claim` via `own` and refuses suffix; headless end calls seal first. `finishable` is read-only and excludes normal head-bearing/routed suffix candidates. Audit writes are not journal/slot mutations. |
| `Objects::update[_guarded]`, `control_state.rs:1976-2021` | Shared raw control-state CAS | **No operation journal/suffix access**, by design. Checks route epoch floors/profile retention/valid snapshot, but is not a suffix authorization layer. All relevant call-site transitions are listed above. |
| `Objects::apply` / `keep_reservations`, `control_state.rs:2033-2072`, `2112-2135` | Operator control-state edits | Does **not** return suffix-only. Requires identical held slot/lifecycle and route, allows only restrictions on tenant/credentials. Thus ordinary admin control edits cannot replace or mutate a suffix reservation. |

### Other records/resources inspected (not operation journal or slot)

| Surface | Evidence and conclusion |
|---|---|
| Intent/content creation and replay | `tenant_provisioning.rs:805-815`, `835-964`: create-only objects under intent/content names; no second journal writer. |
| Target binding | `tenant_provisioning/binding.rs:81-155`: `binding.json` create-only; existing binding is reused, no suffix test. Does not mutate slot/journal. Proper suffix setup already has the binding. |
| Credential delivery | `tenant_provisioning.rs:2291-2430`: `update_delivery` and issue/replace/ack write `delivery.json`, no suffix guard; not journal/slot writers. Production credential publication requires Create (`publish_view` at 2698, `Snapshot::with_candidate` at `control_state.rs:597-623`). |
| Transfer report and views | `tenant_provisioning/transfer.rs:175-223`, `425-440`; `admin.rs:780-795`: read-only. No suffix-only refusal needed to read status/report. |
| Phase-two report/ack/prepare/dispatch/reconcile | Distinct `{prefix}/failover/failover-operations/{id}.json`, not operation `journal.json`. `failover_lifecycle.rs:734-736` claims generic ownership **before** phase-two accept. `Managed::check_grant` at 294-310 invokes guard owner checks, which call `Operations::holds` (`guard.rs:249`). Phase-two `publish_report`/`prepare` use `check_safety[_on]` (`failover_phase_two.rs:852`, `917`); acknowledge/cancel directly check_owner (899/942). No new prefix invocation can obtain a generic fence once suffix is set. This is not a proof of arbitrary paused resource effects (D2). |
| Guard grants/handoff | `tenant_provisioning/guard.rs:189-269` and `failover_lifecycle.rs:228-245`, `575-590`: generic claim/holds transitively refuse an open current suffix journal. Guard primitives themselves do not read suffix. They are resource APIs, not slot/journal writers; E6 must supply exact suffix-authorized release. |
| Worker outcome/audit reports | `tenant_provisioning/worker.rs:226-265`, `admin.rs:1765-1795`, `1900-1945`: report existing attempt/T status, not suffix completion. No SuffixResult consumer/producer is connected to this production path. |

## Entry into suffix-only mode: implemented versus published

**Implemented E0:** `SuffixState` is only a strict serde data struct (`src/server/failover_suffix/journal.rs:15-33`); that file has no Operations implementation. New default journals use `suffix: None` (`tenant_provisioning.rs:1099-1107`). Production has no assignment to `suffix`, no `claim_suffix`, no `SuffixOwned`, no `suffix_predecessor`, no event appender and no suffix closer. The driver/contract files are declaration comments only.

Consequently, no production caller can presently set it once, set it twice, clear it, or set it on any kind/attempt. E0's tests set raw persisted JSON deliberately; a trusted out-of-band object writer can also do so. The ordinary reader checks journal schema/operation ID but not suffix schema string/receipt/L validity (`tenant_provisioning.rs:1092-1096`); generic paths fail closed based on presence, even for an otherwise invalid suffix state. Unknown suffix fields are rejected. There is no acting suffix grant to acquire from such a payload.

**Published, not implemented or dynamically validated:** `dd009-s5-prefix.md:2339-2352` requires a Transfer intent, genuine same-operation TransferLanded, matching Transfer slot/L, exclusion of headless-unrouted end, opaque expected predecessor, attempt/fence+1 CAS, unchanged suffix identity on takeover, monotonically raised high-water, readback before grant and cancellation-aware settling. That is the answer to *what E1 must do*, not evidence E0 already does it.

The generic CAS serializes the whole Journal including suffix in one conditional object write (`tenant_provisioning.rs:1184-1196`), so E1 can make mode entry atomic with the ownership update. It must not split them into separate writes. Existing helpers expose sufficient mechanisms, but do not validate E1's identity/predecessor policy automatically. The struct/module privacy also does not replace these runtime checks: provisioning descendants share private helpers and state fields.

## Byte compatibility and old consumers

Static diff against `61dfa9b2` confirms all existing Journal fields remain in the same declaration order: `schema`, `operation_id`, `generation`, optional `attempt`, optional/nonzero `fence`, `steps`, `closed`; the new optional suffix is appended (`tenant_provisioning.rs:355-393`). Existing `Step.arm_operation` omission is unchanged (`344-350`). `suffix` has both `default` and `skip_serializing_if = "Option::is_none"`. Thus absence does not emit `"suffix":null` or reorder the existing encoded fields.

The **parent** Journal already has `#[serde(deny_unknown_fields)]` (verified with `git show 61dfa9b2:src/server/tenant_provisioning.rs`, preceding its Journal definition). A parent binary reading a journal **with** suffix therefore rejects it as invalid rather than decoding and later dropping the state. This is source-level evidence; I did not run the entire old server binary.

A temporary-copy legacy DTO check compares exact serialization for absent-attempt/zero-fence and claimed/fence-one shapes and verifies that the pre-E0 shape refuses a suffix-bearing object. This checks serde behavior, not an independently running old deployment. A3 explains why the checked-in test is weaker than this requirement.

## Pending versus completion, status and operator surface

- `src/server/failover_suffix.rs:38-60` has `Pending(SuffixPending)` and `Complete(ResolvedSuffixCompletion)`, not unit success. Completion has a private field; no production construction of completion exists. The facade and descendants could construct it once implemented, so "only the driver makes one" is a convention/future implementation obligation, not a distinct driver-only Rust visibility boundary.
- `failover_lifecycle.rs:553-560` returns the suffix result unchanged, after read-only settled-T retrieval and current uncancelled owner checks. It does not seal or release for either variant.
- Source search found `after_transfer` callers only in lifecycle tests (`failover_lifecycle_tests.rs:761`, `822`, `1322`, `2085`), not in production HTTP/CLI handlers. One test discards the `Ok(Pending)` value with `.unwrap()` at 2085, but it does not turn it into a lifecycle seal, release, success report or HTTP status.
- `dd009_a_transfer_receipt_is_not_lifecycle_success` (`failover_lifecycle_tests.rs:716-781`) checks Pending/error retries keep slot and guard unchanged and T is not rerun. `dd009_a_requested_cancellation_still_settles_a_landed_transfer` (792-832) permits settlement but refuses the suffix under cancellation. These are fixture-backed lifecycle tests, not production suffix qualification.
- `admin::shown` (`tenant_provisioning/admin.rs:584-640`) reports terminal success from actual terminal outcomes; a landed T without lifecycle terminal is not silently converted to terminal success. Existing CLI `outcome: "transferred"` describes T and separately carries `ended: false` (`admin.rs:1929-1940`), not a Complete suffix result.
- `operation_suffix_only` uses `conflict`, hence HTTP **409** (`tenant_provisioning.rs:604-605`, `695-699`). `lifecycle_refusal` has its specific message and maps it to **409**, not the unavailable/indeterminate **503** branch (`failover_lifecycle.rs:1056-1064`).
- The runbook row is `docs/HA-ACA.md:1370`; it describes 409, prefix refusal, no production setter and status/escalation. `tests/admin_tools.test.cjs:1670-1683` explicitly lists it in `NOT_FROM_PANEL_ROUTES`. This is consistent with E0 having no production suffix state. It is not evidence that panel routing remains appropriate after E6 enables such state; reassess that integration then.
- A2 limits the runbook's universal refusal-code wording. A1 limits any broader interpretation that every control-state operation is suffix-refusing.

## Tests, persistence realism and mutant coverage

The checked-in E0 refusal test uses the real `Operations` parser/CAS path and stores JSON in fake `Memory` (`tenant_provisioning/tests.rs:1699-1769`), then compares stored journal/control bytes and checks no terminal exists. It is **persisted object-store fixture coverage**, not merely a mock `holds` response. It is **not** disk/Azure persistence, and it injects suffix onto an activated Create rather than having a real suffix claim produce it.

Its directly asserted calls are owner/foreign/proven `claim`, `holds`, fenced/unfenced record, fenced observe, fenced/unfenced settle, and release/seal. Missing direct cases include unfenced observe, request_cancel, valid Transfer generic-seal precedence, closed/terminal replay, stale/predecessor races with suffix entry, and actual suffix acquisition. Shared implementations give useful coverage for unfenced observe, but do not make those additional scenarios tested.

The implementation document records six E0 mutants killed (`dd009-s5-prefix.md:2413-2422`): removing claim guard, putting it after same-owner, removing shared owned guard, removing closing-seal guard, emitting null suffix and allowing unknown suffix fields. Those are **owner-reported historical results, not mutation runs independently reproduced by this review**. Inspection agrees the current two E0 tests contain assertions sensitive to those changes.

Additional mutant risks:

1. Reordering existing Journal fields preserves the E0 key-set assertion while breaking bytes (A3). Independent execution is recorded below.
2. Deleting legacy Journal's `deny_unknown_fields` in an old-reader compatibility fixture would not be detected by the two checked-in E0 tests; the new-state unknown-field test is not a test of the old reader.
3. E0 has no tests capable of killing a wrong-kind, foreign-attempt, changed-receipt/L, double-claim, clear-suffix or missing-readback mutation in `claim_suffix`: that function does not exist yet. These are mandatory E1 tests, not missing E0 production implementation findings.
4. The present refusal test alone cannot establish Pending behavior across production HTTP/CLI outcomes or terminal/guard/slot E6 recovery; those production consumers also do not exist yet.

## Validation executed

All Cargo build output and runtime temp data were directed to a task-specific directory outside the checkout. The source copy used for extra regressions/mutants was produced by `git archive HEAD` into that directory. No source changes, commits, branch changes or pushes were made in the supplied checkout.

| Actually executed check | Result / interpretation |
|---|---|
| `cargo test --locked --features server --lib -- dd009_e0` against the supplied checkout | **2 passed**, 0 failed, 3392 filtered out. |
| The exact baseline test executable from that build, filters `server::tenant_provisioning server::failover --quiet` | **931 passed**, 0 failed, 2463 filtered out. This is execution of the built baseline tests, not a second Cargo build or a claim that only two E0 tests cover everything. |
| `node --test tests\admin_tools.test.cjs` | **1 passed**, including refusal-code classification/NOT_FROM_PANEL_ROUTES consistency. |
| `git diff` / `git show` checks described above | Executed source-history inspection; not runtime validation. |
| Temporary-copy `cargo test --locked --features server --lib -- review_e0 --nocapture` | **1 passed, 2 failed**, exit 101: legacy exact-byte/old-reader DTO check passed; A1 failed because cancellation returned `Ok(())` and changed the slot flag/control generation from 2 to 3; A2 failed with actual `operation_not_terminal` versus expected `operation_suffix_only`. These are reproduced negative findings, not test-suite success. |
| External field-order mutant: `cargo test --locked --features server --lib -- server::tenant_provisioning server::failover --skip review_e0 --quiet` | **931 passed**, 0 failed, 2466 filtered out. Mutant survived the existing relevant suites, including both checked-in E0 tests. |
| Mutant test executable, filter `review_e0_legacy_exact_bytes_and_old_reader --quiet` | **1 failed**, exit 101, as expected: the newly added direct-byte comparison killed the mutant. The orchestration required existing-suite exit 0 and golden-test exit nonzero; both conditions were met. |

### Static inspection / fixture-only limits

The writer inventory, privacy/constructor analysis, runbook/status mapping and parent serde annotation checks are **static inspection**. All Rust state-store tests here use local fixtures; they do not qualify real distributed storage, process fencing, Azure RBAC or actual S2/S3/K3/S6 ports. No network/cloud test was required or represented as run. No `ha-fault-barriers` feature was needed by the selected E0 tests.

Not checked: Task B; future E1-E6 code absent from this base; actual production suffix startup/route/closure/quarantine; full workspace/all-features/Clippy suites; a whole old server binary reading new state; arbitrary already-admitted ARM/resource effects; live S7 process evidence. These are not claimed to pass.

No selected required check was blocked by missing tools or dependencies. The two negative regressions are failures of the stronger advertised behavior, not an inability to execute validation. Temporary sources, mutant, build outputs and test data were removed after the checks; only this report is delivered.

## Integration recommendations

Preserve E0's conservative no-production-setter boundary until the D9 prerequisites exist. Before merging E1/E6, add valid Transfer suffix fixtures, make the cancellation exception/guard policy explicit, fix generic-seal refusal precedence, pin legacy bytes exactly, and audit terminal replay against D8. Future suffix identity/ownership, immutable event indexing, cancellation-aware Pending and exact terminal/guard/slot recovery need their own executable tests; neither this report nor today's two E0 tests supplies that qualification.

## Reproduction details for the external-only tests

The two negative tests were added in the temporary copy to `src/server/tenant_provisioning/admin/tests/transfer_verbs.rs`, reusing that file's existing real CLI-core `Lab`, `request`, `journal_object`, `SEEDED` and `NOW` helpers. This is the complete added setup and assertion logic (formatting condensed here):

```rust
fn review_e0_landed_suffix() -> (Lab, String) {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("review-e0", SEEDED, &report));
    let worked = lab.work(&id, "worker-1").unwrap();
    assert_eq!(worked["transfer"]["ended"], false);
    let name = journal_object(&id);
    let mut journal: Value =
        serde_json::from_slice(&lab.control.raw(&name).unwrap()).unwrap();
    journal["suffix"] = json!({
        "schema": "vlite.tenant-deployment.transfer-suffix.v1",
        "phase_two_id": worked["transfer"]["phase_two_operation_id"],
        "lifecycle_generation": 1,
        "transfer_receipt": worked["transfer"]["receipt_digest"],
    });
    lab.control.set_raw(&name, &serde_json::to_vec(&journal).unwrap());
    (lab, id)
}

#[test]
fn review_e0_suffix_transfer_cancel_refused() {
    let (lab, id) = review_e0_landed_suffix();
    let deployments = lab.deployments();
    let before = lab.control.raw(CONTROL).unwrap();
    let result = request_cancel(
        &deployments.ops, &deployments.objects, &lab.intent(&id), NOW,
    );
    assert_eq!(lab.control.raw(CONTROL).unwrap(), before,
        "generic cancellation mutated a suffix-owned slot; result={result:?}");
    assert_eq!(result.unwrap_err().code, "operation_suffix_only");
}

#[test]
fn review_e0_suffix_transfer_seal_refused() {
    let (lab, id) = review_e0_landed_suffix();
    let deployments = lab.deployments();
    let error = deployments.ops.release(
        &deployments.objects, &lab.intent(&id), NOW,
    ).unwrap_err();
    assert_eq!(error.code, "operation_suffix_only");
}
```

The positive `review_e0_legacy_exact_bytes_and_old_reader` test in the temporary `tenant_provisioning/tests.rs` defines a `LegacyJournal` with the exact parent Journal fields/serde attributes (including `deny_unknown_fields`, optional attempt omission and zero-fence omission), but no suffix. It gets an actual claimed Journal from `world()`, then for `(attempt=None, fence=0)` and `(attempt=Some("worker-a"), fence=1)` asserts `serde_json::to_vec(&journal) == serde_json::to_vec(&matching_legacy)`. It next adds the four-field suffix JSON and asserts `serde_json::from_value::<LegacyJournal>(value).is_err()`. Both serialization cases have empty steps; nonempty-step exact-byte goldens remain recommended.
