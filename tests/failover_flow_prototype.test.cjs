// HA:ITEM-044 slice 5: the test-only, non-actuating dashboard flow prototype.
// It drives scripted fake responses shaped by the shared contract; nothing here
// reaches a server, Azure or any authority.
const assert = require("node:assert/strict");
const test = require("node:test");
const { contract, createFailoverFlow, explanations } = require("./prototypes/failover_flow.cjs");

const report = {
  digest: "a".repeat(64),
  generation: "18446744073709551615",
  epoch: "9007199254740993",
  revision: "b".repeat(32),
};

function operation(state, extra = {}) {
  return {
    state,
    report: state === "awaiting_report" ? null : report,
    acknowledged: false,
    may_have_dispatched: false,
    terminal_on_fake_authority: null,
    slot_released: false,
    replacement_started: false,
    ...extra,
  };
}

function reply(status, body, { label = true, envelope = contract.envelope } = {}) {
  const headers = new Map(label ? [contract.header] : []);
  return {
    status,
    headers: { get: (name) => headers.get(name.toLowerCase()) ?? null },
    text: async () => (typeof body === "string" ? body : JSON.stringify({ ...envelope, ...body })),
  };
}

function refused(code, op) {
  return reply(contract.refusals[code], {
    error: { code, message: "refused" },
    ...(op ? { operation: op } : {}),
  });
}

function scripted(responses) {
  const calls = [];
  const fetch = async (url, init) => {
    calls.push({ url, method: init.method, body: init.body, auth: init.headers.authorization });
    const next = responses.shift();
    if (!next) throw new Error(`unscripted ${init.method} ${url}`);
    if (next instanceof Error) throw next;
    return next;
  };
  return { calls, fetch };
}

test("explanations cover exactly the contract refusals", () => {
  assert.deepEqual(Object.keys(explanations).sort(), Object.keys(contract.refusals).sort());
  for (const text of Object.values(explanations)) assert.ok(text.length > 0);
});

test("every view is labelled prototype and non-actuating", async () => {
  const { fetch } = scripted([reply(200, { operation: operation("awaiting_report") })]);
  const flow = createFailoverFlow({ fetch, token: "prototype-admin" });
  await flow.load();
  const text = flow.render();
  assert.match(text, /PROTOTYPE/);
  assert.match(text, /non-actuating/);
  assert.match(text, /not a failover/i);
  assert.match(text, /not qualified/i);
  assert.doesNotMatch(text, /failover (complete|succeeded)|\bhealthy\b|\bpromoted\b/i);
});

test("walks the fake flow, keeps u64 strings lossless and never claims success", async () => {
  const acknowledged = operation("acknowledged", { acknowledged: true });
  const prepared = operation("transfer_prepared", {
    acknowledged: true,
    may_have_dispatched: true,
    terminal_on_fake_authority: { epoch: "9007199254740994", phase: "recovering", writer_id: null },
  });
  const { calls, fetch } = scripted([
    reply(200, { operation: operation("report_ready") }),
    reply(200, { operation: acknowledged }),
    reply(202, { operation: operation("reconciling", { acknowledged: true, may_have_dispatched: true }) }),
    reply(200, { operation: prepared }),
  ]);
  const flow = createFailoverFlow({ fetch, token: "prototype-admin" });
  await flow.report();
  assert.equal(flow.state().operation.report.generation, "18446744073709551615");
  await flow.acknowledge({
    report_digest: report.digest,
    report_generation: report.generation,
    epoch: report.epoch,
    revision: report.revision,
  });
  assert.deepEqual(JSON.parse(calls[1].body), {
    report_digest: report.digest,
    report_generation: "18446744073709551615",
    epoch: "9007199254740993",
    revision: report.revision,
  });
  await flow.transfer();
  assert.deepEqual(JSON.parse(calls[2].body), { report_digest: report.digest });
  assert.equal(flow.state().phase, "reconcile_only");
  assert.match(flow.render(), /outcome unknown until reconciled/i);
  await flow.reconcile();
  const text = flow.render();
  assert.match(text, /transfer_prepared on the fake authority/);
  assert.match(text, /epoch 9007199254740994/);
  assert.match(text, /replacement not started/i);
  assert.match(text, /not a failover/i);
  assert.deepEqual(
    calls.map((call) => `${call.method} ${call.url}`),
    [
      "POST /prototype/failover/report",
      "POST /prototype/failover/acknowledge",
      "POST /prototype/failover/transfer",
      "POST /prototype/failover/reconcile",
    ],
  );
  for (const call of calls) assert.equal(call.auth, "Bearer prototype-admin");
});

