# DD-009 E7 lane B, round 4: CR-I8-1 (pre-claim StagedSuffix C4) and two integrated killers

Read `pool-briefs/dd009-e7-lane-common.md` first; its rules apply (scope, red first, no new
dependencies, honest NOT RUN, gates stay NOT PASSED). This round's base already contains lane B
round 3 on HA (B3 + F1), R's real route history, K4 and S5's transfer-stage verb. On this base,
the approved-empty authorizer reaches `VerifiedNoReaders` in
`approved_empty_authorizer_composition_reaches_verified_no_readers`.

## Allowed files (exclusive write ownership)

- `src/server/tenant_provisioning/no_reader_sources.rs`
- `src/server/tenant_provisioning/no_reader_sources_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md` (append a "Round 4" section)
- `src/server/tenant_provisioning/landed_fixture.rs`: append-only test helpers, if item 2 needs a
  published route; no change to existing helpers' behavior.

Nothing else. Run any mutation in an external copy (`git archive` of your working tree) with its own
Cargo target; never mutate the checkout.

## Item 1 (main): CR-I8-1, `C4Expected::StagedSuffix` (coordinator ruling, 2026-12-04)

**Why.** Ruling 5(c) (dd009-e7-scope.md, about line 240) requires G's qualification `verify` to run
before the suffix claim, because the claim fences the previous suffix owner and an unqualified run
must not take it. G needs a `VerifiedCampaignC4`. Today B issues a suffix-live one only through
`C4Expected::SuffixLive { sources }`, whose `verify_stage_grant` compares against the held grant
(`SuffixOwned`), which exists only after the claim. So there is no conforming order. S5's item-8
`work` order becomes:

1. `TrustedInvocation::connect`;
2. B: `verify_campaign_c4(.., C4Expected::StagedSuffix { .. })` (this round);
3. G: `verify(acceptance, invocation, c4, live)`;
4. the staged non-adopting claim, with its fence pre-check (S5);
5. `claimed`;
6. the runner; B re-verifies `SuffixLive` on every producer call.

**Add** a variant `StagedSuffix { invocation: &'a TrustedInvocation, intent: &'a Intent,
attempt_id: &'a str, fence: u64 }` to `C4Expected` and its arm in `Operations::verify_campaign_c4`.
It is SuffixLive's verification minus the held-grant and custody parts:

- The trusted-input checks at the top of `verify_campaign_c4` apply unchanged (take the invocation
  from the variant).
- The live packet's stage must be `C4Stage::SuffixLive(stage)` with
  `stage.operation_id == intent.operation_id`, `stage.attempt_id == attempt_id` and
  `stage.fence == fence`; any other value is `invalid_history`. `attempt_id` and `fence` come from
  trusted context (work's `--suffix-attempt` and `--suffix-fence`), never from the packet.
- The Transfer must be landed (`transfer::landed(self, intent)`, missing is `unreadable`).
- The same scope checks as SuffixLive's (tenant, installation, scope, lineage, authority store and
  prefix against `binding.scope`). No `SuffixOwned` exists before the claim, so take the target
  from the authentic landed Transfer and its control state, by the same accessors SuffixLive's
  sources use underneath `live_transfer`, never from the packet. `NoReaderSources::live_transfer`
  (about :1155) uses `owned` only for its operation-ID check; the rest (`ops.load`, the Transfer
  payload, `ops.binding`) needs only `ops` and `intent`. Extract that part into a small private
  helper used by both, and keep the `owned` check in `live_transfer`; SuffixLive's behavior must
  not change.
- The same reservation resolution (`resolve_suffix_reservation` through the invocation's operations
  pair, `{prefix}failover/`) and `compare_product` of the reservation bytes against
  `stage.reservation`.
- Then `consume_c4_invocation` with the same stage bytes, **only after every check above passes**,
  and the same `VerifiedCampaignC4` construction.

**Write-order rule (5(c) as amended).** The only write StagedSuffix may make is the create-only C4
consumption record, after all checks pass. It fences nothing. A refused StagedSuffix writes
nothing. If G's `verify` refuses after a successful StagedSuffix, the record stays: a retry with
the same invocation and stage adopts it by exact readback, and a different stage refuses (AB3,
unchanged).

**Adoption.** After the staged claim, the post-claim `SuffixLive` verification of the same live
packet must adopt the consumption record by exact readback. The staged claim makes the held grant
equal the staged attempt and fence.

**Tests (red first, then green):**
- each mismatch refuses before any claim, with **zero writes** to the operations store (assert the
  store's object list before and after): operation_id, attempt_id, fence, each scope field,
  reservation bytes, and a Transfer that has not landed;
- the success path returns a `VerifiedCampaignC4` whose stage equals the packet's, and writes
  exactly the one consumption record;
- adoption: a StagedSuffix consumption, followed (in the fixture) by the staged claim and a
  `SuffixLive` verification of the same packet, succeeds;
- an attempt or fence that differs between staging and the claim makes the post-claim `SuffixLive`
  refuse;
- a second StagedSuffix of the same invocation with a different stage refuses (AB3).

## Item 2: a published-route fixture (B6 class)

On HA the coordinator re-ran round 3's B6 mutant (defined in dd009-e7-b.md's round 3 mutant table
and its "Round 3 on HA" section: route history replaced by a no-links literal derived from
custody). Only `authentic_transfer_constructs_sources_but_missing_identity_is_pending` kills it,
and only because that fixture's custody is Pending. The composition and positive tests
still reach `VerifiedNoReaders`, since in the approved-empty fixture a fabricated no-links history
equals R's real unrouted history.

Add an integrated test in which R's real history has a published route (non-empty links or a
current route), and require that `reload_inventory` or `authorize` refuses (no `VerifiedNoReaders`
for a tenant whose route was ever published). Use R's real publication path in the fixture, not a
hand-written history: `take_over_suffix` (about :284) and `publish_suffix_route` (about :358) in
`src/server/control_state_suffix.rs`, read back through `no_reader_route_history` (about :398).
Do not edit that file. Then re-run B6 in your external copy; it must be killed by this test as
well.

## Item 3 (secondary): an integrated manifest-readback tamper (B9)

B9 (`if false && readback.bytes != bytes` in WP-B3's `persist`, `reader_apply/no_readers.rs`)
survives the lane; only WP-B3's own suite kills it. If practical, add a lane test that alters the
persisted manifest between write and readback (a `Memory` hook) and requires a refusal. If it isn't
practical, record why and leave it to WP-B3's suite.

## Evidence

- Selector filters (module paths): `server::tenant_provisioning::no_reader_sources`,
  `suffix::qualification` (not `failover_suffix::...`, which matches nothing) and
  `server::reader_apply`. Run them with `--features server` and with
  `--features "server ha-fault-barriers"`.
- Full lib (`cargo test --locked --features server --lib`), `cargo fmt --all -- --check`,
  `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`,
  `python tests/api_reference.py`.
- Mutants, each in the external copy with a fresh compile and a SHA-verified restore:
  - SS1: drop the operation_id comparison;
  - SS2: drop the attempt comparison;
  - SS3: drop the fence comparison;
  - SS4: drop one scope comparison (name which);
  - SS5: skip `compare_product` of the reservation;
  - SS6: consume the invocation before the checks;
  - SS7: accept a not-landed Transfer;
  - SS8: take the fence from the packet instead of the trusted argument;
  - B6 re-run against item 2's test;
  - B9 re-run if item 3 lands.
- Record every mutant as killed (with its test), or survived (as a residual).
- Append "Round 4" to dd009-e7-b.md, with the table and every NOT RUN item. Gates stay NOT PASSED.
