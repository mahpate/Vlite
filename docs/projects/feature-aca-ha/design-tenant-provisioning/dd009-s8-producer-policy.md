# DD-009 S8 producer policy, v1

**Status:** drafted by the CI child, as the producer's owner (decision 35(g); the coordinator's D4 ruling, 2026-12-04), and adopted as D9 v1's W1a by decision 41 ([`dd009-d9-v1.md`](dd009-d9-v1.md), section 2). The coordinator approves it on the user's behalf by landing it on HA: that landing is the approval. S5 reviews its `drv.steps` and `drv.requests`. Production C4 stays NOT PASSED.

[`s8-producer-policy.json`](../../../../src/server/tenant_provisioning/d9_readers/s8-producer-policy.json) names the S8 producer and what it may do, so that D9 never approves its own producer (decision 35(g)). `deploy/azure-container-apps/ha/s8-producer-policy.ps1` derives it from the checkout, and its suite holds the committed bytes to that derivation. Decision 41 moved it from this directory into the product's tree, so that `vlite-server` compiles the same bytes in.

## Bytes

The file is `C(policy)`, in the C4 packets' restricted profile ([`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), "Canonical bytes and types"): printable ASCII, keys sorted ordinally, no whitespace, no BOM and no line ending at all. Line-ending conversion therefore can't change it, and its SHA-256 is the same in every checkout.

## Shape

```text
ProducerPolicy = {schema:"vlite.s8-producer-policy/1", predicate:"no-legitimate-unretained-reader/1",
  producer:{entry:RepoPath, scripts:[{path:RepoPath, blob:GitBlobId}]},
  drv:{command, verbs:[String], job:"vha-s8-<run>-drv-<step>", max_concurrent:SafeUInt,
       secrets:[{name, file}], directories:[String], steps:[{step, args:[String], values:{name:Pattern}}], overrides:String,
       requests:{steps:[{step, args:[String], flag, pool:SafeUInt, values:{name:Type}}], job:"vha-s8-<run>-drv-<step>-<n>",
                 n:String, envelope:{schema, members:[String], binding_domain, locator},
                 bounds:{envelope:SafeUInt, artifact:SafeUInt, route-artifact:SafeUInt}, types:{Type:String}, start:String}},
  trust_boundary:{participants:[{name, kind:"user-assigned-identity"|"run-actor", binding:"principals.<name>",
                                 grants:[{role, scope}]}], bypass:String, unledgered:String},
  evidence_store:{container, writers:[String], readers:[String], name, placement, publish, republish, read},
  residuals:[String]}
```

| Field | Derived from |
|---|---|
| `producer` | The entry, `qualify-disposable-writer.ps1`, and every script it loads, sorted by path. `blob` is the git blob ID from `git hash-object`, which applies the path's clean conversion, so a CRLF checkout gives the committed LF blob's ID. |
| `drv` | `s8-driver-steps.ps1`'s catalog, admitted by `Get-VLiteS8DriverSteps`: the server command, the offline verbs, each step's exact command line in catalog order, each run-time value's grammar pattern, and the directories a step may name. These are `seed`, `binding`, `control` (N5) and `report` (batch 73), which run before the checkpoint, just in time. `secrets` is drv's closed set from `s8-secrets.ps1`: decision 25 ruling 1's two targets, `archive-policy-g1` (decision 35(h) ruling 3) and `evidence-target-g1` (decision 41's fourth projected file). |
| `drv.requests` | Decision 41's W6: the steps after the checkpoint, from `s8-driver-steps.ps1`'s request-step table, admitted by `Get-VLiteS8RequestSteps`, in table order. Each field is derived through the harness function that does what it states, and checked against that function, so it can't drift:<br>- `steps[].args`: the command line every pre-created job of the step carries, with the run's `<tenant>` and `<object>` and the request number `<n>` as placeholders. It is checked for every planned n against `Get-VLiteS8RequestStepArgs`. `flag`, `pool` and `values` (name to type) are the table's.<br>- `job`: `Get-VLiteS8StepJobName`'s name, checked against every pre-created job.<br>- `envelope`: read back from `ConvertTo-VLiteS8DrvRequest` (its members, schema and binding digest domain). `locator` is `Get-VLiteS8RequestName`'s; every planned one must be among the evidence store's closed fixed names.<br>- `bounds`: the table's byte bounds for the envelope, an `artifact` and a `route-artifact`.<br>- `types`: each value type in words, exactly the table's types. A type without words, or words for a type the table doesn't name, refuses. The suite holds the words to `Test-VLiteS8RequestValue` at their edges.<br>- `n` and `start`, in words: n's range, and how a job starts. There is no override, a job starts at most once, its request is published create-only and ledgered before the start POST, and an Unknown start is never replayed.<br>A refusal from the harness refuses as `s8_producer_policy_refused: drv: <its reason>`. |
| `trust_boundary` | Decision 35(b): the run's workload identities w0, gw and drv, and the run actor. Each participant's grants come from the plan's grant matrix, sorted by scope, then role. A grant to anyone else refuses. |
| `evidence_store` | The C4 contract's retention and P4 rules. `writers` and `readers` come from the grant matrix: unless the run actor alone writes `s8-evidence` and the others at most read it (decision 35(e)), the policy refuses. |
| `residuals` | The bullets of the C4 contract's "Residuals" section, in order, each one line of printable ASCII, without its closing `;` or `.`. Decision 36(g)'s four are among them, and the suite checks that they stay there. |

