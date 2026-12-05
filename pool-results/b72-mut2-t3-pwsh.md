# External mutants: pwsh 7.6.10 at 8a45ac5eeb009347365300a760a997a3fc9fde52 (2026-12-05T13:37:19.0872662-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| Q00 | Comment-only control (QDW, prefix C4) | survived (control) | 0 | 628 | qualify-disposable-writer: 2890 checks passed |
| CW01 | Any cleanup refusal, not only export-missing, leads to the export | killed | 1 | 274.9 | The directory is not empty. : 'C:\Users\mahpate\AppData\Local\Temp\vlite-s8-inputs-a8fc8388f12d4bac8a9362c234c2398d'. |
| CW02 | processesStopped passed as observed without the operator | killed | 1 | 256.9 | CLI Cleanup refused otherwise: S8_REFUSED / qualification=INCOMPLETE / azureCalls=0 / reasons=["s8_cleanup_refused: attestation (handlesClosed: each is given only once it is checked)"] / cleanup={"phase":"run","planSha256":"0145f03d423a397cdc54dafbb3688923e9f7bccf5a060a08d54977a6ee0e4e02","runId":"1 |
| CW03 | handlesClosed passed as observed without the operator | killed | 1 | 257.8 | CLI Cleanup refused otherwise: S8_REFUSED / qualification=INCOMPLETE / azureCalls=0 / reasons=["s8_cleanup_refused: attestation (processesStopped: each is given only once it is checked)"] / cleanup={"phase":"run","planSha256":"3b0d8859ee27ddbc0f89516aa0055bc5ea102d53db208626998db489a1bb1072","runId" |
| CW04 | The operator's -AttestAbsent dropped | killed | 1 | 394.3 | -Mode Cleanup (an absence of no open create) did not refuse first: |
| CW05 | Cleanup's requests not counted | killed | 1 | 378.6 | -Mode Cleanup did not settle phase 1's ACR: |
| CW06 | No fallback to the newest complete export when the exporter fails | killed | 1 | 576.3 | -Mode Cleanup took a failed exporter over a substituted export: s8_cleanup_refused: export (s8_evidence_export_refused: list; and the run folder holds no complete export) |
| CW07 | The caller's exporter not passed to cleanup | killed | 1 | 502.6 | The process cannot access the file 'C:\Users\mahpate\AppData\Local\Temp\vlite-s8-foreign-641f2bbb6e9f4406bfa771209101c60f' because it is being used by another process. |
| LW01 | Run never checks the W1b listing | killed | 1 | 248.1 | Run did not check the W1b listing: live campaign not authorized: it waits for the coordinator go (after S2c/S2d, S3 (d), S5 slice E with CR-S4-1, S6 wiring and S7); exclusive resource group write-use attestation required; no producer policy approval: the live run refuses at its start check (decision |
| LW02 | Every mode checks the W1b listing | killed | 1 | 232.9 | ValidateInputs refused valid inputs: s8_capacity_refused: listing: W1b at candidateSha is not approved |
| LW03 | The listing read in the input folder, not the checkout | killed | 1 | 234.4 | Run did not check the W1b listing: live campaign not authorized: it waits for the coordinator go (after S2c/S2d, S3 (d), S5 slice E with CR-S4-1, S6 wiring and S7); exclusive resource group write-use attestation required; no producer policy approval: the live run refuses at its start check (decision |
| LW04 | The listing's refusal dropped | killed | 1 | 235.8 | Run did not check the W1b listing: live campaign not authorized: it waits for the coordinator go (after S2c/S2d, S3 (d), S5 slice E with CR-S4-1, S6 wiring and S7); exclusive resource group write-use attestation required; no producer policy approval: the live run refuses at its start check (decision |

MUTANTS=12 KILLED=11 CONTROLS_SURVIVED=1 OTHER=0
