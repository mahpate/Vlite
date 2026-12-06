# External mutants: pwsh 7.6.10 at bdea9bc04e2703d06790aacdfdac65609548b239 (2026-12-05T18:01:00.3727984-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| Q00 | Comment-only control (QDW, prefix C4) | survived (control) | 0 | 845.2 | qualify-disposable-writer: 2890 checks passed |
| LG01 | The dirty-checkout refusal removed | killed | 1 | 602.9 | Expected (?-i)\As8_go_refused: live: the executing checkout is dirty or unverified\z, got '' |
| LG02 | An unverified state (dirty not a boolean) admitted | killed | 1 | 598.8 | Expected (?-i)\As8_go_refused: live: the executing checkout is dirty or unverified\z, got '' |
| LG03 | The HEAD-is-the-candidate check removed | killed | 1 | 596.6 | Expected (?-i)\As8_go_refused: live: the executing checkout's HEAD is not the candidate\z, got '' |
| LG04 | The go read at local time instead of UTC | killed | 1 | 589.1 | The live go did not ask the go record for the checkout's HEAD, the mode, this checkout and the real UTC clock |
| LG05 | The go read from another repository than the executing checkout | killed | 1 | 596.5 | The live go did not ask the go record for the checkout's HEAD, the mode, this checkout and the real UTC clock |
| LG06 | The go read for a fixed mode, not the named one | killed | 1 | 596.5 | The live go did not ask the go record for the checkout's HEAD, the mode, this checkout and the real UTC clock |
| LG07 | A refused check kept as passed | killed | 1 | 586.6 | Expected (?-i)\As8_go_refused: fixture\z, got '' |

MUTANTS=8 KILLED=7 CONTROLS_SURVIVED=1 OTHER=0
AZURE_CONFIG_DIR_EMPTY=True
