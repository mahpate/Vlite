# S2 capacity mutants: s2-cap-pa

HEAD 2bf00de76c968f2cbb24f9a54ac9a62d39110ba8, CPC-mahpa-46PSC, pwsh 7.6.10, 3 lanes, 2026-12-05T07:57:21.1578401-08:00 to 2026-12-05T08:54:32.9809992-08:00.

| Job | Id | Result | Seconds | Killer |
|---|---|---|---|---|
| 00-q-MQ00.L1 | MQ00 | SURVIVED | 1459.6 |  |
| 02-q-MQ02.L3 | MQ02 | killed | 575.7 | Expected (?-i)\Ano\ producer\ policy\ approval:\ the\ foundation\ is\ not\ produced\z, got 'drv's capacity probe job vha-s8-123456abcdef-drv's start is Unknown (only a driver step job, a request step's job or drv's own job for its capacity probe is started or read by execution); it is never replayed, and phase 2 stops before any writer exists' |
| 04-q-MQ04.L2 | MQ04 | killed | 596.1 | Phase 2 ledgered another order than the planned one (import, D2 creates, drv, w0, gw, the seed, binding and control step jobs, then the 14 request steps' jobs: 41 operations) |
| 06-q-MQ06.L3 | MQ06 | killed | 559.4 | Expected (?-i)\Ano\ producer\ policy\ approval:\ the\ foundation\ is\ not\ produced\z, got 'drv's capacity probe job vha-s8-123456abcdef-drv's start is Unknown (a start needs its confirmed step job with a flushed Dispatched start and no execution yet); it is never replayed, and phase 2 stops before any writer exists' |
| 08-q-MQ08.L2 | MQ08 | killed | 567.6 | Expected (?-i)\As8_capacity_refused:\ writer\ row\ budget\z, got '' |
| 10-q-MQ10.L3 | MQ10 | killed | 576.7 | Expected (?-i)\Aa\ live\ or\ refusal\ row\ that\ runs\ w0\ declares\ no\ capacity\ terms\ \(S,\ planned\ snapshots\ and\ checkpoints\ and\ failed\ appends,\ section\ 8\),\ so\ no\ capacity\ budget\ exists\ and\ none\ is\ assumed;\ no\ writer\ is\ created\z, got '' |
| 12-q-MQ11.L2 | MQ11 | killed | 300.8 | Manifest mutation admitted: probe on fewer vCPUs |
| 14-q-MQ13.L1 | MQ13 | killed | 563.5 | Expected (?-i)\Ano\ producer\ policy\ approval:\ the\ foundation\ is\ not\ produced\z, got 'the capacity evidence does not read back as the SHA-256 phase 2 generated it with (section 8); phase 2 stops' |
| 16-q-MQ15.L2 | MQ15 | killed | 577.2 | Expected (?-i)\As8_capacity_refused:\ measurement\ binary\ binding\z, got '' |
| 18-q-MP01.L3 | MP01 | killed | 642.6 | Phase 2's ARM requests differ from its command list: GET /subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/resources?api-version=2021-04-01 GET /subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups?api-version=2021-04-01 GET |
| 20-q-MS01.L1 | MS01 | killed | 407.9 | Expected (?-i)\Aw0's\ writer-image\ capacity\ file\ does\ not\ exist\ yet:\ phase\ 2\ generates\ it\ from\ drv's\ probe,\ and\ no\ writer\ is\ created\ before\ it\ \(dd009-s8-readiness\.md\ section\ 8,\ F2d\ ruling\ 3\)\z, got '' |
| 22-r-MR02.L2 | MR02 | killed | 322.4 | Validation admitted no writer row: |
| 24-r-MR04.L3 | MR04 | killed | 333.5 | Manifest mutation admitted: an active window a second beyond 8 h |
| 26-r-MR06.L2 | MR06 | killed | 329.5 | Manifest mutation admitted: snapshots a second more often than hourly |
| 28-r-MR08.L1 | MR08 | killed | 332.9 | Manifest mutation admitted: a snapshot interval beyond the product's |
| 30-r-MR10.L3 | MR10 | killed | 25.3 | archive policy without the fields the product defaults refused: archive policy needs interval_secs of at least 3600 and archive.interval_secs of at least 300, the intervals the scenario table's capacity terms are counted at (section 8) |
| 32-r-MR12.L2 | MR12 | killed | 365.6 | backup_policy.rs's interval defaults or maxima are no longer the ones the capacity rows ruling reads |
| 34-r-MR14.L3 | MR14 | killed | 324.2 | Manifest mutation admitted: a snapshot interval beyond the product's |
| 36-r-MR16.L1 | MR16 | killed | 656 | Expected (?-i)\Aa\ live\ or\ refusal\ row\ that\ runs\ w0\ declares\ no\ capacity\ terms\ \(S,\ planned\ snapshots\ and\ checkpoints\ and\ failed\ appends,\ section\ 8\),\ so\ no\ capacity\ budget\ exists\ and\ none\ is\ assumed;\ no\ writer\ is\ created\z, got 'phase 2 needs the run ACR from phase 1' |
| 38-z-MZ01.L3 | MZ01 | killed | 2.4 | The capacity window or intervals changed: recompute the rows (readiness section 8) for the coordinator's ruling |
| 40-z-MZ03.L3 | MZ03 | killed | 2.2 | The capacity window or intervals changed: recompute the rows (readiness section 8) for the coordinator's ruling |
| 42-z-MZ05.L3 | MZ05 | killed | 2.2 | The rows' capacity terms are not the ruling's: S8-01={"checkpoints":96,"failedAppends":0,"retainedSpools":1,"snapshots":9} S8-02={"checkpoints":96,"failedAppends":0,"retainedSpools":1,"snapshots":9} S8-03={"checkpoints":96,"failedAppends":0,"retainedSpools":1,"snapshots":9} S8-03-authority-missing={"checkpoints":96,"failedAppends":0,"retainedSpools":1,"snapshots":9} |
| 44-z-MZ07.L3 | MZ07 | killed | 11.6 | Scenario mutation 'terms on a live row without w0': expected runs no live w0 step, so it declares no capacity terms, got '' |
| 46-z-MZ09.L3 | MZ09 | killed | 10.6 | Scenario mutation 'a term that is text': expected runs w0, so it declares its capacity terms, got '' |
| 48-z-MZ11.L2 | MZ11 | SURVIVED | 11.2 |  |
| 50-k-MK01.L3 | MK01 | killed | 17.4 |  |
| 52-l-ML39.L2 | ML39 | killed | 6.9 | s8_log_refused: line |
| 54-l-ML41.L2 | ML41 | killed | 7 | Expected line, got '' |
| 56-l-ML43.L2 | ML43 | killed | 6.7 | the probe read is not Pending after exactly 60 GETs and 59 waits, keeping the last response |
| 58-l-ML45.L3 | ML45 | killed | 6.2 | the probe line is not found on its third GET |
| 60-l-ML47.L2 | ML47 | killed | 6.4 | the probe line is not found on its first GET, the pinned URL |
| 62-l-ML49.L3 | ML49 | killed | 6.5 | response body not read before its deadline |
| 64-t-MT01.L2 | MT01 | killed | 1.6 | Writer Secrets must contain only that role's explicit generation-suffixed projections; extra secrets (including admin credentials) are prohibited. |

TOTAL jobs=33 ran=33 killed=31 not_killed=2
