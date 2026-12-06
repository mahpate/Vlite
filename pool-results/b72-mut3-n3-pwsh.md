# External mutants: pwsh 7.6.10 at bdea9bc04e2703d06790aacdfdac65609548b239 (2026-12-05T16:22:32.6334083-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| Q00 | Comment-only control (QDW, prefix C4) | survived (control) | 0 | 686.1 | qualify-disposable-writer: 2890 checks passed |
| A00 | Comment-only control (ARM sender) | survived (control) | 0 | 42.9 | s8-arm-transport: 1013 checks passed |
| GT01 | No gate before the quota read | killed | 1 | 467.5 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, provision@40,0,1, apps@130,0,1, probe@136,0,1, w0@144,0,2, gw@150,0,2, evidence@156,0,2, seed@156,27,2, seed-start@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT02 | No gate before drv's probe start | killed | 1 | 468.3 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, capacity@39,0,1, provision@40,0,1, apps@130,0,1, w0@144,0,2, gw@150,0,2, evidence@156,0,2, seed@156,27,2, seed-start@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT03 | No gate before w0's and gw's creates | killed | 1 | 481.7 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, capacity@39,0,1, provision@40,0,1, apps@130,0,1, probe@136,0,1, evidence@156,0,2, seed@156,27,2, seed-start@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT04 | No gate at the seed's start | killed | 1 | 482.8 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, capacity@39,0,1, provision@40,0,1, apps@130,0,1, probe@136,0,1, w0@144,0,2, gw@150,0,2, evidence@156,0,2, seed@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT05 | The seed-start gate before drv's grants' wait | killed | 1 | 469.4 | The seed gates are not either side of drv's grants' wait: binding,control,requestJobs,checkpoint |
| A01 | The sender sends without its gate | killed | 1 | 41.4 | Expected \As8_arm_refused: a read-and-delete sender sends no PUT\z, got 'fixture: the token was asked for' |
| A02 | A read-and-delete sender sends any method | killed | 1 | 36.3 | Expected \As8_arm_refused: a read-and-delete sender sends no PUT\z, got 'fixture: the token was asked for' |
| A03 | A sender built with both uses, or neither | killed | 1 | 36.3 | Expected \As8_arm_refused: a live ARM sender is built either -GoMode or -ReadDelete\z, got 's8_go_refused: live: no go mode ' |
| A04 | A go-mode sender's gate never checks the go | killed | 1 | 36.3 | Expected \As8_go_refused: fixture\z, got 'fixture: the token was asked for' |
| A05 | A read-and-delete sender admits GET in any case | killed | 1 | 35.9 | Expected \As8_arm_refused: a read-and-delete sender sends no get\z, got 'fixture: the token was asked for' |

MUTANTS=12 KILLED=10 CONTROLS_SURVIVED=2 OTHER=0
AZURE_CONFIG_DIR_EMPTY=True
