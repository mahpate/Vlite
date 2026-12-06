# External mutants: pwsh 7.6.10 at bdea9bc04e2703d06790aacdfdac65609548b239 (2026-12-05T16:37:25.9500560-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| PI00 | Comment-only control (QDW, Image prefix) | survived (control) | 0 | 610.7 | qualify-disposable-writer: 2500 checks passed |
| PI01 | Image takes the manifest's directory unadmitted | killed | 1 | 608.8 | Image with an ordinary folder did not refuse after its go and before any call or file: s8_image_refused: the ledger is not a file directly in the run's private folder (ruling 11) |
| PI02 | Image admits a private folder of any run ID | killed | 1 | 600.1 | Image with another run's private folder did not refuse after its go and before any call or file: s8_image_refused: the ledger is not a file directly in the run's private folder (ruling 11) |
| PI03 | Image's ledger not admitted | killed | 1 | 593.9 | Image with a ledger outside the folder did not refuse after its go and before any call or file: baseline requires exactly the seven decision-20(e) originals |
| PI04 | Image's baseline not admitted | killed | 1 | 585 | Image with a baseline outside the folder did not refuse after its go and before any call or file: baseline requires exactly the seven decision-20(e) originals |
| PI05 | Image's receipt not admitted | killed | 1 | 586.9 | Image with a receipt outside the folder did not refuse after its go and before any call or file: baseline requires exactly the seven decision-20(e) originals |
| PI06 | Image's help not admitted | killed | 1 | 589.2 | Image with a help file outside the folder did not refuse after its go and before any call or file: baseline requires exactly the seven decision-20(e) originals |

MUTANTS=7 KILLED=6 CONTROLS_SURVIVED=1 OTHER=0
AZURE_CONFIG_DIR_EMPTY=True
