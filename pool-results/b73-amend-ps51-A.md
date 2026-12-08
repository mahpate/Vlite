# s8-safety-probes mutants, powershell.exe 5.1.26100.9711, at 899761800bda8dce6b60a261ff0a746711ac7606 (2026-12-07T22:49:40.9802861-08:00)
exit 0, 786 s, ids S00,P11,P15,P16,P17,P32,P40,F04,F05

s8-safety-probes: 4501 checks passed (56 cases)
S00 SURVIVED (the comment-only control)
P11 KILLED by probe: a change beyond its provider's stamps is not honoured with effect: the record, then the stop
P15 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
P16 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
P17 KILLED by probe: a change beyond its provider's stamps is not honoured with effect: the record, then the stop
P32 KILLED by probe: Microsoft.App's systemData times with no offset read as UTC, as cleanup reads them (shape probe M3)
P40 KILLED by probe: a 2xx that changed nothing beyond its provider's stamps is ignored: the record, and no stop (shape probe M6)
F04 KILLED by probe: a 5xx is an answer whose outcome is unknown: the record, then the unknown stop
F05 KILLED by probe: a 2xx's operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop
s8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged
AZURE_CONFIG_DIR_EMPTY=True
