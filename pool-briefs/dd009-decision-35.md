- **Decision 35 (2026-12-03, the C4 predicate and evidence contract for the S8 campaign; sources: pool plan `879c99a7`, merged report `0194c335b59d121c65dd2f74e4205c1bfd82d250:reports/879c99a72a8344ca92d0c1997174c889/915b18e2a2624108a82b6514ef7fabf2.md`; design B's red-team, `ba43aa1ecfa59e3dfefc4f0e5b93c114fc0e861d:reports/098ab4b050054bd1a56e1e1942e4f2a4/2f85875ff63741b38465a94a64d16b24.md`, its section 5 row C4 and its attacks 2 and 8):**
  - The merged report is a static design: it made no Azure call and implements nothing. Its provider-behaviour claims stay proposals until fixtures confirm them.
  - (a) **Predicate.** C4 means what 32(b) and its design-B source say: no *legitimate* (product-issued or deployment-configured) reader-capable credential or configuration without retained materialization, from inception. 34(d)'s wording, "no reader-capable credential exists at the archive scope", is amended to this. The literal reading (no principal can read archive bytes) is rejected for three reasons:
    - the successor writer must read the archive to restore (33(b));
    - the deploying actor always holds management rights;
    - a read-only listing of the test RG's inherited role assignments (2026-12-03) found subscription- and management-group-scope principals with blob data-plane read, and others with management rights. No RG-scoped design can remove them.
  - (b) **Trust boundary.** Design B's attack 8 requires it to be explicit.
    - *Protocol participants:* the run's workload identities w0, drv and gw, plus the authenticated run actor as the deployer.
    - *Bypass principals:* every principal whose archive read path (direct, or obtainable through keys, SAS, role assignment or workload control) is not issued by the run's ledger. That is every inherited subscription, management-group or root assignment, and its group members.
      - They are outside B's boundary, as they are outside A's (a shared trust exclusion).
      - The evidence enumerates each one, with its principal type, role, scope and capability class; none is ignored.
      - The enumeration is retained only in the protected evidence store. Repository documents record only its digest, and whether it is nonempty.
    - Any archive-applicable assignment at RG scope or below that is not in the run's ledger refuses.
  - (c) **Positive C4 v1** (predicate `no-legitimate-unretained-reader/1`) requires all of the following, each proved:
    1. **Nothing reader-capable issued.**
       - The run's ledger is complete, and its grants equal their exact readback.
       - No reader identity, app, job or configuration was issued: no `--reader-apply-file`, no `--serve-mode reader`, no SetReaders or reader endpoint, no reader profile secret, and no identity issued for reader pinning.
       - w1 is absent.
    2. **No writer-identity misuse.**
       - w0's UAMI is attached only to app w0, and every retained revision runs the admitted writer template (image digest, command and args).
       - drv's UAMI is attached only to the admitted drv-step jobs, and every retained execution ran the admitted template with no override.
       - gw's UAMI is attached only to gw and holds no archive grant.
    3. **No other binaries.** Every revision and execution uses the admitted image digest, whose binary SHA-256 D9 binds.
    4. **No reader effect dispatched.** B3's empty materialization and pin scans, together with the ledger, show none.
    5. **Storage controls:** Shared Key access explicitly false from the creating PUT; public access off on the account and containers; no local users, SFTP or HNS.
    6. **The bypass set is retained** as in (b).
    - Anything unknown or incomplete stays Pending. A product-path witness refuses with `c4_reader_capable_credential`.
  - (d) **Bounded claim.** A pass means "no legitimate unretained reader path within the collected model", for the exact S8 RG at the observed times.
    - Bypass principals can still read raw archive bytes. They cannot become a routed VLite reader (C3), and B3's scans refuse any raw pin that is present when they run.
    - That residual is recorded in the evidence and the delivery record, together with out-of-band copies, other RGs and later mutation.
    - Production C4 stays NOT PASSED.
  - (e) **Collection and verification** (no new dependencies).
    - *The S8 harness collects*, through a GET-only ARM collector (report section 3: no Graph, data-plane, key, SAS, exec or POST request).
      - It produces the foundation at the checkpoint.
      - Before each drv-step producer invocation, it produces a live packet bound to that invocation's stage. For seed-preflight, the stage is the seed intent and receipt. For suffix-live, it is the operation, attempt, fence and reservation.
    - *The product makes no ARM call.* On every producer call (C5), B:
      - verifies the packets: canonical bytes, digests, a binding equal to the foundation's, the stage binding, a freshness bound, and single use, which is recorded in its journal;
      - re-checks everything it can itself: custody, route history, WP-B1 and the B3 reload.
    - *Authenticity in v1 comes from protected retention, not signatures.*
      - Packets are written create-only, with exact readback, to a dedicated evidence container. The run actor is the only protocol participant that can write there; workload identities can at most read.
      - Ed25519 or ECDSA signing is not adopted: a self-issued key adds no independent trust, and Windows PowerShell 5.1 has no Ed25519.
    - *Canonical form:* the report's single restricted RFC 8785/JCS profile (safe integers, printable-ASCII semantic text), raw SHA-256 artifact names, and labelled domain-separated semantic digests. The two kinds of digest are never substituted for each other.
  - (f) **D9 acceptance.**
    - The report's section 6.1 schemas, `vlite.dd009-d9-candidate/1` and `vlite.dd009-d9-acceptance/1`, finalize S5's provisional item-0 schema, with 5(b) as the floor.
    - Also adopted from the report:
      - section 6.2's order and create-only semantics;
      - its acceptance key, which excludes the candidate and evidence hashes so that contradictory candidates collide;
      - section 6.3's every-invocation rules.
    - The verb must work before any writer claim, because D9 precedes the bootstrap reservation.
      - A product admin CLI verb satisfies 34(c) if it runs in an admitted drv-step job, is authenticated by drv's Entra identity, and is authorized by the committed policy.
      - A REST endpoint is not required. If one is added, it needs its `site/api.html` row.
    - The recorded acceptor is the principal that actually authenticated.
  - (g) **Producer and policy approval** precede D9: a canonical policy document committed at a landed HA SHA. D9 never approves its own producer.
  - (h) **Sequence.** The report's section 7 is adopted with this predicate. Its step 8 stop-with-a-capability-witness rule applies only to a product-path witness, not to w0 or drv.
    - The plan change is the S8 owner's: drop w1; add the evidence container and the drv-step job set; set the storage-account properties; thread `-AttestExclusiveResourceGroup` through.
  - Gates stay NOT PASSED.
