# External mutants: pwsh 7.6.10 at bdea9bc04e2703d06790aacdfdac65609548b239 (2026-12-05T16:37:46.6521554-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| Q00 | Comment-only control (QDW, prefix C4) | survived (control) | 0 | 628 | qualify-disposable-writer: 2890 checks passed |
| CW01 | Any cleanup refusal, not only export-missing, leads to the export | killed | 1 | 275.7 | CLI Cleanup refused otherwise: S8_REFUSED / qualification=INCOMPLETE / azureCalls=0 / reasons=["s8_cleanup_refused: export (s8_evidence_export_refused: token; and the run folder holds no complete export)"] / cleanup={"phase":"run","planSha256":"adcc7e97096205ac352e76cbf0ad36c8208974d42bd2b1591998476 |
| CW02 | processesStopped passed as observed without the operator | killed | 1 | 268.4 | CLI Cleanup refused otherwise: S8_REFUSED / qualification=INCOMPLETE / azureCalls=0 / reasons=["s8_cleanup_refused: attestation (handlesClosed: each is given only once it is checked)"] / cleanup={"phase":"run","planSha256":"f2978a8fe0562ef10e03130269ac41b4b8e2a0801e85acbb8b95e64f6641710a","runId":"1 |
| CW03 | handlesClosed passed as observed without the operator | killed | 1 | 256.4 | CLI Cleanup refused otherwise: S8_REFUSED / qualification=INCOMPLETE / azureCalls=0 / reasons=["s8_cleanup_refused: attestation (processesStopped: each is given only once it is checked)"] / cleanup={"phase":"run","planSha256":"979bc03364c2e240a94ad953739c414390468ec260599f5c2ffb7c1a36fc53e5","runId" |
| CW04 | The operator's -AttestAbsent dropped | killed | 1 | 381.4 | -Mode Cleanup (an absence of no open create) did not refuse first: |
| CW05 | Cleanup's requests not counted | killed | 1 | 380.1 | -Mode Cleanup did not settle phase 1's ACR: |
| CW06 | No fallback to the newest complete export when the exporter fails | killed | 1 | 587 | -Mode Cleanup took a failed exporter over a substituted export: s8_cleanup_refused: export (s8_evidence_export_refused: list; and the run folder holds no complete export) |
| CW07 | The caller's exporter not passed to cleanup | killed | 1 | 506.5 | -Mode Cleanup took a missing export: s8_cleanup_refused: export (s8_evidence_export_refused: token; and the run folder holds no complete export) |
| LW01 | Run never checks the W1b listing | killed | 1 | 236.9 | Run did not check the W1b listing: live campaign not authorized: it waits for the coordinator go (after S2c/S2d, S3 (d), S5 slice E with CR-S4-1, S6 wiring and S7); exclusive resource group write-use attestation required; no producer policy approval: the live run refuses at its start check (decision |
| LW02 | Every mode checks the W1b listing | killed | 1 | 232.7 | ValidateInputs refused valid inputs: s8_capacity_refused: listing: W1b at candidateSha is not approved |
| LW03 | The listing read in the input folder, not the checkout | killed | 1 | 236.2 | Run did not check the W1b listing: live campaign not authorized: it waits for the coordinator go (after S2c/S2d, S3 (d), S5 slice E with CR-S4-1, S6 wiring and S7); exclusive resource group write-use attestation required; no producer policy approval: the live run refuses at its start check (decision |
| LW04 | The listing's refusal dropped | killed | 1 | 236.6 | Run did not check the W1b listing: live campaign not authorized: it waits for the coordinator go (after S2c/S2d, S3 (d), S5 slice E with CR-S4-1, S6 wiring and S7); exclusive resource group write-use attestation required; no producer policy approval: the live run refuses at its start check (decision |

MUTANTS=12 KILLED=11 CONTROLS_SURVIVED=1 OTHER=0
AZURE_CONFIG_DIR_EMPTY=True
