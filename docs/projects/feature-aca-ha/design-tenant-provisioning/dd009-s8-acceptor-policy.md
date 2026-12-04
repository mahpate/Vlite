# DD-009 S8 acceptor policy, v1

**Status:** a draft by the CI child, as decision 41 ruling 4 assigns. It carries P1's placeholders for the run actor, the capacity record and `s2-c`'s cases, so it can't authorize anything. The coordinator approves it on the user's behalf by landing `approved` bytes on HA: that landing is the approval. Production C4 stays NOT PASSED.

[`s8-acceptor-policy.json`](../../../../src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json) is D9's acceptor policy, W1b `vlite.s8-acceptor-policy/1` ([`dd009-d9-v1.md`](dd009-d9-v1.md), section 2). `vlite-server` compiles it in and parses it (P1, `d9_readers/policy.rs`). D9 requires the candidate's retained `acceptor_policy` to equal the compiled bytes exactly, and only an `approved` policy authorizes. `deploy/azure-container-apps/ha/s8-acceptor-policy.ps1` derives it from the checkout, and its suite holds the committed bytes to that derivation.

## Bytes

The file is `C(policy)` in the restricted profile ([`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), "Canonical bytes and types"): printable ASCII, keys sorted ordinally, no whitespace, no BOM and no line ending at all, at most 64 KiB. These are also the bytes P1's parser requires: `serde_json`'s sorted output. The draft is 20,755 bytes.

## Fields

| Field | Source |
|---|---|
| `schema`, `domain`, `repository`, `acceptor`, `controls`, `locators` | Decision 41's frozen values, which P1's parser requires exactly. `controls` and `locators` are relative to the evidence prefix, which is empty for S8. |
| `resource_group_id` | The harness's S8 resource group, in P1's form: `/subscriptions/<lowercase GUID>/resourcegroups/<lowercase name>`. |
| `run_actor` | An approval input. `directory_id` is the run actor's Entra directory. `object_id_sha256` is the SHA-256 of the lowercase object ID's ASCII (decision 41, option (b)), so the object ID itself is never committed. A draft carries the all-zero GUID and hash. |
| `capacity.approved_records` | An approval input: the approved capacity records' SHA-256s, sorted and unique. A draft carries one all-zero hash. |
| `s7` | The `ha-azurite` job of `.github/workflows/ci.yml`, and S7a's required cases (decision 41 section 1.7), 117 at HA batch 52. They come from four sources: <ul><li>the `EXPECTED_TESTS` registries of `ha_disposable_writer_azurite` (97) and `ha_disposable_writer_admission` (15);</li><li>the `#[test]` functions of `authority_bootstrap_azurite` (2), which has no registry;</li><li>ci.yml's `HA_AZURITE_LIB_TESTS`, as target `lib` (3).</li></ul> Each of the three targets must be in `HA_AZURITE_TARGETS`. |
| `capabilities` | In decision 41's order. <ul><li>`s2-c` (S2): pending until S2's tests land, so the draft carries P1's placeholder case.</li><li>`s3-b2` (S3): every `#[test]` function of the two test modules that `backup_policy.rs` mounts (32), with S3's two residuals.</li><li>`cr-s4-1` (S5): S5's 21 named cases, each checked against a `#[test]` function in source, with S5's five residuals.</li></ul> Their jobs, `ha-s2-c`, `ha-s3-b2` and `ha-cr-s4-1`, are B-CI's. |

Every case list is sorted ordinally by target, then case. P1's parser requires that strictly ascending order.

## How it is held

- **In CI.** `s8-acceptor-policy.test.ps1` regenerates the policy from the checkout, with the committed file's own status and approval inputs, and requires the committed bytes exactly. So a change to a source list regenerates the policy in the same commit: a registry, the bootstrap target's tests, ci.yml's named lib tests or a mounted `s3-b2` module.
  - The suite also pins the lists' SHA-256s to the owners': S7a's `b3bf02db…` (117 cases), S3's `2a7d5d05…` (32) and S5's `138afb87…` (21). So no list changes silently. S7a's growth to 121 when item 9 lands is a deliberate change to the pin.
  - Run `pwsh -File deploy/azure-container-apps/ha/s8-acceptor-policy.test.ps1 -WritePolicy`. CI runs the suite under pwsh and Windows PowerShell 5.1.
- **Approval.** `New-VLiteS8AcceptorPolicy -Status approved -RunActor (ConvertTo-VLiteS8AcceptorRunActor <directory ID> <object ID>) -CapacityRecords <hashes>` refuses a placeholder run actor, record or case, and a job that isn't in ci.yml.
- **In the product.** P1's parser refuses everything else: an unknown or duplicate field, non-canonical bytes, an unordered list, and a constant that differs.

## What the derivation refuses

- a registry whose declared length isn't its entry count, or a second registry in the file;
- in a target's file or a mounted module, a `#[test]` that is gated by `cfg` or isn't a top-level plain function's: nested in a module, on the function's line, or separated from its `fn` by a comment;
- a target missing from `HA_AZURITE_TARGETS`, or a missing or malformed `HA_AZURITE_LIB_TESTS`;
- a duplicate case;
- a test module that isn't mounted exactly once as `#[cfg(test)] #[path = "<file>"] mod <name>;`, or that has no test;
- a named case with no plain, ungated `#[test]` function in its module's files;
- a source that is missing or isn't UTF-8.

## Not in it

- **The cases' run-time proof.** B-CI's jobs run the required cases, and W2 (P3) checks each one is `ok` in the retained raw log. A named case's full module path is proved by its job's exact count: `--exact` with a path that matches nothing runs nothing.
- **`s2-c`'s cases.** S2 sends them after its P2 tests land.

## Executed evidence

The draft (pwsh 7.6 and Windows PowerShell 5.1, at HA batch 52 with decision 41's documents):
- **green:** 66 checks on both shells. The generator reproduces S7a's 117 cases byte for byte (12,071 bytes, `b3bf02db…`), S3's 32 and S5's 21, and all 21 of S5's cases resolve in source.
- **red first:** against a stub module whose functions throw, the suite fails on both shells.
- **mutants:** 26, W01-W26, each run in its own process on both shells by the suite's `-Mutants` mode: all are killed, and the comment-only control W00 survives. They:
  - drop a registry's length check or its uniqueness;
  - stop refusing a gated test, or an irregular one in a target's file;
  - drop the targets check or the lib-path grammar;
  - sort by culture instead of ordinally;
  - admit a duplicate case, a module mounted twice or a module with no test;
  - drop the named-case lookup, or the rule that a lib case is a server module's;
  - hash the object ID without lowercasing it;
  - drop approval's placeholder checks for the run actor, a case or a capacity record, or its job check;
  - leave the records unsorted or admit duplicates;
  - drop the 64 KiB bound or the committed-bytes comparison;
  - keep the RG ID's `resourceGroups` spelling;
  - read CRLF sources unnormalized;
  - drop the bootstrap target's tests or the named lib tests;
  - read job names from outside `jobs:`.
