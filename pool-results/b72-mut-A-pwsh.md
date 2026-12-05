# External mutants: pwsh 7.6.10 at 26aec07edfa4251cf2b1660c92ffe6b74e569c2f (2026-12-05T12:03:15.2789177-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| LG01 | The dirty-checkout refusal removed | killed | 1 | 291.4 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG02 | An unverified state (dirty not a boolean) admitted | killed | 1 | 276.7 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG03 | The HEAD-is-the-candidate check removed | killed | 1 | 282.1 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG04 | The go read at local time instead of UTC | killed | 1 | 285.8 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG05 | The go read from another repository than the executing checkout | killed | 1 | 276.7 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG06 | The go read for a fixed mode, not the named one | killed | 1 | 278.8 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG07 | A refused check kept as passed | killed | 1 | 279.9 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG08 | A passed check made again on every request | killed | 1 | 279 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG09 | Postflight admitted as a go mode | killed | 1 | 280.5 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG10 | The live go's mode compared in any case | killed | 1 | 295.4 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG11 | The kept check never asks the go | killed | 1 | 283.5 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG12 | The default evidence sender built for a fixed mode | killed | 1 | 281.5 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG13 | The live run-actor probe asks az without its go | killed | 1 | 283 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| LG14 | A sender or runner built for a mode that has no go | killed | 1 | 299.4 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| B01 | The plain runner runs az | killed | 1 | 288.3 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| B02 | az recognized only in its exact case | killed | 1 | 280.5 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| I01 | The image runner runs az without its go | killed | 1 | 280.5 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |
| I02 | Phase 1 without a runner takes the plain runner | killed | 1 | 280.5 | The suite's checkout Q:/CopilotPool/worker-work-cpc-mahpa-z9s8k/65f8975140364fc19f568dd1ce89e531-a1/checkout is not the harness's |

MUTANTS=18 KILLED=18 CONTROLS_SURVIVED=0 OTHER=0
