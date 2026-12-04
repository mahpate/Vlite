# Decision 40, amendment 1: the ABSENT plan is WP-B1's approved-empty inventory (coordinator, Dec 3 ~22:30 PST)

S5 found the defect, and the coordinator verified it independently on HA d1245302 and K3 0e5676b3. This amendment supersedes decision 40's K3-F1 ruling. It also defers F2 and F3 (see "Scope" below).

## The defect: no ABSENT plan can authenticate with B's real authorizer

- **WP-B1's verifier.** `tenant_provisioning/seed/no_readers_authorization.rs:984-995`, `verify_no_readers_authorization`, refuses `Code::Configuration` unless all of these hold:
  - `plan.inventory.configuration_sha256 == proof.configuration_sha256` (WP-B1's approval digest);
  - `desired == 0`;
  - `old`, `successors`, `current`, `replacement`, `inflight` and `restores` are all empty;
  - `route.readers` is empty.
- **B's authorizer calls it with K's plan on every K3 call.** The frozen B→K seam is in `no_readers_seam.rs`. B's `Authorizer::authorize` is at `no_reader_sources.rs:1486` (B round 2).
- **K3's ABSENT `plan()` fills those lists.** `reader_apply/closure/production.rs:398-418` at 0e5676b3 sets `current: [closure(base)]` and `replacement: [closure(head)]`.
- **K3's `authenticate` also fills them, through its shared tail.** `reader_apply/closure.rs:989-1018` requires:
  - K1's anchor in `replacement` (otherwise `Invalid("missing anchor closure")`);
  - the authority base in `current`;
  - the current head in `replacement`.
- **The result.** An amendment-3 AB1 plan fails WP-B1 with `Configuration`, and an empty plan fails the anchor check. `begin` can never reach Prepared, so E4 can never publish the route. That breaks 33(b)'s "the route is published", not just suffix completion.
- **Why the tests missed it.** K3's tests use a fake authorizer that skips WP-B1's inventory predicate. K3's base (K2 + S5 c0d7adad) does not even contain WP-B1's verifier.
- **Root cause.** AB1 copied `authenticate`'s requirements without checking them against WP-B1's.

## The ruling

### 1. ABSENT `plan()` is WP-B1's approved-empty inventory

| Field | Value |
|---|---|
| `binding` | unchanged |
| `inventory.revision`, `inventory.configuration_sha256` | from `AbsentPlanInputs::roster()` (WP-B1's approval digest by contract, `trusted_invocation.rs:509`) |
| `desired` | 0 |
| `old`, `successors`, `current`, `replacement`, `inflight`, `restores`, `writer_roots` | empty |
| `route` | `{ generation (unchanged rule), route_digest(target_route(startup)), readers: [], binding_generation }` |

There is no authority base or head read.

### 2. `authenticate`, `NoReadersAuthorization` arm

- **Unchanged:**
  - the digest and ETag check;
  - B's verification (WP-B1 + C4);
  - the `target_sha256` and `configuration_sha256` comparisons;
  - the K1 binding check before the `match`;
  - the `ReaderEnrollment` arm and its tail (anchor, base, current head, successors).
- **Added:** require `current` and `replacement` to be empty, and refuse `Invalid` otherwise. This is K's own defence, independent of WP-B1.
- **Not applied to ABSENT:** the anchor, base and current-head checks. They protect readers, and ABSENT proves there are none.

### 3. ABSENT `hold()` and `closure()` refuse

- Both refuse with `Invalid("an ABSENT plan names no closure")`.
- AB2's and AB4's ABSENT parts are withdrawn. ABSENT takes no holds: S6 protects the successor's native head and base itself.
- `ha_head_objects` stays, as an additive part of the Handoff path's future completeness.

### 4. K3-F1 is resolved by construction

The plan no longer reads the moving head. So it is byte-stable across `begin`, `finish`, `resume` and `supersede` with no descent rule, while the successor appends. Decision 40's descent rule is withdrawn.

### 5. The positive composition goes through WP-B1's *real* verifier

K4 adds a test authorizer that calls `verify_no_readers_authorization` over WP-B1's test seed origin. It drives `begin` → Prepared → `finish` → Closed.

## Scope

- **K4** (critical path to route publication) is sections 1 to 5 only.
- **K3-F2 and K3-F3 are deferred to K5, the Handoff path.** After this amendment:
  - ABSENT never calls `closure()`;
  - `ReaderEnrollment` stays `Unavailable` in production.
  - So neither finding is reachable in the ACA-first minimum. RK1 stays open for Handoff.
- **Lane B round 3:**
  - its positive authorizer composition must hand WP-B1 this approved-empty plan;
  - one pinned negative must show that a plan with a non-empty `current` or `replacement` is refused with WP-B1's `Configuration`;
  - WP-B1 itself is not relaxed.
- **S5** folds sections 1 to 4 into amendment 3's text as "note 2 (decision 40 amendment 1)" on its line.
