# W7a: canonical image receipt v3

Implemented decision 41 W7 offline, without commits, pushes, branch switches, Azure calls, network access or new dependencies.

## Changes and rationale

- Phase 1 writes `vlite.s8-image-receipt/3`: the existing 19 fields plus `binary_sha256` and `binary_run_id`. The shared receipt serializer rejects strings/keys outside printable ASCII or over 4096 bytes, and rejects non-string scalars. It emits canonical UTF-8 bytes without BOM or trailing LF.
- The image build now writes the hash task create-new, without BOM, beside the candidate worktree. It calls `Get-VLiteS8BinaryHashTask` with the registry's readback **digest**, then runs `az acr run` and `az acr task logs` through the injected runner and `Invoke-VLiteS8BuildStep`. The hash run ID must have the required grammar and differ ordinally from the build run ID.
- The task and both hash commands remain inside the existing build `try/finally`. This deliberately reuses its fresh temporary directory and cleanup boundary, including every hash failure. Raw log stdout is retained because `Invoke-VLiteS8BuildStep` trims text: trimming must not admit space-prefixed/suffixed markers. Status is checked ordinally before the existing binary-hash reader.
- Phase 2 requires all 21 v3 fields, the two new grammars and distinct run IDs. Both receipt-read surfaces use `Read-VLiteS8RecordJson`, which now requires exact ordinal equality between the raw receipt text and its canonical re-encoding. BOM, trailing LF, whitespace and reordered keys refuse.
- Plan prints both hash commands. Scope admits them only in the image plan for the exact run ACR and S8 subscription; foreign registries, absent/wrong subscriptions and phase 2 refuse.
- Added the literal capacity dot-source and updated the exact producer closure pin. Checked that `s8-capacity.ps1` itself loads no other code. Regenerated W1a using the policy suite, not by hand. Updated the readiness document and entry/image headers.

## Red-first evidence

Extended the qualification suite before changing production code. Ran on both shells:

```powershell
pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File deploy\azure-container-apps\ha\qualify-disposable-writer.test.ps1
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File deploy\azure-container-apps\ha\qualify-disposable-writer.test.ps1
```

Both exited **1** at the new assertion: `W7 golden receipt differs from the 21-field v3 vector`. This was against the unchanged v2 production implementation; the suite is fail-fast, so subsequent new checks did not execute in that red run.

## Green evidence

Shells: PowerShell **7.6.10**, Windows PowerShell **5.1.26100.9711**. Every suite invocation used `-NoProfile -NonInteractive -ExecutionPolicy Bypass -File`.

| Suite / selection | pwsh 7 | Windows PowerShell 5.1 |
|---|---:|---:|
| `qualify-disposable-writer.test.ps1` (final full suite) | 2789 passed | 2789 passed |
| Same suite, `-W7Only` | 27 passed | 27 passed |
| Same suite, `-W7Mutants` | 38 passed | 38 passed |
| `s8-producer-policy.test.ps1` | 149 passed | 149 passed |
| `s8-capacity.test.ps1` | 631 checks, 0 failed | 631 checks, 0 failed |

`-WritePolicy` also passed with 149 checks on pwsh after the final code/test edits. Default policy verification then passed on both shells.

The golden check constructs `New-VLiteS8ImageReceipt` from the supplied fixture and compares both canonical text and the shared phase-1 writer bytes to `pool-briefs/w7-receipt-v3-golden.json`: **1183 bytes**, SHA-256 **c334a61f7621d7fc5adfe685a678628de291f48ee89a1f15258762a26e1c050e**.

Full coverage includes the four-command Azure sequence, exact digest task text/encoding/location, actual receipt bytes, v2 and malformed/missing/extra fields, all four noncanonical file forms, hash status/log/run-ID/exit failures, and worktree cleanup with no receipt on each hash refusal. Extra cases cover invisible characters in status/scope and leading/trailing spaces on markers.

The initial post-implementation full runs encountered the pre-existing checkout identity assertion because this worker exposes the same checkout through a `C:` alias and canonical `Q:` path. Reran from the canonical checkout path without changing that assertion. Both final full runs above passed there.

## Mutation evidence

Reproduce with either shell and the standard flags above, appending `-W7Mutants`. The engine creates a local, offline scratch Git clone under `[IO.Path]::GetTempPath()`, overlays the current scripts, mutates only that copy, runs the focused behavioural selection in a child of the same shell, restores the scratch source and removes the clone. The working checkout is never mutated. All kills below were runtime/assertion failures, not parse errors.

| ID | Target | Change / deciding failure | pwsh 7 | 5.1 |
|---|---|---|---|---|
| M00 | `s8-image.ps1` | Append comment only | Survived | Survived |
| M01 | `s8-image.ps1` | Emit schema v2; golden receipt differs | Killed | Killed |
| M02 | `s8-image.ps1` | Replace binary SHA with zeros; golden receipt differs | Killed | Killed |
| M03 | `s8-image.ps1` | Append LF to writer bytes; golden writer bytes differ | Killed | Killed |
| M04 | `s8-image.ps1` | Remove ASCII/length refusal; expected restricted-profile refusal absent | Killed | Killed |
| M05 | `qualify-disposable-writer.ps1` | Drop canonical text comparison; expected noncanonical-file refusal absent | Killed | Killed |
| M06 | `qualify-disposable-writer.ps1` | Drop binary/build run inequality; expected run-ID refusal absent | Killed | Killed |
| M07 | `s8-image.ps1` | Hash against tag instead of digest; runtime digest-grammar refusal on happy path | Killed | Killed |
| M08 | `s8-plan-commands.ps1` | Remove hash-command image-phase gate; expected phase-2 scope refusal absent | Killed | Killed |
| M09 | `s8-image.ps1` | Bypass status guard and pass Succeeded to reader; expected failed-status refusal absent | Killed | Killed |
| M10 | `s8-image.ps1` | Trim captured raw logs; expected whitespace-marker refusal absent | Killed | Killed |

## W1a and remaining limits

Regenerated `src/server/tenant_provisioning/d9_readers/s8-producer-policy.json`:

- Byte length: **5514**
- SHA-256: **96473999aa0d86b2a2995759dccb13e9a9cbde2f841c81451141edcad8755ce9**
- Producer closure: ten scripts, including `s8-capacity.ps1`.

No requested offline check was blocked or omitted. Live Azure/network validation was intentionally not run, as prohibited by the brief. Changes are left uncommitted for collection.
