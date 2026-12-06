# External mutants: pwsh 7.6.10 at bdea9bc04e2703d06790aacdfdac65609548b239 (2026-12-05T18:11:47.0683468-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| Q00 | Comment-only control (QDW, prefix C4) | survived (control) | 0 | 675.1 | qualify-disposable-writer: 2890 checks passed |
| LG08 | A passed check made again on every request | killed | 1 | 445 | The live check kept a refusal, or checked again after a pass |
| LG09 | Postflight admitted as a go mode | killed | 1 | 454.5 | Expected (?-i)\As8_go_refused: live: no go mode Postflight\z, got '' |
| LG10 | The live go's mode compared in any case | killed | 1 | 426.9 | Expected (?-i)\As8_go_refused: live: no go mode image\z, got '' |
| LG11 | The kept check never asks the go | killed | 1 | 442 | Expected (?-i)\As8_go_refused: fixture\z, got '' |
| LG12 | The default evidence sender built for a fixed mode | killed | 1 | 438.9 | Phase 2's default senders were not built for the mode and candidate given: log Image dddddddddddddddddddddddddddddddddddddddd &#124; evidence Rehearsal ddddddddddddddddddddddddddddddddddd |
| LG13 | The live run-actor probe asks az without its go | killed | 1 | 1370.4 | Expected (?-i)\As8_go_refused: live: no (go mode&#124;candidate), g |
| LG14 | A sender or runner built for a mode that has no go | killed | 1 | 451.3 | Expected (?-i)\As8_go_refused: live: no (go mode&#124;candidate), g |
| B01 | The plain runner runs az | killed | 1 | 442.7 | Expected (?-i)\As8_go_refused: live: az runs only through phase 1's go-checked runner \(New-VLiteS8ImageRunner\)\z, got '' |
| B02 | az recognized only in its exact case | killed | 1 | 438.6 | Expected (?-i)\As8_go_refused: live: az runs only through phase 1's go-checked runner \(New-VLiteS8ImageRunner\)\z, got '' |
| I01 | The image runner runs az without its go | killed | 1 | 432.8 | Expected (?-i)\As8_go_refused: fixture\z, got '' |
| I02 | Phase 1 without a runner takes the plain runner | killed | 1 | 432.5 | Phase 1 without a runner did not take the go-checked image runner: s8_go_refused: live: az runs only through phase 1's go-checked runner (New-VLiteS8ImageRunner) / |

MUTANTS=12 KILLED=11 CONTROLS_SURVIVED=1 OTHER=0
AZURE_CONFIG_DIR_EMPTY=True
