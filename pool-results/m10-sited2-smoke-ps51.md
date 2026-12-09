# s8-safety-probes mutants with kill sites, powershell.exe 5.1.26100.9711, at 6c5294c9eeeddcfa75f224aec87cb66bb1c54154 (2026-12-08T17:47:55.7920582-08:00), bound 600 s
ids S00,T01,X01

S00	SURVIVED (the comment-only control)		129s				
T01	KILLED	assertion	74s	probe: any PUT exception, whatever it says, is recorded with an unknown outcome and passed on as it is (F3)	the runner did not pass on 'response body not read before its deadline' as it was	<copy>\deploy\azure-container-apps\ha\s8-safety-probes.test.ps1:19	assertion=7 module=15
X01	KILLED	assertion	73s	probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed	Microsoft.ContainerRegistry/registries IfNoneMatch: changedPaths are null, not []	<copy>\deploy\azure-container-apps\ha\s8-safety-probes.test.ps1:19	assertion=19

tally: KILLED/assertion=2 SURVIVED (the comment-only control)/=1; 278 s
s8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged
AZURE_CONFIG_DIR_EMPTY=True
