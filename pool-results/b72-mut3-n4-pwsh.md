# External mutants: pwsh 7.6.10 at bdea9bc04e2703d06790aacdfdac65609548b239 (2026-12-05T17:41:54.8543580-08:00)

| ID | Mutant | Result | Exit | s | Deciding message |
|---|---|---|---|---|---|
| PC00 | Comment-only control (s8-plan-commands, prefix C5) | survived (control) | 0 | 629.8 | qualify-disposable-writer: 3037 checks passed |
| PC01 | Plan lists the imported registry's probes | killed | 1 | 235.6 | Plan refused valid inputs: the command list probes beyond the run's planned probe targets: PUT /subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.ContainerRegistry/registries/vhas8123456abcdefacr?api-version=2023-07-01 |
| PC02 | The scope admits a probe of the imported registry | killed | 1 | 603.9 | Expected probes beyond, got '' |
| PC03 | The scope ignores the probe PUT's body | killed | 1 | 610.8 | Expected probes beyond, got '' |
| PC04 | Plan lists no operation polls after a probe PUT | killed | 1 | 400 | R2c: the rehearsal list is not C4's scans, then 56 probe and 6 export commands, then cleanup over the run and its re-read of every ledgered resource |
| PC05 | A probe PUT's body names no creation operation | killed | 1 | 402.3 | R2c: the probes' or the export's listed commands differ: RUN az evidence-token GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000 list GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000& |
| PC06 | The operation polls listed before the probe PUT | killed | 1 | 396.8 | R2c: the probes' or the export's listed commands differ: RUN az evidence-token GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000 list GET https://vhas8123456abcdef.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000& |
| PC07 | Plan lists the probes in the table's order, not the runner's (grant last) | killed | 1 | 496.2 | R2c: the probes sent other requests than Plan listed: GET /subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-123456abcdef-id-w0?api-version=2023-01-31 PUT /subscriptions/82506e98-9fdb-41f5-ab67-0 |

MUTANTS=8 KILLED=7 CONTROLS_SURVIVED=1 OTHER=0
AZURE_CONFIG_DIR_EMPTY=True
