# DD-009 S8 successor route (CR-I8-2 route builder)

Implements the route a staged suffix run claims, `deploy/azure-container-apps/ha/s8-successor-route.ps1`, for
decision 41's section 1.8 addendum, amendment 1 ([`dd009-d9-v1-values.md`](dd009-d9-v1-values.md), section C). The
harness retains the route's exact bytes create-only, and the `suffix` request's `successor_route` value is the
ArtifactRef of those bytes, so the verb reads exactly the retained evidence. The suite is
`s8-successor-route.test.ps1`.

## Contract

- **`ConvertTo-VLiteS8SuccessorRoute Tenant Writer Audience Lineage Epoch AppResourceId`** returns the route's exact
  bytes. Before it builds anything, it checks CR-I8-2's check 1 and check 2 as `successor_route.rs` holds them:
  - the fixed fields: `kind` `dedicated`, `read_routing` `writer_only`, `binding_generation` 0, and no `reader` and
    no `authority_mode`;
  - `tenant`: 32 lowercase hex;
  - `lineage`: the authority record's lineage as 16 lowercase hex, written as its exact unsigned decimal;
  - `epoch`: T's landed epoch, an integer from 1 to 2^53-1;
  - `audience`: 1 to 2048 printable ASCII characters. The product admits 1 to 2048 bytes without control
    characters; the harness keeps to C4's restricted profile;
  - `writer`: check 2, below.

  Every text input must already be a string. Nothing is converted, so a number is never read as hex. The bytes are
  G's canonical profile: the builder writes C(route) with a placeholder lineage, then splices in the exact decimal.
  So a lineage above 2^53-1 never passes through a double. The result is at most 16384 bytes, CR-I8-2's
  `MAX_ROUTE_BYTES`, the bound the `suffix` step's `route-artifact` type also holds (`s8-driver-steps.ps1`).
- **`Test-VLiteS8SuccessorWriter Writer AppResourceId`** is check 2:
  - `https://` and a host of at most 253 characters, with nothing after it;
  - at least three labels of 1 to 63 lowercase letters, digits and hyphens, none starting or ending with a hyphen;
  - the first label is the transfer target app's name, the last segment of its resource ID, compared as Rust's
    `eq_ignore_ascii_case` compares it.

  Only A to Z fold, so the module lowercases by hand. Neither runtime's casing is used: pwsh's `ToLowerInvariant`
  turns U+212A (the Kelvin sign) into `k`, and .NET Framework's does not. A non-ASCII character in the app's name
  therefore never matches an ASCII label, on either shell.

Refusals throw a pinned message naming the field, never its value.

## Why a separate module

The route names the authority record's lineage, which seed-publish generates (decision 35(h) ruling 3). The qualify
suite's lineage guard admits no `lineage` token in a module that runs before the seed step, so the builder lives in
this post-seed module. It loads after the seed step and dot-sources `s8-c4-evidence.ps1` for C(x).
`s8-driver-steps.ps1` keeps only the `route-artifact` value type and its bound.

## The frozen vector

The addendum's 300-byte route vector (SHA-256 `86ea8443...`) has lineage `fedcba9876543210`, written as
`18364758544493064720`. The suite rebuilds it byte for byte and checks that the addendum carries it verbatim. It
also checks that `ffffffffffffffff` is written as `18446744073709551615` and `0000000000000001` as `1`.

## Executed offline evidence (2026-12-04)

Pwsh 7.6 and Windows PowerShell 5.1, on the B-HW conformance line (`wip-hw4-conf`):

| Run | pwsh 7.6 | Windows PowerShell 5.1 |
|---|---|---|
| `s8-successor-route.test.ps1` | 102 checks passed | 102 checks passed |
| `-Mutants` | 25 killed, control survives | 25 killed, control survives |
| `s8-ordinal.test.ps1` (the module scanned) | 51 checks, no violation | 51 checks, no violation |

The mutants, each replacing one exact text of the module:
- check 2: the scheme check dropped, the 253-character host bound dropped, two labels admitted, hyphen-edged labels
  admitted, 64-character labels admitted, uppercase labels admitted, the fold dropped, the fold's low edge (A) or high
  edge (Z) left unfolded, the comparison dropped, and the app's name read from the wrong segment;
- check 1: the tenant admitting uppercase, the lineage taken as a non-string or as 1 to 16 hex, the epoch's type
  check dropped, 0 admitted, the 2^53-1 bound dropped, the audience admitting any character or 2049 of them, the
  writer and app ID taken as non-strings, and another `kind`, `read_routing` or `binding_generation`;
- the bytes: the lineage spliced as hex rather than decimal, and the 16 KiB bound dropped;
- the comment-only control.

Mutation found two things:
- **A Unicode fold on .NET Framework.** The first module lowercased with `ToLowerInvariant` behind an ASCII check. On
  5.1 the mutant that dropped that check survived: .NET Framework folds no non-ASCII character to ASCII, so no 5.1
  input could tell. On pwsh it was killed by the Kelvin sign. The module now folds A to Z by hand, the same on both
  shells, and three mutants (`appLower`, `appRangeLow`, `appRangeHigh`) pin that fold.
- **An equivalent mutant.** Widening the fold to `[` (or `@`) changes no result: a label holds neither the character
  nor what it folds to. The suite pins both narrowing edges instead, with an app named `...-AZ` whose writer label is
  `...-az`.

Not run here:
- the product reading these bytes, beyond the frozen vector the product side computed;
- the `suffix` step's use of the route: retention and the request value are B-POLICY's wiring.
