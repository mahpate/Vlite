# External mutants: pwsh 7.6.10 at 8a45ac5eeb009347365300a760a997a3fc9fde52 (2026-12-05T14:46:20.2574229-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| PC00 | Comment-only control (s8-plan-commands, prefix C5) | survived (control) | 0 | 855 | qualify-disposable-writer: 3037 checks passed |
| PC01 | Plan lists the imported registry's probes | killed | 1 | 407.9 | Plan refused valid inputs: the command list probes beyond the run's planned probe targets: PUT /subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.ContainerRegistry/registries/vhas8123456abcdefacr?api-version=2023-07-01 |
| PC02 | The scope admits a probe of the imported registry | killed | 1 | 843.1 | Expected probes beyond, got '' |
| PC03 | The scope ignores the probe PUT's body | killed | 1 | 869 | Expected probes beyond, got '' |
| PC04 | Plan lists no operation polls after a probe PUT | killed | 1 | 634 | R2c: the rehearsal list is not C4's scans, then 56 probe and 6 export commands, then cleanup over the run and its re-read of every ledgered resource |
| PC05 | A probe PUT's body names no creation operation | killed | 1 | 618.2 | R2c: the probes' or the export's listed commands differ: RUN az evidence-token GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000 list GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000& |
| PC06 | The operation polls listed before the probe PUT | killed | 1 | 634.3 | R2c: the probes' or the export's listed commands differ: RUN az evidence-token GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000 list GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000& |

MUTANTS=7 KILLED=6 CONTROLS_SURVIVED=1 OTHER=0
