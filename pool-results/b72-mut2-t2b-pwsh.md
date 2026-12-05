# External mutants: pwsh 7.6.10 at 8a45ac5eeb009347365300a760a997a3fc9fde52 (2026-12-05T15:10:27.2592667-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| LG08 | A passed check made again on every request | killed | 1 | 372.8 | The live check kept a refusal, or checked again after a pass |
| LG09 | Postflight admitted as a go mode | killed | 1 | 371.4 | Expected (?-i)\As8_go_refused: live: no go mode Postflight\z, got '' |
| LG10 | The live go's mode compared in any case | killed | 1 | 372.9 | Expected (?-i)\As8_go_refused: live: no go mode image\z, got '' |
| LG11 | The kept check never asks the go | killed | 1 | 383 | Expected (?-i)\As8_go_refused: fixture\z, got '' |
| LG12 | The default evidence sender built for a fixed mode | killed | 1 | 379.2 | Phase 2's default senders were not built for the mode and candidate given: log Image dddddddddddddddddddddddddddddddddddddddd &#124; evidence Rehearsal ddddddddddddddddddddddddddddddddddd |
| LG13 | The live run-actor probe asks az without its go | killed | 1 | 1374 | Expected (?-i)\As8_go_refused: live: no (go mode&#124;candidate), g |
| LG14 | A sender or runner built for a mode that has no go | killed | 1 | 389.5 | Expected (?-i)\As8_go_refused: live: no (go mode&#124;candidate), g |
| B01 | The plain runner runs az | killed | 1 | 370.5 | Expected (?-i)\As8_go_refused: live: az runs only through phase 1's go-checked runner \(New-VLiteS8ImageRunner\)\z, got '' |
| B02 | az recognized only in its exact case | killed | 1 | 372.6 | Expected (?-i)\As8_go_refused: live: az runs only through phase 1's go-checked runner \(New-VLiteS8ImageRunner\)\z, got '' |
| I01 | The image runner runs az without its go | killed | 1 | 372.2 | Expected (?-i)\As8_go_refused: fixture\z, got '' |
| I02 | Phase 1 without a runner takes the plain runner | killed | 1 | 373.9 | Phase 1 without a runner did not take the go-checked image runner: git worktree add failed (exit 128); the run refuses: Updating files: 100% (1587/1587) &#124; Updating files: 100% (1587/1587), done. &#124; fatal: Could not reset index file to revision |

MUTANTS=11 KILLED=11 CONTROLS_SURVIVED=0 OTHER=0
