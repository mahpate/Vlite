# S2 capacity mutants: s2-cap-pb

HEAD 2bf00de76c968f2cbb24f9a54ac9a62d39110ba8, CPC-mahpa-Z9S8K, pwsh 7.6.10, 3 lanes, 2026-12-05T07:54:46.6693553-08:00 to 2026-12-05T08:22:33.7554083-08:00.

| Job | Id | Result | Seconds | Killer |
|---|---|---|---|---|
| 01-q-MQ01.L1 | MQ01 | killed | 1150.8 | Expected drv's own job starts its capacity probe only before any writer or gateway exists \(section 8, F2d ruling 3\), got 'the request reached the transport' |
| 03-q-MQ03.L3 | MQ03 | killed | 398.7 | Expected (?-i)\Ano\ producer\ policy\ approval:\ the\ foundation\ is\ not\ produced\z, got 'ledger write records an execution without a driver step, a request step's request or drv's own capacity probe' |
| 05-q-MQ05.L2 | MQ05 | killed | 523.1 | Expected (?-i)\Adrv's\ capacity\ probe\ did\ not\ end\ Succeeded\ within\ drv's\ replicaTimeout\ plus\ 300\ s\ \(section\ 8,\ F2d\ ruling\ 3\);\ its\ output\ is\ not\ read,\ and\ phase\ 2\ stops\ before\ any\ writer\ exists\z, got 'the seed step's execution did not end Succeeded: drv archive grants not yet effective, or another seed-publish failure, since its output is never read |
| 07-q-MQ07.L3 | MQ07 | killed | 374.6 | Expected (?-i)\As8_capacity_refused:\ budget\ volume\ fit\z, got '' |
| 09-q-MQ09.L2 | MQ09 | killed | 366.8 | Expected (?-i)\Ano\ live\ or\ refusal\ row\ that\ runs\ w0\ is\ budgeted,\ so\ the\ capacity\ record\ bounds\ no\ writer\ \(section\ 8\);\ phase\ 2\ stops\ before\ any\ writer\ exists\z, got '' |
| 11-q-MQ10b.L3 | MQ10b | killed | 184.2 | Validation admitted a w0 row without its terms: no live or refusal row that runs w0 is budgeted, so the capacity record bounds no writer (section 8); phase 2 stops before any writer exists |
| 13-q-MQ12.L2 | MQ12 | killed | 167.8 | Manifest mutation admitted: w0 without its capacity file |
| 15-q-MQ14.L3 | MQ14 | killed | 5.8 | no live or refusal row that runs w0 is budgeted, so the capacity record bounds no writer (section 8); phase 2 stops before any writer exists |
| 17-q-MQ16.L3 | MQ16 | killed | 370.4 | Section 8: capacity object 0 is not retained create-only as its exact bytes |
| 19-q-MP02.L2 | MP02 | killed | 210.8 | Plan refused valid inputs: the command list starts beyond the run's driver step jobs: POST /subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/jobs/vha-s8-123456abcdef-drv/start?api-version=2024-03-01 |
| 21-r-MR01.L1 | MR01 | killed | 179.1 | Manifest mutation admitted: a capacity record one byte short of the binding row |
| 23-r-MR03.L2 | MR03 | killed | 5.6 | no live or refusal row that runs w0 is budgeted, so the capacity record bounds no writer (section 8); phase 2 stops before any writer exists |
| 25-r-MR05.L2 | MR05 | killed | 6.2 | limits.activeSeconds must be at most 28800, the window the scenario table's capacity terms charge one writer attempt for (section 8) |
| 27-r-MR07.L2 | MR07 | killed | 185.7 | Manifest mutation admitted: checkpoints a second more often than every 5 min |
| 29-r-MR09.L1 | MR09 | killed | 190.2 | Manifest mutation admitted: a checkpoint interval beyond the product's |
| 31-r-MR11.L3 | MR11 | killed | 18.6 | archive policy without the fields the product defaults refused: archive policy needs interval_secs of at least 3600 and archive.interval_secs of at least 300, the intervals the scenario table's capacity terms are counted at (section 8) |
| 33-r-MR13.L3 | MR13 | killed | 210.8 | backup_policy.rs's interval defaults or maxima are no longer the ones the capacity rows ruling reads |
| 35-r-MR15.L2 | MR15 | killed | 188.7 | Manifest mutation admitted: a checkpoint interval beyond the product's |
| 37-z-MZ00.L1 | MZ00 | SURVIVED | 9.8 |  |
| 39-z-MZ02.L1 | MZ02 | killed | 1.7 | The capacity window or intervals changed: recompute the rows (readiness section 8) for the coordinator's ruling |
| 41-z-MZ04.L1 | MZ04 | killed | 1.8 | A row's capacity terms are not Measure-VLiteS8CapacityBudget's names, in order |
| 43-z-MZ06.L1 | MZ06 | killed | 1.8 | The rows' capacity terms are not the ruling's: S8-01={"checkpoints":95,"failedAppends":0,"retainedSpools":1,"snapshots":9} S8-02={"checkpoints":96,"failedAppends":0,"retainedSpools":1,"snapshots":9} S8-03={"checkpoints":96,"failedAppends":0,"retainedSpools":1,"snapshots":9} S8-03-authority-missing={"checkpoints":0,"failedAppends":0,"retainedSpools":0,"snapshots":0} |
| 45-z-MZ08.L1 | MZ08 | killed | 5.6 | Scenario mutation 'a negative term': expected runs w0, so it declares its capacity terms, got '' |
| 47-z-MZ10.L1 | MZ10 | killed | 5.5 | Scenario mutation 'a w0 row with another term': expected runs w0, so it declares its capacity terms, got '' |
| 49-k-MK00.L1 | MK00 | SURVIVED | 25.1 |  |
| 51-l-ML00.L3 | ML00 | SURVIVED | 12.5 |  |
| 53-l-ML40.L1 | ML40 | killed | 6.4 | Expected line-count, got '' |
| 55-l-ML42.L3 | ML42 | killed | 5.9 | Expected line, got '' |
| 57-l-ML44.L1 | ML44 | killed | 6.3 | a late first body did not poll on to the probe line |
| 59-l-ML46.L3 | ML46 | killed | 6.2 | Expected foreign, got '' |
| 61-l-ML48.L1 | ML48 | killed | 5.1 | the probe's query text is pinned: the execution's rows with no marker filter |
| 63-t-MT00.L3 | MT00 | SURVIVED | 3.1 |  |
| 65-t-MT02.L3 | MT02 | killed | 1.5 | Expected refusal /16384-byte/; received: |

TOTAL jobs=33 ran=33 killed=29 not_killed=4