test("acknowledgement needs the exact operator-entered report values", async () => {
  const { calls, fetch } = scripted([reply(200, { operation: operation("report_ready") })]);
  const flow = createFailoverFlow({ fetch, token: "prototype-admin" });
  await flow.report();
  const exact = {
    report_digest: report.digest,
    report_generation: report.generation,
    epoch: report.epoch,
    revision: report.revision,
  };
  for (const [field, value] of [
    ["report_digest", "A".repeat(64)],
    ["report_generation", "18446744073709551616"],
    ["report_generation", 18446744073709551615],
    ["epoch", "09007199254740993"],
    ["epoch", " 9007199254740993"],
    ["revision", undefined],
  ]) {
    const result = await flow.acknowledge({ ...exact, [field]: value });
    assert.equal(result.refused, "failover_ack_mismatch", `${field}=${value}`);
  }
  assert.equal(calls.length, 1, "a mismatch never reaches the routes");
  const result = await flow.acknowledge({ ...exact, fence: "confirmed" });
  assert.equal(result.refused, "invalid_arguments");
  assert.equal(calls.length, 1);
});

test("never retries a transfer whatever its response", async () => {
  for (const response of [
    reply(202, { operation: operation("reconciling", { acknowledged: true, may_have_dispatched: true }) }),
    refused("failover_indeterminate", operation("indeterminate", { may_have_dispatched: true })),
    new Error("network reset"),
    reply(502, "<html>bad gateway</html>"),
  ]) {
    const { calls, fetch } = scripted([
      reply(200, { operation: operation("acknowledged", { acknowledged: true }) }),
      response,
    ]);
    const flow = createFailoverFlow({ fetch, token: "prototype-admin" });
    await flow.load();
    await flow.transfer();
    const again = await flow.transfer();
    assert.equal(again.refused, "failover_already_dispatched");
    assert.equal(calls.filter((call) => call.url.endsWith("/transfer")).length, 1);
    assert.ok(["reconcile_only", "halted"].includes(flow.state().phase));
  }
});

test("an unknown, unlabelled or non-JSON response halts for inspection", async () => {
  for (const response of [
    reply(409, { error: { code: "failover_mystery" } }),
    reply(200, { operation: operation("report_ready") }, { label: false }),
    reply(200, { operation: operation("report_ready") }, { envelope: { ...contract.envelope, actuating: true } }),
    reply(200, { operation: operation("report_ready") }, { envelope: { ...contract.envelope, qualified: true } }),
    reply(200, "not json"),
    reply(200, { operation: operation("teleported") }),
    reply(201, { operation: operation("report_ready") }),
    reply(contract.refusals.failover_conflict, { error: { code: "failover_conflict" } }),
    refused("failover_indeterminate"),
  ]) {
    const { calls, fetch } = scripted([response]);
    const flow = createFailoverFlow({ fetch, token: "prototype-admin" });
    await flow.report();
    assert.equal(flow.state().phase, "halted", JSON.stringify(flow.state()));
    assert.match(flow.render(), /stop and inspect/i);
    const next = await flow.acknowledge({});
    assert.equal(next.refused, "halted");
    assert.equal(calls.length, 1);
  }
});

test("a known refusal is explained and does not invent a state", async () => {
  const { fetch } = scripted([refused("lifecycle_reserved", operation("awaiting_report"))]);
  const flow = createFailoverFlow({ fetch, token: "prototype-admin" });
  await flow.report();
  assert.equal(flow.state().refused, "lifecycle_reserved");
  assert.equal(flow.state().operation.state, "awaiting_report");
  assert.match(flow.render(), new RegExp(explanations.lifecycle_reserved));
});

test("read-only callers only view; the flow keeps no storage", async () => {
  const { calls, fetch } = scripted([
    reply(200, { operation: operation("report_ready") }),
    refused("read_only"),
  ]);
  const flow = createFailoverFlow({ fetch, token: "prototype-reader" });
  await flow.load();
  await flow.report();
  assert.equal(flow.state().refused, "read_only");
  assert.equal(calls[0].method, "GET");
  const source = require("node:fs").readFileSync(require.resolve("./prototypes/failover_flow.cjs"), "utf8");
  assert.doesNotMatch(source, /localStorage|sessionStorage|indexedDB|document\.cookie|innerHTML|\/v1\/admin/);
});
