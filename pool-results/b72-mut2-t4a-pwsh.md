# External mutants: pwsh 7.6.10 at 8a45ac5eeb009347365300a760a997a3fc9fde52 (2026-12-05T13:25:11.0655758-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| A00 | Comment-only control (ARM sender) | survived (control) | 0 | 43.8 | s8-arm-transport: 1009 checks passed |
| GT01 | No gate before the quota read | killed | 1 | 655.3 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, provision@40,0,1, apps@130,0,1, probe@136,0,1, w0@144,0,2, gw@150,0,2, evidence@156,0,2, seed@156,27,2, seed-start@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT02 | No gate before drv's probe start | killed | 1 | 653 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, capacity@39,0,1, provision@40,0,1, apps@130,0,1, w0@144,0,2, gw@150,0,2, evidence@156,0,2, seed@156,27,2, seed-start@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT03 | No gate before w0's and gw's creates | killed | 1 | 636 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, capacity@39,0,1, provision@40,0,1, apps@130,0,1, probe@136,0,1, evidence@156,0,2, seed@156,27,2, seed-start@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT04 | No gate at the seed's start | killed | 1 | 640.7 | Phase 2 ran its gates otherwise: start@21,0,0, preflight@36,0,0, capacity@39,0,1, provision@40,0,1, apps@130,0,1, probe@136,0,1, w0@144,0,2, gw@150,0,2, evidence@156,0,2, seed@156,27,2, binding@177,27,2, control@198,31,3, requestJobs@219,31,3, checkpoint@303,31,3 |
| GT05 | The seed-start gate before drv's grants' wait | killed | 1 | 637 | The seed gates are not either side of drv's grants' wait: binding,control,requestJobs,checkpoint |
| A01 | The sender sends without its gate | killed | 1 | 46 | Expected \As8_arm_refused: a read-and-delete sender sends no PUT\z, got 'fixture: the token was asked for' |
| A02 | A read-and-delete sender sends any method | killed | 1 | 38.4 | Expected \As8_arm_refused: a read-and-delete sender sends no PUT\z, got 'fixture: the token was asked for' |
| A03 | A sender built with both uses, or neither | killed | 1 | 37.8 | Expected \As8_arm_refused: a live ARM sender is built either -GoMode or -ReadDelete\z, got 's8_go_refused: live: no go mode ' |
| A04 | A go-mode sender's gate never checks the go | killed | 1 | 38.6 | Expected \As8_go_refused: fixture\z, got 'fixture: the token was asked for' |
| A05 | A read-and-delete sender admits GET in any case | killed | 1 | 38.7 | Expected \As8_arm_refused: a read-and-delete sender sends no get\z, got 'fixture: the token was asked for' |

MUTANTS=11 KILLED=10 CONTROLS_SURVIVED=1 OTHER=0
