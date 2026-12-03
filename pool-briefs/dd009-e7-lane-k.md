# DD-009 E7 lane K (trusted CR-S4-1 K3 production backend and the E5 replay wrapper)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Implement packet K per `pool-briefs/dd009-e7-design-report.md` section 4.5 and the section 3.2 port table, against `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 1-3, lane K).

## Must hold

- `ClosurePort` and `ClosureIndex` use a retained per-binding CAS ledger. Its head carries the owner/fence, the index chain and the hold/release state. `Backend::take_over` changes that head before returning.
- Fixed create-only hold IDs bind the full plan and reference content. A release compares the exact content and the current owner atomically at the ledger.
- The existing replay algorithms (`reader_apply/closure.rs`, `closure/replay.rs`) are consumed unchanged. The K3 algorithms and the v1 and v2 encodings stay intact.
- Initial support is scoped to the B-authorized writer-only/no-reader (ABSENT) domain. For enrolled readers without authentic sources, plan, serving and drain refuse.
- The ABSENT branch still positively rechecks the approved empty selection/work roster, reads the E4 route back, and invents no reader records. Raw pins are read completely, and unrelated pins are preserved.
- If a producer cannot honor the fence, that branch is `Unavailable`.
- **The B-to-K seam is open** (scope.md section 3, "Open seam B->K"). `ClosurePort::verify_no_readers_authorization` stays `Unavailable` in non-test code. Do not define or guess the type B hands K. You may exercise the post-authorization ABSENT logic through a `cfg(test)`-only seam inside your own files, and you must say so in your lane doc.

## Tests and mutants

- Red-first tests per 4.5, including the D2 paused-after-final-owner-check interleaving at the real ledger backend.
- Mutants K1-K10.

## Scope (literal; everything else is forbidden)

- `src/server/reader_apply/closure/production.rs`
- `src/server/reader_apply/closure/production_tests.rs`
- `src/server/failover_suffix/closure_adapter.rs`
- `src/server/reader_apply/closure.rs`: only narrow exports for verified construction and takeover.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md` (your lane doc).