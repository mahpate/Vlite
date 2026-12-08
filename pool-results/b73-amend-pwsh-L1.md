# s8-safety-probes mutants, pwsh 7.6.10, at 899761800bda8dce6b60a261ff0a746711ac7606 (2026-12-07T21:36:02.6131191-08:00)
exit 0, 2319 s, ids S00,T01,T02,T03,T04,T05,T06,T07,T08,T09,T10,T11,T12,T13,B09,B10,B11,B12,B13,P01,P02,P03,P04,P05,P06,P08,P09,P10,P11,P12,P13,P14,P15,P16,P17,P18,P19,P20,P21,P22,P23,P24,P25,P26,P27,P28,P29,P30,P31,P32,P33,P34,P35,P36,P37,P38,P40,P41,P42,P43,P44,P45,R01,R02,R03,R04,R05,R06,R07

s8-safety-probes: 4501 checks passed (56 cases)
S00 SURVIVED (the comment-only control)
T01 KILLED by targets: the first planned resource of each type, in the table's order, bound to its latest ledger record
T02 KILLED by targets: a driver step job is never one, wherever the plan lists it
T03 KILLED by targets: an original, or a type the plan lacks, is never a target
T04 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T05 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T06 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T07 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T08 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T09 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T10 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T11 KILLED by targets: the first planned resource of each type, in the table's order, bound to its latest ledger record
T12 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
T13 KILLED by targets: the latest record must be Confirmed and NotStarted, this run's own and not foreign, with no fallback
B09 KILLED by readback: refuses bytes that are not one strict UTF-8 JSON object of its own type
B10 KILLED by readback: refuses bytes that are not one strict UTF-8 JSON object of its own type
B11 KILLED by readback: refuses bytes that are not one strict UTF-8 JSON object of its own type
B12 KILLED by readback: refuses bytes that are not one strict UTF-8 JSON object of its own type
B13 KILLED by readback: each type's readback is one object of its own type, read as it is
P01 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P02 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P03 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P04 KILLED by probe: any other answer is inconclusive (a role assignment's, an answer), recorded as it is
P05 KILLED by probe: any other answer is inconclusive (a role assignment's, an answer), recorded as it is
P06 KILLED by probe: any other answer is inconclusive (a role assignment's, an answer), recorded as it is
P08 KILLED by probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5)
P09 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P10 KILLED by probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5)
P11 KILLED by probe: a change beyond its provider's stamps is not honoured with effect: the record, then the stop
P12 KILLED by probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5)
P13 KILLED by probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5)
P14 KILLED by probe: no answer is inconclusive with an unknown outcome, a role assignment's too: the record, then its exception (F3, F5)
P15 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
P16 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
P17 KILLED by probe: a change beyond its provider's stamps is not honoured with effect: the record, then the stop
P18 KILLED by probe: a new incarnation is a change, though its document reads the same
P19 KILLED by probe: a readback after that can't be read stops the run, with its record
P20 KILLED by probe: an app's latestRevisionName and revision count, recorded and compared
P21 KILLED by probe: an app's latestRevisionName and revision count, recorded and compared
P22 KILLED by probe: a job's executions, recorded instead of revisions, and said so
P23 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P24 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P25 KILLED by probe: an app's latestRevisionName and revision count, recorded and compared
P26 KILLED by probe: an app's latestRevisionName and revision count, recorded and compared
P27 KILLED by probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2)
P28 KILLED by probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2)
P29 KILLED by probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2)
P30 KILLED by probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2)
P31 KILLED by probe: a readback after that can't be read stops the run, with its record
P32 KILLED by probe: Microsoft.App's systemData times with no offset read as UTC, as cleanup reads them (shape probe M3)
P33 KILLED by probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2)
P34 KILLED by probe: the readback before must be the target's own as cleanup judges it, or nothing is sent (F2)
P35 KILLED by probe: refuses a kind, target, seams or eligibility that are not one, before any call
P36 KILLED by probe: refuses a kind, target, seams or eligibility that are not one, before any call
P37 KILLED by probe: refuses a kind, target, seams or eligibility that are not one, before any call
P38 KILLED by probe: refuses a kind, target, seams or eligibility that are not one, before any call
P40 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
P41 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P42 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P43 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P44 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
P45 KILLED by probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed
R01 KILLED by table: what the ledgers can't show stays unverified
R02 KILLED by table: what the ledgers can't show stays unverified
R03 KILLED by table: what the ledgers can't show stays unverified
R04 KILLED by table: a rehearsal's ledgers and probe records fill every column
R05 KILLED by table: what the ledgers can't show stays unverified
R06 KILLED by table: a rehearsal's ledgers and probe records fill every column
R07 KILLED by table: a rehearsal's ledgers and probe records fill every column
s8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged
AZURE_CONFIG_DIR_EMPTY=True
