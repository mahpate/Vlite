# s8-safety-probes mutants, pwsh 7.6.10, at 899761800bda8dce6b60a261ff0a746711ac7606 (2026-12-07T21:37:39.9239178-08:00)
exit 0, 2357 s, ids S00,F06,F07,G02,G03,G04,G05,G06,G07,G08,G09,E01,E02,E03,E04,E05,E06,E07,E08,E09,E10,E11,E12,E13,E14,E15,E16,E17,E18,E19,G10,G11,G12,G13,G14,G15,G16,Q01,Q02,Q03,N01,N02,N03,N04,N05,N06,N07,N08,N09,N10,N11,N12,M01,M02,M03,M04,M05,M06,M07,M08,M09,M10,M11,M12,M13,M14,M15,M16

s8-safety-probes: 4501 checks passed (56 cases)
S00 SURVIVED (the comment-only control)
F06 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
F07 KILLED by probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5)
G02 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
G03 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
G04 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
G05 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
G06 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
G07 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
G08 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
G09 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
E01 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E02 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E03 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E04 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E05 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E06 KILLED by eligibility: the runner refuses before any call without this run's live, unclaimed one (F4)
E07 KILLED by eligibility: the runner refuses before any call without this run's live, unclaimed one (F4)
E08 KILLED by eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4)
E09 KILLED by probe: any PUT exception, whatever it says, is recorded with an unknown outcome and passed on as it is (F3)
E10 KILLED by eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4)
E11 KILLED by eligibility: the runner refuses before any call without this run's live, unclaimed one (F4)
E12 KILLED by eligibility: the runner refuses before any call without this run's live, unclaimed one (F4)
E13 KILLED by probe: refuses a kind, target, seams or eligibility that are not one, before any call
E14 KILLED by eligibility: every probe checks it again just before its PUT (F4)
E15 KILLED by probe: refuses a kind, target, seams or eligibility that are not one, before any call
E16 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
E17 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E18 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
E19 KILLED by eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)
G10 KILLED by eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4)
G11 KILLED by eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4)
G12 KILLED by runner: refuses seams without a target gate, before any call (L1-F6)
G13 KILLED by R2b seams preserve requests and exact answers, and pass the gate on
G14 KILLED by R2b seams preserve requests and exact answers, and pass the gate on
G15 KILLED by eligibility: the runner refuses before any call without this run's live, unclaimed one (F4)
G16 KILLED by eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4)
Q01 KILLED by runner: the target gate runs before each target's first call, in the run order: the table's, the grant last (L1-F6, call 4)
Q02 KILLED by runner: the target gate runs before each target's first call, in the run order: the table's, the grant last (L1-F6, call 4)
Q03 KILLED by eligibility: the runner refuses before any call without this run's live, unclaimed one (F4)
N01 KILLED by eligibility: any exception after a single probe's PUT spends its eligibility first; a return or an earlier refusal leaves it (N1)
N02 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
N03 KILLED by eligibility: a single probe refuses one its runner hasn't claimed, before any call (N1)
N04 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N05 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N06 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N07 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N08 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N09 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N10 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N11 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
N12 KILLED by probe: with no createdAt in the ledger, a readback's systemData must prove a genuine create, as cleanup requires (N2)
M01 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M02 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M03 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M04 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M05 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M06 KILLED by probe: as the live providers answered, each type's own stamps alone are no effect: recorded ignored, and no stop (shape probe M6)
M07 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M08 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
M09 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
M10 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
M11 KILLED by probe: as the live providers answered, each type's own stamps alone are no effect: recorded ignored, and no stop (shape probe M6)
M12 KILLED by table: a rehearsal's ledgers and probe records fill every column
M13 KILLED by probe: Microsoft.App's systemData times with no offset read as UTC, as cleanup reads them (shape probe M3)
M14 KILLED by probe: only each type's own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)
M15 KILLED by probe: as the live providers answered, each type's own stamps alone are no effect: recorded ignored, and no stop (shape probe M6)
M16 KILLED by probe: as the live providers answered, each type's own stamps alone are no effect: recorded ignored, and no stop (shape probe M6)
s8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged
AZURE_CONFIG_DIR_EMPTY=True