## The closure

The only admitted way to load code is `. (Join-Path $PSScriptRoot '<script>.ps1')`, naming a sibling literally with a lowercase, hyphenated name. A test or helper file's name doesn't fit, so neither can join the producer. The parser refuses every other loading form it can see, naming the script that uses it:
- any other dot-source form;
- `Import-Module` or `ipmo`, in any case;
- `using module` or `using assembly`;
- a script name run as a command, or passed to one. This covers `& (Join-Path ...)`, `-File` and `Start-Process` arguments.

A script name that is only assigned or compared is admitted. The closure is static, so a path computed at run time and run with `&`, or passed through a splatted hashtable, is not seen. Review catches that residual.

## How it is held

- **In CI.** `s8-producer-policy.test.ps1` regenerates the policy from the checkout and requires the committed file byte for byte. So a change to any of these regenerates the policy in the same commit:
  - a producer script;
  - the driver catalog, or the request-step table;
  - drv's secret set;
  - the grant matrix;
  - the C4 residuals.

  Run `pwsh -File deploy/azure-container-apps/ha/s8-producer-policy.test.ps1 -WritePolicy`. The suite also pins the exact closure list, so adding a module to the harness is deliberate. CI runs the suite under pwsh and Windows PowerShell 5.1.
- **In the product.** `vlite-server` compiles the file in with `include_bytes!` and never parses it: D9 requires `candidate.c4.producer_policy_approval`'s retained bytes to equal the compiled bytes exactly (decision 41, section 1.5).
- **At run time.** With the h-wiring, `Test-VLiteS8Inputs` reads a `producerPolicyApproval` document from git at its landed commit and checks its pinned SHA-256 (h-wiring D4), and phase 2 refuses at its start check without one, unless `-AllowNoProducerPolicy` (a rehearsal). Two pieces are B-POLICY's integration, not done yet:
  - the approval's pinned path is still the h-wiring's `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-producer-policy.json` (`$script:VLiteS8ProducerPolicyPath`), not this file's product path;
  - the harness neither loads `s8-producer-policy.ps1` nor calls `Assert-VLiteS8ProducerPolicy`.

  Once integrated, `Test-VLiteS8Inputs` calls it after the hash check. It regenerates the policy from the running checkout, already required clean at `candidateSha`, and requires the approved bytes exactly. So ValidateInputs, phase 2 and `-Mode Run` all refuse a stale approval before anything else. The refusal names what differs, the producer's scripts first: a script it loads but the policy doesn't name, a script the policy names but it doesn't load, or a changed blob.

## Not in it

- **Run inputs.** The image digest and binary SHA-256 are bound by the campaign binding. `logWorkspaceCustomerId` and the inputs' `collector` record stay out of the repository.
- **The product's side of a request.** `drv.requests` states what the harness writes and starts. How a verb reads and checks its request (P6's bounded read, the trusted input for each envelope field, and the single-use marker) is the product's: see the section 1.8 addendum, [`dd009-d9-v1-values.md`](dd009-d9-v1-values.md).
