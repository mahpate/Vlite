"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");

function element(id, tagName = "BUTTON") {
  const listeners = [];
  const inputs = [];
  const changes = [];
  return { id, tagName, value: "", textContent: "", disabled: false, checked: false, hidden: false, attributes: {}, children: [], focused: 0, listeners, inputs, changes,
    setAttribute(name, value) { this.attributes[name] = String(value); }, replaceChildren(...nodes) { this.children = nodes; },
    append(...nodes) { this.children.push(...nodes); }, focus() { this.focused++; },
    addEventListener(type, fn) { if (type === "click") listeners.push(fn); else if (type === "input") inputs.push(fn); else if (type === "change") changes.push(fn); },
    click() { return Promise.all(listeners.map((fn) => fn())); },
    input() { inputs.forEach((fn) => fn()); },
    change() { changes.forEach((fn) => fn()); } };
}
const ids = ["tenant-list", "tenant-name", "tenant-max-vectors", "tenant-create", "tenant-id", "tenant-delete", "tenant-result",
  "tenant-usage", "tenant-new-name", "tenant-limit-mode", "tenant-new-limit", "tenant-save-settings", "tenant-suspend", "tenant-resume",
  "tls-reload", "tls-result", "replication-after", "replication-max-bytes", "replication-export", "replication-download", "replication-result",
  "user-list", "user-id", "user-username", "user-role", "user-tenant", "user-password", "user-must-change", "user-disabled",
  "user-create", "user-save", "user-reset-password", "user-delete", "user-result",
  "backup-name", "backup-preview", "backup-preview-refresh", "backup-preview-status", "backup-preview-facts",
  "compaction-status", "compaction-facts", "compaction-reasons", "compaction-refresh", "compaction-start", "compaction-cancel", "compaction-start-help",
  "compaction-ack", "compaction-ack-error", "compaction-ack-downtime", "compaction-ack-history", "compaction-enabled", "compaction-history-policy",
  "compaction-history-policy-error", "compaction-start-utc", "compaction-start-utc-error", "compaction-local-time", "compaction-window", "compaction-window-error",
  "compaction-max-run", "compaction-max-run-error", "compaction-min-file", "compaction-min-file-error", "compaction-min-growth", "compaction-min-growth-error",
  "compaction-growth-percent", "compaction-growth-percent-error", "compaction-cooldown", "compaction-cooldown-error", "compaction-max-source",
  "compaction-max-source-error", "compaction-save", "compaction-result",
  "cloud-backup-status", "cloud-backup-facts", "cloud-backup-reasons", "cloud-backup-refresh", "cloud-backup-run", "cloud-backup-collect", "cloud-backup-help",
  "cloud-backup-enabled", "cloud-backup-account", "cloud-backup-account-error", "cloud-backup-container", "cloud-backup-container-error",
  "cloud-backup-coordination", "cloud-backup-coordination-error", "cloud-backup-prefix", "cloud-backup-prefix-error",
  "cloud-backup-client-id", "cloud-backup-client-id-error", "cloud-backup-interval", "cloud-backup-interval-error",
  "cloud-backup-drill-every", "cloud-backup-drill-every-error", "cloud-backup-endpoint-note", "cloud-backup-retention",
  "cloud-backup-keep-sets", "cloud-backup-keep-sets-error", "cloud-backup-keep-days", "cloud-backup-keep-days-error",
  "cloud-backup-grace", "cloud-backup-grace-error", "cloud-backup-save", "cloud-backup-sets", "cloud-backup-set-id", "cloud-backup-set-facts",
  "cloud-backup-drill", "cloud-backup-restore", "cloud-backup-pin-reason", "cloud-backup-pin-reason-error", "cloud-backup-pin",
  "cloud-backup-pin-id", "cloud-backup-force", "cloud-backup-unpin", "cloud-backup-sets-help", "cloud-backup-result",
  "auto-failover-status", "auto-failover-facts", "auto-failover-refresh", "auto-failover-toggle", "auto-failover-help", "auto-failover-result",
  "tenant-deployment-status", "tenant-deployment-list", "tenant-deployment-refresh", "tenant-deployment-next", "tenant-deployment-help", "tenant-deployment-result",
  ...["create", "status", "profile", "facts", "name", "max-vectors", "submit", "message"].map((id) => `tenant-dedicated-${id}`),
  ...["operation", "operation-status", "operation-facts", "operation-help", "operation-message", "check", "seed-review", "writer-review", "capacity-review", "compute-review", "seed-report", "cancel",
    "dedicated-reader", "readers-form", "reader-plan-form",
    "name", "max-vectors", "resources", "secrets", "archive-target", "archive-request-id", "reader-trust", "reader-trust-bundle", "create", "create-message",
    "readers-tenant", "readers-mode", "readers-present", "readers-request-id", "readers-origin", "readers-plan-help", "readers-min", "readers-max", "readers-routing", "readers", "readers-message",
    "reader-identity", "reader-client", "reader-domain", "reader-capacity", "reader-plan", "approve-readers",
    "retire-tenant", "retire-receipt", "retire-reason", "retire", "retire-message",
    "grant-name", "grant-days", "grant-graphs", "issue", "application", "ack-confirm", "ack-text", "acknowledge", "replace-confirm", "replace-text", "replace",
    "token", "token-copy", "token-dismiss", "delivery-help", "delivery-message",
    "ready-app", "ready-validator", "ready", "ready-message",
    ...["read", "search", "search_build", "write", "import", "index", "collections", "diagnostics", "backup", "graph_read", "graph_write"].map((op) => `grant-op-${op}`),
    ...["writer", "init", "reader", "scaling"].flatMap((p) => [`${p}-file`, `${p}-text`, `${p}-note`])].map((id) => `tenant-deployment-${id}`)];
const elements = Object.fromEntries(ids.map((id) => [id, element(id, id.endsWith("-result") ? "PRE" : "BUTTON")]));
// File inputs: clearing the value clears the chosen files, as in a browser.
for (const id of ids.filter((name) => name.endsWith("-file"))) {
  const e = elements[id];
  let value = "";
  e.files = [];
  Object.defineProperty(e, "value", { enumerable: true, get: () => value, set: (next) => { value = next; if (next === "") e.files = []; } });
}
const downloads = [];
// Polling timers (5 s and longer) are captured so tests advance them by hand.
const timers = [];
// This tab's sessionStorage (a saved cancel survives a reload).
const session = new Map();
const sandbox = {
  sessionStorage: { getItem: (k) => session.get(k) ?? null, setItem: (k, v) => session.set(k, String(v)), removeItem: (k) => session.delete(k),
    key: (i) => [...session.keys()][i] ?? null, get length() { return session.size; } },
  window: {}, URLSearchParams, Blob, BigInt, Number, JSON, Uint8Array, Date, crypto: globalThis.crypto, TextEncoder, TextDecoder,
  setTimeout: (fn, ms) => { if (ms >= 5000) { timers.push({ fn, ms }); return timers.length; } return setTimeout(fn, ms); },
  clearTimeout: (id) => { if (typeof id === "number") { if (timers[id - 1]) timers[id - 1].fn = null; } else clearTimeout(id); },
  // A real URL parser (the page resolves its API address with it), with object URLs captured for downloads.
  URL: Object.assign(class extends URL {}, { createObjectURL: (blob) => { downloads.push(blob); return "blob:x"; }, revokeObjectURL() {} }),
  document: {
    baseURI: "http://dash.test/console/",
    getElementById: (id) => elements[id] ?? null,
    createElement: (tag) => ({ ...element("", tag.toUpperCase()), click() { downloads.push(this.download); }, remove() {} }),
    body: { append() {} },
  },
};
vm.createContext(sandbox);
vm.runInContext(fs.readFileSync("src/dashboard/tenant-deployments.js", "utf8"), sandbox);
vm.runInContext(fs.readFileSync("src/dashboard/admin-tools.js", "utf8"), sandbox);
const { init, utils } = sandbox.window.VLiteAdminTools;
const { tenantName, maxVectors, tenantId, tenantRequest, tenantPath, tenantList, tenantSettings, tenantUsage, identity, exportPath, exportSegment, exportFilename, availability, explain,
  username, password, userRole, userTenant, userId, userRequest, userChanges, userView, userList } = utils;

// Validators mirror the server's byte/control rules.
assert.equal(tenantName("a"), "a");
assert.equal(tenantName("x".repeat(64)), "x".repeat(64));
assert.equal(tenantName("é".repeat(32)), "é".repeat(32));
assert.equal(tenantName(" spaced "), " spaced ");
for (const bad of ["", "x".repeat(65), "é".repeat(33), "😀".repeat(17), "a\tb", "a\nb", "\u0000", "\u007f", "\u0085", "\ud800", "a\udc00", 5, null])
  assert.throws(() => tenantName(bad), undefined, JSON.stringify(bad));
assert.equal(tenantName("😀".repeat(16)), "😀".repeat(16));
assert.equal(maxVectors(""), null);
assert.equal(maxVectors("  "), null);
assert.equal(maxVectors("0"), 0);
assert.equal(maxVectors("9007199254740991"), 9007199254740991);
for (const bad of ["9007199254740992", "18446744073709551615", "18446744073709551616", "-1", "01", "1.5", "1e3", "abc", "0x10"])
  assert.throws(() => maxVectors(bad), undefined, bad);
assert.match(String((() => { try { maxVectors("18446744073709551615"); } catch (e) { return e.message; } })()), /cannot be sent exactly/);
assert.deepEqual({ ...tenantRequest("t", "") }, { name: "t", max_vectors: null });
const hex = "0123456789abcdef0123456789ABCDEF";
assert.equal(tenantId(` ${hex} `), hex.toLowerCase());
assert.equal(tenantPath(hex), `/v1/admin/tenants/${hex.toLowerCase()}`);
for (const bad of ["", "0123", `${hex}0`, "g".repeat(32), "../../v1/database".padEnd(32, "a")]) assert.throws(() => tenantId(bad));
const listed = tenantList({ items: [{ id: hex, name: "a", max_vectors: null }, { id: hex, name: "b", max_vectors: 2 ** 60 }] });
assert.equal(listed.count, 2);
assert.equal(listed.tenants[0].max_vectors, "unlimited");
assert.match(listed.tenants[1].max_vectors, /exceeds browser integer precision/);
assert.throws(() => tenantList({}));
// Lifecycle fields appear only when a newer server reports them.
const rich = tenantList({ items: [{ id: hex, name: "a", max_vectors: 5, state: "suspended", suspended_unix_ms: 0, collections: 2, vectors: 7 }] }).tenants[0];
assert.deepEqual({ ...rich }, { id: hex, name: "a", max_vectors: "5", state: "suspended (API keys blocked)", suspended_since: "1970-01-01T00:00:00.000Z", collections: 2, vectors: 7 });
assert.equal("state" in listed.tenants[0], false);

// Settings: blank name keeps it; limit choice must match the limit field.
assert.deepEqual({ ...tenantSettings("Renamed", "keep", "") }, { name: "Renamed" });
assert.deepEqual({ ...tenantSettings("", "set", " 0 ") }, { max_vectors: 0 });
assert.deepEqual({ ...tenantSettings("", "unlimited", "") }, { max_vectors: null });
assert.deepEqual({ ...tenantSettings("n", "set", "10") }, { name: "n", max_vectors: 10 });
for (const [name, mode, limit, pattern] of [["", "keep", "", /Nothing to change/], ["", "set", "", /Enter the new vector limit/],
  ["", "keep", "5", /not "Set a new limit"/], ["", "unlimited", "5", /not "Set a new limit"/], ["", "set", "9007199254740992", /cannot be sent exactly/],
  ["bad\nname", "keep", "", /control characters/], ["", "bogus", "", /Unknown vector limit/]])
  assert.throws(() => tenantSettings(name, mode, limit), pattern, `${name}/${mode}/${limit}`);

const usage = tenantUsage({ tenant: { id: hex, name: "a", max_vectors: 10, state: "active" }, collections: [{ name: "docs", physical_name: `t${hex}__docs`, vectors: 12 }],
  vectors: 12, max_vectors: 10, remaining_vectors: 0, over_quota: true, credentials: { active: 1, expired: 2, revoked: 3 } });
assert.equal(usage.vectors, 12);
assert.equal(usage.vector_limit, "10");
assert.equal(usage.remaining_vectors, 0);
assert.match(usage.over_limit, /^yes: new vectors are refused/);
assert.deepEqual({ ...usage.collections[0] }, { name: "docs", stored_as: `t${hex}__docs`, vectors: 12 });
assert.deepEqual({ ...usage.api_keys }, { active: 1, expired: 2, revoked: 3 });
const unlimited = tenantUsage({ tenant: { id: hex, name: "a", max_vectors: null }, collections: [], vectors: 0, max_vectors: null, remaining_vectors: null, over_quota: false, credentials: { active: 0, expired: 0, revoked: 0 } });
assert.equal(unlimited.remaining_vectors, "unlimited");
assert.equal(unlimited.over_limit, "no");
assert.throws(() => tenantUsage({ tenant: null, collections: [] }));

// Identity: display-only text from capabilities, with a fallback for older servers.
assert.deepEqual({ ...identity(null, false) }, { kind: "none", text: "Not signed in", detail: identity(null, false).detail });
assert.equal(identity({ role: "admin" }, false).text, "Not signed in");
const su = identity({ role: "admin", identity: { kind: "super_admin", label: "Super admin (bootstrap admin token)" } });
assert.equal(su.kind, "super_admin");
assert.equal(su.text, "Signed in as Super admin (bootstrap admin token)");
assert.match(su.detail, /manage tenants, API keys/);
const open = identity({ role: "admin", identity: { kind: "open", label: "Open access (no admin token configured; every caller is admin)" } });
assert.equal(open.text, "Open access (no admin token configured; every caller is admin)");
assert.match(open.detail, /Configure an admin token/);
const scoped = identity({ role: "scoped", scope: { operations: ["read", "search"], collections: ["docs"], tenant_id: hex },
  identity: { kind: "scoped", label: `API key "ci" (k1) · tenant "Acme"`, credential_id: "k1", credential_name: "ci", tenant_id: hex, tenant_name: "Acme" } });
assert.equal(scoped.text, `Signed in as API key "ci" (k1) · tenant "Acme"`);
assert.equal(scoped.detail, `Can read, search on collections docs inside tenant "Acme" (${hex}). Cannot administer the server.`);
assert.match(identity({ role: "scoped", scope: { operations: ["write"], collections: ["*"] } }).detail, /^Can write on all collections\. Cannot/);
const legacy = identity({ role: "read_only" });
assert.equal(legacy.kind, "read_only");
assert.match(legacy.text, /Read-only token \(this server does not report identity details\)/);
assert.match(identity({ role: "admin", identity: { label: "" } }).text, /Admin token \(this server/);
assert.match(identity({ role: "mystery" }).text, /Role "mystery"/);
// Password accounts: role-specific text, tenant placement and a pending password change.
const lowerHex = hex.toLowerCase();
const editor = identity({ role: "scoped", identity: { kind: "user", label: "ann (Editor)", username: "ann", account_role: "editor", tenant_id: lowerHex, tenant_name: "Acme", must_change_password: false } });
assert.equal(editor.kind, "user");
assert.equal(editor.text, "Signed in as ann (Editor)");
assert.equal(editor.detail, `Can read, search and change data inside tenant "Acme" (${lowerHex}). Cannot administer the server.`);
const boss = identity({ role: "admin", identity: { kind: "user", label: "root (Super admin)", account_role: "super_admin", must_change_password: true } });
assert.match(boss.detail, /^Full administrator: can manage users, tenants/);
assert.match(boss.detail, /Choose a new password to continue\.$/);
assert.match(identity({ role: "read_only", identity: { kind: "user", label: "v", account_role: "viewer" } }).detail, /^Can read and search in every collection\. Cannot change data/);

// User validators mirror the server's account rules; nothing invalid is sent.
assert.equal(username(" Alice.Ops@x "), "alice.ops@x");
for (const bad of ["", "ab", ".alice", "a b c", "x".repeat(65), "al\nice", 7, null]) assert.throws(() => username(bad), /Username must be/, JSON.stringify(bad));
const strong = "correct horse battery staple";
assert.equal(password(strong), strong);
assert.equal(password("😀".repeat(15)), "😀".repeat(15));
for (const [bad, pattern] of [["", /required/], [5, /required/], ["x".repeat(14), /15 to 128/], ["x".repeat(129), /15 to 128/], ["😀".repeat(129), /it has 129/],
  [`${"x".repeat(15)}\n`, /control characters/], [`${"x".repeat(15)}\ud800`, /invalid Unicode/]])
  assert.throws(() => password(bad), pattern, JSON.stringify(bad));
assert.equal(userRole("editor"), "editor");
for (const bad of ["admin", "", "toString", "__proto__", undefined]) assert.throws(() => userRole(bad), /Choose a role/, String(bad));
assert.equal(userTenant("  ", "editor"), null);
assert.equal(userTenant("", "super_admin"), null);
assert.equal(userTenant(` ${hex} `, "viewer"), lowerHex);
assert.throws(() => userTenant(hex, "super_admin"), /cannot belong to a tenant/);
assert.throws(() => userTenant("../x", "editor"), /Tenant ID must be/);
assert.equal(userId(` ${hex} `), lowerHex);
for (const bad of ["", "abc", `${hex}0`, "../../v1/database".padEnd(32, "a"), null]) assert.throws(() => userId(bad), /User ID must be/, String(bad));
assert.deepEqual({ ...userRequest({ username: "Ann", password: strong, role: "editor", tenant: hex, mustChange: true, disabled: false }) },
  { username: "ann", password: strong, role: "editor", tenant_id: lowerHex, must_change_password: true, disabled: false });
assert.deepEqual({ ...userRequest({ username: "root1", password: strong, role: "super_admin", tenant: "", mustChange: false, disabled: true }) },
  { username: "root1", password: strong, role: "super_admin", must_change_password: false, disabled: true });
assert.throws(() => userRequest({ username: "ann", password: "short", role: "viewer" }), /15 to 128/);
assert.throws(() => userRequest(null), /Choose a role/);
const account = { id: "a".repeat(32), username: "ann", role: "editor", tenant_id: null, disabled: false, must_change_password: true };
const same = { username: "", role: "editor", tenant: "", disabled: false, mustChange: true };
assert.throws(() => userChanges(undefined, same), /List users first/);
assert.throws(() => userChanges(account, same), /Nothing to change/);
assert.throws(() => userChanges(account, { ...same, username: "ANN" }), /Nothing to change/);
assert.deepEqual({ ...userChanges(account, { ...same, username: "bob.smith" }) }, { username: "bob.smith" });
assert.deepEqual({ ...userChanges(account, { ...same, role: "viewer", tenant: hex, disabled: true, mustChange: false }) },
  { role: "viewer", tenant_id: lowerHex, disabled: true, must_change_password: false });
assert.deepEqual({ ...userChanges({ ...account, tenant_id: lowerHex }, { ...same, role: "super_admin" }) }, { role: "super_admin", tenant_id: null });
assert.throws(() => userChanges(account, { ...same, role: "super_admin", tenant: hex }), /cannot belong to a tenant/);
assert.deepEqual({ ...userView({ ...account, role_label: "Editor", tenant_id: lowerHex, tenant_name: "Acme", disabled: true, created_unix_ms: 0 }) },
  { id: "a".repeat(32), username: "ann", role: "Editor", access: `tenant "Acme" (${lowerHex})`, status: "disabled (cannot sign in)", must_change_password: "yes, at next sign-in" });
assert.equal(userView({ id: "b", username: "root", role: "super_admin", tenant_id: null }).access, "whole server");
assert.equal(userView({ id: "c", username: "v", role: "viewer", tenant_id: null, must_change_password: false }).must_change_password, "no");
assert.equal(userView({ role: "auditor", role_label: "Auditor" }).role, "Auditor");
const users = userList({ items: [account], capacity: 1024 });
assert.deepEqual([users.count, users.limit, users.users[0].role, users.users[0].access], [1, 1024, "Editor", "all collections"]);
assert.throws(() => userList({}), /Unexpected user list/);

// Account graph knobs: sent only when the form supplies them (graph builds), never for super admins.
const graphUtils = require("../src/dashboard/graph.js").utils;
const graphFields = (graphs, access) => ({ graph: { graphs, access } });
assert.deepEqual({ ...userRequest({ username: "Ann", password: strong, role: "editor", tenant: "", ...graphFields("people, docs", "read") }, graphUtils) },
  { username: "ann", password: strong, role: "editor", must_change_password: true, disabled: false, graphs: ["people", "docs"], graph_access: "read" });
assert.deepEqual({ ...userRequest({ username: "Ann", password: strong, role: "viewer", tenant: "", ...graphFields("", "") }, graphUtils) },
  { username: "ann", password: strong, role: "viewer", must_change_password: true, disabled: false });
assert.deepEqual({ ...userRequest({ username: "root1", password: strong, role: "super_admin", tenant: "", ...graphFields("people", "read") }, graphUtils) },
  { username: "root1", password: strong, role: "super_admin", must_change_password: true, disabled: false });
assert.deepEqual({ ...userRequest({ username: "Ann", password: strong, role: "editor", tenant: "", ...graphFields("people", "") }) },
  { username: "ann", password: strong, role: "editor", must_change_password: true, disabled: false });
assert.throws(() => userRequest({ username: "Ann", password: strong, role: "viewer", tenant: "", ...graphFields("", "write") }, graphUtils), /Viewers cannot write graphs/);
assert.throws(() => userRequest({ username: "Ann", password: strong, role: "editor", tenant: hex, ...graphFields("x".repeat(29), "") }, graphUtils), /1 to 28/);
const graphAccount = { ...account, graphs: ["people"], graph_access: "read" };
assert.deepEqual({ ...userChanges(graphAccount, { ...same, username: "bob", ...graphFields("people", "read") }, graphUtils) }, { username: "bob" });
assert.throws(() => userChanges(graphAccount, { ...same, ...graphFields("people", "read") }, graphUtils), /Nothing to change/);
assert.deepEqual({ ...userChanges(graphAccount, { ...same, ...graphFields("[]", "") }, graphUtils) }, { graphs: [], graph_access: null });
assert.deepEqual({ ...userChanges(graphAccount, { ...same, role: "super_admin", ...graphFields("people", "read") }, graphUtils) },
  { role: "super_admin", graphs: null, graph_access: null });
assert.deepEqual({ ...userChanges(account, { ...same, role: "super_admin", ...graphFields("", "") }, graphUtils) }, { role: "super_admin" });
assert.equal(userView(graphAccount, graphUtils).graphs, "read: people");
assert.equal(userView({ ...account, graphs: null, graph_access: null }, graphUtils).graphs, "read and write: every graph");
assert.equal("graphs" in userView(account, graphUtils), false);
assert.equal(userList({ items: [graphAccount] }, graphUtils).users[0].graphs, "read: people");

assert.equal(exportPath("", ""), "/v1/admin/replication/export");
assert.equal(exportPath("18446744073709551615", "16777216"), "/v1/admin/replication/export?after_sequence=18446744073709551615&max_bytes=16777216");
for (const [after, max] of [["01", ""], ["18446744073709551616", ""], ["-1", ""], ["1&x=1", ""], ["", "0"], ["", "16777217"], ["", "1.5"]])
  assert.throws(() => exportPath(after, max), undefined, `${after}/${max}`);
const segmentResponse = { segment_base64: "AAECAw==", lineage: "abc/def", base_sequence: "0", last_sequence: "5", head_sequence: "9" };
const parsed = exportSegment(segmentResponse);
assert.equal(parsed.summary.segment_bytes, 4);
assert.equal(parsed.summary.more_available, true);
assert.equal(exportSegment({ ...segmentResponse, head_sequence: "5" }).summary.more_available, false);
assert.equal(exportFilename(parsed.envelope), "vlite-replication-abc_def-0-5.json");
for (const bad of [null, { ...segmentResponse, segment_base64: "A" }, { ...segmentResponse, last_sequence: 5 }, { ...segmentResponse, lineage: 1 }])
  assert.throws(() => exportSegment(bad));

// Gating: bootstrap admin plus real feature flags; replication by read-all reach.
const routes = ["/v1/admin/replication/export"];
const adminCaps = { role: "admin", features: { tenants: true, tls_reload: true, native_tls: true }, routes };
assert.equal(availability(adminCaps).tenants.allowed, true);
assert.equal(availability(adminCaps).tls.allowed, true);
assert.equal(availability(adminCaps, false).tenants.allowed, false);
const disabled = availability({ role: "admin", features: { tenants: false, tls_reload: false, native_tls: true }, routes: [] });
assert.match(disabled.tenants.reason, /VLITE_ADMIN_DIR/);
assert.match(disabled.tls.reason, /no file-backed TLS listener/);
assert.match(disabled.replication.reason, /does not expose/);
const ro = availability({ role: "read_only", features: { tenants: true, tls_reload: true }, routes });
assert.match(ro.tenants.reason, /bootstrap admin/);
assert.match(ro.tls.reason, /bootstrap admin/);
assert.equal(ro.replication.allowed, true);
assert.equal(availability({ role: "scoped", features: { tenants: true }, routes, scope: { operations: ["read"], collections: ["*"] } }).replication.allowed, true);
assert.equal(availability({ role: "scoped", features: { tenants: true }, routes, scope: { operations: ["read"], collections: ["docs"] } }).replication.allowed, false);
assert.equal(availability({ role: "scoped", features: { tenants: true }, routes, scope: { operations: ["read"], collections: ["*"] } }).tenants.allowed, false);
// Lifecycle needs tenants plus a server that advertises the lifecycle feature or routes.
assert.match(availability(adminCaps).lifecycle.reason, /cannot show tenant usage/);
assert.equal(availability({ ...adminCaps, features: { ...adminCaps.features, tenant_lifecycle: true } }).lifecycle.allowed, true);
assert.equal(availability({ ...adminCaps, routes: ["/v1/admin/tenants/{id}/usage"] }).lifecycle.allowed, true);
assert.match(ro.lifecycle.reason, /bootstrap admin/);
assert.match(disabled.lifecycle.reason, /VLITE_ADMIN_DIR/);
assert.match(availability(null, false).lifecycle.reason, /Sign in first/);
// User management needs a super admin and a server with accounts enabled.
assert.equal(availability({ ...adminCaps, features: { ...adminCaps.features, accounts: true } }).users.allowed, true);
assert.match(availability(adminCaps).users.reason, /VLITE_ADMIN_DIR/);
assert.match(ro.users.reason, /requires a super admin/);
assert.match(availability(null, false).users.reason, /Sign in first/);
assert.match(explain(Object.assign(new Error("HTTP 409: cannot_modify_self"), { code: "cannot_modify_self", status: 409 })), /Use Change password/);
assert.match(explain(Object.assign(new Error("HTTP 422: weak_password"), { code: "weak_password", status: 422 })), /less predictable/);
assert.match(explain(Object.assign(new Error("HTTP 409: username_taken"), { code: "username_taken", status: 409 })), /ignore case/);
assert.match(explain(Object.assign(new Error("HTTP 403"), { code: "tenant_suspended", status: 403 })), /Resume the tenant first/);
assert.match(explain(Object.assign(new Error("HTTP 403"), { code: "tenant_unavailable", status: 403 })), /was deleted/);
assert.match(explain(Object.assign(new Error("HTTP 409: tenant_not_empty: x"), { code: "tenant_not_empty", status: 409 })), /Drop those collections and graphs first/);
assert.match(explain(Object.assign(new Error("HTTP 422"), { code: "tls_reload_failed" })), /previous certificates remain active/);

// Init wiring with a fake ctx following app.js semantics.
function fakeCtx() {
  const ctx = {
    calls: [], responses: [], errors: [], confirms: [], answer: true, isConnected: true, caps: adminCaps, statuses: [],
    // app.js's apiBase (the vlite-api-base meta): requests go to `${apiBase}${path}`, here the site root.
    apiBase: "",
    connected: () => ctx.isConnected, capabilities: () => ctx.caps,
    api: async (method, path, body, options) => {
      ctx.calls.push({ method, path, body, options });
      const next = ctx.responses.shift();
      if (typeof next === "function") return next();
      if (next instanceof Error) throw next;
      return next;
    },
    confirm: async (message) => { ctx.confirms.push(message); return typeof ctx.answer === "function" ? ctx.answer() : ctx.answer; },
    run: async (fn) => { try { await fn(); } catch (error) { ctx.errors.push(error); } },
    status: (message) => ctx.statuses.push(message),
    reads: [], readResponses: [],
    background: async (path) => {
      ctx.reads.push(path);
      const next = ctx.readResponses.shift();
      if (next instanceof Error) throw next;
      if (next === undefined) throw new Error("unexpected background read");
      return next;
    },
  };
  return ctx;
}
const reset = () => { for (const e of Object.values(elements)) { e.listeners.length = 0; e.inputs.length = 0; e.changes.length = 0; e.value = ""; e.textContent = ""; e.disabled = false; e.checked = false; e.hidden = false; e.attributes = {}; e.children = []; } };

(async () => {
  // Missing markup fails loudly; init itself issues no requests.
  {
    const saved = elements["tls-result"]; delete elements["tls-result"];
    assert.throws(() => init(fakeCtx()), /#tls-result/);
    elements["tls-result"] = saved; reset();
  }
  let ctx = fakeCtx();
  let tools = init(ctx);
  assert.deepEqual(Object.keys(tools).sort(), ["capabilities", "disconnect", "forgetAccountCancels", "gate"]);
  tools.capabilities(adminCaps);
  assert.equal(ctx.calls.length, 0);
  assert.equal(elements["replication-export"].disabled, false);
  assert.equal(elements["replication-download"].disabled, true);

  // Tenant list and create happy path.
  ctx.responses.push({ items: [{ id: hex.toLowerCase(), name: "acme", max_vectors: 10 }] });
  await elements["tenant-list"].click();
  assert.deepEqual(ctx.calls.at(-1).path, "/v1/admin/tenants");
  assert.match(elements["tenant-result"].textContent, /acme/);
  elements["tenant-name"].value = "team é";
  elements["tenant-max-vectors"].value = "1000";
  ctx.responses.push({ tenant: { id: "f".repeat(32), name: "team é", max_vectors: 1000 } });
  await elements["tenant-create"].click();
  assert.deepEqual({ ...ctx.calls.at(-1).body }, { name: "team é", max_vectors: 1000 });
  assert.equal(ctx.calls.at(-1).method, "POST");
  assert.match(ctx.confirms.at(-1), /aggregate limit of 1000/);
  assert.equal(elements["tenant-id"].value, "f".repeat(32));

  // Unsafe input never reaches the API.
  const before = ctx.calls.length;
  elements["tenant-max-vectors"].value = "18446744073709551615";
  await elements["tenant-create"].click();
  elements["tenant-max-vectors"].value = "";
  elements["tenant-name"].value = "bad\nname";
  await elements["tenant-create"].click();
  elements["tenant-id"].value = "../database";
  await elements["tenant-delete"].click();
  assert.equal(ctx.calls.length, before);
  assert.match(elements["tenant-result"].textContent, /Tenant ID must be/);

  // Confirmation declined sends nothing.
  ctx.answer = false;
  elements["tenant-id"].value = hex;
  await elements["tenant-delete"].click();
  await elements["tls-reload"].click();
  assert.equal(ctx.calls.length, before);
  assert.match(ctx.confirms.at(-2), /tenant_not_empty/);
  assert.match(ctx.confirms.at(-1), /Nothing is uploaded/);
  ctx.answer = true;

  // Delete error explains nonempty rejection.
  ctx.responses.push(Object.assign(new Error("HTTP 409: tenant_not_empty: drop tenant collections before deleting the tenant"), { status: 409, code: "tenant_not_empty" }));
  await elements["tenant-delete"].click();
  assert.equal(ctx.calls.at(-1).method, "DELETE");
  assert.equal(ctx.calls.at(-1).path, `/v1/admin/tenants/${hex.toLowerCase()}`);
  assert.match(elements["tenant-result"].textContent, /Drop those collections and graphs first/);
  ctx.responses.push({ deleted: true });
  await elements["tenant-delete"].click();
  assert.match(elements["tenant-result"].textContent, /"deleted": true/);

  // Lifecycle: older servers get an explanation and no request.
  let lifecycleCount = ctx.calls.length;
  elements["tenant-id"].value = hex;
  await elements["tenant-usage"].click();
  assert.equal(ctx.calls.length, lifecycleCount);
  assert.match(elements["tenant-result"].textContent, /cannot show tenant usage/);
  ctx.caps = { ...adminCaps, features: { ...adminCaps.features, tenant_lifecycle: true } };
  const lower = hex.toLowerCase();
  ctx.responses.push({ tenant: { id: lower, name: "acme", max_vectors: 10, state: "active" }, collections: [], vectors: 3, max_vectors: 10, remaining_vectors: 7, over_quota: false, credentials: { active: 1, expired: 0, revoked: 0 } });
  await elements["tenant-usage"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, ctx.calls.at(-1).body], ["GET", `/v1/admin/tenants/${lower}/usage`, undefined]);
  assert.match(elements["tenant-result"].textContent, /"remaining_vectors": 7/);
  assert.match(elements["tenant-result"].textContent, /"active": 1/);

  // Settings: invalid choices send nothing; a confirmed save sends PUT and clears the form.
  lifecycleCount = ctx.calls.length;
  await elements["tenant-save-settings"].click();
  assert.match(elements["tenant-result"].textContent, /Nothing to change/);
  elements["tenant-new-limit"].value = "50";
  elements["tenant-limit-mode"].value = "keep";
  await elements["tenant-save-settings"].click();
  assert.match(elements["tenant-result"].textContent, /not "Set a new limit"/);
  assert.equal(ctx.calls.length, lifecycleCount);
  elements["tenant-new-name"].value = "Acme Prod";
  elements["tenant-limit-mode"].value = "set";
  ctx.answer = false;
  await elements["tenant-save-settings"].click();
  assert.equal(ctx.calls.length, lifecycleCount);
  assert.match(ctx.confirms.at(-1), /rename it to "Acme Prod" and set its vector limit to 50/);
  ctx.answer = true;
  ctx.responses.push({ tenant: { id: lower, name: "Acme Prod", max_vectors: 50, state: "active" } });
  await elements["tenant-save-settings"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, { ...ctx.calls.at(-1).body }], ["PUT", `/v1/admin/tenants/${lower}/settings`, { name: "Acme Prod", max_vectors: 50 }]);
  assert.match(elements["tenant-result"].textContent, /"name": "Acme Prod"/);
  assert.deepEqual([elements["tenant-new-name"].value, elements["tenant-limit-mode"].value, elements["tenant-new-limit"].value], ["", "keep", ""]);
  elements["tenant-limit-mode"].value = "unlimited";
  ctx.responses.push({ tenant: { id: lower, name: "Acme Prod", max_vectors: null, state: "active" } });
  await elements["tenant-save-settings"].click();
  assert.deepEqual({ ...ctx.calls.at(-1).body }, { max_vectors: null });
  assert.match(ctx.confirms.at(-1), /remove its vector limit/);

  // Suspend and resume are confirmed, body-less POSTs; server errors are explained.
  ctx.responses.push({ tenant: { id: lower, name: "Acme Prod", max_vectors: null, state: "suspended", suspended_unix_ms: 1000 } });
  await elements["tenant-suspend"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, ctx.calls.at(-1).body], ["POST", `/v1/admin/tenants/${lower}/suspend`, undefined]);
  assert.match(ctx.confirms.at(-1), /Every API key bound to it is refused/);
  assert.match(elements["tenant-result"].textContent, /suspended \(API keys blocked\)/);
  ctx.responses.push({ tenant: { id: lower, name: "Acme Prod", max_vectors: null, state: "active" } });
  await elements["tenant-resume"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path], ["POST", `/v1/admin/tenants/${lower}/resume`]);
  assert.match(elements["tenant-result"].textContent, /"state": "active"/);
  ctx.responses.push(Object.assign(new Error("HTTP 404: tenant_not_found"), { status: 404, code: "tenant_not_found" }));
  await elements["tenant-resume"].click();
  assert.match(elements["tenant-result"].textContent, /No live tenant has this ID/);
  ctx.caps = adminCaps;

  // Users: List caches accounts; entering a listed ID loads it; Save sends only changed fields.
  ctx.caps = { ...adminCaps, features: { ...adminCaps.features, accounts: true } };
  tools.capabilities(ctx.caps);
  assert.equal(elements["user-result"].textContent, "");
  const uid = "a".repeat(32);
  const ann = { id: uid, username: "ann", role: "editor", role_label: "Editor", tenant_id: null, tenant_name: null, disabled: false, must_change_password: true };
  ctx.responses.push({ items: [ann], capacity: 1024 });
  await elements["user-list"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, ctx.calls.at(-1).body], ["GET", "/v1/admin/users", undefined]);
  assert.match(elements["user-result"].textContent, /"count": 1/);
  assert.match(elements["user-result"].textContent, /"access": "all collections"/);
  elements["user-id"].value = ` ${uid.toUpperCase()} `;
  elements["user-id"].input();
  assert.deepEqual([elements["user-username"].value, elements["user-role"].value, elements["user-tenant"].value, elements["user-must-change"].checked, elements["user-disabled"].checked],
    ["ann", "editor", "", true, false]);
  assert.match(elements["user-result"].textContent, /"loaded"/);
  let userCalls = ctx.calls.length;
  await elements["user-save"].click();
  assert.equal(ctx.calls.length, userCalls);
  assert.match(elements["user-result"].textContent, /Nothing to change/);
  elements["user-role"].value = "viewer";
  elements["user-disabled"].checked = true;
  ctx.answer = false;
  await elements["user-save"].click();
  assert.equal(ctx.calls.length, userCalls);
  assert.equal(ctx.confirms.at(-1), `Update "ann" (${uid}): role → Viewer; account disabled → yes? Their open sessions end and they sign in again.`);
  ctx.answer = true;
  ctx.responses.push({ user: { ...ann, role: "viewer", role_label: "Viewer", disabled: true }, changed: ["role", "disabled"] });
  await elements["user-save"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, { ...ctx.calls.at(-1).body }], ["PUT", `/v1/admin/users/${uid}`, { role: "viewer", disabled: true }]);
  assert.match(elements["user-result"].textContent, /"status": "disabled \(cannot sign in\)"/);
  await elements["user-save"].click();
  assert.match(elements["user-result"].textContent, /Nothing to change/);

  // Create validates locally, confirms, clears the password field and fills in the new ID.
  elements["user-id"].value = "";
  elements["user-username"].value = "Bob";
  elements["user-password"].value = "short";
  elements["user-role"].value = "viewer";
  elements["user-tenant"].value = "";
  elements["user-must-change"].checked = true;
  elements["user-disabled"].checked = false;
  userCalls = ctx.calls.length;
  await elements["user-create"].click();
  assert.match(elements["user-result"].textContent, /15 to 128 characters/);
  elements["user-password"].value = strong;
  elements["user-role"].value = "super_admin";
  elements["user-tenant"].value = hex;
  await elements["user-create"].click();
  assert.match(elements["user-result"].textContent, /cannot belong to a tenant/);
  assert.equal(ctx.calls.length, userCalls);
  elements["user-tenant"].value = "";
  const bobId = "b".repeat(32);
  ctx.responses.push({ user: { id: bobId, username: "bob", role: "super_admin", tenant_id: null, disabled: false, must_change_password: true } });
  await elements["user-create"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, { ...ctx.calls.at(-1).body }],
    ["POST", "/v1/admin/users", { username: "bob", password: strong, role: "super_admin", must_change_password: true, disabled: false }]);
  assert.equal(ctx.confirms.at(-1), `Add super admin "bob" with access to the whole server? They must choose a new password at their first sign-in. Share the password with them privately.`);
  assert.equal(elements["user-password"].value, "");
  assert.equal(elements["user-id"].value, bobId);
  assert.match(elements["user-result"].textContent, /"added"/);

  // Set new password requires a password; the request carries the must-change choice.
  userCalls = ctx.calls.length;
  await elements["user-reset-password"].click();
  assert.equal(ctx.calls.length, userCalls);
  assert.match(elements["user-result"].textContent, /New password is required/);
  elements["user-password"].value = strong;
  elements["user-must-change"].checked = false;
  ctx.responses.push({ user: { id: bobId, username: "bob", role: "super_admin", tenant_id: null, disabled: false, must_change_password: false } });
  await elements["user-reset-password"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, { ...ctx.calls.at(-1).body }], ["POST", `/v1/admin/users/${bobId}/password`, { password: strong, must_change_password: false }]);
  assert.equal(ctx.confirms.at(-1), `Set a new password for "bob" (${bobId})? Their open sessions end. Share the password with them privately.`);
  assert.equal(elements["user-password"].value, "");

  // Delete explains server refusals; a deleted account must be listed again before saving.
  ctx.responses.push(Object.assign(new Error("HTTP 409: cannot_modify_self"), { status: 409, code: "cannot_modify_self" }));
  await elements["user-delete"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path], ["DELETE", `/v1/admin/users/${bobId}`]);
  assert.match(ctx.confirms.at(-1), /cannot undo this\.$/);
  assert.match(elements["user-result"].textContent, /Use Change password/);
  ctx.responses.push({ deleted: true });
  await elements["user-delete"].click();
  assert.match(elements["user-result"].textContent, /"deleted": true/);
  userCalls = ctx.calls.length;
  await elements["user-save"].click();
  assert.equal(ctx.calls.length, userCalls);
  assert.match(elements["user-result"].textContent, /List users first/);

  // Disconnect forgets the typed password and the cached accounts.
  elements["user-password"].value = strong;
  tools.disconnect();
  assert.equal(elements["user-password"].value, "");
  assert.equal(elements["user-result"].textContent, "");
  elements["user-id"].value = uid;
  elements["user-username"].value = "";
  elements["user-id"].input();
  assert.equal(elements["user-username"].value, "");
  ctx.caps = adminCaps;
  tools.capabilities(adminCaps);
  assert.match(elements["user-result"].textContent, /User accounts are disabled/);

  // TLS reload uses the body-less POST schema.
  ctx.responses.push({ reloaded: 2 });
  await elements["tls-reload"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path, ctx.calls.at(-1).body], ["POST", "/v1/admin/tls/reload", undefined]);
  assert.match(elements["tls-result"].textContent, /"reloaded": 2/);
  ctx.responses.push(Object.assign(new Error("HTTP 422: tls_reload_failed"), { status: 422, code: "tls_reload_failed" }));
  await elements["tls-reload"].click();
  assert.match(elements["tls-result"].textContent, /previous certificates remain active/);

  // Replication export, continuation and download.
  elements["replication-max-bytes"].value = "1024";
  ctx.responses.push(segmentResponse);
  await elements["replication-export"].click();
  assert.equal(ctx.calls.at(-1).path, "/v1/admin/replication/export?max_bytes=1024");
  assert.equal(elements["replication-after"].value, "5");
  assert.equal(elements["replication-download"].disabled, false);
  assert.doesNotMatch(elements["replication-result"].textContent, /AAECAw/);
  await elements["replication-download"].click();
  assert.equal(downloads.at(-1), "vlite-replication-abc_def-0-5.json");

  // Disconnect during a pending request: stale result is discarded and outputs cleared.
  let release;
  ctx.responses.push(() => new Promise((resolve) => { release = resolve; }));
  const pending = elements["tenant-list"].click();
  await new Promise((resolve) => setImmediate(resolve));
  tools.disconnect();
  ctx.isConnected = false;
  release({ items: [{ id: hex, name: "late", max_vectors: null }] });
  await pending;
  assert.equal(elements["tenant-result"].textContent, "");
  assert.equal(elements["replication-result"].textContent, "");
  assert.equal(elements["replication-after"].value, "");
  assert.equal(elements["replication-export"].disabled, true);
  assert.equal(elements["replication-download"].disabled, true);

  // Disconnect while confirming: nothing is sent after confirmation.
  ctx.isConnected = true;
  tools.capabilities(adminCaps);
  const sent = ctx.calls.length;
  ctx.answer = () => { tools.disconnect(); return true; };
  await elements["tls-reload"].click();
  assert.equal(ctx.calls.length, sent);
  assert.equal(elements["tls-result"].textContent, "");
  ctx.answer = true;

  // Stale errors from ctx.api are not written.
  ctx.responses.push(Object.assign(new Error("Connection or collection changed; response discarded"), { stale: true }));
  await elements["tls-reload"].click();
  assert.equal(elements["tls-result"].textContent, "");

  // Gating: non-admin and disabled features get explicit messages and no requests.
  const count = ctx.calls.length;
  ctx.caps = { role: "read_only", features: { tenants: true, tls_reload: true }, routes };
  tools.capabilities(ctx.caps);
  assert.match(elements["tenant-result"].textContent, /bootstrap admin/);
  assert.match(elements["tls-result"].textContent, /bootstrap admin/);
  assert.match(elements["user-result"].textContent, /User management requires a super admin/);
  assert.equal(elements["replication-result"].textContent, "");
  await elements["tenant-list"].click();
  await elements["tls-reload"].click();
  await elements["tenant-suspend"].click();
  await elements["user-list"].click();
  await elements["user-delete"].click();
  assert.equal(ctx.calls.length, count);
  ctx.caps = { role: "admin", features: { tenants: false, tls_reload: false, native_tls: true }, routes: [] };
  tools.capabilities(ctx.caps);
  assert.match(elements["tenant-result"].textContent, /disabled/);
  assert.match(elements["tls-result"].textContent, /no file-backed TLS listener/);
  assert.match(elements["replication-result"].textContent, /does not expose/);
  assert.equal(elements["replication-export"].disabled, true);
  await elements["tenant-create"].click();
  await elements["replication-export"].click();
  assert.equal(ctx.calls.length, count);
  await backupPreviewTests();
  await compactionTests();
  await cloudBackupTests();
  await autoFailoverTests();
  await tenantDeploymentTests();
  await tenantDeploymentWriteTests();
  await deliveryTests();
  await dedicatedCreateTests();
  console.log("admin tools tests passed");
})().catch((error) => { console.error(error); process.exit(1); });

async function backupPreviewTests() {
  reset();
  timers.length = 0;
  const ctx = fakeCtx(), tools = init(ctx);
  const select = elements["backup-name"], start = elements["backup-preview"], refresh = elements["backup-preview-refresh"];
  const status = elements["backup-preview-status"], grid = elements["backup-preview-facts"];
  const facts = () => grid.children.flatMap(row => row.children.map(cell => cell.textContent)).join(" ");
  const name = "backup-123-4-5.vlite", path = `/v1/admin/backups/${name}/compaction-preview`;
  const running = { id: "1234567890abcdef", name, status: "running" };
  const report = { source_bytes: 4096, candidate_bytes: 1024, saved_bytes: 3072, elapsed_ms: 210,
    records: 7, graphs: 2, active_keys: 5, unmatched_keys: 1, memory_bindings: 2, memory_bindings_valid: false,
    orphan_bindings: null, history_floor_sequence: "9007199254740993" };
  const done = { ...running, status: "succeeded", report };
  const caps = { role: "admin", features: { backup_compaction_preview: true, compaction: false } };
  select.value = name;
  for (const denied of [adminCaps, { ...caps, role: "read_only" }, { ...caps, role: "scoped" }]) {
    tools.capabilities(ctx.caps = denied);
    assert.ok(start.disabled && refresh.disabled);
    await start.click();
    await refresh.click();
  }
  tools.capabilities(ctx.caps = caps);
  for (const invalid of ["", "../backup-x.vlite", "restore-a.vlite"]) {
    select.value = invalid;
    select.change();
    await start.click();
  }
  select.value = name;
  select.change();
  assert.equal(start.disabled, false, "not gated on live compaction");
  ctx.answer = false;
  await start.click();
  assert.equal(ctx.calls.length + ctx.reads.length, 0);
  ctx.answer = true;
  ctx.responses.push(running);
  await start.click();
  assert.ok(start.disabled);
  await start.click();
  assert.equal(ctx.calls.length, 1);
  assert.deepEqual([ctx.calls[0].method, ctx.calls[0].path, ctx.calls[0].options.data], ["POST", path, false]);
  assert.deepEqual(Object.keys(ctx.calls[0].body), []);
  // A collection change aborts background reads; live compaction can also temporarily fence them.
  ctx.readResponses.push(Object.assign(new Error("collection changed"), { name: "AbortError" }),
    Object.assign(new Error("in maintenance"), { status: 503 }));
  await timers.at(-1).fn();
  assert.ok(start.disabled, "keep watching the accepted preview after an interrupted GET");
  const firstDelay = timers.at(-1).ms;
  await timers.at(-1).fn();
  assert.ok(start.disabled && timers.at(-1).ms > firstDelay);
  ctx.readResponses.push(done);
  await timers.at(-1).fn();
  assert.deepEqual(ctx.reads, [path, path, path]);
  assert.equal(ctx.calls.length, 1, "retry the status read, not the submission");
  assert.equal(start.disabled, false);
  assert.equal(status.attributes["data-tone"], "blocked");
  assert.match(status.textContent, /3,072 bytes/);
  for (const value of ["4,096 bytes", "1,024 bytes", "210 ms", "7 records", "2 graphs", "1 unmatched", "9007199254740993", "new snapshot"])
    assert.ok(facts().includes(value), `${value}: ${facts()}`);
  assert.match(facts(), /2 .*not match/);
  ctx.readResponses.push({ ...done, report: { ...report, candidate_bytes: 4200, saved_bytes: 0, records: 1, graphs: 1,
    unmatched_keys: 0, memory_bindings_valid: true, orphan_bindings: 1 } });
  await refresh.click();
  assert.match(status.textContent, /no space/i);
  assert.match(status.textContent, /104 bytes larger/);
  assert.match(facts(), /4,200 bytes/);
  assert.ok(facts().includes("1 record, 1 graph "));
  assert.ok(facts().includes("1 orphaned record "));
  assert.equal(status.attributes["data-tone"], "blocked");
  ctx.readResponses.push({ ...done, report: { ...report, saved_bytes: 9999 } });
  await refresh.click();
  assert.match(status.textContent, /invalid/i);
  assert.equal(facts(), "");
  ctx.readResponses.push({ ...running, status: "failed", error: { code: "verification_failed", message: "Checksum mismatch" } });
  await refresh.click();
  assert.match(status.textContent, /Checksum mismatch/);
  ctx.responses.push(running);
  await start.click();
  ctx.readResponses.push({ ...done, id: "aaaaaaaaaaaaaaaa" });
  await timers.at(-1).fn();
  assert.match(status.textContent, /replaced/i);
  assert.equal(facts(), "");
  for (const stop of [() => { select.value = "backup-2.vlite"; select.change(); }, () => tools.disconnect()]) {
    select.value = name;
    select.change();
    ctx.responses.push(running);
    await start.click();
    let release;
    ctx.readResponses.push(new Promise(resolve => { release = resolve; }));
    const pending = timers.at(-1).fn();
    stop();
    release(done);
    await pending;
    assert.equal(facts(), "", "a late reply cannot repopulate the old backup");
    assert.ok(!status.textContent.includes(name));
  }
}

// ---- File compaction: pure helpers, then the card controller against a fake backend. ----
async function compactionTests() {
  const { formatBytes, compactionForm, compactionSettings, compactionOutcome, compactionView, idempotencyKey } = utils;
  const MIB = 1048576;
  const flush = () => new Promise((resolve) => setImmediate(resolve));
  assert.equal(formatBytes(0), "0 bytes");
  assert.equal(formatBytes(1536), "1.5 KiB (1,536 bytes)");
  assert.equal(formatBytes(-1), "unknown");
  assert.equal(idempotencyKey((b) => b), "00000000-0000-4000-8000-000000000000");
  assert.match(idempotencyKey(), /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  const settings = { enabled: false, daily_start_utc: "02:00", window_minutes: 60, max_run_seconds: 900, min_file_bytes: 256 * MIB,
    min_growth_bytes: 128 * MIB, min_growth_percent: 25, cooldown_hours: 168, max_source_bytes: 1024 * MIB, history_policy: "unacknowledged" };
  // Round trip: what the form shows is exactly what Save sends back.
  assert.deepEqual({ ...compactionSettings(compactionForm(settings)).settings }, settings);
  assert.equal(compactionForm(settings).minFile, "256");
  const bad = compactionSettings({ ...compactionForm(settings), start: "25:00", window: "4", minFile: "10", maxSource: "2048", growthPercent: "5", cooldown: "1", enabled: true });
  assert.deepEqual(Object.keys(bad.errors).sort(), ["cooldown", "growthPercent", "history", "maxSource", "minFile", "start", "window"]);
  assert.equal(bad.settings, undefined);
  assert.match(compactionSettings({ ...compactionForm(settings), maxRun: "3600" }).errors.maxRun, /at most 3540 seconds/);
  assert.match(compactionSettings({ ...compactionForm(settings), minFile: "2000" }).errors.minFile, /largest file size/);
  // The test profile has no 64 MiB floor, so tiny qualification files can be scheduled.
  const tiny = compactionSettings({ ...compactionForm(settings), minFile: "0", minGrowth: "0.001", maxSource: "1" }, 0);
  assert.equal(tiny.settings.min_file_bytes, 0);
  assert.equal(tiny.settings.min_growth_bytes, 1049);
  assert.ok(compactionSettings({ ...compactionForm(settings), minFile: "0" }).errors.minFile);
  assert.equal(compactionSettings({ ...compactionForm(settings), enabled: true, history: true }).settings.history_policy, "resnapshot_allowed");
  assert.match(compactionOutcome({ outcome: "skipped", code: "no_material_savings" }), /kept using the original file.*not have been meaningfully smaller/);
  assert.match(compactionOutcome({ outcome: "failed", selection: "committed" }), /after switching/);

  const status = (over = {}) => ({ capability: true, profile: "linux_ext4", test_profile: false, available: true, reasons: [],
    file: { name: "data.vlite", bytes: 300 * MIB, sampled_unix_ms: 10 }, settings: { ...settings }, settings_version: 3, history_acknowledged: false,
    schedule: { enabled: false, suspended: false, failures: 0, baseline_bytes: null, growth_bytes: null, next_window_unix_ms: null, in_window: false, next_eligible_unix_ms: null },
    job: null, last_job: null, phase: null, fence: "open", recovery: { required: false, retained_bytes: 0, retained_copies: 0 }, selection: null, ...over });
  const job = (over = {}) => ({ id: "job-1", trigger: "manual", phase: "building", cancel_requested: false, created_unix_ms: 1, selection: "none", ...over });
  let view = compactionView(status());
  assert.equal(view.tone, "ready");
  assert.equal(view.canStart, true);
  assert.ok(view.facts.some(([k, v]) => k === "Last run" && v === "Never"));
  view = compactionView(status({ available: false, reasons: [{ code: "history_ack_required", message: "ack" }, { code: "unqualified_filesystem", message: "Not a qualified file system." }] }));
  assert.deepEqual(view.reasons, ["Not a qualified file system."]);
  assert.equal(view.canStart, false);
  view = compactionView(status({ available: false, job: job(), reasons: [{ code: "job_active", message: "busy" }] }));
  assert.equal(view.tone, "busy");
  assert.match(view.headline, /started from Compact now.*Building the compacted copy|In progress/);
  assert.deepEqual([view.canStart, view.canCancel, view.watch, view.reasons.length], [false, true, true, 0]);
  assert.equal(compactionView(status({ job: job({ phase: "selecting" }) })).canCancel, false);
  assert.equal(compactionView(status({ job: job({ cancel_requested: true }) })).canCancel, false);
  view = compactionView(status({ recovery: { required: true, code: "selection_unresolved", retained_bytes: 5, retained_copies: 1 } }));
  assert.equal(view.tone, "blocked");
  assert.equal(view.canStart, false);
  assert.ok(view.facts.some(([k]) => k === "Recovery copies kept"));
  assert.equal(compactionView(status({ fence: "maintenance" })).watch, true);
  assert.equal(compactionView({ capability: false, reasons: [{ code: "managed_runtime_required", message: "managed" }], settings: null, job: null }).headline, "Not available on this server.");
  const last = { id: "job-1", trigger: "manual", outcome: "succeeded", selection: "committed", before_bytes: 300 * MIB, after_bytes: 100 * MIB, saved_bytes: 200 * MIB, finished_unix_ms: 1 };
  assert.ok(compactionView(status({ last_job: last })).facts.some(([k, v]) => k === "Last size change" && /saved 200 MiB/.test(v)));
  assert.ok(compactionView(status({ settings: { ...settings, enabled: true }, schedule: { suspended: true, failures: 3 } })).facts.some(([, v]) => /Suspended after 3/.test(v)));

  // Controller wired to a fake backend.
  reset();
  timers.length = 0;
  const ctx = fakeCtx();
  const caps = { role: "admin", features: { compaction: true }, routes: [] };
  ctx.caps = caps;
  const tools = init(ctx);
  ctx.readResponses.push(status());
  tools.capabilities(caps);
  await flush();
  assert.deepEqual(ctx.reads, ["/v1/admin/compaction"]);
  assert.equal(ctx.calls.length, 0, "status loads through the background reader, not a foreground request");
  assert.match(elements["compaction-status"].textContent, /^Ready/);
  assert.equal(elements["compaction-status"].attributes["data-tone"], "ready");
  assert.equal(elements["compaction-window"].value, "60");
  assert.equal(elements["compaction-min-file"].value, "256");
  assert.match(elements["compaction-local-time"].textContent, /02:00 UTC is/);
  assert.equal(elements["compaction-facts"].children.length > 2, true);
  assert.equal(elements["compaction-reasons"].hidden, true);
  assert.deepEqual([elements["compaction-start"].disabled, elements["compaction-cancel"].disabled, elements["compaction-save"].disabled, elements["compaction-enabled"].disabled], [false, true, false, false]);
  assert.equal(timers.length, 0, "an idle card does not poll");

  // Compact now needs both acknowledgements on every start.
  await elements["compaction-start"].click();
  assert.match(ctx.errors.at(-1).message, /Tick both/);
  assert.equal(elements["compaction-ack-error"].textContent, "Tick both statements to continue.");
  assert.equal(elements["compaction-ack"].attributes["aria-invalid"], "true");
  assert.equal(ctx.calls.length, 0);
  elements["compaction-ack-downtime"].checked = elements["compaction-ack-history"].checked = true;
  ctx.answer = false;
  await elements["compaction-start"].click();
  assert.equal(ctx.calls.length, 0, "declining the confirmation sends nothing");
  assert.match(ctx.confirms.at(-1), /Reads and writes pause.*900 seconds.*new snapshot/);
  ctx.answer = true;
  // Unknown outcome (503): the retry reuses the same idempotency key.
  ctx.responses.push(Object.assign(new Error("HTTP 503"), { status: 503 }));
  await elements["compaction-start"].click();
  ctx.responses.push({ job: job({ phase: "preflight" }), replayed: true });
  ctx.readResponses.push(status({ available: false, job: job(), fence: "maintenance", reasons: [{ code: "job_active", message: "busy" }] }));
  await elements["compaction-start"].click();
  const [first, second] = ctx.calls;
  assert.deepEqual([first.method, first.path], ["POST", "/v1/admin/compaction/jobs"]);
  assert.equal(first.body.idempotency_key, second.body.idempotency_key);
  assert.deepEqual({ ...second.body, idempotency_key: "k" }, { expected_version: 3, acknowledge_downtime: true, acknowledge_history: true, idempotency_key: "k" });
  assert.equal(elements["compaction-ack-downtime"].checked || elements["compaction-ack-history"].checked, false, "acknowledgements reset after a start");
  assert.match(elements["compaction-result"].textContent, /"replayed": true/);
  assert.match(elements["compaction-status"].textContent, /In progress/);
  assert.deepEqual([elements["compaction-start"].disabled, elements["compaction-cancel"].disabled, elements["compaction-save"].disabled, elements["compaction-window"].disabled], [true, false, true, true]);
  assert.equal(timers.at(-1).ms, 5000);

  // A dropped poll while the file switches keeps watching instead of failing.
  ctx.readResponses.push(new Error("Failed to fetch"));
  let tick = timers.at(-1); await tick.fn();
  assert.match(elements["compaction-status"].textContent, /Waiting for the server to answer \(attempt 1\)/);
  assert.notEqual(timers.at(-1), tick);
  assert.equal(timers.at(-1).ms, 5000);
  ctx.readResponses.push(new Error("Failed to fetch"));
  tick = timers.at(-1); await tick.fn();
  assert.match(elements["compaction-status"].textContent, /attempt 2/);
  assert.equal(timers.at(-1).ms, 10000, "dropped polls back off toward 30 seconds");

  // Cancel goes to the running job and is refused once past the safe point.
  ctx.responses.push({ job: job({ cancel_requested: true }) });
  ctx.readResponses.push(status({ available: false, job: job({ cancel_requested: true }), fence: "maintenance" }));
  await elements["compaction-cancel"].click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path], ["POST", "/v1/admin/compaction/jobs/job-1/cancel"]);
  assert.match(ctx.confirms.at(-1), /original file stays in use/);
  assert.match(elements["compaction-status"].textContent, /Cancellation requested/);
  assert.equal(elements["compaction-cancel"].disabled, true);
  const callsBefore = ctx.calls.length;
  await elements["compaction-cancel"].click();
  assert.equal(ctx.calls.length, callsBefore);

  // Polling reports the finished run with before/after sizes and then stops.
  ctx.readResponses.push(status({ last_job: { ...last, outcome: "cancelled", code: "cancelled", selection: "none", after_bytes: null, saved_bytes: null } }));
  tick = timers.at(-1); timers.length = 0; await tick.fn();
  assert.match(elements["compaction-status"].textContent, /^Cancelled: the server kept using the original file\. Reason: an administrator cancelled it\. Ready/);
  assert.equal(timers.length, 0);
  ctx.readResponses.push(status({ last_job: last, schedule: { baseline_bytes: 100 * MIB, growth_bytes: 0 } }));
  await elements["compaction-refresh"].click();
  const facts = elements["compaction-facts"].children.map((row) => row.children.map((cell) => cell.textContent).join(": "));
  assert.ok(facts.some((f) => /^Last size change: 300 MiB .* before, 100 MiB .* after; saved 200 MiB/.test(f)), facts.join("\n"));

  // A later (scheduled) run replaced the watched job as the last job: the card reads the watched job by id.
  elements["compaction-ack-downtime"].checked = elements["compaction-ack-history"].checked = true;
  ctx.responses.push({ job: job({ id: "job-2", phase: "preflight" }), replayed: false });
  ctx.readResponses.push(status({ available: false, job: job({ id: "job-2" }), fence: "maintenance" }));
  await elements["compaction-start"].click();
  ctx.readResponses.push(status({ last_job: { ...last, id: "job-3", trigger: "scheduled" } }),
    { job: { ...last, id: "job-2", outcome: "skipped", code: "no_material_savings", selection: "none", after_bytes: null, saved_bytes: null } });
  tick = timers.at(-1); timers.length = 0; await tick.fn();
  assert.deepEqual(ctx.reads.slice(-2), ["/v1/admin/compaction", "/v1/admin/compaction/jobs/job-2"]);
  assert.match(elements["compaction-status"].textContent, /^Your earlier run: Skipped: the server kept using the original file\. Reason: the compacted file would not have been meaningfully smaller\. Ready/);
  assert.equal(timers.length, 0);

  // Save: inline errors stop the request and focus the first invalid field.
  const putsBefore = ctx.calls.length;
  elements["compaction-window"].value = "4";
  elements["compaction-window"].inputs.forEach((fn) => fn());
  elements["compaction-enabled"].checked = true;
  await elements["compaction-save"].click();
  assert.equal(ctx.calls.length, putsBefore);
  assert.match(elements["compaction-window-error"].textContent, /5 to 120/);
  assert.equal(elements["compaction-window"].attributes["aria-invalid"], "true");
  assert.match(elements["compaction-history-policy-error"].textContent, /needs this consent/);
  await new Promise((resolve) => setTimeout(resolve, 5));
  assert.equal(elements["compaction-window"].focused > 0, true);
  // A version conflict reloads the status without overwriting the edits.
  elements["compaction-window"].value = "90";
  elements["compaction-history-policy"].checked = true;
  ctx.responses.push(Object.assign(new Error("HTTP 409: settings_version_conflict"), { status: 409, code: "settings_version_conflict" }));
  ctx.readResponses.push(status({ settings_version: 4 }));
  await elements["compaction-save"].click();
  assert.match(elements["compaction-result"].textContent, /changed in another session/);
  assert.equal(elements["compaction-window"].value, "90", "edits survive a refresh");
  const enabled = { ...settings, enabled: true, window_minutes: 90, history_policy: "resnapshot_allowed" };
  ctx.responses.push(status({ settings: enabled, settings_version: 5, history_acknowledged: true }));
  await elements["compaction-save"].click();
  const put = ctx.calls.at(-1);
  assert.deepEqual([put.method, put.path, put.body.expected_version, put.body.acknowledge_history], ["PUT", "/v1/admin/compaction/config", 4, true]);
  assert.deepEqual({ ...put.body.settings }, enabled);
  assert.match(ctx.confirms.at(-1), /Turn on automatic compaction daily at 02:00 UTC for up to 90 minutes/);
  assert.match(elements["compaction-result"].textContent, /Saved\. Automatic compaction is on \(settings version 5\)/);
  assert.equal(elements["compaction-window-error"].hidden, true);

  // Gating: non-admins and servers without the feature get plain reasons and send nothing.
  const sent = ctx.calls.length, read = ctx.reads.length;
  ctx.caps = { role: "read_only", features: { compaction: true }, routes: [] };
  tools.capabilities(ctx.caps);
  assert.match(elements["compaction-result"].textContent, /File compaction requires a super admin/);
  assert.match(elements["compaction-start-help"].textContent, /requires a super admin/);
  assert.deepEqual([elements["compaction-start"].disabled, elements["compaction-refresh"].disabled, elements["compaction-save"].disabled], [true, true, true]);
  await elements["compaction-refresh"].click();
  ctx.caps = { role: "admin", features: {}, routes: [] };
  tools.capabilities(ctx.caps);
  assert.match(elements["compaction-result"].textContent, /does not offer file compaction/);
  assert.deepEqual([ctx.calls.length, ctx.reads.length], [sent, read]);
  // Disconnect stops any polling and locks the card.
  ctx.caps = caps;
  ctx.readResponses.push(status({ job: job(), available: false }));
  tools.capabilities(caps);
  await flush();
  const pollTimer = timers.at(-1);
  tools.disconnect();
  assert.equal(pollTimer.fn, null, "disconnect cancels the poll");
  assert.equal(elements["compaction-cancel"].disabled, true);
}
async function cloudBackupTests() {
  const { cloudBackupForm, cloudBackupPolicy, cloudBackupView, cloudBackupSets, cloudBackupSetFacts, cloudRunOutcome, cloudRestoreOutcome, cloudInterval, cloudCollectionText, cloudDrillText } = utils;
  // Values built inside the sandbox have its prototypes; compare them as JSON.
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const T = Date.UTC(2026, 10, 14, 12, 30), WHEN = "2026-11-14 12:30 UTC";

  assert.deepEqual([60, 450, 3600, 172800, 0, NaN].map((s) => cloudInterval(s)), ["1 minute", "7.5 minutes", "1 hour", "2 days", "unknown", "unknown"]);
  assert.deepEqual({ ...cloudBackupForm(null) }, { enabled: false, account: "", container: "", coordination: "", prefix: "", clientId: "", interval: "60",
    drillEvery: "24", retention: false, keepSets: "3", keepDays: "30", grace: "24" });
  // Round trip: what the form shows is exactly what Save sends back.
  const policy = { target: { account: "vlitebackups", container: "backups", coordination_container: "backups-lease", prefix: "vlite/prod/", auth: "managed_identity",
    client_id: "01234567-89ab-cdef-0123-456789abcdef" }, enabled: true, interval_secs: 450, retention_enabled: true, keep_sets: 5, keep_days: 45, orphan_grace_hours: 12, drill_every: 6 };
  const form = cloudBackupForm(policy);
  assert.equal(form.interval, "7.5");
  assert.deepEqual(plain(cloudBackupPolicy(form, policy)), { errors: {}, policy });
  const bare = cloudBackupPolicy({ ...form, coordination: "", clientId: " ", enabled: false, retention: false }, null).policy;
  assert.deepEqual(plain(bare.target), { account: "vlitebackups", container: "backups", prefix: "vlite/prod/", auth: "managed_identity" });
  assert.deepEqual([bare.enabled, bare.retention_enabled], [false, false]);
  assert.equal(cloudBackupPolicy({ ...form, interval: "10080" }, policy).policy.interval_secs, 604800);
  // Saving from the page keeps archive settings it cannot show.
  const archived = { ...policy, archive: { enabled: true, interval_secs: 600 } };
  assert.deepEqual(plain(cloudBackupPolicy(cloudBackupForm(archived), archived)), { errors: {}, policy: archived });
  assert.equal("archive" in cloudBackupPolicy(form, policy).policy, false);
  // Every field is checked at once, in plain words, and nothing is built.
  const bad = cloudBackupPolicy({ account: "Bad_Account", container: "-x", coordination: "", prefix: "/abs/", clientId: "nope", interval: "4",
    drillEvery: "101", keepSets: "2", keepDays: "29", grace: "0" }, null);
  assert.equal(bad.policy, undefined);
  assert.deepEqual(Object.keys(bad.errors).sort(), ["account", "clientId", "container", "drillEvery", "grace", "interval", "keepDays", "keepSets", "prefix"]);
  assert.match(cloudBackupPolicy({ ...form, coordination: "backups" }, policy).errors.coordination, /different container/);
  for (const prefix of ["vlite", "vlite//", "vlite/../", "./", "UPPER/"]) assert.ok(cloudBackupPolicy({ ...form, prefix }, policy).errors.prefix, prefix);
  assert.ok(cloudBackupPolicy({ ...form, interval: "5.12345" }, policy).errors.interval);
  // A policy signed in with an emulator key is left to the REST API.
  const emulator = { ...policy, target: { ...policy.target, auth: "emulator_shared_key", endpoint: "http://127.0.0.1:10000/devstoreaccount1" } };
  assert.match(cloudBackupPolicy(form, emulator).errors.account, /test emulator key/);

  assert.equal(cloudDrillText(null), "Never");
  assert.equal(cloudDrillText({ ok: true, unix_ms: T }), `Passed, ${WHEN}`);
  assert.equal(cloudDrillText({ ok: false, unix_ms: T, error: { code: "cloud_set_corrupt", message: "checksum mismatch" } }), `Failed, ${WHEN}: checksum mismatch`);
  assert.equal(cloudDrillText({ ok: false, unix_ms: T, error: { code: "cloud_set_corrupt" } }), `Failed, ${WHEN}: cloud_set_corrupt`);
  assert.equal(cloudDrillText({ ok: false, unix_ms: T, detail: "object 3 missing" }), `Failed, ${WHEN}: object 3 missing`);
  assert.equal(cloudDrillText({ ok: false }), "Failed, --: no reason recorded");
  assert.equal(cloudCollectionText(undefined), "Never");
  assert.equal(cloudCollectionText({ ok: false, unix_ms: T, error: { message: "403 from storage" } }), `Failed, ${WHEN}: 403 from storage`);
  assert.equal(cloudCollectionText({ ok: true, unix_ms: T, retention_enabled: true, result: { deleted: ["a", "b"], orphans_deleted: { count: 1 }, failures: [] } }),
    `${WHEN}: removed 2 old and 1 unfinished backups`);
  assert.equal(cloudCollectionText({ ok: true, unix_ms: T, result: { failures: { count: 2 } } }),
    `${WHEN}: removed 0 old and 0 unfinished backups (automatic deletion of old backups is off); 2 could not be removed`);

  const state = (over = {}, statusOver = {}) => ({ configured: true, policy, policy_uncertain: false, installation_id: "inst-1", running: false, next_run_unix_ms: T + 60000,
    status: { runs: 3, published: 2, failures: 1, skipped_busy: 0, last_success_unix_ms: T, last_set: "set-2", ...statusOver }, ...over });
  assert.equal(cloudBackupView(null).headline, "Cloud backup status not loaded.");
  const ready = cloudBackupView(state());
  assert.deepEqual([ready.headline, ready.tone, ready.canRun], ["On: a backup is made every 7.5 minutes.", "ready", true]);
  assert.deepEqual(plain(ready.facts), [
    ["Storage", "Account vlitebackups, container backups, coordination container backups-lease, folder vlite/prod/"],
    ["Automatic backups", "On, every 7.5 minutes"],
    ["Next automatic backup", "2026-11-14 12:31 UTC"],
    ["Old backups", "Deleted automatically, keeping the newest 5 and any younger than 45 days"],
    ["This server's ID", "inst-1"],
    ["Last successful backup", `${WHEN}, backup set-2`],
    ["Backups so far", "2 made, 1 failed, 0 skipped because the server was busy"],
    ["Last restore test", "Never"],
    ["Last clean-up", "Never"]]);
  assert.deepEqual(plain(ready.reasons), []);
  const uncertain = cloudBackupView(state({ policy_uncertain: true, running: true }));
  assert.match(uncertain.headline, /could not be confirmed/);
  assert.deepEqual([uncertain.tone, uncertain.canRun], ["blocked", false]);
  assert.match(uncertain.reasons[0], /could not confirm which settings are saved/);
  const unset = cloudBackupView({ configured: false, policy: null, policy_uncertain: false, installation_id: "inst-1", status: {} });
  assert.match(unset.headline, /^Not set up yet/);
  assert.deepEqual([unset.tone, unset.canRun, plain(unset.facts)], ["idle", false, [["This server's ID", "inst-1"]]]);
  const busy = cloudBackupView(state({}, { job: { kind: "run" } }));
  assert.deepEqual([busy.headline, busy.tone, busy.canRun], ["A backup or clean-up is running now.", "busy", false]);
  const failed = cloudBackupView(state({}, { last_failure_unix_ms: T + 1, last_error: { code: "cloud_store_failed", message: "403" }, interrupted: 1, pending: { set_id: "set-3" },
    last_drill: { ok: false, unix_ms: T, error: { message: "bad" } }, last_collection: { ok: false, unix_ms: T, error: { code: "x" } }, clock_reset_unix_ms: T }));
  assert.deepEqual([failed.headline, failed.tone, failed.canRun], ["The latest backup failed. See what needs attention below.", "blocked", true]);
  assert.deepEqual(plain(failed.reasons), [
    "The latest backup failed (cloud_store_failed): 403",
    "1 earlier run(s) did not finish because the server stopped. Clean up now removes what they left behind.",
    "A backup upload (set-3) has not been confirmed as complete yet.",
    "The latest restore test failed: bad",
    "The latest clean-up failed: x",
    `The server clock moved backwards at ${WHEN}, so scheduled times were reset to the clock.`]);
  assert.equal(cloudBackupView(state({}, { last_failure_unix_ms: T - 1 })).tone, "ready", "a failure before the latest success is history");
  const off = cloudBackupView(state({ policy: { ...policy, enabled: false, retention_enabled: false } }));
  assert.deepEqual([off.headline, off.tone], ["Set up. Automatic backups are off; Back up now still works.", "idle"]);
  assert.ok(!off.facts.some(([term]) => term === "Next automatic backup"));
  assert.deepEqual(plain(off.facts.find(([term]) => term === "Old backups")), ["Old backups", "Never deleted automatically"]);

  assert.equal(cloudRunOutcome({ set_id: "set-4", drill: { ok: true, unix_ms: T }, collection: { ok: true, unix_ms: T, retention_enabled: true, result: {} } }),
    `Backup set-4 was uploaded. Restore test: Passed, ${WHEN}. Clean-up: ${WHEN}: removed 0 old and 0 unfinished backups.`);
  assert.equal(cloudRunOutcome({ set_id: "set-4", drill: { ok: true }, stopped_for_shutdown: true }),
    "Backup set-4 was uploaded. The server began shutting down, so the restore test and clean-up were skipped.");
  assert.equal(cloudRunOutcome(null), "The backup finished.");
  assert.match(cloudRestoreOutcome({ name: "restore-set-4.vlite", set_id: "set-4", bundle: { credentials: 2 }, pin_released: false }),
    /^Backup set-4 was restored as a new copy named restore-set-4\.vlite .*The live database was not changed\. 2 credentials must be issued again .*could not be released.*To use the copy: open Backups and restore above/);
  assert.match(cloudRestoreOutcome({ set_id: "s", name: "c", bundle: { credentials: 1 } }), /1 credential must be issued again/);
  assert.doesNotMatch(cloudRestoreOutcome({ name: "c", set_id: "s", bundle: { credentials: 0 }, pin_released: true }), /credential|could not be released/);

  const record = (over = {}) => ({ state: "published", created_unix_ms: T, verified_unix_ms: T, last_drill: { ok: true, unix_ms: T, detail: "" }, pins: [], ...over });
  const setsValue = { installation_id: "inst-1", tombstoned: ["set-0"], sets: [
    { set_id: "set-1", data_objects: 4, record: record({ pins: [{ id: "p1", reason: "audit", created_unix_ms: T, kind: "operator" }, { id: "p2", reason: "restore", created_unix_ms: T, kind: "operation" }] }) },
    { set_id: "set-3", data_objects: 1, record: record({ state: "staging", last_drill: undefined }) },
    { set_id: "set-2", error: { code: "cloud_set_corrupt", message: "record unreadable" } },
    { record: record() }] };
  const sets = cloudBackupSets(setsValue);
  assert.equal(sets.removing, 1);
  assert.deepEqual(plain(sets.items.map((i) => [i.id, i.state, i.complete, i.label])), [
    ["set-3", "unfinished", false, `${WHEN}, unfinished (set-3)`],
    ["set-2", "unreadable", false, "unknown time, unreadable (set-2)"],
    ["set-1", "complete", true, `${WHEN}, complete, held (set-1)`]]);
  assert.deepEqual(plain(sets.items[2].pins), [{ id: "p1", label: "Held by an operator: audit" }, { id: "p2", label: "Held by a running operation: restore" }]);
  assert.deepEqual(plain(cloudBackupSetFacts(sets.items[2])), [["Backup ID", "set-1"], ["State", "Complete"], ["Created", WHEN], ["Last verified", WHEN],
    ["Restore test", `Passed, ${WHEN}`], ["Holds", "2"], ["Stored files", "4"]]);
  assert.deepEqual(plain(cloudBackupSetFacts(sets.items[1])), [["Backup ID", "set-2"], ["State", "Could not be read"], ["Problem", "record unreadable"]]);
  assert.deepEqual(plain(cloudBackupSetFacts(null)), []);

  // Wiring: nothing is fetched until Refresh status.
  reset(); timers.length = 0;
  const ctx = fakeCtx();
  const caps = { role: "admin", features: { cloud_backup: true }, routes: [] };
  ctx.caps = caps;
  const tools = init(ctx);
  tools.capabilities(caps);
  const el = (id) => elements[`cloud-backup-${id}`];
  const disabled = (...names) => names.map((name) => el(name).disabled);
  assert.equal(ctx.calls.length, 0);
  assert.equal(el("status").textContent, "Cloud backup status not loaded.");
  assert.equal(el("help").textContent, "Select Refresh status first.");
  assert.match(el("sets-help").textContent, /^Select Load stored backups/);
  assert.deepEqual(disabled("refresh", "sets", "save", "run", "collect", "drill"), [false, false, false, true, true, true]);
  await el("save").click();
  assert.equal(el("result").textContent, "Select Refresh status first.");
  assert.equal(ctx.calls.length, 0);

  ctx.responses.push(state());
  await el("refresh").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), { method: "GET", path: "/v1/admin/cloud-backup", options: { data: false } });
  assert.equal(el("result").textContent, "Status refreshed.");
  assert.equal(el("status").textContent, "On: a backup is made every 7.5 minutes.");
  assert.equal(el("status").attributes["data-tone"], "ready");
  assert.equal(el("facts").children.length, 9);
  assert.deepEqual(el("facts").children[0].children.map((node) => node.textContent), plain(ready.facts[0]));
  assert.deepEqual([el("account").value, el("interval").value, el("enabled").checked, el("retention").checked], ["vlitebackups", "7.5", true, true]);
  assert.deepEqual(disabled("run", "collect"), [false, false]);
  assert.match(el("help").textContent, /^Back up now uploads/);
  assert.equal(el("endpoint-note").hidden, true);

  // Invalid settings: every bad field is marked, the first is focused, and nothing is sent.
  const focused = el("account").focused;
  el("account").value = "Bad"; el("account").input();
  el("keep-sets").value = "2"; el("keep-sets").input();
  await el("save").click();
  await wait(5);
  assert.equal(el("result").textContent, "Fix the highlighted settings; nothing was saved.");
  assert.equal(ctx.calls.length, 1);
  assert.deepEqual([el("account").attributes["aria-invalid"], el("account-error").hidden, el("keep-sets-error").textContent, el("container").attributes["aria-invalid"]],
    ["true", false, "Enter a whole number from 3 to 1000.", "false"]);
  assert.equal(el("account").focused, focused + 1);
  el("account").value = "vlitebackups"; el("account").input();
  assert.deepEqual([el("account").attributes["aria-invalid"], el("account-error").hidden], ["false", true]);
  el("keep-sets").value = "7"; el("keep-sets").input();
  el("enabled").checked = false; el("enabled").input();
  ctx.answer = false;
  await el("save").click();
  assert.equal(ctx.calls.length, 1, "a declined save sends nothing");
  assert.match(ctx.confirms.at(-1), /^Save cloud backup settings \(account vlitebackups, container backups, folder vlite\/prod\/\)\? Automatic backups are off; nothing is uploaded until you select Back up now\. Old backups are deleted automatically, keeping the newest 7 and any younger than 45 days\./);
  ctx.answer = true;
  const saved = { ...policy, enabled: false, keep_sets: 7 };
  ctx.responses.push(state({ policy: saved }));
  await el("save").click();
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path], ["PUT", "/v1/admin/cloud-backup"]);
  assert.deepEqual(plain(ctx.calls.at(-1).body), saved);
  assert.equal(el("result").textContent, "Saved. Automatic backups are off.");
  assert.equal(el("status").textContent, "Set up. Automatic backups are off; Back up now still works.");

  // Back up now reports the outcome and reloads the status, keeping unsaved edits.
  el("prefix").value = "vlite/next/"; el("prefix").input();
  ctx.responses.push({ set_id: "set-4", drill: { ok: true, unix_ms: T }, collection: { ok: true, unix_ms: T, retention_enabled: true, result: {} } }, state({ policy: saved }));
  await el("run").click();
  assert.match(ctx.confirms.at(-1), /^Back up to account vlitebackups now\?/);
  assert.deepEqual(ctx.calls.slice(-2).map((c) => [c.method, c.path]), [["POST", "/v1/admin/cloud-backup/run"], ["GET", "/v1/admin/cloud-backup"]]);
  assert.equal(el("result").textContent, `Backup set-4 was uploaded. Restore test: Passed, ${WHEN}. Clean-up: ${WHEN}: removed 0 old and 0 unfinished backups.`);
  assert.equal(el("prefix").value, "vlite/next/", "a status reload keeps unsaved edits");
  ctx.responses.push({ ok: true, unix_ms: T, retention_enabled: true, result: { deleted: ["set-0"] } }, state({ policy: saved }));
  await el("collect").click();
  assert.match(ctx.confirms.at(-1), /^Clean up now\? This removes unfinished uploads older than 12 hours and old backups beyond the newest 7 that are older than 45 days\./);
  assert.deepEqual(ctx.calls.slice(-2).map((c) => [c.method, c.path]), [["POST", "/v1/admin/cloud-backup/collect"], ["GET", "/v1/admin/cloud-backup"]]);
  assert.equal(el("result").textContent, `Clean-up ${WHEN}: removed 1 old and 0 unfinished backups`);
  ctx.responses.push(state({ policy: saved }));
  await el("refresh").click();
  assert.equal(el("prefix").value, "vlite/prod/", "Refresh status discards unsaved edits");

  // Stored backups: newest first; unfinished ones cannot be tested, restored or held.
  ctx.responses.push(setsValue);
  await el("sets").click();
  assert.equal(ctx.calls.at(-1).path, "/v1/admin/cloud-backup/sets");
  assert.equal(el("result").textContent, "3 stored backups found, newest first. 1 more is being removed.");
  assert.equal(el("set-id").value, "set-3");
  assert.deepEqual(el("set-id").children.map((o) => o.value), ["set-3", "set-2", "set-1"]);
  assert.deepEqual(disabled("drill", "restore", "pin", "unpin"), [true, true, true, true]);
  assert.match(el("sets-help").textContent, /not complete/);
  await el("drill").click();
  assert.equal(el("result").textContent, "Choose a complete backup first.");
  el("set-id").value = "set-1"; el("set-id").change();
  assert.equal(el("pin-id").value, "p1");
  assert.deepEqual(el("pin-id").children.map((o) => o.textContent), ["Held by an operator: audit", "Held by a running operation: restore"]);
  assert.deepEqual(disabled("drill", "restore", "pin", "unpin"), [false, false, false, false]);
  assert.equal(el("set-facts").children.length, 7);

  ctx.responses.push({ set_id: "set-1", drill: { ok: false, unix_ms: T, detail: "object 2 missing" } }, setsValue);
  await el("drill").click();
  assert.match(ctx.confirms.at(-1), /^Test backup set-1\?/);
  assert.deepEqual(ctx.calls.slice(-2).map((c) => [c.method, c.path]), [["POST", "/v1/admin/cloud-backup/sets/set-1/drill"], ["GET", "/v1/admin/cloud-backup/sets"]]);
  assert.equal(el("result").textContent, `Restore test of set-1: Failed, ${WHEN}: object 2 missing. 3 stored backups found, newest first. 1 more is being removed.`);
  assert.equal(el("set-id").value, "set-1", "a reload keeps the selection");
  const beforeRestore = ctx.calls.length;
  ctx.responses.push({ name: "restore-1", set_id: "set-1", bundle: { credentials: 0 }, pin_released: true });
  await el("restore").click();
  assert.equal(ctx.calls.length, beforeRestore + 1, "restore does not reload");
  assert.deepEqual([ctx.calls.at(-1).method, ctx.calls.at(-1).path], ["POST", "/v1/admin/cloud-backup/sets/set-1/restore"]);
  assert.match(el("result").textContent, /^Backup set-1 was restored as a new copy named restore-1 /);

  // Holds: the reason is checked before anything is sent; holding needs no confirmation.
  const beforePin = ctx.calls.length, confirms = ctx.confirms.length;
  for (const [reason, expected] of [["  ", /^Enter a reason\. Nothing was held\.$/], ["\u00e9".repeat(101), /^Use at most 200 characters .* Nothing was held\.$/],
    ["a\nb", /^Remove line breaks and other control characters\. Nothing was held\.$/]]) {
    el("pin-reason").value = reason;
    await el("pin").click();
    assert.match(el("result").textContent, expected);
    assert.equal(el("pin-reason-error").hidden, false);
  }
  assert.equal(ctx.calls.length, beforePin);
  el("pin-reason").value = "keep for audit"; el("pin-reason").input();
  assert.equal(el("pin-reason-error").hidden, true);
  ctx.responses.push({ set_id: "set-1", pin: { id: "p3", reason: "keep for audit", kind: "operator" } }, setsValue);
  await el("pin").click();
  assert.deepEqual(plain(ctx.calls.at(-2)), { method: "POST", path: "/v1/admin/cloud-backup/sets/set-1/pins", body: { reason: "keep for audit" }, options: { data: false } });
  assert.equal(ctx.confirms.length, confirms);
  assert.equal(el("pin-reason").value, "");
  assert.match(el("result").textContent, /^Backup set-1 is held \(hold p3\); clean-up will not remove it until the hold is released\. 3 stored backups found/);
  el("pin-id").value = "p2"; el("pin-id").change();
  el("force").checked = true;
  ctx.responses.push(undefined, setsValue);
  await el("unpin").click();
  assert.match(ctx.confirms.at(-1), /^Release hold p2 on backup set-1\?.*You confirmed the operation that made this hold is no longer running\.$/);
  assert.deepEqual([ctx.calls.at(-2).method, ctx.calls.at(-2).path], ["DELETE", "/v1/admin/cloud-backup/sets/set-1/pins/p2?force=true"]);
  assert.equal(el("force").checked, false);
  assert.match(el("result").textContent, /^Hold p2 released\. 3 stored backups found/);

  // Server refusals show the message plus a plain hint.
  ctx.responses.push(Object.assign(new Error("HTTP 409: cloud_backup_busy"), { code: "cloud_backup_busy", status: 409 }));
  await el("run").click();
  assert.equal(el("result").textContent, "HTTP 409: cloud_backup_busy\nAnother cloud backup operation is running. Wait for it to finish, then select Refresh status.");
  assert.equal(ctx.errors.at(-1).code, "cloud_backup_busy");

  // Emulator sign-in is shown but not editable; a managed-identity endpoint is just shown.
  ctx.responses.push(state({ policy: emulator }));
  await el("refresh").click();
  assert.match(el("endpoint-note").textContent, /local test emulator/);
  assert.equal(el("endpoint-note").hidden, false);
  assert.deepEqual(disabled("save", "account", "enabled", "run"), [true, true, true, false]);
  ctx.responses.push(state({ policy: { ...policy, target: { ...policy.target, endpoint: "https://example.blob.core.windows.net" } } }));
  await el("refresh").click();
  assert.equal(el("endpoint-note").textContent, "Storage address: https://example.blob.core.windows.net.");
  assert.deepEqual(disabled("save", "account"), [false, false]);
  // While a backup runs, settings and runs wait.
  ctx.responses.push(state({ running: true }));
  await el("refresh").click();
  assert.deepEqual(disabled("save", "run", "collect", "drill", "restore", "refresh", "sets"), [true, true, true, true, true, false, false]);
  assert.match(el("help").textContent, /^A backup or clean-up is running/);
  assert.match(el("sets-help").textContent, /^Test and Restore are off/);

  // Gating: non-admins and servers without the feature get plain reasons and send nothing.
  const sent = ctx.calls.length;
  ctx.caps = { role: "read_only", features: { cloud_backup: true }, routes: [] };
  tools.capabilities(ctx.caps);
  assert.match(el("result").textContent, /^Cloud backup requires a super admin/);
  assert.match(el("help").textContent, /requires a super admin/);
  assert.deepEqual(disabled("refresh", "sets", "save", "run"), [true, true, true, true]);
  await el("refresh").click();
  ctx.caps = { role: "admin", features: {}, routes: [] };
  tools.capabilities(ctx.caps);
  assert.match(el("result").textContent, /does not offer cloud backup/);
  await el("sets").click();
  assert.equal(ctx.calls.length, sent);

  // Disconnect clears the card and locks it; late results are dropped.
  ctx.caps = caps;
  tools.capabilities(caps);
  ctx.responses.push(state());
  await el("refresh").click();
  tools.disconnect();
  assert.equal(el("status").textContent, "Cloud backup status not loaded.");
  assert.deepEqual([el("account").value, el("interval").value, el("result").textContent, el("facts").hidden], ["", "60", "", true]);
  assert.deepEqual(disabled("refresh", "save", "sets"), [true, true, true]);
  assert.equal(el("help").textContent, "Sign in first.");
  tools.capabilities(caps);
  ctx.responses.push(() => { tools.disconnect(); return state(); });
  await el("refresh").click();
  assert.equal(el("status").textContent, "Cloud backup status not loaded.");
}

async function autoFailoverTests() {
  const { autoFailoverView, autoFailoverRequest } = utils;
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const T = Date.UTC(2026, 10, 14, 12, 30), WHEN = "2026-11-14 12:30 UTC";
  const base = { available: true, enabled: false, revision: null, updated_unix_ms: null, source: null, invalid: false, qualified: false, gate: "GATE-005", warning: "w" };
  const on = { ...base, enabled: true, revision: "r2", updated_unix_ms: T, source: "rest:admin" };

  // View: "on" is never shown as healthy, and an unavailable server cannot be switched.
  assert.deepEqual(plain(autoFailoverView(null)), { headline: "Automatic failover status not loaded.", tone: "idle", facts: [], available: false, enabled: false, invalid: false, canToggle: false });
  const off = autoFailoverView(base);
  assert.match(off.headline, /^Off: failover happens only when a person runs it/);
  assert.deepEqual([off.tone, off.enabled, off.canToggle], ["idle", false, true]);
  assert.deepEqual(plain(off.facts), [["Automatic failover", "Off"], ["Proven safe", "No: GATE-005 has not passed"]]);
  const enabled = autoFailoverView(on);
  assert.match(enabled.headline, /^On \(not yet proven safe\)/);
  assert.match(enabled.headline, /recent changes can be lost/);
  assert.deepEqual([enabled.tone, enabled.enabled], ["blocked", true]);
  assert.deepEqual(plain(enabled.facts), [["Automatic failover", "On"], ["Proven safe", "No: GATE-005 has not passed"], ["Last changed", WHEN],
    ["Changed by", "rest:admin"], ["Setting version", "r2"]]);
  const damaged = autoFailoverView({ ...base, invalid: true });
  assert.match(damaged.headline, /damaged/);
  assert.deepEqual([damaged.tone, damaged.invalid, damaged.canToggle], ["blocked", true, true]);
  const missing = autoFailoverView({ ...base, available: false, enabled: true, invalid: true });
  assert.match(missing.headline, /^Not set up/);
  assert.deepEqual([missing.enabled, missing.invalid, missing.canToggle, missing.facts.length], [false, false, false, 0]);

  // Request: turning on acknowledges the warning and carries the revision it saw; turning off needs no revision.
  assert.deepEqual(plain(autoFailoverRequest(base, true)), { enabled: true, acknowledge_unqualified: true });
  assert.deepEqual(plain(autoFailoverRequest({ ...base, revision: "r1" }, true)), { enabled: true, acknowledge_unqualified: true, expected_revision: "r1" });
  assert.deepEqual(plain(autoFailoverRequest(on, false)), { enabled: false });
  assert.match(explain(Object.assign(new Error("HTTP 409"), { code: "auto_failover_not_configured", status: 409 })), /--authority-target-file/);
  assert.match(explain(Object.assign(new Error("HTTP 409"), { code: "auto_failover_conflict", status: 409 })), /Select Refresh status/);
  assert.match(explain(Object.assign(new Error("HTTP 409"), { code: "auto_failover_invalid", status: 409 })), /Turn automatic failover off to replace it/);

  // Wiring: nothing is fetched until Refresh status; the toggle stays off until a status is loaded.
  reset(); timers.length = 0;
  const ctx = fakeCtx();
  const caps = { role: "admin", features: {}, routes: [] };
  ctx.caps = caps;
  const tools = init(ctx);
  tools.capabilities(caps);
  const el = (id) => elements[`auto-failover-${id}`];
  const disabled = (...names) => names.map((name) => el(name).disabled);
  assert.equal(ctx.calls.length, 0);
  assert.equal(el("status").textContent, "Automatic failover status not loaded.");
  assert.equal(el("help").textContent, "Select Refresh status first.");
  assert.deepEqual(disabled("refresh", "toggle"), [false, true]);
  await el("toggle").click();
  assert.equal(el("result").textContent, "Select Refresh status first.");
  assert.equal(ctx.calls.length, 0);

  ctx.responses.push(base);
  await el("refresh").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), { method: "GET", path: "/v1/admin/auto-failover", options: { data: false } });
  assert.equal(el("result").textContent, "Status refreshed.");
  assert.equal(el("status").attributes["data-tone"], "idle");
  assert.equal(el("facts").children.length, 2);
  assert.deepEqual([el("toggle").disabled, el("toggle").textContent], [false, "Turn on automatic failover"]);
  assert.match(el("help").textContent, /does not start a supervisor/);

  // Declining the warning sends nothing.
  ctx.answer = false;
  await el("toggle").click();
  assert.match(ctx.confirms.at(-1), /NOT yet proven safe \(GATE-005 has not passed\)/);
  assert.match(ctx.confirms.at(-1), /can be lost/);
  assert.equal(ctx.calls.length, 1);
  // Turning on: acknowledged PUT, then the card shows the stored setting.
  ctx.answer = true;
  ctx.responses.push(on);
  await el("toggle").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), { method: "PUT", path: "/v1/admin/auto-failover", body: { enabled: true, acknowledge_unqualified: true }, options: { data: false } });
  assert.equal(el("result").textContent, "Automatic failover is on (not yet proven safe).");
  assert.equal(el("status").attributes["data-tone"], "blocked");
  assert.deepEqual([el("toggle").textContent, el("facts").children.length], ["Turn off automatic failover", 5]);
  assert.match(el("help").textContent, /fresh disabled revision/);
  assert.match(el("help").textContent, /one already past that check may complete/);
  // Turning off: plain PUT.
  ctx.responses.push({ ...base, revision: "r3", updated_unix_ms: T, source: "rest:admin" });
  await el("toggle").click();
  assert.match(ctx.confirms.at(-1), /^Turn off automatic failover\?/);
  assert.deepEqual(plain(ctx.calls.at(-1).body), { enabled: false });
  assert.equal(el("result").textContent, "Automatic failover is off.");
  assert.equal(el("toggle").textContent, "Turn on automatic failover");
  // Turning on again carries the revision it saw; a conflict is explained and the stale status is dropped.
  ctx.responses.push(Object.assign(new Error("HTTP 409: auto_failover_conflict"), { code: "auto_failover_conflict", status: 409 }));
  await el("toggle").click();
  assert.deepEqual(plain(ctx.calls.at(-1).body), { enabled: true, acknowledge_unqualified: true, expected_revision: "r3" });
  assert.match(el("result").textContent, /Someone else changed automatic failover first/);
  assert.equal(el("status").textContent, "Automatic failover status not loaded.");
  assert.deepEqual([el("toggle").disabled, el("help").textContent], [true, "Select Refresh status first."]);
  // A damaged setting offers only Turn off.
  ctx.responses.push({ ...base, invalid: true });
  await el("refresh").click();
  assert.equal(el("toggle").textContent, "Turn off automatic failover");
  ctx.responses.push(base);
  await el("toggle").click();
  assert.deepEqual(plain(ctx.calls.at(-1).body), { enabled: false });
  // A server without an authority target cannot be switched.
  ctx.responses.push({ ...base, available: false });
  await el("refresh").click();
  assert.match(el("status").textContent, /^Not set up/);
  assert.equal(el("toggle").disabled, true);
  assert.match(el("help").textContent, /cannot switch automatic failover/);

  // Gating: non-admins get a plain reason and send nothing.
  const sent = ctx.calls.length;
  ctx.caps = { role: "read_only", features: {}, routes: [] };
  tools.capabilities(ctx.caps);
  assert.match(el("result").textContent, /^Automatic failover requires a super admin/);
  assert.deepEqual(disabled("refresh", "toggle"), [true, true]);
  await el("refresh").click();
  assert.equal(ctx.calls.length, sent);
  assert.equal(availability(null, false).autoFailover.allowed, false);

  // Open access (no admin token): status still loads, but switching is refused before a request,
  // because the server answers 401 and that would sign the dashboard out.
  const openCaps = { role: "admin", identity: { kind: "open", label: "Open access" }, features: {}, routes: [] };
  const openGate = availability(openCaps).autoFailover;
  assert.deepEqual([openGate.allowed, openGate.change], [true, false]);
  assert.match(openGate.changeReason, /VLITE_AUTH_TOKEN/);
  ctx.caps = openCaps;
  tools.capabilities(openCaps);
  ctx.responses.push(base);
  await el("refresh").click();
  assert.equal(ctx.calls.at(-1).method, "GET");
  assert.equal(el("toggle").disabled, true);
  assert.match(el("help").textContent, /needs configured admin authentication.*Refresh status still shows the current setting/s);
  const openSent = ctx.calls.length;
  await el("toggle").click();
  assert.equal(ctx.calls.length, openSent);
  assert.match(el("result").textContent, /VLITE_AUTH_TOKEN/);
  assert.deepEqual([availability(caps).autoFailover.change, availability(caps).autoFailover.changeReason], [true, ""]);

  // Disconnect clears the card and locks it; late results are dropped.
  tools.capabilities(caps);
  ctx.responses.push(on);
  await el("refresh").click();
  tools.disconnect();
  assert.equal(el("status").textContent, "Automatic failover status not loaded.");
  assert.deepEqual([el("result").textContent, el("facts").hidden], ["", true]);
  assert.deepEqual(disabled("refresh", "toggle"), [true, true]);
  tools.capabilities(caps);
  ctx.responses.push(() => { tools.disconnect(); return on; });
  await el("refresh").click();
  assert.equal(el("status").textContent, "Automatic failover status not loaded.");
}

// ---- Tenant deployments: read-only list of recorded operations (EPIC-011). ----
async function tenantDeploymentTests() {
  const { deploymentListPath, deploymentRequest, deploymentView, deploymentList, deploymentBlocked, deploymentExplain } = utils;
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const fail = (status, code) => Object.assign(new Error(`HTTP ${status}: ${code}: x`), { status, code });
  const A = "a".repeat(32), B = "b".repeat(32), T = Date.UTC(2026, 10, 14, 12, 30);
  const op = (id, extra = {}) => ({ operation_id: id, kind: "create", tenant_id: "c".repeat(32), phase: "reserved",
    next_step: "cloud execution is blocked (OD-002); cancel to release the reservation",
    operation_generation: 1, lifecycle_generation: 1, control_generation: 3, receipt_digest: null, created_unix_ms: T,
    desired: { kind: "create", name: "acme", max_vectors: 1000, writer_profile: "d".repeat(64), initialization: "e".repeat(64), resources: [], secret_versions: 1 },
    observed: { reserved: true, routed: false, cancellation_requested: false, journal_steps: 2, uncertain_steps: 0, terminal: false }, ...extra });

  // Paths preserve opaque continuation tokens through URL encoding.
  assert.equal(deploymentListPath(), "/v1/admin/tenant-deployment-operations?limit=20");
  assert.equal(deploymentListPath(A), `/v1/admin/tenant-deployment-operations?limit=20&after=${A}`);
  assert.equal(deploymentListPath(null, 100), "/v1/admin/tenant-deployment-operations?limit=100");
  const opaque = "page token/+=&ü";
  const encodedOpaque = "page%20token%2F%2B%3D%26%C3%BC";
  assert.equal(deploymentListPath(opaque), `/v1/admin/tenant-deployment-operations?limit=20&after=${encodedOpaque}`);
  assert.equal(deploymentListPath(""), "/v1/admin/tenant-deployment-operations?limit=20&after=");
  for (const bad of [{}, 1]) assert.throws(() => deploymentListPath(bad), /continuation token/, String(bad));
  for (const bad of [0, 101, 1.5, "20"]) assert.throws(() => deploymentListPath(null, bad), /page size/);

  // View: plain-language kind and phase; server text stays data; unknown values are labelled, not dropped.
  const view = deploymentView(op(A));
  assert.equal(view.headline, "Create tenant: Reserved, waiting for cloud execution");
  assert.deepEqual(plain(view.facts), [["Request", "Name acme; vector limit 1000"], ["Next step", "cloud execution is blocked (OD-002); cancel to release the reservation"],
    ["Requested", "2026-11-14 12:30 UTC"], ["Operation ID", A], ["Tenant ID", "c".repeat(32)], ["Recorded steps", "2"]]);
  assert.equal(deploymentView(op(A, { kind: "retire", phase: "retired" })).headline, "Retire tenant: Retired: route removed, data kept");
  assert.equal(deploymentView(op(A, { kind: "set_readers", phase: "accepted" })).headline, "Change reader replicas: Recorded, nothing reserved yet");
  assert.equal(deploymentView(op(A, { kind: "migrate", phase: "cancelling" })).headline, "Move tenant: Cancelling, not finished");
  assert.equal(deploymentView(op(A, { kind: "transfer", phase: "reserved" })).headline, "Transfer writer (command line only): Reserved, waiting for cloud execution");
  assert.equal(deploymentView(op(A, { kind: "teleport", phase: "constructor" })).headline, "Unrecognized (teleport): Unrecognized (constructor)");
  assert.equal(deploymentView(op(A, { observed: { journal_steps: 3, uncertain_steps: 1 } })).facts[5][1], "3 (1 not confirmed)");
  assert.deepEqual(plain(deploymentView(null).facts.map(([, value]) => value)), ["--", "--", "--", "--", "--", "--"]);
  assert.equal(deploymentRequest("create", { name: "a" }), "Name a; vector limit none");
  assert.equal(deploymentRequest("set_readers", { fleet: { state: "absent" } }), "No reader replicas");
  assert.equal(deploymentRequest("set_readers", { fleet: { state: "present", min_replicas: 1, max_replicas: 3, read_routing: "readers" } }), "1 to 3 reader replicas; reads go to the readers");
  assert.equal(deploymentRequest("set_readers", { fleet: { state: "present", min_replicas: 0, max_replicas: 2, read_routing: "writer_only" } }), "0 to 2 reader replicas; reads go to the writer only");
  assert.match(deploymentRequest("retire", {}), /all data is kept/);
  assert.equal(deploymentRequest("transfer", { target: { target_id: "t-2" }, acknowledgement: { report_id: "r-9" } }),
    "Hand the writer over to managed target t-2, accepting loss report r-9; runs only from the command line");
  assert.equal(deploymentRequest("transfer", { target: { target_id: 7 } }), "Hand the writer over to managed target --, accepting loss report --; runs only from the command line");
  assert.equal(deploymentRequest("set_readers", null), "--");
  assert.equal(deploymentRequest("set_readers", { fleet: { state: "present", min_replicas: -1, max_replicas: 2.5, read_routing: "sideways" } }),
    "? to ? reader replicas; reads go to Unrecognized (sideways)");
  assert.equal(deploymentRequest("set_readers", { fleet: { state: "frozen" } }), "Reader replicas: Unrecognized (frozen)");
  // List: shape-checked; opaque cursors are not normalized or lexically ordered.
  assert.equal(deploymentList({ operations: [op(A)], next_after: A }).next, A);
  assert.equal(deploymentList({ operations: [], next_after: null }).items.length, 0);
  assert.equal(deploymentList({ operations: [], next_after: B }, A).next, B);
  assert.equal(deploymentList({ operations: [], next_after: opaque }, A).next, opaque);
  assert.equal(deploymentList({ operations: [], next_after: null }, A).next, null);
  for (const bad of [null, {}, { operations: {}, next_after: null }, { operations: [], next_after: 1 }, { operations: [] }])
    assert.throws(() => deploymentList(bad), /unexpected tenant deployment list/);
  for (const next of [A]) assert.throws(() => deploymentList({ operations: [], next_after: next }, A), /unexpected tenant deployment list/);

  // Refusals: "not available here" codes are explained, not treated as failures; unknown codes still show.
  assert.match(deploymentBlocked(fail(409, "tenant_deployments_not_configured")), /--tenant-deployments-file/);
  assert.match(deploymentBlocked(fail(403, "read_only")), /Read-only credentials/);
  assert.match(deploymentBlocked(fail(403, "gateway_tenant_required")), /HA gateway/);
  assert.match(deploymentBlocked(fail(404, "not_found")), /does not offer tenant deployments/);
  // Any 404 means the route is missing here, whatever code the proxy or older server used.
  assert.match(deploymentBlocked(fail(404, "route_missing")), /does not offer tenant deployments/);
  assert.match(deploymentExplain(fail(404, "route_missing")), /does not offer tenant deployments/);
  assert.equal(deploymentBlocked(fail(500, "not_found")), "");
  assert.equal(deploymentBlocked(fail(503, "operation_store_unavailable")), "");
  assert.equal(deploymentBlocked(fail(409, "constructor")), "");
  assert.equal(deploymentBlocked(new Error("network")), "");
  assert.match(deploymentExplain(fail(503, "operation_store_unavailable")), /^HTTP 503: operation_store_unavailable: x\nThe operation store could not be read/);
  assert.match(deploymentExplain(fail(400, "invalid_query")), /start again from the first page/);
  assert.match(deploymentExplain(fail(409, "constructor")), /^HTTP 409: constructor: x\nThe dashboard has no explanation for this code/);
  assert.equal(deploymentExplain(new Error("network down")), "network down");

  // Availability: super admin only; everyone else is told why, including about the HA gateway.
  // Capability: the card opens only when the server advertises features.tenant_deployments === true.
  assert.deepEqual({ ...availability({ role: "admin", features: { tenant_deployments: true }, routes: [] }).tenantDeployments }, { allowed: true, reason: "" });
  for (const features of [{ tenant_deployments: false }, {}, { tenant_deployments: "true" }, { tenant_deployments: 1 }, undefined]) {
    const off = availability({ role: "admin", features, routes: [] }).tenantDeployments;
    assert.equal(off.allowed, false, JSON.stringify(features));
    assert.match(off.reason, /^This server does not offer tenant deployments.*--tenant-deployments-file.*older/s);
  }
  // Older servers never send the flag; the dashboard does not fall back to probing for 404.
  assert.equal(availability({ role: "admin", features: { tenants: true, compaction: true }, routes: ["/v1/admin/tenant-deployment-operations"] }).tenantDeployments.allowed, false);
  // Admin-only and no-admin-token reasons still win, whether or not the capability is advertised.
  for (const features of [{}, { tenant_deployments: true }]) {
    assert.match(availability({ role: "read_only", features, routes: [] }).tenantDeployments.reason, /requires a super admin.*HA gateway/s);
    assert.match(availability({ role: "admin", identity: { kind: "open", label: "Open access" }, features, routes: [] }).tenantDeployments.reason, /^Tenant deployments needs configured admin authentication/);
  }
  const reader = availability({ role: "read_only", features: {}, routes: [] }).tenantDeployments;
  assert.equal(reader.allowed, false);
  assert.match(reader.reason, /requires a super admin.*HA gateway/s);
  assert.match(availability({ role: "scoped", scope: { tenant: "t" }, features: {}, routes: [] }).tenantDeployments.reason, /requires a super admin/);
  assert.match(availability(null, false).tenantDeployments.reason, /Sign in first/);
  // Open access (no admin token): the server answers 401, which would sign the dashboard out, so the card stays locked.
  const openTd = availability({ role: "admin", identity: { kind: "open", label: "Open access" }, features: {}, routes: [] }).tenantDeployments;
  assert.equal(openTd.allowed, false);
  assert.match(openTd.reason, /^Tenant deployments needs configured admin authentication.*VLITE_AUTH_TOKEN/s);

  // Wiring: nothing loads on sign-in; Load operations reads page 1 and Next page follows next_after.
  reset(); timers.length = 0;
  const ctx = fakeCtx();
  const caps = { role: "admin", features: { tenant_deployments: true }, routes: [] };
  ctx.caps = caps;
  const tools = init(ctx);
  tools.capabilities(caps);
  const el = (id) => elements[`tenant-deployment-${id}`];
  const rows = () => el("list").children.map((item) => [item.children[0].textContent, ...item.children[1].children.map((row) => row.children[1].textContent)]);
  assert.equal(ctx.calls.length, 0);
  assert.equal(el("status").textContent, "Tenant deployment operations not loaded.");
  assert.deepEqual([el("refresh").disabled, el("next").disabled, el("list").hidden], [false, true, true]);
  assert.match(el("help").textContent, /first 20/);

  const hostile = "<img src=x onerror=alert(1)>";
  ctx.responses.push({ operations: [op(A, { next_step: hostile }), op(B, { kind: "retire", phase: "retired" })], next_after: opaque });
  await el("refresh").click();
  assert.deepEqual(plain(ctx.calls), [{ method: "GET", path: "/v1/admin/tenant-deployment-operations?limit=20", options: { data: false } }]);
  assert.equal(el("list").hidden, false);
  assert.equal(rows().length, 2);
  assert.equal(rows()[0][2], hostile);
  assert.equal(rows()[1][0], "Retire tenant: Retired: route removed, data kept");
  assert.equal(el("status").textContent, "Page 1: 2 operations; more on the next page. Listed in operation ID order, not by time.");
  assert.equal(el("status").attributes["data-tone"], "ready");
  assert.equal(el("next").disabled, false);
  assert.match(el("help").textContent, /after the last one listed/);

  ctx.responses.push({ operations: [op("f".repeat(32))], next_after: null });
  await el("next").click();
  assert.equal(ctx.calls[1].path, `/v1/admin/tenant-deployment-operations?limit=20&after=${encodedOpaque}`);
  assert.equal(el("status").textContent, "Page 2: 1 operation. Listed in operation ID order, not by time.");
  assert.equal(el("next").disabled, true);
  // Next page without a cursor sends nothing.
  await el("next").click();
  assert.equal(ctx.calls.length, 2);
  assert.match(el("result").textContent, /Select Load operations first/);

  // Load operations restarts at page 1; an empty server says so plainly.
  ctx.responses.push({ operations: [], next_after: null });
  await el("refresh").click();
  assert.equal(ctx.calls[2].path, "/v1/admin/tenant-deployment-operations?limit=20");
  assert.equal(el("status").textContent, "No tenant deployment operations are recorded yet.");
  assert.equal(el("list").hidden, true);

  // A network or server failure keeps the page and its position so the same button can try again.
  ctx.responses.push({ operations: [op(A)], next_after: A });
  await el("refresh").click();
  ctx.responses.push({ operations: [op(B)], next_after: B });
  await el("next").click();
  const kept = ctx.errors.length;
  ctx.responses.push(fail(503, "operation_store_unavailable"));
  await el("next").click();
  assert.equal(ctx.calls.at(-1).path, `/v1/admin/tenant-deployment-operations?limit=20&after=${B}`);
  assert.equal(ctx.errors.length, kept + 1);
  assert.match(el("status").textContent, /^Could not load tenant deployment operations; page 2 below is from before/);
  assert.deepEqual([rows().length, el("list").hidden, el("next").disabled], [1, false, false]);
  ctx.responses.push(new Error("network down"));
  await el("next").click();
  assert.equal(ctx.calls.at(-1).path, `/v1/admin/tenant-deployment-operations?limit=20&after=${B}`);
  assert.match(el("status").textContent, /page 2 below is from before/);
  assert.deepEqual([el("list").hidden, el("next").disabled], [false, false]);
  ctx.responses.push({ operations: [op("f".repeat(32))], next_after: null });
  await el("next").click();
  assert.equal(el("status").textContent, "Page 3: 1 operation. Listed in operation ID order, not by time.");
  // A rejected position starts over from the first page.
  ctx.responses.push({ operations: [op(A)], next_after: A });
  await el("refresh").click();
  ctx.responses.push(fail(400, "invalid_query"));
  await el("next").click();
  assert.deepEqual([el("list").hidden, el("next").disabled], [true, true]);
  assert.match(el("result").textContent, /start again from the first page/);
  // A page that repeats the same opaque continuation token is refused, so paging cannot loop.
  ctx.responses.push({ operations: [op(B)], next_after: B });
  await el("refresh").click();
  ctx.responses.push({ operations: [op(A)], next_after: B });
  await el("next").click();
  assert.match(el("result").textContent, /unexpected tenant deployment list/);
  assert.match(el("status").textContent, /^Could not load/);
  assert.deepEqual([el("list").hidden, el("next").disabled], [true, true]);
  // Any 404 reads as "not offered here", not as a failure.
  const quiet = ctx.errors.length;
  ctx.responses.push(fail(404, "route_missing"));
  await el("refresh").click();
  assert.equal(ctx.errors.length, quiet);
  assert.match(el("status").textContent, /does not offer tenant deployments/);

  // Not configured (409): a calm status, not an error; the list and cursor are cleared.
  ctx.responses.push({ operations: [op(A)], next_after: A });
  await el("refresh").click();
  const errors = ctx.errors.length;
  ctx.responses.push(fail(409, "tenant_deployments_not_configured"));
  await el("refresh").click();
  assert.equal(ctx.errors.length, errors);
  assert.match(el("status").textContent, /off on this server.*--tenant-deployments-file/);
  assert.equal(el("status").attributes["data-tone"], "blocked");
  assert.deepEqual([el("list").hidden, el("next").disabled], [true, true]);
  assert.match(el("result").textContent, /^HTTP 409: tenant_deployments_not_configured/);
  assert.match(ctx.statuses.at(-1), /--tenant-deployments-file/);
  // A reader token refused by the server (403 read_only) and the HA gateway refusal read the same way.
  ctx.responses.push(fail(403, "read_only"));
  await el("refresh").click();
  assert.match(el("status").textContent, /Read-only credentials cannot use tenant deployments/);
  ctx.responses.push(fail(403, "gateway_tenant_required"));
  await el("refresh").click();
  assert.match(el("status").textContent, /HA gateway does not serve admin routes/);
  assert.equal(ctx.errors.length, errors);
  // Other failures are reported as errors with a plain-language hint.
  ctx.responses.push(fail(503, "operation_store_unavailable"));
  await el("refresh").click();
  assert.equal(ctx.errors.length, errors + 1);
  assert.match(el("status").textContent, /Could not load/);
  assert.match(el("result").textContent, /operation store could not be read/);
  ctx.responses.push({ operations: "nope", next_after: null });
  await el("refresh").click();
  assert.match(el("result").textContent, /unexpected tenant deployment list/);

  // A read-only sign-in: both buttons are disabled with the reason, and a click sends nothing.
  const roCaps = { role: "read_only", features: {}, routes: [] };
  ctx.caps = roCaps;
  tools.capabilities(roCaps);
  assert.deepEqual([el("refresh").disabled, el("next").disabled], [true, true]);
  assert.match(el("help").textContent, /requires a super admin/);
  assert.match(el("result").textContent, /requires a super admin/);
  const sent = ctx.calls.length;
  await el("refresh").click();
  assert.equal(ctx.calls.length, sent);

  // Sign-out clears the list and locks the card; a late answer is dropped.
  ctx.caps = caps;
  tools.capabilities(caps);
  ctx.responses.push({ operations: [op(A)], next_after: A });
  await el("refresh").click();
  tools.disconnect();
  assert.equal(el("status").textContent, "Tenant deployment operations not loaded.");
  assert.deepEqual([el("list").hidden, el("refresh").disabled, el("next").disabled], [true, true, true]);
  tools.capabilities(caps);
  ctx.responses.push(() => { tools.disconnect(); return { operations: [op(A)], next_after: A }; });
  await el("refresh").click();
  assert.equal(el("status").textContent, "Tenant deployment operations not loaded.");
  assert.equal(el("list").hidden, true);
}

// ---- Tenant deployments: recording create, readers and retire requests, and cancelling an operation (ITEM-024). ----
async function tenantDeploymentWriteTests() {
  const { sha256Hex, deploymentContent, deploymentCreateSubmission, deploymentReadersSubmission, deploymentRetireSubmission, deploymentTerminal, deploymentView,
    deploymentCancelRequest, deploymentCancelConfirm, deploymentRetryable, deploymentProfileText, deploymentExplain, DEPLOY_HINTS, DEPLOY_SETTLED,
    deploymentAck, deploymentReleasePending, deploymentReleaseConfirm, deploymentSavedCancel, DEPLOY_PHASES, DEPLOY_KINDS, RELEASE_PENDING, RELEASE_LOST, RELEASE_REFUSED,
    deploymentPrincipal, deploymentCancelOwner, deploymentCancelScope, deploymentApiScope, READY_HINTS, deploymentPairedReceipt } = utils;
  const nodeSha = (data) => require("node:crypto").createHash("sha256").update(data).digest("hex");
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const fail = (status, code) => Object.assign(new Error(`HTTP ${status}: ${code}: x`), { status, code });
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
  const A = "a".repeat(32), B = "b".repeat(32), T = "c".repeat(32), RC = "d".repeat(64);
  const op = (id, extra = {}) => ({ operation_id: id, kind: "create", tenant_id: T, phase: "reserved",
    next_step: "cloud execution is blocked (OD-002); cancel to release the reservation",
    operation_generation: 4, lifecycle_generation: 2, control_generation: 9, receipt_digest: null, created_unix_ms: 0,
    desired: { kind: "create", name: "acme" }, observed: { journal_steps: 2, uncertain_steps: 0, terminal: false }, ...extra });
  const file = (name, bytes) => ({ name, size: bytes.length, arrayBuffer: async () => Uint8Array.from(bytes).buffer });

  // SHA-256 in plain JS (crypto.subtle is missing on plain HTTP): FIPS 180-2 vectors, then every padding boundary against node.
  assert.equal(sha256Hex(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
  assert.equal(sha256Hex("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  assert.equal(sha256Hex("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
  assert.equal(sha256Hex("a".repeat(1000000)), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
  for (let n = 0; n <= 130; n++) {
    const bytes = Uint8Array.from({ length: n }, (_, i) => (i * 31 + n * 7) & 255);
    assert.equal(sha256Hex(bytes), nodeSha(bytes), `length ${n}`);
  }
  for (const text of ["\u00e9", "\u6f22\u5b57", "\ud83d\ude42 profile\r\n", "\ufeff{}\n"]) assert.equal(sha256Hex(text), nodeSha(Buffer.from(text, "utf8")));
  assert.throws(() => sha256Hex(42), /string or a Uint8Array/);

  // Profile text: the exact text and the SHA-256 of its UTF-8 bytes; empty, broken or over 1 MiB is refused.
  assert.deepEqual(plain(deploymentContent("{}", "Writer profile")), { text: "{}", bytes: 2, digest: nodeSha("{}") });
  assert.equal(deploymentContent("x".repeat(1048576), "W").bytes, 1048576);
  assert.throws(() => deploymentContent("x".repeat(1048577), "Writer profile"), /Writer profile is 1048577 bytes; at most 1048576/);
  assert.throws(() => deploymentContent("", "Writer profile"), /Writer profile is required: choose the file or paste its text/);
  assert.throws(() => deploymentContent("\ud800", "Writer profile"), /invalid Unicode/);
  // A chosen file is used byte for byte (BOM and CRLF kept), so the digest matches sha256sum / Get-FileHash of the file.
  assert.equal(await deploymentProfileText(null, "pasted", "Writer profile"), "pasted");
  const bom = [0xef, 0xbb, 0xbf, ...Buffer.from('{"name":"\u00e9"}\r\n')];
  const read = await deploymentProfileText(file("writer.json", bom), "ignored", "Writer profile");
  assert.equal(read, '\ufeff{"name":"\u00e9"}\r\n');
  assert.equal(deploymentContent(read, "Writer profile").digest, nodeSha(Buffer.from(bom)));
  await assert.rejects(deploymentProfileText(file("app.bin", [0xff, 0xfe, 0x00]), "", "Writer profile"), /Writer profile: app\.bin is not UTF-8 text/);
  await assert.rejects(deploymentProfileText({ name: "big.json", size: 1048577, arrayBuffer: async () => { throw new Error("read"); } }, "", "Writer profile"),
    /big\.json is 1048577 bytes; at most 1048576/);

  // Create: digests of the exact texts, each distinct text once, blank lines dropped, a blank limit omitted.
  const W = '{"apps":{"writer":"w"}}\r\n', I = "seed: empty\n";
  const create = deploymentCreateSubmission({ name: "acme", maxVectors: " 1000 ", writer: W, initialization: I,
    resources: " /subscriptions/s/a \r\n\r\n/subscriptions/s/b\n", secrets: "archive-sas@3" });
  assert.equal(create.path, "/v1/admin/tenant-deployments");
  assert.deepEqual(plain(create.request), { kind: "create", name: "acme", max_vectors: 1000, writer_profile: nodeSha(W), initialization: nodeSha(I),
    resources: ["/subscriptions/s/a", "/subscriptions/s/b"], secret_versions: ["archive-sas@3"] });
  assert.deepEqual(plain(create.contents), [W, I]);
  assert.match(create.confirm, /^Record a request to create tenant "acme" \(vector limit 1000\)\?\n/);
  assert.match(create.confirm, /Submission does not issue credentials, deploy a writer or activate a route\./);
  assert.doesNotMatch(create.confirm, /publish the encrypted seed/);
  const digest = "d".repeat(64);
  assert.deepEqual(plain(deploymentView({ kind: "create", request_digest: digest }).facts.at(-1)),
    ["Request SHA-256 for operator approval", digest]);
  assert.ok(!deploymentView({ kind: "create", request_digest: "invalid" }).facts.some(([label]) => label.includes("approval")));
  assert.ok(create.confirm.includes(`Writer profile: ${Buffer.byteLength(W)} bytes, SHA-256 ${nodeSha(W)}`));
  assert.match(create.confirm, /2 Azure resources and 1 secret version listed/);
  const same = deploymentCreateSubmission({ name: "b", maxVectors: "", writer: "{}", initialization: "{}", resources: "", secrets: "" });
  assert.equal(Object.hasOwn(same.request, "max_vectors"), false);
  assert.deepEqual(plain(same.contents), ["{}"]);
  assert.deepEqual(plain([same.request.resources, same.request.secret_versions]), [[], []]);
  for (const [form, pattern] of [
    [{ name: "", writer: "{}", initialization: "{}" }, /Tenant name is required/],
    [{ name: "x".repeat(65), writer: "{}", initialization: "{}" }, /at most 64/],
    [{ name: "a", maxVectors: "0", writer: "{}", initialization: "{}" }, /whole number above 0/],
    [{ name: "a", maxVectors: "-1", writer: "{}", initialization: "{}" }, /Max vectors must be blank/],
    [{ name: "a", writer: "", initialization: "{}" }, /Writer profile is required/],
    [{ name: "a", writer: "{}", initialization: "" }, /Initialization settings is required/],
    [{ name: "a", writer: "{}", initialization: "{}", resources: "x\ty" }, /Azure resources line 1 must not contain/],
    [{ name: "a", writer: "{}", initialization: "{}", resources: "x".repeat(2049) }, /2049 bytes; at most 2048/],
    [{ name: "a", writer: "{}", initialization: "{}", secrets: Array(65).fill("s@1").join("\n") }, /Secret versions has 65 lines; at most 64/],
  ]) assert.throws(() => deploymentCreateSubmission(form), pattern);

  const plannedId = "11111111-2222-4333-8444-555555555555", adminId = "a1".repeat(16);
  const plan = (id) => {
    const operation = nodeSha(`vlite.tenant-operation/1\0user:${adminId}\0${id}`).slice(0, 32);
    const reference = `s${nodeSha(`vlite.seed-key/1\0${operation}`).slice(0, 16)}-g1@${operation}`;
    const writer = JSON.stringify({ resources: [], seed_configuration: { dimensions: 3,
      encryption: { mode: "secret_reference", secretRef: reference } } });
    return { operation, writer, reference };
  };
  const { operation: boundOperation, writer, reference } = plan(plannedId);
  const initialization = '{"mode":"empty"}';
  const identity = { resource_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/RG-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/acme-writer",
    client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee" };
  const target = { generation: 1, account: "acmearchive", container: "archive-data", coordination_container: "archive-coord",
    prefix: "tenants/acme/", writer_identities: [identity], deployment_id: "acme-ha",
    control_projection: { account: "acmearchive", container: "reader-control", prefix: "tenants/acme/" } };
  const boundForm = { name: "acme", writer, initialization, secrets: reference, archiveTarget: JSON.stringify(target), archiveRequestId: plannedId, principal: `user:${adminId}` };
  const bound = deploymentCreateSubmission(boundForm);
  assert.deepEqual(plain(bound.request), { kind: "create", name: "acme", writer_profile: nodeSha(writer),
    initialization: nodeSha(initialization), resources: [], secret_versions: [reference], archive_target: target });
  for (const secrets of ["", "other@1", `${reference}\n${reference}`]) {
    assert.throws(() => deploymentCreateSubmission({ ...boundForm, secrets }), /secret versions.*exactly once/i);
  }
  assert.deepEqual(plain(bound.contents), [writer, initialization]);
  assert.match(bound.confirm, /acme-ha.*generation 1/);
  assert.match(bound.confirm, /reader-control/);
  assert.match(bound.confirm, /publish the encrypted seed.*same request/i);
  assert.equal(Object.hasOwn(deploymentCreateSubmission({ ...boundForm, archiveTarget: " \n ", archiveRequestId: "" }).request, "archive_target"), false);
  assert.throws(() => deploymentCreateSubmission({ ...boundForm, archiveTarget: "" }), /without an archive target/i);
  assert.throws(() => deploymentCreateSubmission({ ...boundForm, archiveRequestId: "" }), /request UUID/i);
  assert.throws(() => deploymentCreateSubmission({ ...boundForm, principal: "admin_token" }), /request UUID and signed-in administrator/i);
  const { control_projection, coordination_container, ...writerOnly } = target;
  assert.deepEqual(plain(deploymentCreateSubmission({ ...boundForm, archiveTarget: JSON.stringify(writerOnly) }).request.archive_target), writerOnly);
  const invalidTargets = [
    { ...target, deployment_id: undefined },
    { ...target, deployment_id: "acme." },
    { ...target, generation: "1" },
    { ...target, generation: 1000001 },
    { ...target, account: "https://acmearchive.blob.core.windows.net/?sig=not-for-display" },
    { ...target, prefix: "tenants/../" },
    { ...target, coordination_container: target.container },
    { ...target, writer_identities: [] },
    { ...target, writer_identities: [{ ...identity, resource_id: `${identity.resource_id}?sig=not-for-display` }] },
    { ...target, writer_identities: [{ ...identity, client_id: identity.client_id.toUpperCase() }] },
    { ...target, writer_identities: [identity, { ...identity, resource_id: identity.resource_id.toUpperCase(),
      client_id: "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee" }] },
    { ...target, control_projection: { account: target.account, container: "reader-control" } },
    { ...target, control_projection: { ...control_projection, coordination_container } },
    { ...target, control_projection: { ...control_projection, endpoint: "https://example.test/?sig=not-for-display" } },
    { ...target, writer_identities: [{ ...identity, client_secret: "not-for-display" }] },
    { ...target, sas_token: "not-for-display" },
  ];
  for (const archiveTarget of ["not-for-display", "null", ...invalidTargets.map((value) => JSON.stringify(value))]) {
    assert.throws(() => deploymentCreateSubmission({ ...boundForm, archiveTarget }),
      (error) => /no request sent/i.test(error.message) && !error.message.includes("not-for-display"));
  }
  assert.throws(() => deploymentCreateSubmission({ ...boundForm, writer: '{"seed_configuration":{"encryption":{"mode":"none"}}}' }),
    /encrypted writer profile.*no request sent/i);

  // ITEM-024/010 paired reader trust: an explicit opt-in (off by default) on a planned encrypted create whose archive and
  // control prefixes lie under tenants/<deployment_id>/ and whose writer client IDs are not zero. The idempotent request and
  // its contents are unchanged; the builder adds ?reader_trust=true to the sent path, which is part of the fingerprint.
  assert.equal(Object.hasOwn(bound, "readerTrust"), false);
  assert.doesNotMatch(bound.confirm, /reader trust/i);
  const pairedTarget = { ...target, prefix: "tenants/acme-ha/data/", control_projection: { ...control_projection, prefix: "tenants/acme-ha/" } };
  const pairedForm = { ...boundForm, archiveTarget: JSON.stringify(pairedTarget), readerTrust: true };
  const paired = deploymentCreateSubmission(pairedForm);
  const unpaired = deploymentCreateSubmission({ ...pairedForm, readerTrust: false });
  assert.deepEqual([paired.path, paired.readerTrust, unpaired.path, Object.hasOwn(unpaired, "readerTrust")],
    ["/v1/admin/tenant-deployments?reader_trust=true", true, "/v1/admin/tenant-deployments", false]);
  assert.deepEqual(plain([paired.request, paired.contents, paired.plan]), plain([unpaired.request, unpaired.contents, unpaired.plan]));
  assert.match(paired.confirm, /paired reader trust[\s\S]*PUBLIC reader verification bundle[\s\S]*no reader[\s\S]*approval[\s\S]*activation[\s\S]*deployment/i);
  assert.doesNotMatch(unpaired.confirm, /reader trust/i);
  const zeroClient = "00000000-0000-0000-0000-000000000000";
  for (const [label, form] of [
    ["unbound", { ...pairedForm, archiveTarget: "", archiveRequestId: "" }],
    ["no projection", { ...pairedForm, archiveTarget: JSON.stringify({ ...pairedTarget, control_projection: undefined }) }],
    ["legacy prefix", { ...pairedForm, archiveTarget: JSON.stringify(target) }],
    ["partial segment", { ...pairedForm, archiveTarget: JSON.stringify({ ...pairedTarget, prefix: "tenants/acme-hax/" }) }],
    ["case variant", { ...pairedForm, archiveTarget: JSON.stringify({ ...pairedTarget, deployment_id: "Acme-ha" }) }],
    ["control outside", { ...pairedForm, archiveTarget: JSON.stringify({ ...pairedTarget, control_projection: { ...control_projection, prefix: "tenants/acme-ha-2/" } }) }],
    ["control root", { ...pairedForm, archiveTarget: JSON.stringify({ ...pairedTarget, control_projection: { ...control_projection, prefix: "tenants/" } }) }],
    ["zero client", { ...pairedForm, archiveTarget: JSON.stringify({ ...pairedTarget, writer_identities: [{ ...identity, client_id: zeroClient }] }) }],
  ]) {
    assert.throws(() => deploymentCreateSubmission(form), /reader trust[\s\S]*no request sent/i, label);
    assert.doesNotThrow(() => deploymentCreateSubmission({ ...form, readerTrust: false }), label);
  }

  // The returned bundle is checked against TenantReaderTrust (src/openapi.json) and against the fresh linked reservation it pins.
  const K1 = `${"a".repeat(42)}E`, K2 = `${"b".repeat(42)}Q`;
  const freshObserved = { reserved: true, routed: false, cancellation_requested: false, release_pending: false, journal_steps: 2, uncertain_steps: 0, terminal: false };
  const desiredCreate = (p) => ({ ...paired.request, writer_profile: nodeSha(p.writer), secret_versions: 1 });
  const linkedOp = (id, extra = {}) => op(id, { request_digest: "e".repeat(64), observed: freshObserved, desired: desiredCreate({ writer }), ...extra });
  const trustOp = linkedOp(boundOperation);
  const trust = { schema_version: 1, delivery_generation: 1, keys: [{ kid: "operator-1", public_key: K1 }, { kid: `validator-${T}`, public_key: K2 }] };
  const answer = (t = trust, extra = {}) => ({ duplicate: false, operation: trustOp, reader_trust: t, ...extra });
  assert.deepEqual(plain(deploymentPairedReceipt(answer(), paired.request).bundle), trust);
  assert.equal(deploymentPairedReceipt(answer({ ...trust, delivery_generation: Number.MAX_SAFE_INTEGER }), paired.request).bundle.delivery_generation, Number.MAX_SAFE_INTEGER);
  assert.deepEqual(plain(deploymentPairedReceipt(answer({ delivery_generation: 1, keys: trust.keys, schema_version: 1 }), paired.request).bundle), trust);
  const badKey = (i, key) => ({ ...trust, keys: trust.keys.map((k, j) => (i === j ? key : k)) });
  for (const [label, value, operation = trustOp] of [
    ["missing", { duplicate: false, operation: trustOp }],
    ["null", answer(null)],
    ["array", answer([trust])],
    ["extra answer field", answer(trust, { note: "x" })],
    ["duplicate not boolean", answer(trust, { duplicate: "false" })],
    ["extra trust field", answer({ ...trust, private_key: "x" })],
    ["schema 2", answer({ ...trust, schema_version: 2 })],
    ["schema text", answer({ ...trust, schema_version: "1" })],
    ["generation 0", answer({ ...trust, delivery_generation: 0 })],
    ["generation negative", answer({ ...trust, delivery_generation: -1 })],
    ["generation fraction", answer({ ...trust, delivery_generation: 1.5 })],
    ["generation unsafe", answer({ ...trust, delivery_generation: 2 ** 53 })],
    ["generation text", answer({ ...trust, delivery_generation: "1" })],
    ["one key", answer({ ...trust, keys: [trust.keys[0]] })],
    ["three keys", answer({ ...trust, keys: [...trust.keys, { kid: "other", public_key: `${"c".repeat(42)}A` }] })],
    ["keys object", answer({ ...trust, keys: { 0: trust.keys[0], 1: trust.keys[1] } })],
    ["extra key field", answer(badKey(0, { ...trust.keys[0], d: "x" }))],
    ["upper kid", answer(badKey(0, { kid: "Operator", public_key: K1 }))],
    ["long kid", answer(badKey(0, { kid: "o".repeat(65), public_key: K1 }))],
    ["padded key", answer(badKey(0, { kid: "operator-1", public_key: `${K1}=` }))],
    ["non-canonical key", answer(badKey(0, { kid: "operator-1", public_key: `${"a".repeat(42)}B` }))],
    ["standard base64", answer(badKey(0, { kid: "operator-1", public_key: `${"a".repeat(41)}+E` }))],
    ["validator first", answer({ ...trust, keys: [trust.keys[1], trust.keys[0]] })],
    ["validator-prefixed operator", answer(badKey(0, { kid: "validator-x", public_key: K1 }))],
    ["other tenant validator", answer(badKey(1, { kid: `validator-${"d".repeat(32)}`, public_key: K2 }))],
    ["same keys", answer(badKey(1, { kid: `validator-${T}`, public_key: K1 }))],
    ["missing desired", answer(), linkedOp(boundOperation, { desired: undefined })],
    ["different writer", answer(), linkedOp(boundOperation, { desired: { ...trustOp.desired, writer_profile: "f".repeat(64) } })],
    ["different projection", answer(), linkedOp(boundOperation, { desired: { ...trustOp.desired, archive_target: target } })],
    ["unredacted secrets", answer(), linkedOp(boundOperation, { desired: paired.request })],
    ["accepted", answer(), linkedOp(boundOperation, { phase: "accepted" })],
    ["not reserved", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, reserved: false } })],
    ["routed", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, routed: true } })],
    ["cancelling", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, cancellation_requested: true } })],
    ["release pending", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, release_pending: true } })],
    ["release pending missing", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, release_pending: undefined } })],
    ["release pending text", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, release_pending: "false" } })],
    ["receipt", answer(), linkedOp(boundOperation, { receipt_digest: "f".repeat(64) })],
    ["receipt missing", answer(), linkedOp(boundOperation, { receipt_digest: undefined })],
    ["request digest missing", answer(), op(boundOperation, { observed: freshObserved })],
    ["request digest upper", answer(), linkedOp(boundOperation, { request_digest: "E".repeat(64) })],
    ["request digest short", answer(), linkedOp(boundOperation, { request_digest: "e".repeat(63) })],
    ["uncertain", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, uncertain_steps: 1 } })],
    ["terminal", answer(), linkedOp(boundOperation, { observed: { ...freshObserved, terminal: true } })],
    ["not create", answer(), linkedOp(boundOperation, { kind: "set_readers" })],
    ["bad tenant", answer(), linkedOp(boundOperation, { tenant_id: T.toUpperCase() })],
  ]) assert.equal(deploymentPairedReceipt({ ...value, operation }, paired.request), null, label);
  assert.equal(deploymentPairedReceipt(answer(trust, { operation: linkedOp(boundOperation, { tenant_id: "d".repeat(32) }) }), paired.request), null);
  for (const code of ["reader_trust_unavailable", "reader_trust_mismatch", "archive_target_namespace_mismatch"]) assert.ok(DEPLOY_SETTLED.has(code), code);
  assert.match(DEPLOY_HINTS.reader_trust_unavailable, /control projection[\s\S]*delivery[\s\S]*Do not use a new request UUID/);
  assert.match(DEPLOY_HINTS.reader_trust_mismatch, /Do not use a new request UUID or new keys[\s\S]*administrator/);
  assert.match(DEPLOY_HINTS.archive_target_namespace_mismatch, /tenants\/[\s\S]*deployment_id[\s\S]*Nothing was recorded/);

  // Readers: a present fleet references both profiles; absent sends no contents.
  const R = "reader: {}\n", S = "scale: cpu above 70\n";
  const readers = deploymentReadersSubmission({ tenant: ` ${T.toUpperCase()} `, mode: "present", min: "1", max: " 3 ", routing: "writer_only", reader: R, scaling: S });
  assert.equal(readers.path, `/v1/admin/tenant-deployments/${T}/readers`);
  assert.deepEqual(plain(readers.request), { kind: "set_readers", tenant_id: T,
    fleet: { state: "present", min_replicas: 1, max_replicas: 3, reader_profile: nodeSha(R), scaling_rule: nodeSha(S), read_routing: "writer_only" } });
  assert.deepEqual(plain(readers.contents), [R, S]);
  assert.match(readers.confirm, /^Record a request for 1 to 3 reader replicas on tenant c{32}, with reads going to the writer only\?/);
  assert.match(readers.confirm, /Submission does not change Azure apps or routes[\s\S]*healthy reader fleet/);
  assert.equal(deploymentReadersSubmission({ tenant: T, mode: "present", min: "0", max: "1", routing: "readers", reader: R, scaling: S }).request.fleet.read_routing, "readers");
  const absent = deploymentReadersSubmission({ tenant: T, mode: "absent", min: "junk", reader: "" });
  assert.deepEqual(plain([absent.request, absent.contents]), [{ kind: "set_readers", tenant_id: T, fleet: { state: "absent" } }, []]);
  assert.match(absent.confirm, /remove all reader replicas from tenant c{32}\?\nThis only records/);
  for (const [form, pattern] of [
    [{ tenant: "x", mode: "absent" }, /Tenant ID must be the 32-character/],
    [{ tenant: T, mode: "" }, /Choose whether the tenant should have reader replicas/],
    [{ tenant: T, mode: "present", min: "1.5", max: "2", reader: R, scaling: S }, /Minimum readers must be a whole number from 0/],
    [{ tenant: T, mode: "present", min: "0", max: "0", reader: R, scaling: S }, /Maximum readers must be a whole number from 1/],
    [{ tenant: T, mode: "present", min: "3", max: "2", reader: R, scaling: S }, /must not be more than maximum/],
    [{ tenant: T, mode: "present", min: "0", max: "4294967296", reader: R, scaling: S }, /from 1 to 4294967295/],
    [{ tenant: T, mode: "present", min: "0", max: "1", routing: "sideways", reader: R, scaling: S }, /Choose where reads go/],
    [{ tenant: T, mode: "present", min: "0", max: "1", reader: "", scaling: S }, /Reader profile is required/],
    [{ tenant: T, mode: "present", min: "0", max: "1", reader: R, scaling: "" }, /Scaling rule is required/],
  ]) assert.throws(() => deploymentReadersSubmission(form), pattern);

  // Retire: the receipt from the tenant's latest finished operation; data is always retained.
  const retire = deploymentRetireSubmission({ tenant: T, receipt: ` ${RC.toUpperCase()} `, reason: "  customer left  " });
  assert.equal(retire.path, `/v1/admin/tenant-deployments/${T}/retire`);
  assert.deepEqual(plain([retire.request, retire.contents]), [{ kind: "retire", tenant_id: T, expected_receipt: RC, reason: "customer left", data_disposition: "retain" }, []]);
  assert.match(retire.confirm, /^Record a request to retire tenant c{32}\?\n.*All data is kept\.\nThis only records/);
  assert.match(retire.confirm, /Reason: customer left/);
  for (const [form, pattern] of [
    [{ tenant: T, receipt: "abc", reason: "r" }, /Receipt must be the 64-character receipt/],
    [{ tenant: T, receipt: RC, reason: " " }, /Reason is required/],
    [{ tenant: T, receipt: RC, reason: "x".repeat(513) }, /Reason is 513 bytes; at most 512/],
    [{ tenant: T, receipt: RC, reason: "a\nb" }, /Reason must not contain tabs, line breaks/],
  ]) assert.throws(() => deploymentRetireSubmission(form), pattern);

  // Cancel quotes the tokens of the status just read; ended operations cannot be cancelled.
  assert.equal(deploymentTerminal(op(A)), false);
  for (const phase of ["succeeded", "cancelled", "retired"]) assert.equal(deploymentTerminal(op(A, { phase })), true);
  assert.equal(deploymentTerminal(op(A, { phase: "cancelling", observed: { terminal: true } })), true);
  assert.equal(deploymentTerminal(null), false);
  assert.deepEqual(plain(deploymentCancelRequest(op(A), "k")), { path: `/v1/admin/tenant-deployment-operations/${A}/cancel`,
    body: { idempotency_key: "k", expected_operation_generation: 4, expected_lifecycle_generation: 2 } });
  assert.equal(deploymentCancelRequest(op(A, { receipt_digest: RC }), "k").body.expected_receipt, RC);
  for (const bad of [null, op("x"), op(A, { operation_generation: "4" }), op(A, { lifecycle_generation: undefined })])
    assert.throws(() => deploymentCancelRequest(bad, "k"), /unexpected operation status/);
  const confirmText = deploymentCancelConfirm(op(A), false);
  assert.match(confirmText, /^Cancel operation a{32}\?\nIt is: Create tenant for tenant c{32}, now Reserved, waiting for cloud execution\.\n/);
  assert.match(confirmText, /cleanup may keep it reserved.*tenant record stays\.\nCancellation does not delete a writer/);
  assert.doesNotMatch(confirmText, /same request key/);
  assert.match(deploymentCancelConfirm(op(A, { kind: "set_readers", phase: "accepted" }), true), /Change reader replicas[\s\S]*withdraws it for good[\s\S]*same request key/);
  assert.match(deploymentCancelConfirm(op(A, { kind: "transfer", phase: "reserved" }), false), /^Cancel operation a{32}\?\nIt is: Transfer writer \(command line only\) for tenant c{32}/);

  // Retry rules: an unknown outcome keeps the key; a definite answer discards it.
  for (const error of [new Error("network down"), fail(408, "timeout"), fail(429, "rate_limited"), fail(500, "internal_error"), fail(503, "operation_store_unavailable"),
    fail(409, "lifecycle_conflict"), fail(422, "invalid_input")]) assert.equal(deploymentRetryable(error), true, error.message);
  for (const error of [fail(400, "operation_request_invalid"), fail(409, "operation_request_conflict"), fail(409, "operation_generation_stale"),
    fail(404, "operation_not_found"), fail(404, "route_missing"), fail(401, "admin_auth_required"),     fail(403, "read_only"), fail(409, "transition_unavailable"),
        fail(409, "transfer_cli_only")])
    assert.equal(deploymentRetryable(error), false, error.message);
  assert.match(deploymentExplain(Object.assign(fail(503, "operation_store_unavailable"), { deployRetry: true })),
    /^HTTP 503: operation_store_unavailable: x\nThe operation store could not be read or written right now\. Try again shortly\.\nThe server may already have recorded this/);
  // invalid_input may follow a recorded request, so the key stays; but an immediate resend fails the same way, so the
  // message says to fix the cause first (deleted tenants still count towards the 1,024 limit) and not to edit the form.
  const invalidInput = deploymentExplain(Object.assign(fail(422, "invalid_input"), { deployRetry: true }));
  assert.match(invalidInput, /^HTTP 422: invalid_input: x\nThe server may already have recorded/);
  assert.match(invalidInput, /Resending does not help until the cause is fixed[\s\S]*deleted tenants still count[\s\S]*server operator[\s\S]*without changing the form[\s\S]*recorded at most once[\s\S]*stays listed/);
  assert.doesNotMatch(invalidInput, /without changing anything/);
  assert.doesNotMatch(deploymentExplain(fail(422, "invalid_input")), /Resending does not help/);
  assert.match(deploymentExplain(fail(409, "operation_generation_stale")), /Select Check status to read it again/);
  assert.match(deploymentExplain(fail(404, "operation_not_found")), /No operation with this ID is recorded/);

  // Every refusal code the tenant deployment routes can raise has a plain explanation (kept in sync with the server).
  const sourceOf = (path) => { const text = fs.readFileSync(path, "utf8"); const cut = text.search(/#\[cfg\(test\)\]\s*mod tests/); return cut < 0 ? text : text.slice(0, cut); };
  const raising = /(?:ApiError::new\(\s*StatusCode::[A-Z_]+,\s*|\bconflict\(\s*|lifecycle_error\(\s*|\bunavailable\(\s*)"([a-z][a-z0-9_]*)"/g;
  const raised = new Set();
  // DD-009 decision 23(a): the transfer verbs run through admin.rs too, so their own codes are scanned as well.
  for (const path of ["src/server/tenant_provisioning.rs", "src/server/tenant_provisioning/admin.rs", "src/server/control_state.rs",
    "src/server/tenant_provisioning/transfer.rs", "src/server/tenant_provisioning/binding.rs", "src/server/failover_lifecycle.rs"])
    for (const match of sourceOf(path).matchAll(raising)) raised.add(match[1]);
  // Raised only by the cloud worker, actuators, migration and rollback, or control-state setup: never by the routes this panel calls.
  // (Credential delivery codes are raised by the delivery actions, which this panel now calls, so they need hints.)
  // actuator_fence_stale needs a fenced caller presenting its claim epoch; the panel's reads and actions never present one.
  // operation_suffix_only (DD-009 slice E) refuses the generic claim, journal changes and seal of a transfer its suffix owns.
  // lifecycle_managed_tenant (DD-009 CR-S5-L5) refuses legacy control edits and the legacy admin tenant deletion, never a deployment route.
  // qualification_missing (DD-009 ruling D9) refuses a transfer's steps after T in the command line's work: production runs no suffix yet.
  // The transfer and lifecycle codes (DD-009 decision 23(a)) come only from the command line's transfer verbs: no route accepts a
  // transfer. The cancel route refuses one with transfer_cli_only before anything is recorded, so that code is explained.
  // suffix_headless and transfer_not_landed (DD-009 E7 amendment 3 P3) come only from the command line's transfer-stage verb.
  // not_a_transfer (DD-009 E7, the transfer-stage review) comes only from the command line's transfer-stage verb and staged work run.
  // admin_dir_invalid and invalid_arguments (DD-009 E7 P5: d9-accept maps the admin-directory lock's refusals into its refused line)
  // come only from the command line's flags and its --admin-dir lock: no route takes an admin directory or command-line flags.
  // deployment_operation_mismatch and seed_handoff_unconfigured (ITEM-024/010 writer custody) come only from the seed-writer and
  // deliver-writer-key verbs (the command line, or the server's own admin routes for those verbs), which this panel never calls.
  // reader_trust_unavailable comes from the explicit reader_trust=true opt-in, which the create form can now request, so it is explained.
  // The ready route reads the seed handoff as optional, so a missing handoff never raises seed_handoff_unconfigured there.
  // validator_signer_unproven is raised only by route activation (the worker and the command line). The ready route reports an
  // activation refusal as text in its success answer, never as an error, and without a qualified clock it names
  // serving_freshness_unproven there.
  // control_state_clock_unavailable is raised by Feed::poll_once at startup, in the poll thread or during a gateway
  // envelope refresh. The tenant deployment admin routes do not poll that feed.
  const NOT_FROM_PANEL_ROUTES = new Set(["activation_route_invalid", "actuator_fence_stale", "actuator_fence_unproven", "actuator_not_owner", "admin_dir_invalid",
    "control_state_clock_unavailable", "control_state_exists", "credential_delivery_unacknowledged", "deployment_operation_mismatch", "directory_invalid", "invalid_arguments",
    "lifecycle_cancellation_requested", "lifecycle_guard_held",
    "lifecycle_managed_tenant", "lifecycle_target_mismatch", "migration_source_released", "not_a_transfer", "operation_suffix_only",
    "qualification_missing", "rollback_requires_reconciliation", "seed_handoff_unconfigured", "suffix_headless",
    "tenant_migration_ack_required", "transfer_acknowledgement_mismatch", "transfer_dispatched", "transfer_indeterminate", "transfer_not_landed", "transfer_refused",
    "transfer_target_not_managed", "validator_signer_unproven"]);
  assert.ok(raised.size > 40, "the error code scan found too few codes; check the pattern");
  // The readiness check (ITEM-010) explains its own codes in READY_HINTS, a superset of DEPLOY_HINTS.
  assert.deepEqual([...raised].filter((code) => !Object.hasOwn(READY_HINTS, code) && !NOT_FROM_PANEL_ROUTES.has(code)).sort(), [],
    "new tenant deployment error codes need a plain explanation in DEPLOY_HINTS or READY_HINTS (tenant-deployments.js)");
  assert.deepEqual([...NOT_FROM_PANEL_ROUTES].filter((code) => !raised.has(code)), [], "codes no longer raised: drop them from NOT_FROM_PANEL_ROUTES");
  const rustFiles = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => entry.isDirectory() ? rustFiles(`${dir}/${entry.name}`)
    : entry.name.endsWith(".rs") ? [`${dir}/${entry.name}`] : []);
  const server = rustFiles("src/server").map((path) => fs.readFileSync(path, "utf8")).join("\n");
  assert.deepEqual(Object.keys(READY_HINTS).filter((code) => !server.includes(`"${code}"`)), [], "explained codes the server no longer uses");
  for (const code of ["tenant_deployments_not_configured", "admin_auth_required", "read_only", "forbidden_scope", "gateway_tenant_required", "not_found",
    "operation_not_found", "tenant_deployment_action_unknown", "operation_request_invalid", "operation_request_conflict", "action_request_conflict",
    "operation_generation_stale", "pin_scope_unproven", "retirement_required", "operation_terminal", "readers_in_progress", "retirement_in_progress",
    "withdrawal_capacity", "transition_unavailable", "irreversible_ack_required", "tenants_disabled", "admin_dir_busy"]) assert.ok(Object.hasOwn(DEPLOY_HINTS, code), code);
  for (const code of DEPLOY_SETTLED) assert.ok(Object.hasOwn(DEPLOY_HINTS, code), code);
  for (const [code, hint] of Object.entries(DEPLOY_HINTS)) assert.ok(typeof hint === "string" && hint.length > 20 && !/[<>]/.test(hint), code);
  // Codes that can follow a durable record say so; invalid_input is not settled, so it does not claim a definite outcome.
  assert.doesNotMatch(DEPLOY_HINTS.invalid_input, /^The request is recorded/);
  assert.match(DEPLOY_HINTS.invalid_input, /may already have recorded[\s\S]*fails the same way/);
  assert.match(DEPLOY_HINTS.tenant_id_conflict, /stays recorded \(Load operations lists it\)/);
  assert.match(DEPLOY_HINTS.writer_storage_conflict, /storage mapping and file share.*may already be recorded/);
  assert.ok(!DEPLOY_SETTLED.has("writer_storage_conflict"));
  // transfer.rs cli_only(): the cancel route refuses a transfer before recording anything; the hint names the CLI verbs.
  assert.match(DEPLOY_HINTS.transfer_cli_only, /only from the command line[\s\S]*coordination store[\s\S]*Nothing was recorded[\s\S]*tenant-deployment work or cancel[\s\S]*--operation[\s\S]*--authority-target-file/);
  assert.match(DEPLOY_HINTS.tenants_commit_indeterminate, /refresh the Tenants list[\s\S]*same request key/);
  for (const code of ["readers_in_progress", "retirement_in_progress", "withdrawal_capacity"]) assert.match(DEPLOY_HINTS[code], /cancel may stay recorded/, code);
  // tenant_provisioning.rs seal: an unresolved step, or (for a cancel) a recorded writer key delivery of an encrypted create.
  assert.match(DEPLOY_HINTS.cleanup_pending, /step's outcome is still unresolved[\s\S]*ends it only once that is settled/);
  assert.match(DEPLOY_HINTS.cleanup_pending, /cancel never ends an encrypted create once a writer key delivery was started[\s\S]*live writer this operation has no authority to delete[\s\S]*cancel stays recorded, the tenant stays reserved and the operation stays open[\s\S]*sending Cancel again refuses the same way[\s\S]*server operator/);
  // Not settled: an unresolved step can still be settled, so the cancel keeps its key; the hint says when a resend cannot help.
  assert.equal(DEPLOY_SETTLED.has("cleanup_pending"), false);
  assert.match(deploymentExplain(Object.assign(fail(409, "cleanup_pending"), { deployRetry: true })), /^HTTP 409: cleanup_pending: x\nThe operation cannot end yet\.[\s\S]*refuses the same way[\s\S]*\nThe server may already have recorded this/);

  // Check writer readiness (ITEM-010): the request carries only the writer app and the validator, never a file path.
  for (const [code, hint] of Object.entries(READY_HINTS)) assert.ok(typeof hint === "string" && hint.length > 20 && !/[<>]/.test(hint), code);
  // ready_create: these refuse before the pending admission is published, so nothing was; the later two refuse after it.
  for (const code of ["seed_install_unauthorized", "validator_unbound", "validator_signer_unscoped"]) assert.match(READY_HINTS[code], /Nothing was published/, code);
  for (const code of ["seed_install_unobserved", "validator_unauthenticated"]) {
    assert.doesNotMatch(READY_HINTS[code], /Nothing was published/, code);
    assert.match(READY_HINTS[code], /pending admission may already be published, but the tenant is not routed[\s\S]*server operator/, code);
  }
  assert.match(READY_HINTS.validator_unbound, /current candidate credential[\s\S]*Select Check status[\s\S]*credential ID/);
  assert.match(READY_HINTS.seed_install_unobserved, /validator signer[\s\S]*wait and select Check writer readiness again/);
  assert.match(READY_HINTS.validator_signer_unscoped, /validator signer[\s\S]*server operator/);
  assert.match(READY_HINTS.seed_install_unauthorized, /Do not edit records by hand/);
  assert.match(READY_HINTS.ready_successor_unbound, /operation ID.*validator.*server operator/);
  assert.match(deploymentExplain(fail(409, "validator_unbound"), READY_HINTS), /^HTTP 409: validator_unbound: x\nThat validator credential ID is not/);
  // The explicit pending publisher's refusals are checked as the readiness form shows them (Wiring, below).
  // The panel never calls the custody verbs. It requests paired installer trust only through the create form's explicit
  // opt-in: tenant-deployments.js holds the one ?reader_trust=true query, and no other dashboard script names reader_trust.
  for (const file of fs.readdirSync("src/dashboard").filter((name) => name.endsWith(".js"))) {
    const text = fs.readFileSync(`src/dashboard/${file}`, "utf8");
    assert.doesNotMatch(text, /\/(?:seed-writer|deliver-writer-key)\b/, file);
    if (file !== "tenant-deployments.js") assert.doesNotMatch(text, /\breader_trust\b/, file);
    else {
      assert.deepEqual(text.match(/reader_trust\s*=[^"]*/g), ["reader_trust=true"], file);
      assert.equal(text.match(/"\?reader_trust=true"/g)?.length, 1, file);
    }
  }
  const readyOp = "0123456789abcdef0123456789abcdef";
  const readyApp = "/subscriptions/s/resourceGroups/rg/providers/Microsoft.App/containerApps/w-1";
  assert.deepEqual(JSON.parse(JSON.stringify(utils.deploymentReadyRequest(readyOp, ` ${readyApp} `, " abcdefgh2345 "))),
    { path: `/v1/admin/tenant-deployment-operations/${readyOp}/ready`, body: { writer_app: readyApp, validator: "abcdefgh2345" } });
  assert.throws(() => utils.deploymentReadyRequest("../x", readyApp, "abcdefgh2345"), /Operation ID[\s\S]*nothing was sent/);
  assert.throws(() => utils.deploymentReadyRequest(readyOp, "/subscriptions/s/resourceGroups/rg/providers/Microsoft.App/jobs/w", "abcdefgh2345"), /Writer app[\s\S]*nothing was sent/);
  for (const bad of ["abcdefgh234", "abcdefgh2341", "ABCDEFGH2345", ""]) assert.throws(() => utils.deploymentReadyRequest(readyOp, readyApp, bad), /Validator[\s\S]*nothing was sent/, bad);
  const readyProof = { digest: "d1", route_digest: "r1", epoch: 3, lineage: 7, freshness: "causal" };
  assert.equal(utils.deploymentReadyReport({ operation_id: readyOp, proof: readyProof, route: {},
    activation: { state: "refused", code: "serving_freshness_unproven", message: "needs a clock proof" } }, readyOp),
    `The writer of operation ${readyOp} is ready (proof d1, authority epoch 3, causal freshness).\nRoute activation is refused: serving_freshness_unproven (needs a clock proof). The tenant is not routed.`);
  assert.match(utils.deploymentReadyReport({ operation_id: readyOp, proof: { ...readyProof, freshness: "clock" }, activation: { state: "eligible" } }, readyOp),
    /eligible, but this check never activates the route/);
  const successor = { operation_id: readyOp, stage: "writer_observed", admission: "pending", activated: false, deployable: false,
    epoch: 2, proof: { ...readyProof, epoch: 2, validation: "authenticated" }, activation: { state: "refused", code: "serving_freshness_unproven" } };
  assert.match(utils.deploymentReadyReport(successor, readyOp), /authenticated.*pending admission[\s\S]*tenant is not routed/i);
  for (const changed of [{ activated: true }, { deployable: true }, { admission: "active" }, { epoch: 3 },
    { proof: { ...successor.proof, validation: "unauthenticated" } }, { activation: { state: "eligible" } }]) {
    assert.throws(() => utils.deploymentReadyReport({ ...successor, ...changed }, readyOp), /did not confirm a readiness proof/);
  }
  for (const bad of [null, { operation_id: "f".repeat(32), proof: readyProof, activation: { state: "refused" } },
    { operation_id: readyOp, proof: { ...readyProof, freshness: "assumed" }, activation: { state: "refused" } },
    { operation_id: readyOp, proof: readyProof, activation: { state: "activated" } }]) {
    assert.throws(() => utils.deploymentReadyReport(bad, readyOp), /did not confirm a readiness proof/);
  }

  // Whitespace-only profiles are refused before anything is sent.
  assert.throws(() => deploymentContent("  \r\n\t\n", "Writer profile"), /Writer profile contains only spaces or blank lines/);

  // The same bytes hash the same here and in the server (tenant_provisioning::sha256_hex; see its tests.rs twin).
  assert.equal(sha256Hex("\ufeffline1\r\nna\u00efve \u2013 \u65e5\u672c \ud83d\ude00\r\n"), "e07ad4b95327338923a222fd2dabade046c608d400549667038c9a51f046d3fa");

  // A 2xx answer only counts when it names the operation (and kind/tenant) that was asked for.
  assert.equal(deploymentAck({ operation: op(A) }, { operation: A, kind: "create", tenant: T }).operation_id, A);
  for (const [value, expect] of [[null, {}], [{}, {}], [{ operation: "x" }, {}], [{ operation: op("x") }, {}], [{ operation: op(A) }, { operation: B }],
    [{ operation: op(A) }, { kind: "retire" }], [{ operation: op(A) }, { tenant: B }]]) assert.equal(deploymentAck(value, expect), null, JSON.stringify(expect));

  // A cancelled operation that still holds its reservation is released by resending the earlier cancel or by a new one.
  assert.equal(deploymentReleasePending(op(A, { phase: "cancelled", observed: { terminal: true, reserved: true } })), true);
  for (const other of [op(A, { phase: "cancelled", observed: { terminal: true, reserved: false } }), op(A, { observed: { reserved: true } }), null])
    assert.equal(deploymentReleasePending(other), false);
  // A server that reports observed.release_pending decides alone: its own predicate also needs the cancel requested
  // and no receipt, which `reserved` cannot show. Anything but a boolean fails closed; only an older server that
  // omits the flag falls back to the phase and `reserved`.
  assert.equal(deploymentReleasePending(op(A, { phase: "cancelled", observed: { terminal: true, reserved: true, release_pending: true } })), true);
  for (const flagged of [
    op(A, { phase: "cancelled", observed: { terminal: true, reserved: true, release_pending: false } }),
    op(A, { phase: "cancelled", observed: { terminal: true, reserved: false, release_pending: false } }),
    op(A, { phase: "reserved", observed: { terminal: false, reserved: true, release_pending: true } }),
    ...[null, "true", 1, {}].map((release_pending) => op(A, { phase: "cancelled", observed: { terminal: true, reserved: true, release_pending } })),
  ]) assert.equal(deploymentReleasePending(flagged), false, JSON.stringify(flagged.phase) + JSON.stringify(flagged.observed));
  assert.match(deploymentReleaseConfirm(op(A, { phase: "cancelled" }), true), /^Finish cancelling operation a{32}\?\n[\s\S]*resends your earlier cancel exactly, with the same request key/);
  const freshRelease = deploymentReleaseConfirm(op(A, { phase: "cancelled" }), false);
  assert.match(freshRelease, /^Finish cancelling operation a{32}\?\n[\s\S]*sends a new cancel that quotes the status just read[\s\S]*the server refuses it and nothing changes[\s\S]*Releasing the reservation does not change Azure apps or routes/);
  assert.doesNotMatch(freshRelease, /same request key/);
  assert.match(RELEASE_LOST, /^This operation is cancelled, but the server has not released[\s\S]*another account sent it from this tab[\s\S]*can sign in here again to resend it[\s\S]*select Cancel to send a new cancel[\s\S]*should then finish releasing the reservation \(a server older than this dashboard refuses it, and nothing changes\)\.$/);
  assert.doesNotMatch(RELEASE_LOST, /refused|report the operation ID/);
  // The refusal is the same when another administrator just finished the release and when the server is older.
  assert.match(RELEASE_REFUSED, /^The server refused a new cancel[\s\S]*may have just finished the release: select Check status[\s\S]*still held[\s\S]*can sign in here again to resend it; otherwise report the operation ID to the server operator\. Cancel stays off for this operation[\s\S]*\.$/);
  // The refusal is explained through the code-based table, not a custom property on the error: a stray `deployHint`
  // is ignored, and the cancel path passes a table whose operation_terminal entry is RELEASE_REFUSED.
  const strayHint = Object.assign(fail(409, "operation_terminal"), { deployHint: "custom hint" });
  assert.equal(deploymentExplain(strayHint), `HTTP 409: operation_terminal: x\n${DEPLOY_HINTS.operation_terminal}`);
  assert.equal(deploymentExplain(fail(409, "operation_terminal"), { ...DEPLOY_HINTS, operation_terminal: RELEASE_REFUSED }),
    `HTTP 409: operation_terminal: x\n${RELEASE_REFUSED}`);
  assert.match(deploymentExplain(fail(503, "operation_store_unavailable"), { ...DEPLOY_HINTS, operation_terminal: RELEASE_REFUSED }),
    /^HTTP 503: operation_store_unavailable: x\nThe operation store could not be read/);
  // Contract (tests/fixtures/ha/tenant-deployment-release-cases.json, also checked against the server rule and the
  // browser fake): rendered as the server renders each case, the dashboard follows observed.release_pending, and an
  // ended operation is offered a new cancel exactly when the server would accept one.
  const releaseCases = JSON.parse(fs.readFileSync(`${__dirname}/fixtures/ha/tenant-deployment-release-cases.json`, "utf8")).cases;
  assert.ok(releaseCases.length >= 8);
  for (const c of releaseCases) {
    const slot = c.slot;
    const phase = c.terminal ?? (slot?.receipt ? "activated" : slot?.cancellation_requested ? "cancelling" : "reserved");
    const rendered = op(A, { phase, receipt_digest: slot?.receipt ? RC : null,
      observed: { reserved: slot !== null, routed: false, cancellation_requested: slot?.cancellation_requested === true,
        release_pending: c.release_pending, journal_steps: 3, uncertain_steps: 0, terminal: c.terminal !== null } });
    assert.equal(deploymentReleasePending(rendered), c.release_pending, c.name);
    assert.equal(utils.deploymentView(rendered).releasePending, c.release_pending, c.name);
    assert.equal(deploymentTerminal(rendered), c.terminal !== null, c.name);
    if (c.terminal !== null) assert.equal(deploymentReleasePending(rendered) ? "ok" : "operation_terminal", c.cancel, c.name);
  }
  // At least one case is cancelled and reserved yet not release-pending; the dashboard must not offer a cancel for it.
  assert.ok(releaseCases.some((c) => c.terminal === "cancelled" && c.slot !== null && !c.release_pending));
  // The tab keeps a saved cancel only for the verified account that sent it, until it signs out or its session ends.
  assert.match(RELEASE_LOST, /only for the account that sent it[\s\S]*signs out or its session ends/);
  // Whose a saved cancel is: a verified account (the server's actor names), never a role alone; anything else is no account.
  const ALICE = "a1".repeat(16), BOB = "b2".repeat(16), STORE = "vlite.tenant-deployment.cancel.";
  const userCaps = (id, accountRole = "super_admin") => ({ role: "admin", identity: { kind: "user", user_id: id, account_role: accountRole, label: "x" }, features: { tenant_deployments: true }, routes: [] });
  const tokenCaps = { role: "admin", identity: { kind: "super_admin", label: "Super admin (bootstrap admin token)" }, features: { tenant_deployments: true }, routes: [] };
  assert.equal(deploymentPrincipal(userCaps(ALICE)), `user:${ALICE}`);
  assert.equal(deploymentPrincipal(tokenCaps), "admin_token");
  for (const caps of [null, {}, { role: "admin" }, { role: "admin", features: {}, routes: [] }, { role: "admin", identity: "user" },
    { role: "admin", identity: { kind: "open", label: "Open access" } }, { role: "read_only", identity: tokenCaps.identity },
    { role: "read_only", identity: userCaps(ALICE).identity }, { role: "scoped", identity: userCaps(ALICE, "editor").identity },
    userCaps(ALICE, "editor"), userCaps(ALICE, "viewer"), userCaps(ALICE.toUpperCase()), userCaps("a1"), userCaps(undefined), userCaps(null),
    { role: "admin", identity: { kind: "read_only" } }, { role: "admin", identity: { kind: "admin_token" } }])
    assert.equal(deploymentPrincipal(caps), null, JSON.stringify(caps));
  // Storage keys are filed under the API address the page sends requests to, then the owner. sessionStorage is shared by
  // every page of a site in this tab, and a dashboard can reach its API under a path (the Docker image serves it at /api).
  const PAGE = "http://dash.test/console/", ROOT = "http://dash.test", PROXIED = "http://dash.test/vlite-b/api";
  assert.equal(deploymentApiScope("", PAGE), ROOT);
  assert.equal(deploymentApiScope("", "http://dash.test/console/index.html?tab=admin#tenants"), ROOT);
  assert.equal(deploymentApiScope("/vlite-b/api", PAGE), PROXIED);
  // Exactly the prefix the requests use (fetch resolves `${apiBase}/v1/...` against the page), never a guess about it.
  assert.equal(deploymentApiScope("/vlite-b/api/", PAGE), `${PROXIED}/`);
  assert.equal(deploymentApiScope("api", PAGE), "http://dash.test/console/api");
  assert.equal(deploymentApiScope("https://api.test:8443/v", PAGE), "https://api.test:8443/v");
  // No address can be established, so nothing is saved: no base or page, a page that is not http(s), or a base that
  // carries credentials, a query or a fragment (these are never put in a key).
  for (const [base, page] of [[undefined, PAGE], [null, PAGE], [1, PAGE], ["", undefined], ["", "about:blank"], ["", "file:///c/dash.html"],
    ["https://user:pw@api.test/v", PAGE], ["https://token@api.test/v", PAGE], ["/api?key=secret", PAGE], ["/api#x", PAGE], ["javascript:void 0;//", PAGE]])
    assert.equal(deploymentApiScope(base, page), null, `${base} @ ${page}`);
  const keyIn = (scope, who, id) => `${STORE}${encodeURIComponent(scope)}/${who}.${id}`;
  assert.equal(keyIn(ROOT, "admin_token", A), `${STORE}http%3A%2F%2Fdash.test/admin_token.${A}`);
  assert.equal(deploymentCancelOwner(keyIn(ROOT, `user:${ALICE}`, A), ROOT), `user:${ALICE}`);
  assert.equal(deploymentCancelOwner(keyIn(ROOT, "admin_token", A), ROOT), "admin_token");
  assert.equal(deploymentCancelOwner(keyIn(PROXIED, "admin_token", A), PROXIED), "admin_token");
  // Another API address's keys are not this page's (undefined): never read and never deleted, whatever they hold.
  for (const key of [keyIn(PROXIED, `user:${ALICE}`, A), keyIn(PROXIED, "admin_token", A), keyIn(PROXIED, "user:nope", A), `${STORE}${encodeURIComponent(PROXIED)}/`,
    keyIn(`${ROOT}/`, "admin_token", A)])
    assert.equal(deploymentCancelOwner(key, ROOT), undefined, key);
  // Unknown (null, deleted, never used): an older page's key filed under no address (the operation alone, or owner and
  // operation), or a damaged key under this address.
  for (const unknown of [`${STORE}${A}`, STORE, `${STORE}user:${ALICE}.${A}`, `${STORE}admin_token.${A}`, `${STORE}/admin_token.${A}`,
    keyIn(ROOT, `user:${ALICE.toUpperCase()}`, A), keyIn(ROOT, `user:${ALICE}`, "nope"), `${STORE}${encodeURIComponent(ROOT)}/user:${ALICE}`,
    `${STORE}${encodeURIComponent(ROOT)}/`, keyIn(ROOT, "open", A), keyIn(ROOT, "read_only_token", A), `${keyIn(ROOT, `user:${ALICE}`, A)}.x`])
    assert.equal(deploymentCancelOwner(unknown, ROOT), null, unknown);
  // A page that cannot establish its address owns no key, but still recognizes (and deletes) an older page's.
  assert.equal(deploymentCancelOwner(keyIn(ROOT, "admin_token", A), null), undefined);
  assert.equal(deploymentCancelOwner(`${STORE}admin_token.${A}`, null), null);
  for (const other of ["vlite.theme", "", `x${STORE}admin_token.${A}`]) assert.equal(deploymentCancelOwner(other, ROOT), undefined, other);
  // What the page says about a saved cancel's reach, by owner.
  const aliceScope = deploymentCancelScope(`user:${ALICE}`, ROOT);
  assert.match(aliceScope, /never a password or token[\s\S]*for the account that sent it[\s\S]*same account signed in again can resend it, as long as its session did not end[\s\S]*Signing out, or the session ending, deletes it[\s\S]*Another account signed in to this tab cannot resend it[\s\S]*plain text that anyone using this tab can read/);
  assert.match(aliceScope, /under the API address this dashboard uses[\s\S]*a dashboard on this site that uses another API address neither resends nor deletes it/);
  assert.doesNotMatch(aliceScope, /cannot see/);
  assert.doesNotMatch(aliceScope, /bootstrap admin token/);
  assert.match(deploymentCancelScope("admin_token", ROOT), /Everyone signed in with the bootstrap admin token counts as one account[\s\S]*rejected token counts as the session ending/);
  assert.match(deploymentCancelScope(null, ROOT), /did not identify your account, so that cancel is not saved[\s\S]*a reload, a sign-out or another sign-in loses it/);
  for (const who of [`user:${ALICE}`, "admin_token"])
    assert.match(deploymentCancelScope(who, null), /could not tell which API address it uses, so that cancel is not saved[\s\S]*a reload, a sign-out or another sign-in loses it/);
  assert.match(RELEASE_LOST, /for the account signed in now under this dashboard's API address/);
  const savedBody = { idempotency_key: "k", expected_operation_generation: 4, expected_lifecycle_generation: 2 };
  const saved = { operation: A, principal: `user:${ALICE}`, scope: ROOT, path: `/v1/admin/tenant-deployment-operations/${A}/cancel`, body: savedBody };
  assert.deepEqual(plain(deploymentSavedCancel(saved, A, `user:${ALICE}`, ROOT)), plain(saved));
  assert.equal(deploymentSavedCancel({ ...saved, body: { ...savedBody, expected_receipt: RC } }, A, `user:${ALICE}`, ROOT).body.expected_receipt, RC);
  for (const bad of [null, { ...saved, operation: B }, { ...saved, path: "/v1/admin/tenants" }, { ...saved, body: { ...savedBody, extra: 1 } },
    { ...saved, body: { ...savedBody, idempotency_key: "" } }, { ...saved, body: { ...savedBody, expected_operation_generation: "4" } },
    { ...saved, principal: `user:${BOB}` }, { ...saved, principal: undefined }, { ...saved, principal: "admin_token" },
    { ...saved, scope: PROXIED }, { ...saved, scope: `${ROOT}/` }, { ...saved, scope: undefined }])
    assert.equal(deploymentSavedCancel(bad, A, `user:${ALICE}`, ROOT), null);
  // Without a verified account or an API address there is nothing to match, so nothing is used (fails closed).
  for (const who of [null, undefined, ""]) {
    assert.equal(deploymentSavedCancel(saved, A, who, ROOT), null);
    assert.equal(deploymentSavedCancel({ ...saved, principal: who }, A, who, ROOT), null);
  }
  for (const where of [null, undefined, ""]) {
    assert.equal(deploymentSavedCancel(saved, A, `user:${ALICE}`, where), null);
    assert.equal(deploymentSavedCancel({ ...saved, scope: where }, A, `user:${ALICE}`, where), null);
  }

  // The phase and kind tables match the server's enums, so a new server phase or kind fails here.
  const camel = (name) => name.replace(/[A-Z]/g, (c, i) => (i ? "_" : "") + c.toLowerCase());
  const variants = (source, name) => {
    const body = source.match(new RegExp(`pub(?:\\([a-z]+\\))? enum ${name}\\s*\\{([\\s\\S]*?)\\n\\}`))?.[1];
    assert.ok(body, `enum ${name} not found`);
    return [...body.replace(/\/\/.*$/gm, "").replace(/#\[[^\]]*\]/g, "").matchAll(/^\s*([A-Z][A-Za-z]*)\s*(?:[,{(]|$)/gm)].map((m) => camel(m[1]));
  };
  assert.deepEqual(Object.keys(DEPLOY_KINDS).sort(), variants(sourceOf("src/server/control_state.rs"), "OperationKind").sort());
  const terminal = variants(sourceOf("src/server/tenant_provisioning.rs"), "TerminalOutcome").sort();
  // DD-009 decision 28(b): `transferred` is a terminal outcome, not a phase: admin.rs renders it as "succeeded".
  assert.deepEqual(terminal, ["cancelled", "retired", "succeeded", "transferred"]);
  const terminalPhases = terminal.filter((outcome) => outcome !== "transferred");
  for (const phase of terminalPhases) assert.equal(deploymentTerminal({ phase, observed: {} }), true, phase);
  const admin = sourceOf("src/server/tenant_provisioning/admin.rs");
  const render = admin.match(/\nfn shown\([\s\S]*?\n\}/)?.[0];
  assert.ok(render, "the phase match in admin.rs shown() was not found");
  const rendered = [...new Set([...render.matchAll(/=>\s*\(\s*"([a-z_]+)"/g)].map((m) => m[1]))].sort();
  assert.deepEqual(Object.keys(DEPLOY_PHASES).sort(), rendered, "DEPLOY_PHASES must list exactly the phases admin.rs renders");
  assert.deepEqual(Object.keys(DEPLOY_PHASES).filter((phase) => deploymentTerminal({ phase, observed: {} })).sort(), terminalPhases);

  // ---- Wiring against a fake backend ----
  reset(); timers.length = 0;
  const ctx = fakeCtx();
  const caps = userCaps(ALICE);
  ctx.caps = caps;
  const tools = init(ctx);
  tools.capabilities(caps);
  const el = (id) => elements[`tenant-deployment-${id}`];
  const FIELDS = ["operation", "name", "max-vectors", "resources", "secrets", "archive-target", "archive-request-id", "readers-tenant", "readers-mode", "readers-min", "readers-max", "readers-routing", "readers-request-id",
    "readers-origin", "retire-tenant", "retire-receipt", "retire-reason", ...["writer", "init", "reader", "scaling"].flatMap((p) => [`${p}-file`, `${p}-text`])];
  const BUTTONS = ["check", "cancel", "create", "reader-plan", "readers", "retire"];
  const disabled = () => [...FIELDS, ...BUTTONS].filter((id) => el(id).disabled);
  assert.deepEqual(disabled(), []);
  assert.equal(ctx.calls.length, 0);
  assert.equal(el("operation-status").textContent, "No operation selected.");
  assert.match(el("operation-help").textContent, /^Check status reads/);
  const listed = (ops = []) => ({ operations: ops, next_after: null });

  // A review is an explicit, read-only check of this particular paired Create.
  {
    const selected = op(A, { request_digest: RC, observed: {
      reserved: true, routed: false, terminal: false, release_pending: false, cancellation_requested: false,
      journal_steps: 2, uncertain_steps: 0, credential_delivery: { generation: 1, credential_id: "abcdefghijkl", acknowledged: true },
    } });
    const sequence = "18446744073709551615";
    const review = {
      report: {
        report_id: RC, scope_id: T, lineage: "1".repeat(16), epoch: "1", revision: B, phase: "serving", writer_id_prefix: "1234abcf",
        archived: { epoch: "1", set_id: "20261223T012345Z-0123456789abcdef", manifest_sha256: RC, index_sha256: null,
          sequence, chain_sha256: RC },
        archived_unix_ms: null, archive_status: null, observation: null, loss: { kind: "unknown" },
      },
      acknowledgement: { report_id: RC, expected_epoch: "1", expected_revision: B },
    };
    const response = { operation: selected, seed_review: review };
    assert.ok(el("seed-review").hidden);
    el("operation").value = A; el("operation").input();
    ctx.responses.push({ operation: selected }, response);
    await el("check").click();
    assert.equal(el("seed-review").hidden, false);
    assert.ok(el("writer-review").hidden);
    assert.ok(el("capacity-review").hidden);
    assert.ok(el("compute-review").hidden);
    assert.equal(el("seed-report").textContent, "");
    await el("seed-review").click();
    assert.deepEqual(plain(ctx.calls.at(-1)), { method: "GET", path: `/v1/admin/tenant-deployment-operations/${A}?seed_review=true`,
      options: { data: false, inspectorSummary: { action: "seed-review", operation: A } } });
    assert.equal(ctx.confirms.length, 0);
    assert.ok(el("seed-report").textContent.includes(sequence));
    assert.match(el("seed-report").textContent, /unknown[\s\S]*No loss was accepted/);
    for (const bad of [
      { operation: selected },
      { ...response, operation: { ...selected, tenant_id: B } },
      { ...response, operation: { ...selected, request_digest: A + A } },
      { ...response, seed_review: { ...review, acknowledgement: { ...review.acknowledgement, expected_revision: A } } },
      ...[{ loss: { kind: "known", commits: "0" } }, { scope_id: B }, { observation: {} },
        ...[1, "01", "18446744073709551616"].map((sequence) => ({ archived: { ...review.report.archived, sequence } })),
      ].map((override) => ({ ...response, seed_review: { ...review, report: { ...review.report, ...override } } })),
    ]) {
      ctx.responses.push(bad);
      await el("seed-review").click();
      assert.equal(el("seed-report").textContent, "");
      assert.match(el("operation-message").textContent, /did not return a matching/);
    }
    ctx.responses.push(() => { el("operation").value = B; el("operation").input(); return response; });
    await el("seed-review").click();
    assert.ok(el("seed-review").hidden);
    assert.equal(el("seed-report").textContent, "");
    el("operation").value = A; el("operation").input();
    const errors = ctx.errors.length;
    ctx.responses.push(() => { el("operation").value = B; el("operation").input(); throw fail(409, "seed_review_stale"); });
    await el("seed-review").click();
    assert.equal(ctx.errors.length, errors, "a late failure belongs to the old selection");
    el("operation").value = A; el("operation").input();
    ctx.responses.push(response);
    await el("seed-review").click();
    assert.ok(el("seed-report").textContent.includes(sequence));
    const name = `writer-${nodeSha(`vlite.app-name/1\0${A}\0writer`).slice(0, 16)}`;
    const app = `/subscriptions/12345678-1234-1234-1234-123456789abc/resourceGroups/rg/providers/Microsoft.App/containerApps/${name}`;
    const operation = { ...selected, observed: { ...selected.observed, journal_steps: 3 },
      desired: { ...selected.desired, resources: [app.toLowerCase()] } };
    const files = Object.fromEntries(["trust.json", "public-keys.json", "control-target.json", "archive-target.json", "archive-policy.json"]
      .map((file) => [file, nodeSha(file)]));
    const draft = { app_resource_id: app, receipt: RC, config_digest: nodeSha("config"), binding_sha256: nodeSha("binding") };
    const writer = { epoch: 2, authority_revision: B, deployable: false, projection_sha256: files, approval_draft: draft };
    const preview = { operation, writer_review: writer };
    ctx.responses.push({ operation }, preview);
    await el("check").click();
    assert.ok(el("seed-review").hidden);
    assert.equal(el("writer-review").hidden, false);
    assert.equal(el("seed-report").textContent, "");
    await el("writer-review").click();
    assert.deepEqual(plain(ctx.calls.at(-1)), { method: "GET", path: `/v1/admin/tenant-deployment-operations/${A}?writer_review=true`,
      options: { data: false, inspectorSummary: { action: "writer-review", operation: A } } });
    for (const text of [app, ...Object.values(files), draft.config_digest, draft.binding_sha256, "Preview only"]) {
      assert.ok(el("seed-report").textContent.includes(text));
    }
    for (const bad of [
      { ...preview, operation: selected },
      { ...preview, operation: { ...operation, tenant_id: B } },
      { ...preview, operation: { ...operation, request_digest: A + A } },
      ...[{ deployable: true }, { epoch: 3 }, { body: {} }, { projection_sha256: { ...files, "trust.json": "wrong" } },
        { approval_draft: { ...draft, app_resource_id: app.replace("/rg/", "/other/") } },
        { approval_draft: { ...draft, receipt: "invalid" } },
      ].map((override) => ({ operation, writer_review: { ...writer, ...override } })),
    ]) {
      ctx.responses.push(bad);
      await el("writer-review").click();
      assert.equal(el("seed-report").textContent, "");
      assert.match(el("operation-message").textContent, /did not return a matching/);
    }
    ctx.responses.push(() => { el("operation").value = B; el("operation").input(); return preview; });
    await el("writer-review").click();
    assert.equal(el("seed-report").textContent, "");
    el("operation").value = A; el("operation").input();
    ctx.responses.push(preview);
    await el("writer-review").click();
    assert.ok(el("seed-report").textContent.includes(draft.binding_sha256));
    const sizing = { epoch: 2, authority_revision: B, qualified: false, deployable: false, approval_sha256: nodeSha("approval"),
      emptydir_allowance_bytes: 2147483648, restore_floor_bytes: 67110891, writer_floor_bytes: 90701824,
      minimum_budget_bytes: 95940896, before_download: { additional_bytes: 91701248, additional_inodes: 37 },
      before_claim: { additional_bytes: 91467680, additional_inodes: 24 } };
    const capacity = { operation, capacity_review: sizing };
    assert.equal(el("capacity-review").hidden, false);
    ctx.responses.push(capacity);
    await el("capacity-review").click();
    assert.deepEqual(plain(ctx.calls.at(-1)), { method: "GET", path: `/v1/admin/tenant-deployment-operations/${A}?capacity_review=true`,
      options: { data: false, inspectorSummary: { action: "capacity-review", operation: A } } });
    for (const text of ["95940896 bytes", "37 inodes", "24 inodes", sizing.approval_sha256, "Estimate only"]) {
      assert.ok(el("seed-report").textContent.includes(text));
    }
    for (const invalid of [
      { ...capacity, operation: { ...operation, request_digest: A + A } },
      { ...capacity, writer_review: writer },
      ...[{ qualified: true }, { deployable: true }, { approval_sha256: "wrong" }, { phase_two_id: B },
        { minimum_budget_bytes: 1 }, { restore_floor_bytes: "67110891" }, { before_download: { ...sizing.before_download, additional_inodes: -1 } },
        { before_claim: { ...sizing.before_claim, secret: "unexpected" } },
      ].map((override) => ({ operation, capacity_review: { ...sizing, ...override } })),
    ]) {
      ctx.responses.push(invalid);
      await el("capacity-review").click();
      assert.equal(el("seed-report").textContent, "");
      assert.match(el("operation-message").textContent, /did not return matching writer storage/);
    }
    const peak = { apps: 1, cores_milli: 1000, memory_mib: 2048 };
    const compute = { epoch: 2, authority_revision: B, qualified: false, deployable: false,
      approval_sha256: sizing.approval_sha256, peak };
    const checked = { operation, compute_review: compute };
    assert.equal(el("compute-review").hidden, false);
    ctx.responses.push(checked);
    await el("compute-review").click();
    assert.deepEqual(plain(ctx.calls.at(-1)), { method: "GET", path: `/v1/admin/tenant-deployment-operations/${A}?compute_review=true`,
      options: { data: false, inspectorSummary: { action: "compute-review", operation: A } } });
    for (const text of ["1000 millicores", "2048 MiB", "revision overlap", "No quota was reserved", sizing.approval_sha256]) {
      assert.ok(el("seed-report").textContent.includes(text));
    }
    for (const [code, hint] of [["quota_unproven", "Microsoft.App/managedEnvironments/usages/read"],
      ["quota_exceeded", "ACA headroom"], ["budget_unapproved", "approved budget"]]) {
      ctx.responses.push(fail(409, code));
      await el("compute-review").click();
      assert.equal(el("seed-report").textContent, "");
      assert.ok(el("operation-message").textContent.includes(hint));
    }
    for (const invalid of [
      { ...checked, operation: { ...operation, tenant_id: B + B } },
      { ...checked, capacity_review: sizing },
      ...[{ qualified: true }, { deployable: true }, { approval_sha256: "bad" }, { authority_revision: "bad" },
        { peak: { ...peak, apps: 2 } }, { peak: { ...peak, cores_milli: "1000" } },
        { peak: { ...peak, memory_mib: 1 } }, { peak: { ...peak, environment: "unexpected" } },
      ].map((override) => ({ operation, compute_review: { ...compute, ...override } })),
    ]) {
      ctx.responses.push(invalid);
      await el("compute-review").click();
      assert.equal(el("seed-report").textContent, "");
      assert.match(el("operation-message").textContent, /did not return matching writer compute/);
    }
    ctx.responses.push(() => { el("operation").value = B; el("operation").input(); return checked; });
    await el("compute-review").click();
    assert.ok(el("capacity-review").hidden);
    assert.ok(el("compute-review").hidden);
    assert.equal(el("seed-report").textContent, "");
    el("operation").value = A; el("operation").input();
    ctx.responses.push(capacity);
    await el("capacity-review").click();
    assert.ok(el("seed-report").textContent.includes(sizing.approval_sha256));
    assert.equal(ctx.confirms.length, 0);
    tools.disconnect();
    assert.equal(el("seed-report").textContent, "");
    tools.capabilities(caps);
    ctx.calls.length = ctx.errors.length = 0;
  }

  // Create: a declined confirmation sends nothing.
  el("name").value = "acme"; el("max-vectors").value = "1000";
  el("writer-file").files = [file("writer.json", [...Buffer.from(W)])];
  el("writer-file").change();
  assert.match(el("writer-note").textContent, /^Using the file writer\.json \(25 bytes\) exactly as it is/);
  el("init-text").value = I;
  el("resources").value = "/subscriptions/s/a"; el("secrets").value = "archive-sas@3";
  ctx.answer = false;
  await el("create").click();
  assert.equal(ctx.calls.length, 0);
  assert.match(ctx.confirms.at(-1), /^Record a request to create tenant "acme"/);
  assert.ok(ctx.confirms.at(-1).includes(nodeSha(W)));
  assert.equal(el("create-message").textContent, "Nothing was sent.");
  // An unknown outcome (503 or no answer) keeps the request key: the same button repeats the same request.
  ctx.answer = true;
  ctx.responses.push(fail(503, "operation_store_unavailable"));
  await el("create").click();
  const first = ctx.calls.at(-1);
  assert.deepEqual([first.method, first.path, plain(first.options)], ["POST", "/v1/admin/tenant-deployments", {
    data: false, inspectorSummary: { documents: 2, resources: 1, secret_versions: 1, profile_digests: [nodeSha(W), nodeSha(I)] },
  }]);
  assert.deepEqual(Object.keys(first.body), ["idempotency_key", "request", "contents"]);
  assert.match(first.body.idempotency_key, uuid);
  assert.deepEqual(plain(first.body.request), { kind: "create", name: "acme", max_vectors: 1000, writer_profile: nodeSha(W), initialization: nodeSha(I),
    resources: ["/subscriptions/s/a"], secret_versions: ["archive-sas@3"] });
  assert.deepEqual(plain(first.body.contents), [W, I]);
  assert.match(el("create-message").textContent, /operation store could not be read[\s\S]*Select the same button again without changing anything/);
  ctx.responses.push(new Error("network down"));
  await el("create").click();
  assert.equal(ctx.calls.at(-1).body.idempotency_key, first.body.idempotency_key);
  assert.match(ctx.confirms.at(-1), /repeats your earlier request whose outcome is unknown, with the same request key/);
  // Editing any field of the form makes the next submission a new request with a new key.
  el("secrets").value = "archive-sas@4"; el("secrets").input();
  ctx.responses.push(fail(400, "operation_request_invalid"));
  await el("create").click();
  const second = ctx.calls.at(-1).body.idempotency_key;
  assert.notEqual(second, first.body.idempotency_key);
  assert.doesNotMatch(ctx.confirms.at(-1), /repeats your earlier request/);
  assert.match(el("create-message").textContent, /^HTTP 400: operation_request_invalid: x\nThe server refused a field/);
  assert.doesNotMatch(el("create-message").textContent, /same button again/);
  // A definite refusal discards the key, even when nothing was edited.
  ctx.responses.push(fail(503, "operation_store_unavailable"));
  await el("create").click();
  const third = ctx.calls.at(-1).body.idempotency_key;
  assert.notEqual(third, second);
  // invalid_input (for example "tenant capacity reached") may follow a recorded request: the key stays for the same
  // form, and the message says to fix the cause before resending instead of resending at once.
  ctx.responses.push(fail(422, "invalid_input"));
  await el("create").click();
  assert.equal(ctx.calls.at(-1).body.idempotency_key, third);
  assert.match(el("create-message").textContent, /^HTTP 422: invalid_input: x\nThe server may already have recorded[\s\S]*Resending does not help until the cause is fixed[\s\S]*without changing the form/);
  assert.doesNotMatch(el("create-message").textContent, /without changing anything/);
  // A 2xx answer that does not name a matching operation is an unknown outcome: the form and the key stay for an exact resend.
  ctx.responses.push({ duplicate: false, operation: op(A, { kind: "retire" }) });
  await el("create").click();
  assert.equal(ctx.calls.at(-1).body.idempotency_key, third);
  assert.match(el("create-message").textContent, /did not confirm this request[\s\S]*same button again/);
  assert.equal(el("name").value, "acme");
  // Success (here a duplicate): said plainly; the form clears; the operation box and the list show the result.
  const hostile = "<img src=x onerror=alert(1)>";
  const recorded = op(A, { next_step: hostile });
  ctx.responses.push({ duplicate: true, operation: recorded }, listed([recorded]));
  await el("create").click();
  assert.equal(ctx.calls.at(-2).body.idempotency_key, third);
  assert.equal(ctx.calls.at(-1).path, "/v1/admin/tenant-deployment-operations?limit=20");
  assert.equal(el("create-message").textContent, [
    "Reused the same operation. No second tenant was created.",
    "Create tenant: Reserved, waiting for cloud execution",
    `Next step: ${hostile}`,
    `Operation ID: ${A} (now in the operation box below, where Cancel withdraws it)`,
    `Tenant ID: ${T}`,
  ].join("\n"));
  assert.deepEqual([el("name").value, el("max-vectors").value, el("writer-file").files.length, el("init-text").value, el("resources").value, el("secrets").value,
    el("writer-note").textContent], ["", "", 0, "", "", "", ""]);
  assert.equal(el("operation").value, A);
  assert.equal(el("operation-status").textContent, "Create tenant: Reserved, waiting for cloud execution");
  assert.equal(el("operation-facts").hidden, false);
  assert.equal(el("list").children.length, 1);
  // The next create is a new request, and a fresh answer says it was recorded.
  el("name").value = "beta"; el("writer-text").value = "{}"; el("init-text").value = "{}";
  ctx.responses.push({ duplicate: false, operation: op(B, { phase: "accepted" }) }, listed());
  await el("create").click();
  assert.notEqual(ctx.calls.at(-2).body.idempotency_key, third);
  assert.deepEqual(plain(ctx.calls.at(-2).body.contents), ["{}"]);
  assert.match(el("create-message").textContent, /^Recorded\. Submission did not deploy a writer or activate a route\.\nCreate tenant: Recorded, nothing reserved yet\n/);
  // Validation errors are shown in the form and send nothing.
  const before = ctx.calls.length;
  el("name").value = "acme";
  await el("create").click();
  assert.match(el("create-message").textContent, /Writer profile is required: choose the file or paste its text; no request sent/);
  el("writer-file").files = [file("bin.dat", [0xff])];
  el("init-text").value = "{}";
  await el("create").click();
  assert.match(el("create-message").textContent, /bin\.dat is not UTF-8 text/);
  assert.equal(ctx.calls.length, before);
  // Pasting replaces a chosen file (and says so).
  el("writer-text").value = "{}"; el("writer-text").input();
  assert.deepEqual([el("writer-file").files.length, el("writer-note").textContent], [0, "Using the pasted text instead of the file."]);

  // The binding is verified before confirmation and is part of the idempotent request, not a content document.
  el("writer-text").value = writer; el("init-text").value = initialization;
  el("secrets").value = reference;
  el("archive-target").value = JSON.stringify({ ...target, password: "not-for-display" });
  const beforeConfirm = ctx.confirms.length;
  await el("create").click();
  assert.equal(ctx.calls.length, before);
  assert.equal(ctx.confirms.length, beforeConfirm);
  assert.match(el("create-message").textContent, /archive target.*unsupported field/i);
  assert.doesNotMatch(el("create-message").textContent, /not-for-display/);
  el("archive-target").value = boundForm.archiveTarget;
  el("archive-target").input();
  el("archive-request-id").value = plannedId;
  el("archive-request-id").input();
  ctx.responses.push(fail(503, "operation_store_unavailable"), { duplicate: false, operation: recorded });
  await el("create").click();
  const boundPost = ctx.calls.at(-1);
  assert.equal(boundPost.body.idempotency_key, plannedId);
  assert.equal(bound.plan.operation, boundOperation);
  assert.deepEqual(plain(boundPost.body.request.archive_target), target);
  assert.deepEqual(plain(boundPost.body.contents), [writer, initialization]);
  await el("create").click();
  assert.deepEqual(plain(ctx.calls.at(-1).body), plain(boundPost.body));
  assert.match(el("create-message").textContent, /did not confirm this request[\s\S]*same button again/);
  assert.equal(el("archive-target").value, boundForm.archiveTarget);
  el("archive-target").value = JSON.stringify({ ...target, generation: 2 });
  el("archive-target").input();
  const boundCallCount = ctx.calls.length;
  await el("create").click();
  assert.equal(ctx.calls.length, boundCallCount);
  assert.match(el("create-message").textContent, /outcome is unknown.*new request UUID/i);
  const newId = "22222222-3333-4444-8555-666666666666", nextPlan = plan(newId);
  el("archive-request-id").value = newId;
  el("archive-request-id").input();
  el("writer-text").value = nextPlan.writer;
  el("writer-text").input();
  el("secrets").value = nextPlan.reference;
  el("secrets").input();
  ctx.responses.push({ duplicate: false, operation: op(nextPlan.operation) }, listed());
  await el("create").click();
  assert.notEqual(ctx.calls.at(-2).body.idempotency_key, boundPost.body.idempotency_key);
  assert.equal(ctx.calls.at(-2).body.request.archive_target.generation, 2);
  assert.equal(el("archive-target").value, "");
  assert.equal(el("archive-request-id").value, "");
  assert.match(el("create-message").textContent, /^Recorded\. Submission did not deploy a writer or activate a route/);

  // Paired reader trust (ITEM-024/010): off by default; ineligible bindings are refused before confirmation.
  assert.deepEqual([el("reader-trust").checked, el("reader-trust-bundle").textContent, el("reader-trust-bundle").hidden], [false, "", true]);
  assert.equal(ctx.calls.at(-2).path, "/v1/admin/tenant-deployments");
  const pairedId = "33333333-4444-4555-8666-777777777777", pairedPlan = plan(pairedId);
  const pairedOp = (extra = {}) => linkedOp(pairedPlan.operation, { desired: desiredCreate(pairedPlan), ...extra });
  const fillPaired = (p, id) => {
    el("name").value = "acme"; el("writer-text").value = p.writer; el("init-text").value = initialization; el("secrets").value = p.reference;
    el("archive-target").value = JSON.stringify(pairedTarget); el("archive-request-id").value = id;
    el("reader-trust").checked = true; el("reader-trust").change();
  };
  fillPaired(pairedPlan, pairedId);
  el("archive-target").value = JSON.stringify(target);
  const beforePaired = [ctx.calls.length, ctx.confirms.length];
  await el("create").click();
  assert.deepEqual([ctx.calls.length, ctx.confirms.length], beforePaired);
  assert.match(el("create-message").textContent, /reader trust[\s\S]*tenants\/acme-ha\/[\s\S]*no request sent/);
  el("archive-target").value = JSON.stringify(pairedTarget);
  // A malformed or missing bundle on a fresh reserved create is not confirmed: the planned UUID and form stay for the same
  // request, and nothing the server sent is shown.
  ctx.responses.push({ duplicate: false, operation: pairedOp(), reader_trust: { ...trust, keys: [trust.keys[0], { kid: "not-for-display", public_key: K2 }] } });
  await el("create").click();
  const pairedPost = ctx.calls.at(-1);
  assert.deepEqual([pairedPost.path, pairedPost.body.idempotency_key], ["/v1/admin/tenant-deployments?reader_trust=true", pairedId]);
  assert.deepEqual(plain(pairedPost.body.request.archive_target), pairedTarget);
  assert.match(ctx.confirms.at(-1), /paired reader trust[\s\S]*PUBLIC reader verification bundle/);
  assert.match(el("create-message").textContent, /did not confirm the paired reader trust[\s\S]*same planned request UUID/);
  assert.doesNotMatch(el("create-message").textContent, /not-for-display|^Recorded|new UUID and matching/);
  assert.deepEqual([el("reader-trust-bundle").textContent, el("reader-trust-bundle").hidden], ["", true]);
  assert.deepEqual([el("archive-request-id").value, el("reader-trust").checked], [pairedId, true]);
  ctx.responses.push({ duplicate: true, operation: pairedOp({ desired: desiredCreate(nextPlan) }), reader_trust: trust });
  await el("create").click();
  assert.equal(el("reader-trust-bundle").textContent, "", "a receipt for a different writer cannot pair the reader");
  assert.equal(el("archive-request-id").value, pairedId);
  ctx.responses.push({ duplicate: true, operation: pairedOp() });
  await el("create").click();
  assert.deepEqual(plain(ctx.calls.at(-1).body), plain(pairedPost.body));
  assert.match(ctx.confirms.at(-1), /repeats your earlier request whose outcome is unknown/);
  assert.match(el("create-message").textContent, /did not confirm the paired reader trust/);
  // The sent path is part of the fingerprint: an unknown paired Create is never silently downgraded under its key. The
  // pending retry stays, and the message points back to the original choice, not to a new UUID.
  el("reader-trust").checked = false; el("reader-trust").change();
  const beforeToggle = [ctx.calls.length, ctx.confirms.length];
  await el("create").click();
  assert.deepEqual([ctx.calls.length, ctx.confirms.length], beforeToggle);
  assert.match(el("create-message").textContent, /unknown outcome[\s\S]*Request paired reader trust on\. Set it back to on[\s\S]*do not use a new request UUID; no request sent/);
  // Changing the choice while the confirmation is open is refused too.
  el("reader-trust").checked = true; el("reader-trust").change();
  ctx.answer = () => { el("reader-trust").checked = false; return true; };
  const beforeConfirmToggle = ctx.calls.length;
  await el("create").click();
  ctx.answer = true;
  assert.equal(ctx.calls.length, beforeConfirmToggle);
  assert.match(el("create-message").textContent, /paired reader trust choice changed[\s\S]*no request sent/);
  // Back on the original choice, the same pending request is repeated; a verified bundle is shown, rebuilt from checked fields.
  el("reader-trust").checked = true; el("reader-trust").change();
  ctx.responses.push({ duplicate: true, operation: pairedOp({ next_step: hostile }), reader_trust: { delivery_generation: 1, keys: trust.keys, schema_version: 1 } }, listed());
  await el("create").click();
  assert.match(ctx.confirms.at(-1), /repeats your earlier request whose outcome is unknown/);
  assert.equal(ctx.calls.at(-2).path, "/v1/admin/tenant-deployments?reader_trust=true");
  assert.deepEqual(plain(ctx.calls.at(-2).body), plain(pairedPost.body));
  assert.deepEqual([el("reader-trust-bundle").textContent, el("reader-trust-bundle").hidden], [JSON.stringify(trust, null, 2), false]);
  assert.match(el("create-message").textContent, /^Reused the same operation\. No second tenant was created\.\n[\s\S]*PUBLIC reader verification bundle[\s\S]*[Vv]erify the operator key[\s\S]*independently/);
  assert.match(el("create-message").textContent, /no reader, approval, activation or deployment/);
  assert.deepEqual([el("reader-trust").checked, el("archive-request-id").value, el("name").value], [false, "", ""]);
  // Any later create clears the bundle first, even one that is not sent.
  el("name").value = "beta"; el("writer-text").value = "{}"; el("init-text").value = "{}";
  ctx.answer = false;
  await el("create").click();
  ctx.answer = true;
  assert.deepEqual([el("reader-trust-bundle").textContent, el("reader-trust-bundle").hidden], ["", true]);
  // A terminal replay carries no trust: it is shown, not retried, and the request key is dropped.
  const endedId = "44444444-5555-4666-8777-888888888888", endedPlan = plan(endedId);
  fillPaired(endedPlan, endedId);
  const endedOp = linkedOp(endedPlan.operation, { phase: "cancelled", desired: desiredCreate(endedPlan), observed: { ...freshObserved, reserved: false, terminal: true } });
  for (const reply of [
    { duplicate: true, operation: { ...endedOp, desired: desiredCreate(nextPlan) } },
    { duplicate: true, operation: { ...endedOp, observed: freshObserved } },
    { duplicate: true, operation: { ...endedOp, phase: "reserved" } },
    { duplicate: false, operation: endedOp },
    { duplicate: true, operation: endedOp, reader_trust: trust },
  ]) {
    ctx.responses.push(reply);
    await el("create").click();
    assert.match(el("create-message").textContent, /did not confirm the paired reader trust/);
    assert.equal(el("archive-request-id").value, endedId);
    assert.equal(el("reader-trust-bundle").textContent, "");
  }
  ctx.responses.push({ duplicate: true, operation: endedOp });
  await el("create").click();
  assert.match(ctx.confirms.at(-1), /repeats your earlier request whose outcome is unknown/);
  assert.equal(ctx.calls.at(-1).path, "/v1/admin/tenant-deployments?reader_trust=true");
  assert.match(el("create-message").textContent, /already ended[\s\S]*no reader trust/);
  assert.doesNotMatch(el("create-message").textContent, /same button again|same planned request UUID|Select Record create request again/);
  assert.equal(el("operation").value, endedPlan.operation);
  assert.equal(el("reader-trust-bundle").textContent, "");
  ctx.answer = false;
  await el("create").click();
  ctx.answer = true;
  assert.doesNotMatch(ctx.confirms.at(-1), /repeats your earlier request/);
  // Refusals of the opt-in are settled and explained; they never suggest a new UUID or keys to obtain trust.
  for (const code of ["reader_trust_unavailable", "reader_trust_mismatch"]) {
    ctx.responses.push(fail(409, code));
    await el("create").click();
    assert.match(el("create-message").textContent, new RegExp(`^HTTP 409: ${code}: x\\n[\\s\\S]*Do not use a new request UUID`), code);
    assert.doesNotMatch(el("create-message").textContent, /same button again/, code);
  }
  // An unknown ordinary Create is never silently upgraded under its key either.
  const plainId = "66666666-7777-4888-9999-aaaaaaaaaaaa", plainPlan = plan(plainId);
  fillPaired(plainPlan, plainId);
  el("reader-trust").checked = false; el("reader-trust").change();
  ctx.responses.push(new Error("network down"));
  await el("create").click();
  assert.equal(ctx.calls.at(-1).path, "/v1/admin/tenant-deployments");
  el("reader-trust").checked = true; el("reader-trust").change();
  const beforeUpgrade = ctx.calls.length;
  await el("create").click();
  assert.equal(ctx.calls.length, beforeUpgrade);
  assert.match(el("create-message").textContent, /unknown outcome[\s\S]*Request paired reader trust off\. Set it back to off[\s\S]*no request sent/);
  assert.doesNotMatch(el("create-message").textContent, /new request UUID and matching/);
  el("reader-trust").checked = false; el("reader-trust").change();
  ctx.responses.push({ duplicate: true, operation: linkedOp(plainPlan.operation) }, listed());
  await el("create").click();
  assert.match(ctx.confirms.at(-1), /repeats your earlier request whose outcome is unknown/);
  assert.deepEqual([ctx.calls.at(-2).path, ctx.calls.at(-2).body.idempotency_key], ["/v1/admin/tenant-deployments", plainId]);
  assert.match(el("create-message").textContent, /^Reused the same operation/);
  // The bundle is placed below the create message, as the message says.
  const createMarkup = fs.readFileSync("src/dashboard/index.html", "utf8");
  assert.ok(createMarkup.indexOf('id="tenant-deployment-create-message"') < createMarkup.indexOf('id="tenant-deployment-reader-trust-bundle"'));
  // Sign-out clears the shown bundle and the opt-in.
  const lastId = "55555555-6666-4777-8888-999999999999", lastPlan = plan(lastId);
  fillPaired(lastPlan, lastId);
  ctx.responses.push({ duplicate: false, operation: linkedOp(lastPlan.operation, { desired: desiredCreate(lastPlan) }), reader_trust: trust }, listed());
  await el("create").click();
  assert.equal(el("reader-trust-bundle").textContent, JSON.stringify(trust, null, 2));
  el("reader-trust").checked = true;
  tools.disconnect();
  assert.deepEqual([el("reader-trust-bundle").textContent, el("reader-trust-bundle").hidden, el("reader-trust").checked], ["", true, false]);
  tools.capabilities(caps);

  // Readers: profiles hidden and ignored when the tenant should have no readers.
  el("readers-tenant").value = T; el("readers-min").value = "1"; el("readers-max").value = "2";
  el("reader-text").value = R; el("scaling-file").files = [file("scale.json", [...Buffer.from(S)])];
  el("readers-mode").value = "present"; el("readers-routing").value = "readers";
  ctx.responses.push({ duplicate: false, operation: op(B, { kind: "set_readers", phase: "accepted" }) }, listed());
  await el("readers").click();
  assert.equal(ctx.calls.at(-2).path, `/v1/admin/tenant-deployments/${T}/readers`);
  assert.deepEqual(plain(ctx.calls.at(-2).body.request.fleet), { state: "present", min_replicas: 1, max_replicas: 2, reader_profile: nodeSha(R), scaling_rule: nodeSha(S), read_routing: "readers" });
  assert.deepEqual(plain(ctx.calls.at(-2).body.contents), [R, S]);
  assert.deepEqual(plain(ctx.calls.at(-2).options.inspectorSummary), {
    documents: 2, resources: 0, secret_versions: 0, profile_digests: [nodeSha(R), nodeSha(S)],
  });
  assert.match(ctx.confirms.at(-1), /ITEM-008/);
  assert.match(el("readers-message").textContent, /^Recorded\. Submission did not change Azure apps or routes\.\nChange reader replicas: Recorded, nothing reserved yet/);
  assert.deepEqual([el("readers-tenant").value, el("readers-min").value, el("readers-mode").value, el("readers-routing").value, el("scaling-file").files.length],
    ["", "", "present", "writer_only", 0]);
  el("readers-mode").value = "absent"; el("readers-mode").change();
  assert.equal(el("readers-present").hidden, true);
  el("readers-request-id").value = "ignored even though it is not a UUID";
  el("readers-tenant").value = T;
  el("reader-file").files = [{ name: "never.json", size: 2, arrayBuffer: async () => { throw new Error("must not be read"); } }];
  ctx.responses.push({ duplicate: false, operation: op(B, { kind: "set_readers", phase: "accepted" }) }, listed());
  await el("readers").click();
  assert.deepEqual(plain([ctx.calls.at(-2).body.request, ctx.calls.at(-2).body.contents]), [{ kind: "set_readers", tenant_id: T, fleet: { state: "absent" } }, []]);
  assert.match(ctx.calls.at(-2).body.idempotency_key, uuid);
  assert.equal(el("readers-present").hidden, false);

  // A planned Present request previews the actor-bound name before a profile exists.
  const readerKey = "abcdef12-3456-4789-abcd-ef1234567890";
  const readerOperation = (actor, key = readerKey) => nodeSha(`vlite.tenant-operation/1\0${actor}\0${key}`).slice(0, 32);
  const readerApp = (operation) => `reader-${nodeSha(`vlite.app-name/1\0${operation}\0reader`).slice(0, 16)}`;
  const readerOp = readerOperation(`user:${ALICE}`), appName = readerApp(readerOp);
  const appId = (name) => `/subscriptions/12345678-1234-1234-1234-123456789abc/resourceGroups/rg/providers/Microsoft.App/containerApps/${name}`;
  const readerProfile = (name, ownership = "owned", resourceName = name) => JSON.stringify({
    reader_app_id: appId(name),
    resources: [{ id: appId(resourceName), ownership, body: {} }],
  });
  const setReaderKey = (value) => { el("readers-request-id").value = value; el("readers-request-id").input(); };
  {
    const key = "abcd1234-3456-4789-abcd-ef1234567890";
    const operation = readerOperation(`user:${ALICE}`, key), name = readerApp(operation);
    const identity = {
      resource_id: "/subscriptions/12345678-1234-1234-1234-123456789abc/resourceGroups/rg/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a",
      client_id: "11111111-2222-4333-8444-55555555abcd",
    };
    const domain = "blue-1.westus2.azurecontainerapps.io", endpoint = `https://${name}.internal.${domain}`;
    const bounds = { min_replicas: 1, max_replicas: 3 };
    const body = { request_id: key, identity, environment_default_domain: domain, ...bounds, capacity_bytes: 1073741824 };
    const assigned = { type: "UserAssigned", userAssignedIdentities: { [identity.resource_id]: {} } };
    const storage = { kind: "storage_target", content: { client_id: identity.client_id } };
    const reader = JSON.stringify({ schema: "vlite.reader-profile/1-aca-internal", reader_app_id: appId(name),
      resources: [{ id: appId(name), ownership: "owned", body: { identity: assigned } }],
      tenant_id: T, endpoint, files: [{ kind: "reader_apply", content: { capacity_bytes: body.capacity_bytes } }, storage, storage] });
    const scaling = JSON.stringify({ schema: "vlite.reader-scaling/1", reader_app_id: appId(name), ...bounds });
    const digests = { reader_profile: nodeSha(reader), scaling_rule: nodeSha(scaling) };
    const submission = { idempotency_key: key, contents: [reader, scaling], request: {
      kind: "set_readers", tenant_id: T, fleet: { state: "present", ...bounds, ...digests, read_routing: "writer_only" },
    } };
    const plan = { stage: "reader_plan", reader_operation_id: operation, submission,
      approval_draft: { deployment_id: "blue", generation: 1, approval: { tenant_id: T, reader_app_id: appId(name), ...digests, identity, endpoint } },
      expected_writer_projection: { role: "writer", deployment_id: "blue", projection_sha256: RC },
    };
    const response = { operation_id: A, tenant_id: T, reader_plan: plan };
    el("operation").value = A; el("operation").input();
    el("readers-tenant").value = T; el("readers-min").value = "1"; el("readers-max").value = "3";
    setReaderKey(key);
    el("reader-identity").value = identity.resource_id; el("reader-client").value = identity.client_id;
    el("reader-domain").value = domain;
    const calls = ctx.calls.length, confirms = ctx.confirms.length;
    el("reader-capacity").value = "9007199254740993";
    await el("reader-plan").click();
    assert.equal(ctx.calls.length, calls);
    el("reader-capacity").value = String(body.capacity_bytes);
    el("reader-text").value = "manual";
    await el("reader-plan").click();
    assert.equal(ctx.calls.length, calls);
    assert.equal(el("reader-text").value, "manual");
    el("reader-text").value = "";
    const changedProfile = (text) => {
      const result = JSON.parse(JSON.stringify(response));
      const preview = result.reader_plan;
      preview.submission.contents[0] = text;
      preview.submission.request.fleet.reader_profile = preview.approval_draft.approval.reader_profile = nodeSha(text);
      return result;
    };
    for (const bad of [
      { ...response, operation_id: B }, { ...response, tenant_id: A },
      changedProfile(reader.replace(identity.resource_id, `${identity.resource_id}-other`)),
      changedProfile(reader.replace(identity.client_id, "11111111-2222-4333-8444-55555555abce")),
      changedProfile(reader.replace(`"ownership":"owned"`, `"ownership":"verified"`)),
      { ...response, reader_plan: { ...plan, reader_operation_id: B } },
      { ...response, reader_plan: { ...plan, submission: { ...submission, contents: [reader + " ", scaling] } } },
      { ...response, reader_plan: { ...plan, submission: { ...submission, idempotency_key: readerKey } } },
    ]) {
      ctx.responses.push(bad);
      await el("reader-plan").click();
      assert.equal(el("reader-text").value, "");
      assert.equal(el("scaling-text").value, "");
      assert.match(el("readers-message").textContent, /matching first reader plan/);
    }
    ctx.responses.push(() => { el("reader-domain").input(); return response; });
    await el("reader-plan").click();
    assert.equal(el("reader-text").value, "");
    const errors = ctx.errors.length;
    ctx.responses.push(() => { el("operation").input(); throw fail(409, "reader_plan_unbound"); });
    await el("reader-plan").click();
    assert.equal(ctx.errors.length, errors);
    ctx.responses.push(response);
    await el("reader-plan").click();
    assert.deepEqual(plain(ctx.calls.at(-1)), { method: "POST", path: `/v1/admin/tenant-deployment-operations/${A}/reader-plan`,
      body, options: { data: false, inspectorSummary: { action: "reader-plan", operation: A } } });
    assert.equal(ctx.confirms.length, confirms);
    assert.deepEqual([el("reader-text").value, el("scaling-text").value], submission.contents);
    assert.ok(el("approve-readers").hidden && el("approve-readers").disabled);
    el("readers-max").input();
    assert.deepEqual([el("reader-text").value, el("scaling-text").value], ["", ""]);
    ctx.responses.push(response, { duplicate: false, operation: op(operation, { kind: "set_readers", phase: "accepted" }) }, listed());
    await el("reader-plan").click();
    await el("readers").click();
    assert.equal(ctx.confirms.length, confirms + 1);
    assert.deepEqual(plain(ctx.calls.at(-2).body), submission);
    assert.equal(el("reader-client").value, "");
    assert.equal(el("approve-readers").hidden, false);
    const sent = ctx.calls.length;
    ctx.answer = false;
    await el("approve-readers").click();
    assert.equal(ctx.calls.length, sent);
    assert.match(ctx.confirms.at(-1), /Approve the first reader plan/);
    assert.ok(ctx.confirms.at(-1).includes(digests.reader_profile));
    ctx.answer = true;
    const receipt = { operation_id: A, reader_operation_id: operation, tenant_id: T, deployment_id: "blue", generation: 1, ...digests, duplicate: true };
    ctx.responses.push({ reader_approval: { ...receipt, reader_operation_id: B } }, { reader_approval: receipt });
    await el("approve-readers").click();
    assert.match(el("readers-message").textContent, /did not confirm/);
    assert.deepEqual(plain(ctx.calls.at(-1)), {
      method: "POST", path: `/v1/admin/tenant-deployment-operations/${A}/approve-readers`,
      body: { reader: body, reader_operation_id: operation, writer_projection_sha256: RC, approval_draft: plan.approval_draft },
      options: { data: false, inspectorSummary: { action: "approve-readers", operation: A } },
    });
    await el("approve-readers").click();
    assert.deepEqual(plain(ctx.calls.at(-1)), plain(ctx.calls.at(-2)));
    assert.match(el("readers-message").textContent, /Already approved/);
    assert.ok(el("approve-readers").hidden && el("approve-readers").disabled);
  }
  const refusedReaders = async (message, confirmations = 0) => {
    const calls = ctx.calls.length, confirms = ctx.confirms.length;
    await el("readers").click();
    assert.equal(ctx.calls.length, calls);
    assert.equal(ctx.confirms.length, confirms + confirmations);
    assert.match(el("readers-message").textContent, message);
  };
  el("readers-tenant").value = T; el("readers-min").value = "1"; el("readers-max").value = "2";
  el("scaling-text").value = S;
  for (const malformed of [readerKey.toUpperCase(), readerKey.replace("-4", "-3"), ` ${readerKey}`, readerKey.replace("-a", "-7")]) {
    setReaderKey(malformed);
    await refusedReaders(/lowercase v4 UUID/);
  }
  setReaderKey(readerKey);
  assert.ok(el("readers-plan-help").textContent.includes(appName));
  assert.equal(el("reader-text").value, "");
  ctx.caps = { ...caps, identity: undefined };
  tools.capabilities(ctx.caps);
  assert.match(el("readers-plan-help").textContent, /verified administrator identity/);
  await refusedReaders(/verified administrator identity/);
  ctx.caps = caps;
  tools.capabilities(caps);
  for (const profile of [readerProfile(readerApp(readerOperation(`user:${BOB}`))), readerProfile(appName, "verified"),
    readerProfile(appName, "owned", "different-app")]) {
    el("reader-text").value = profile;
    await refusedReaders(/owned reader app for this UUID and signed-in administrator/);
  }
  el("reader-text").value = readerProfile(appName);
  ctx.answer = () => { setReaderKey(newId); return true; };
  await refusedReaders(/reader plan changed.*submit again/, 1);
  ctx.answer = true;
  await refusedReaders(/owned reader app for this UUID and signed-in administrator/);
  setReaderKey(readerKey);
  const readerAck = op(readerOp, { kind: "set_readers", phase: "accepted" });
  ctx.responses.push(fail(503, "operation_store_unavailable"), { duplicate: false, operation: op(B, { kind: "set_readers" }) });
  await el("readers").click();
  const plannedReaderPost = ctx.calls.at(-1);
  assert.equal(plannedReaderPost.path, `/v1/admin/tenant-deployments/${T}/readers`);
  assert.deepEqual(plain(plannedReaderPost.body), {
    idempotency_key: readerKey, contents: [readerProfile(appName), S],
    request: { kind: "set_readers", tenant_id: T, fleet: {
      state: "present", min_replicas: 1, max_replicas: 2, reader_profile: nodeSha(readerProfile(appName)), scaling_rule: nodeSha(S), read_routing: "writer_only",
    } },
  });
  assert.ok(ctx.confirms.at(-1).includes(appName));
  await el("readers").click();
  assert.deepEqual(plain(ctx.calls.at(-1).body), plain(plannedReaderPost.body));
  assert.match(el("readers-message").textContent, /did not confirm this request/);
  el("scaling-text").value = "{}"; el("scaling-text").input();
  await refusedReaders(/original request unchanged.*new request UUID/);
  el("scaling-text").value = S; el("scaling-text").input();
  ctx.responses.push({ duplicate: true, operation: readerAck }, listed());
  await el("readers").click();
  assert.deepEqual(plain(ctx.calls.at(-2).body), plain(plannedReaderPost.body));
  assert.equal(el("readers-request-id").value, "");
  assert.doesNotMatch(el("readers-plan-help").textContent, new RegExp(appName));
  // Even after success and form clearing, a changed body cannot reuse the UUID.
  el("readers-tenant").value = T; el("readers-min").value = "1"; el("readers-max").value = "3";
  el("reader-text").value = readerProfile(appName); el("scaling-text").value = S;
  setReaderKey(readerKey);
  await refusedReaders(/UUID was already used.*new request UUID/);
  const nextReaderKey = "abcdef12-3456-4789-abcd-ef1234567891";
  const origin = el("readers-origin");
  origin.value = readerOp; origin.input();
  await refusedReaders(/new request UUID/);
  setReaderKey("");
  await refusedReaders(/new request UUID/);
  setReaderKey(nextReaderKey);
  const nextReaderOp = readerOperation(`user:${ALICE}`, nextReaderKey);
  origin.value = readerOp.toUpperCase(); origin.input();
  await refusedReaders(/reader creation operation/);
  origin.value = readerOp; origin.input();
  assert.ok(el("readers-plan-help").textContent.includes(appName));
  el("reader-text").value = readerProfile(readerApp(nextReaderOp));
  await refusedReaders(/owned reader app/);
  const scaled = JSON.parse(readerProfile(appName));
  scaled.resources[0].body.properties = { template: { scale: { minReplicas: 2, maxReplicas: 3 } } };
  const rule = JSON.stringify({ reader_app_id: appId(appName), min_replicas: 2, max_replicas: 3 });
  el("readers-min").value = "2";
  el("reader-text").value = JSON.stringify(scaled);
  el("scaling-text").value = rule;
  ctx.answer = () => { origin.value = ""; origin.input(); return true; };
  await refusedReaders(/reader plan changed/, 1);
  ctx.answer = true;
  origin.value = readerOp; origin.input();
  ctx.responses.push({ duplicate: false, operation: op(nextReaderOp, { kind: "set_readers", phase: "accepted" }) }, listed());
  await el("readers").click();
  assert.equal(ctx.calls.at(-2).body.idempotency_key, nextReaderKey);
  assert.deepEqual(plain(ctx.calls.at(-2).body.request.fleet), {
    state: "present", min_replicas: 2, max_replicas: 3, read_routing: "writer_only",
    reader_profile: nodeSha(JSON.stringify(scaled)), scaling_rule: nodeSha(rule),
  });
  assert.deepEqual(plain(ctx.calls.at(-2).body.contents), [JSON.stringify(scaled), rule]);
  assert.equal(origin.value, "");

  // "Use this operation" fills the operation, tenant and receipt in; Retire then quotes that receipt.
  const finished = op(A, { phase: "succeeded", receipt_digest: RC, observed: { journal_steps: 5, uncertain_steps: 0, terminal: true } });
  ctx.responses.push(listed([finished]));
  await el("refresh").click();
  const item = el("list").children[0];
  assert.deepEqual(item.children[1].children.at(-1).children.map((cell) => cell.textContent), ["Receipt (needed to retire this tenant)", RC]);
  const use = item.children[2];
  assert.equal(use.textContent, "Use this operation");
  // Elements made by the page fake record downloads on click(), so run the button's listener directly.
  assert.equal(use.listeners.length, 1);
  await use.listeners[0]();
  assert.deepEqual([el("operation").value, el("readers-tenant").value, el("retire-tenant").value, el("retire-receipt").value], [A, T, T, RC]);
  assert.match(el("operation-message").textContent, /^Filled in operation a{32} and its tenant ID c{32} in the Readers and Retire forms, with its receipt\./);
  el("retire-reason").value = "customer left";
  ctx.responses.push({ duplicate: false, operation: op(B, { kind: "retire", phase: "accepted" }) }, listed());
  await el("retire").click();
  assert.equal(ctx.calls.at(-2).path, `/v1/admin/tenant-deployments/${T}/retire`);
  assert.deepEqual(plain(ctx.calls.at(-2).body), { idempotency_key: ctx.calls.at(-2).body.idempotency_key, contents: [],
    request: { kind: "retire", tenant_id: T, expected_receipt: RC, reason: "customer left", data_disposition: "retain" } });
  assert.match(ctx.confirms.at(-1), /retire tenant c{32}\?[\s\S]*All data is kept/);
  assert.deepEqual([el("retire-tenant").value, el("retire-receipt").value, el("retire-reason").value], ["", "", ""]);
  // A refusal of the retirement is explained in its form.
  el("retire-tenant").value = T; el("retire-receipt").value = RC; el("retire-reason").value = "again";
  ctx.responses.push(fail(409, "retirement_in_progress"));
  await el("retire").click();
  assert.match(el("retire-message").textContent, /retirement of this tenant already started/);
  // Using an operation without a receipt empties the receipt box, so another tenant is never paired with this receipt.
  const otherTenant = "e".repeat(32);
  ctx.responses.push(listed([op(B, { tenant_id: otherTenant })]));
  await el("refresh").click();
  await el("list").children[0].children[2].listeners[0]();
  assert.deepEqual([el("retire-tenant").value, el("retire-receipt").value], [otherTenant, ""]);
  assert.match(el("operation-message").textContent, /it has no receipt, so the Retire receipt box was emptied/);

  // Cancel reads the current status first, names the operation in the confirmation, then quotes the fresh tokens.
  el("operation").value = ` ${A.toUpperCase()} `; el("operation").input();
  assert.equal(el("cancel").disabled, false);
  ctx.answer = false;
  ctx.responses.push({ operation: op(A, { operation_generation: 7, lifecycle_generation: 3 }) });
  const sentBefore = ctx.calls.length;
  await el("cancel").click();
  assert.deepEqual(plain(ctx.calls.slice(sentBefore)), [{ method: "GET", path: `/v1/admin/tenant-deployment-operations/${A}`, options: { data: false } }]);
  assert.match(ctx.confirms.at(-1), /^Cancel operation a{32}\?\nIt is: Create tenant for tenant c{32}, now Reserved/);
  assert.equal(el("operation-message").textContent, "Nothing was sent.");
  ctx.answer = true;
  const cancelled = op(A, { phase: "cancelled", operation_generation: 8, observed: { journal_steps: 3, uncertain_steps: 0, terminal: true } });
  ctx.responses.push({ operation: op(A, { operation_generation: 7, lifecycle_generation: 3 }) }, { action: "cancel", operation: cancelled }, listed([cancelled]));
  await el("cancel").click();
  const cancel = ctx.calls.at(-2);
  assert.deepEqual([ctx.calls.at(-3).method, cancel.method, cancel.path], ["GET", "POST", `/v1/admin/tenant-deployment-operations/${A}/cancel`]);
  assert.match(cancel.body.idempotency_key, uuid);
  assert.deepEqual(plain(cancel.body), { idempotency_key: cancel.body.idempotency_key, expected_operation_generation: 7, expected_lifecycle_generation: 3 });
  assert.match(el("operation-message").textContent, /^Cancelled\. No Azure resources were deleted by this action\.\nCreate tenant: Cancelled\n/);
  // An ended operation cannot be cancelled: the button is disabled while its ID is in the box.
  assert.equal(el("cancel").disabled, true);
  assert.match(el("operation-help").textContent, /has ended, so it cannot be cancelled/);
  // Check status of an ended operation says so; a click on Cancel that still arrives sends no cancel.
  ctx.responses.push({ operation: cancelled });
  await el("check").click();
  assert.equal(el("operation-message").textContent, "This operation has ended; it cannot be cancelled.");
  ctx.responses.push({ operation: cancelled });
  const sent = ctx.calls.length;
  await el("cancel").click();
  assert.deepEqual(ctx.calls.slice(sent).map((call) => call.method), ["GET"]);
  assert.match(el("operation-message").textContent, /already ended, so there is nothing to cancel\. Nothing was sent\./);

  // Stale tokens: explained, the next Cancel reads fresh ones and uses a new key.
  el("operation").value = B; el("operation").input();
  assert.equal(el("cancel").disabled, false);
  ctx.responses.push({ operation: op(B) }, fail(409, "operation_generation_stale"));
  await el("cancel").click();
  const staleKey = ctx.calls.at(-1).body.idempotency_key;
  assert.match(el("operation-message").textContent, /^HTTP 409: operation_generation_stale: x\nThe operation changed after its status was read[\s\S]*Select Check status/);
  ctx.responses.push({ operation: op(B, { operation_generation: 9 }) }, fail(503, "operation_store_unavailable"));
  await el("cancel").click();
  const unknown = ctx.calls.at(-1).body;
  assert.notEqual(unknown.idempotency_key, staleKey);
  assert.equal(unknown.expected_operation_generation, 9);
  assert.match(el("operation-message").textContent, /same button again/);
  // After an unknown outcome, Cancel re-reads the status but repeats the exact earlier cancel (same key, same tokens).
  const half = op(B, { phase: "cancelling", operation_generation: 10 });
  ctx.responses.push({ operation: half }, { action: "cancel", operation: half }, listed());
  await el("cancel").click();
  assert.deepEqual(plain(ctx.calls.at(-2).body), plain(unknown));
  assert.match(ctx.confirms.at(-1), /repeats your earlier cancel whose outcome is unknown/);
  assert.match(el("operation-message").textContent, /^Cancellation started but is not finished\. Select Cancel again to finish it\./);
  // ...and the cancel after that is new again.
  ctx.responses.push({ operation: half }, fail(409, "transition_unavailable"));
  await el("cancel").click();
  assert.notEqual(ctx.calls.at(-1).body.idempotency_key, unknown.idempotency_key);
  assert.equal(ctx.calls.at(-1).body.expected_operation_generation, 10);
  assert.match(el("operation-message").textContent, /That change is not possible for this operation now/);

  // The server seals a cancel before releasing the reservation; if the release fails, the exact earlier cancel finishes it.
  const E = "e".repeat(32), stored = keyIn(ROOT, `user:${ALICE}`, E);
  const releasing = op(E, { phase: "cancelled", operation_generation: 5, observed: { journal_steps: 3, uncertain_steps: 0, terminal: true, reserved: true } });
  const nowReleasedOf = (id) => op(id, { phase: "cancelled", operation_generation: 6, observed: { journal_steps: 4, uncertain_steps: 0, terminal: true, reserved: false } });
  el("operation").value = E; el("operation").input();
  // An answer naming another operation is an unknown outcome: the cancel stays saved.
  ctx.responses.push({ operation: op(E) }, { action: "cancel", operation: op(B) });
  await el("cancel").click();
  const sealed = plain(ctx.calls.at(-1).body);
  assert.match(el("operation-message").textContent, /did not confirm the cancel[\s\S]*same button again/);
  assert.deepEqual(JSON.parse(session.get(stored)).body, sealed);
  // The saved record holds only the operation, its owner, the API address, the path and the cancel body: no password or token.
  assert.deepEqual(Object.keys(JSON.parse(session.get(stored))).sort(), ["body", "operation", "path", "principal", "scope"]);
  assert.equal(JSON.parse(session.get(stored)).principal, `user:${ALICE}`);
  assert.equal(JSON.parse(session.get(stored)).scope, ROOT);
  ctx.responses.push({ operation: op(E) }, { action: "cancel", operation: releasing }, listed());
  await el("cancel").click();
  assert.deepEqual(plain(ctx.calls.at(-2).body), sealed);
  assert.equal(el("operation-message").textContent.split("\n")[0], `${RELEASE_PENDING} Select Cancel again to resend the same cancel and finish the release.`);
  assert.equal(el("operation-message").textContent.split("\n").at(-1), deploymentCancelScope(`user:${ALICE}`, ROOT));
  assert.equal(el("cancel").disabled, false);
  assert.match(el("operation-help").textContent, /Select Cancel to resend[\s\S]*for the account that sent it/);
  // The saved cancel survives losing the page's memory (this tab's sessionStorage keeps it).
  el("operation").value = B; el("operation").input(); el("operation").value = E; el("operation").input();
  ctx.responses.push({ operation: releasing });
  await el("check").click();
  assert.match(el("operation-message").textContent, /Select Cancel to resend your earlier cancel exactly[\s\S]*for the account that sent it/);
  const released = op(E, { phase: "cancelled", operation_generation: 6, observed: { journal_steps: 4, uncertain_steps: 0, terminal: true, reserved: false } });
  ctx.responses.push({ operation: releasing }, { action: "cancel", operation: released }, listed());
  await el("cancel").click();
  assert.match(ctx.confirms.at(-1), /^Finish cancelling operation e{32}\?/);
  assert.deepEqual(plain(ctx.calls.at(-2).body), sealed);
  assert.match(el("operation-message").textContent, /^Cancelled\./);
  assert.equal(session.has(stored), false);
  assert.equal(el("cancel").disabled, true);
  // A server that says release_pending: false is believed even while `reserved` is true (for example a sealed cancel
  // whose reservation holds a receipt): Cancel stays disabled and nothing is sent.
  const unflagged = "2".repeat(32), unflaggedOp = { ...releasing, operation_id: unflagged, observed: { ...releasing.observed, release_pending: false } };
  el("operation").value = unflagged; el("operation").input();
  ctx.responses.push({ operation: unflaggedOp });
  await el("check").click();
  assert.equal(el("operation-message").textContent, "This operation has ended; it cannot be cancelled.");
  assert.equal(el("cancel").disabled, true);
  const unflaggedCalls = ctx.calls.length;
  ctx.responses.push({ operation: unflaggedOp });
  await el("cancel").click();
  assert.deepEqual(ctx.calls.slice(unflaggedCalls).map((call) => call.method), ["GET"]);
  assert.match(el("operation-message").textContent, /already ended, so there is nothing to cancel\. Nothing was sent\./);
  // Without the earlier cancel, Cancel sends a new one that quotes the status it reads first.
  const lost = "1".repeat(32), lostKey = keyIn(ROOT, `user:${ALICE}`, lost);
  const lostReleasing = { ...releasing, operation_id: lost, operation_generation: 7, lifecycle_generation: 3 };
  el("operation").value = lost; el("operation").input();
  ctx.responses.push({ operation: lostReleasing });
  await el("check").click();
  assert.equal(el("operation-message").textContent, RELEASE_LOST);
  assert.equal(el("cancel").disabled, false);
  assert.ok(el("operation-help").textContent.includes(RELEASE_LOST));
  // Declining the confirmation sends nothing.
  const declined = ctx.calls.length;
  ctx.answer = false;
  ctx.responses.push({ operation: lostReleasing });
  await el("cancel").click();
  ctx.answer = true;
  assert.deepEqual(ctx.calls.slice(declined).map((call) => call.method), ["GET"]);
  assert.equal(el("operation-message").textContent, "Nothing was sent.");
  assert.equal(session.has(lostKey), false);
  const freshSend = ctx.calls.length;
  ctx.responses.push({ operation: lostReleasing }, { action: "cancel", operation: { ...nowReleasedOf(lost), operation_generation: 8 } }, listed());
  await el("cancel").click();
  assert.deepEqual(ctx.calls.slice(freshSend).map((call) => call.method), ["GET", "POST", "GET"]);
  const fresh = ctx.calls[freshSend + 1];
  assert.equal(fresh.path, `/v1/admin/tenant-deployment-operations/${lost}/cancel`);
  assert.equal(fresh.body.expected_operation_generation, 7);
  assert.equal(fresh.body.expected_lifecycle_generation, 3);
  assert.notEqual(fresh.body.idempotency_key, sealed.idempotency_key);
  assert.match(ctx.confirms.at(-1), /^Finish cancelling operation 1{32}\?\n[\s\S]*sends a new cancel that quotes the status just read/);
  assert.doesNotMatch(ctx.confirms.at(-1), /same request key/);
  assert.match(el("operation-message").textContent, /^Cancelled\./);
  assert.equal(session.has(lostKey), false);
  assert.equal(el("cancel").disabled, true);
  // A server older than this recovery refuses the new cancel: the page says what to do and keeps no saved copy.
  const old = "2".repeat(32), oldKey = keyIn(ROOT, `user:${ALICE}`, old);
  el("operation").value = old; el("operation").input();
  ctx.responses.push({ operation: { ...releasing, operation_id: old } }, fail(409, "operation_terminal"));
  await el("cancel").click();
  assert.equal(ctx.calls.at(-1).method, "POST");
  assert.match(el("operation-message").textContent, /^HTTP 409: operation_terminal: x\n/);
  assert.ok(el("operation-message").textContent.includes(RELEASE_REFUSED));
  assert.equal(session.has(oldKey), false);
  // Cancel stays off for the refused operation instead of offering the same refusal again; Check status still works.
  assert.equal(el("cancel").disabled, true);
  assert.equal(el("operation-help").textContent, RELEASE_REFUSED);
  ctx.responses.push({ operation: { ...releasing, operation_id: old } });
  await el("check").click();
  assert.equal(el("operation-message").textContent, RELEASE_REFUSED);
  assert.equal(el("cancel").disabled, true);
  // Another operation is unaffected.
  el("operation").value = lost; el("operation").input();
  assert.equal(el("cancel").disabled, false);
  el("operation").value = old; el("operation").input();
  assert.equal(el("cancel").disabled, true);
  // A new cancel whose outcome is unknown is kept for this account and resent exactly.
  const unsure = "5".repeat(32), unsureKey = keyIn(ROOT, `user:${ALICE}`, unsure);
  el("operation").value = unsure; el("operation").input();
  ctx.responses.push({ operation: { ...releasing, operation_id: unsure } }, fail(503, "operation_store_unavailable"));
  await el("cancel").click();
  const unsureBody = plain(ctx.calls.at(-1).body);
  assert.match(el("operation-message").textContent, /same button again/);
  assert.deepEqual(JSON.parse(session.get(unsureKey)).body, unsureBody);
  ctx.responses.push({ operation: { ...releasing, operation_id: unsure } }, { action: "cancel", operation: nowReleasedOf(unsure) }, listed());
  await el("cancel").click();
  assert.deepEqual(plain(ctx.calls.at(-2).body), unsureBody);
  assert.match(ctx.confirms.at(-1), /resends your earlier cancel exactly, with the same request key/);
  assert.match(el("operation-message").textContent, /^Cancelled\./);
  assert.equal(session.has(unsureKey), false);
  // A saved new cancel the server never recorded (its first send failed) is refused on resend by an older server:
  // the page explains the refusal, drops the copy and keeps Cancel off.
  const unrecorded = "6".repeat(32), unrecordedKey = keyIn(ROOT, `user:${ALICE}`, unrecorded);
  el("operation").value = unrecorded; el("operation").input();
  ctx.responses.push({ operation: { ...releasing, operation_id: unrecorded } }, fail(503, "operation_store_unavailable"));
  await el("cancel").click();
  assert.ok(session.has(unrecordedKey));
  ctx.responses.push({ operation: { ...releasing, operation_id: unrecorded } }, fail(409, "operation_terminal"));
  await el("cancel").click();
  assert.match(ctx.confirms.at(-1), /resends your earlier cancel exactly/);
  assert.ok(el("operation-message").textContent.includes(RELEASE_REFUSED));
  assert.equal(session.has(unrecordedKey), false);
  assert.equal(el("cancel").disabled, true);
  // A malformed ID or status sends nothing further.
  el("operation").value = "nope"; el("operation").input();
  const quiet = ctx.calls.length;
  await el("cancel").click();
  await el("check").click();
  assert.equal(ctx.calls.length, quiet);
  assert.match(el("operation-message").textContent, /Operation ID must be the 32-character ID/);
  el("operation").value = B;
  ctx.responses.push({ operation: op(A) });
  await el("cancel").click();
  assert.deepEqual(ctx.calls.slice(quiet).map((call) => call.method), ["GET"]);
  assert.match(el("operation-message").textContent, /unexpected operation status/);

  // A saved cancel belongs to the verified account that sent it. Another account signed in to this tab can neither resend
  // nor delete it; leaving the page keeps it for a reload; signing out or the session ending deletes it; unknown records go.
  const F = "f".repeat(32), G = "9".repeat(32), H = "8".repeat(32), J = "7".repeat(32), K = "6".repeat(32), M = "4".repeat(32), N = "3".repeat(32);
  const keyOf = (who, id) => keyIn(ROOT, who, id);
  const stillReserved = (id) => op(id, { phase: "cancelled", operation_generation: 5, observed: { journal_steps: 3, uncertain_steps: 0, terminal: true, reserved: true } });
  const nowReleased = (id) => op(id, { phase: "cancelled", operation_generation: 6, observed: { journal_steps: 4, uncertain_steps: 0, terminal: true, reserved: false } });
  const signIn = (next, c = ctx, t = tools) => { c.caps = next; t.capabilities(next); };
  async function leaveReleasePending(id, c = ctx) {
    el("operation").value = id; el("operation").input();
    c.responses.push({ operation: op(id) }, { action: "cancel", operation: stillReserved(id) }, listed());
    await el("cancel").click();
    assert.equal(el("operation-message").textContent.split("\n")[0], `${RELEASE_PENDING} Select Cancel again to resend the same cancel and finish the release.`);
    return plain(c.calls.at(-2).body);
  }
  async function checkShows(id, c = ctx) {
    el("operation").value = id; el("operation").input();
    c.responses.push({ operation: stillReserved(id) });
    await el("check").click();
    return el("operation-message").textContent;
  }
  async function resend(id, c = ctx) {
    el("operation").value = id; el("operation").input();
    c.responses.push({ operation: stillReserved(id) }, { action: "cancel", operation: nowReleased(id) }, listed());
    await el("cancel").click();
    assert.match(c.confirms.at(-1), /^Finish cancelling operation/);
    assert.match(el("operation-message").textContent, /^Cancelled\./);
    return plain(c.calls.at(-2).body);
  }
  const aliceF = keyOf(`user:${ALICE}`, F);
  const aliceBody = await leaveReleasePending(F);
  assert.ok(session.has(aliceF));
  // Leaving the page (pagehide) keeps it for a reload.
  tools.disconnect({ sessionEnded: false });
  assert.ok(session.has(aliceF));
  // Bob signs in to the same tab: Alice's cancel is neither offered nor sent; declining his new cancel sends nothing.
  signIn(userCaps(BOB));
  assert.equal(await checkShows(F), RELEASE_LOST);
  assert.equal(el("cancel").disabled, false);
  const bobSent = ctx.calls.length;
  ctx.answer = false;
  ctx.responses.push({ operation: stillReserved(F) });
  await el("cancel").click();
  ctx.answer = true;
  assert.deepEqual(ctx.calls.slice(bobSent).map((call) => call.method), ["GET"]);
  assert.match(ctx.confirms.at(-1), /sends a new cancel that quotes the status just read/);
  assert.equal(el("operation-message").textContent, "Nothing was sent.");
  assert.ok(session.has(aliceF));
  // Bob's own new cancel uses a new key and, while its outcome is unknown, is saved under Bob; Alice's stays hers.
  const bobF = keyOf(`user:${BOB}`, F);
  ctx.responses.push({ operation: stillReserved(F) }, fail(503, "operation_store_unavailable"));
  await el("cancel").click();
  assert.notEqual(ctx.calls.at(-1).body.idempotency_key, aliceBody.idempotency_key);
  assert.deepEqual(JSON.parse(session.get(bobF)).body, plain(ctx.calls.at(-1).body));
  assert.deepEqual(JSON.parse(session.get(aliceF)).body, aliceBody);
  // Bob's own cancel is saved under Bob.
  const bobG = keyOf(`user:${BOB}`, G);
  await leaveReleasePending(G);
  assert.ok(session.has(bobG));
  // Bob's session ends (sign-out, or a rejected session): his cancel and every unknown record (an older page's key under no
  // API address, with or without an owner, or a damaged key) are deleted; Alice's cancel, another API address's cancels
  // and unrelated keys stay.
  const legacy = `${STORE}${F}`, legacyOwned = `${STORE}user:${BOB}.${F}`, damaged = keyOf("user:nope", F), elsewhere = keyIn(PROXIED, `user:${BOB}`, G);
  const legacyValue = JSON.stringify({ operation: F, path: `/v1/admin/tenant-deployment-operations/${F}/cancel`, body: aliceBody });
  session.set(legacy, legacyValue); session.set(legacyOwned, legacyValue); session.set(damaged, "{}"); session.set(elsewhere, session.get(bobG));
  session.set("vlite.other", "kept");
  tools.disconnect({ sessionEnded: true });
  assert.deepEqual([...session.keys()].sort(), [aliceF, elsewhere, "vlite.other"].sort());
  session.delete(elsewhere);
  // Any sign-in deletes unknown records as well, so an older page's unowned cancel is never used.
  session.set(legacy, legacyValue);
  // Alice signs in again (her session never ended): her saved cancel resends exactly and is then deleted.
  signIn(userCaps(ALICE));
  assert.equal(session.has(legacy), false);
  assert.match(await checkShows(F), /Select Cancel to resend your earlier cancel exactly/);
  assert.deepEqual(await resend(F), aliceBody);
  assert.equal(session.has(aliceF), false);
  // Signing out deletes her saved cancel: signed in again, she can no longer resend it.
  const aliceH = keyOf(`user:${ALICE}`, H);
  await leaveReleasePending(H);
  assert.ok(session.has(aliceH));
  tools.disconnect({ sessionEnded: true });
  assert.equal(session.has(aliceH), false);
  signIn(userCaps(ALICE));
  assert.equal(await checkShows(H), RELEASE_LOST);
  // Refresh session first clears the page (no options), then finds the session ended (401): that still deletes it.
  const aliceJ = keyOf(`user:${ALICE}`, J);
  await leaveReleasePending(J);
  tools.disconnect();
  assert.ok(session.has(aliceJ));
  tools.disconnect({ sessionEnded: true });
  assert.equal(session.has(aliceJ), false);
  // The bootstrap admin token is one account for everyone who holds it. A page load with no password session deletes
  // the accounts' cancels only; after a reload, signing in with the token again resends the token's cancel exactly.
  signIn(tokenCaps);
  const tokenK = keyOf("admin_token", K);
  const tokenBody = await leaveReleasePending(K);
  assert.ok(session.has(tokenK));
  assert.equal(el("operation-message").textContent.split("\n").at(-1), deploymentCancelScope("admin_token", ROOT));
  session.set(aliceF, session.get(tokenK));
  const aliceElsewhere = keyIn(PROXIED, `user:${ALICE}`, F);
  session.set(aliceElsewhere, session.get(tokenK));
  tools.forgetAccountCancels();
  assert.deepEqual([...session.keys()].sort(), [tokenK, aliceElsewhere, "vlite.other"].sort());
  session.delete(aliceElsewhere);
  tools.disconnect({ sessionEnded: false });
  signIn(tokenCaps);
  assert.deepEqual(await resend(K), tokenBody);
  assert.equal(session.has(tokenK), false);
  // A rejected token or a sign-out ends the token's session too, and deletes its cancels.
  await leaveReleasePending(M);
  assert.ok(session.has(keyOf("admin_token", M)));
  tools.disconnect({ sessionEnded: true });
  assert.equal(session.has(keyOf("admin_token", M)), false);
  // A role without a verified account (fails closed): the cancel is kept only in the page's memory, never saved, and says so.
  signIn({ role: "admin", features: { tenant_deployments: true }, routes: [] });
  assert.deepEqual(disabled(), []);
  const keysBefore = [...session.keys()];
  const memoryBody = await leaveReleasePending(N);
  assert.deepEqual([...session.keys()], keysBefore);
  assert.equal(el("operation-message").textContent.split("\n").at(-1), deploymentCancelScope(null, ROOT));
  assert.deepEqual(await resend(N), memoryBody);
  session.delete("vlite.other");
  signIn(caps);

  // Gating: reader, tenant-scoped and open-access sign-ins get every control disabled with the reason, and clicks send nothing.
  for (const [locked, reason] of [
    [{ role: "read_only", features: {}, routes: [] }, /requires a super admin/],
    [{ role: "scoped", scope: { tenant: "t" }, features: {}, routes: [] }, /requires a super admin/],
    [{ role: "admin", identity: { kind: "open", label: "Open access" }, features: {}, routes: [] }, /needs configured admin authentication/],
    [{ ...caps, features: { ...caps.features, tenant_deployments: false } }, /does not offer tenant deployments.*--tenant-deployments-file/s],
    [{ ...caps, features: Object.fromEntries(Object.entries(caps.features).filter(([name]) => name !== "tenant_deployments")) }, /does not offer tenant deployments.*older/s],
  ]) {
    ctx.caps = locked;
    tools.capabilities(locked);
    assert.deepEqual(disabled(), [...FIELDS, ...BUTTONS]);
    assert.match(el("operation-help").textContent, reason);
    assert.match(elements["tenant-deployment-help"].textContent, reason);
    assert.deepEqual([elements["tenant-deployment-refresh"].disabled, elements["tenant-deployment-next"].disabled], [true, true]);
    const count = ctx.calls.length;
    el("name").value = "acme"; el("writer-text").value = "{}"; el("init-text").value = "{}"; el("operation").value = A;
    for (const id of BUTTONS) await el(id).click();
    assert.equal(ctx.calls.length, count);
    assert.match(el("create-message").textContent, reason);
    assert.match(el("operation-message").textContent, reason);
  }
  assert.match(availability({ role: "read_only", features: {}, routes: [] }, true).tenantDeployments.reason, /HA gateway/);
  // The HA gateway refuses the submission itself; that is explained, not retried.
  ctx.caps = caps;
  tools.capabilities(caps);
  assert.deepEqual(disabled(), []);
  assert.equal(el("operation-status").textContent, "No operation selected.");
  el("readers-tenant").value = T; el("readers-mode").value = "absent";
  ctx.responses.push(fail(403, "gateway_tenant_required"));
  await el("readers").click();
  assert.match(el("readers-message").textContent, /HA gateway does not serve admin routes/);
  assert.doesNotMatch(el("readers-message").textContent, /same button again/);

  // Sign-out clears every form, message, choice and the operation box, and drops pending keys.
  el("name").value = "acme"; el("writer-file").files = [file("writer.json", [123, 125])]; el("writer-file").change();
  el("init-text").value = "{}"; el("retire-reason").value = "r"; el("readers-mode").value = "absent"; el("readers-present").hidden = true;
  el("readers-routing").value = "readers"; el("operation").value = A;
  ctx.responses.push(fail(503, "operation_store_unavailable"));
  await el("create").click();
  const pendingKey = ctx.calls.at(-1).body.idempotency_key;
  ctx.responses.push({ operation: op(A) });
  await el("check").click();
  tools.disconnect();
  assert.deepEqual(FIELDS.filter((id) => !["readers-mode", "readers-routing"].includes(id) && el(id).value !== ""), []);
  assert.deepEqual([el("readers-mode").value, el("readers-routing").value, el("readers-present").hidden, el("writer-file").files.length], ["present", "writer_only", false, 0]);
  assert.deepEqual(["create-message", "readers-message", "retire-message", "operation-message", "writer-note"].map((id) => el(id).textContent), ["", "", "", "", ""]);
  assert.deepEqual([el("operation-status").textContent, el("operation-facts").hidden], ["No operation selected.", true]);
  assert.deepEqual(disabled(), [...FIELDS, ...BUTTONS]);
  // After signing in again the same create is a new request.
  tools.capabilities(caps);
  el("name").value = "acme"; el("writer-file").files = [file("writer.json", [123, 125])]; el("init-text").value = "{}";
  ctx.responses.push(fail(503, "operation_store_unavailable"));
  await el("create").click();
  assert.notEqual(ctx.calls.at(-1).body.idempotency_key, pendingKey);
  // A late answer after sign-out is dropped.
  ctx.responses.push(() => { tools.disconnect(); return { duplicate: false, operation: op(A) }; });
  await el("create").click();
  assert.equal(el("create-message").textContent, "");
  assert.equal(el("operation-status").textContent, "No operation selected.");

  // Check writer readiness reports in its own message. A refusal of the explicit pending publisher shows its code and plain
  // advice there and still reaches ctx.run as the original API error. A changed source or a concurrent publisher (409) means
  // this check published nothing; an unknown write (503) may have. The advice speaks only for this check (never for the
  // tenant's routing or another publisher's admission), reads status first and never retries a cancelled or withdrawn operation.
  tools.capabilities(caps);
  el("operation").value = readyOp; el("ready-app").value = readyApp; el("ready-validator").value = "abcdefgh2345";
  for (const [code, status] of [["projection_source_changed", 409], ["projection_conflict", 409], ["projection_indeterminate", 503]]) {
    const refusal = fail(status, code);
    const sent = ctx.calls.length, failed = ctx.errors.length;
    ctx.responses.push(refusal);
    await el("ready").click();
    assert.deepEqual(ctx.calls.slice(sent).map((call) => `${call.method} ${call.path}`), [`POST /v1/admin/tenant-deployment-operations/${readyOp}/ready`], code);
    assert.deepEqual(ctx.errors.slice(failed).map((error) => error.message), [refusal.message], code);
    assert.equal(ctx.errors.at(-1), refusal, code);
    const shown = el("ready-message").textContent;
    assert.ok(shown.startsWith(`HTTP ${status}: ${code}: x\n`) && !/no explanation for this code/.test(shown), code);
    assert.match(shown, /Select Check status first/, code);
    assert.match(shown, /Do not retry a cancelled or withdrawn operation/, code);
    assert.doesNotMatch(shown, /tenant is not routed|Nothing was published|\b(?:force|resend|credential|key)\b/i, code);
    const scoped = shown.split("\n")[1].split(/(?<=\.)\s+/).filter((s) => /pending admission|\brout/.test(s));
    assert.ok(scoped.some((s) => /\brout/.test(s)) && scoped.every((s) => s.startsWith("This check ")), code);
    if (status === 409) {
      assert.match(shown, /This check did not publish/, code);
      assert.doesNotMatch(shown, /may have published|reconcile/, code);
    } else {
      assert.match(shown, /This check may have published[\s\S]*server operator reconcile[\s\S]*before retrying/, code);
      assert.doesNotMatch(shown, /did not publish/, code);
    }
    if (code === "projection_conflict") assert.match(shown, /concurrent publisher/);
  }

  // ---- One site, two API addresses ----
  // sessionStorage belongs to the site (scheme, host and port) and the tab, not to one dashboard: the Docker image sends
  // its requests under /api, and one site can serve dashboards for two servers under two paths. A saved cancel is read,
  // resent and deleted only by a page that sends its requests to the same API address.
  for (const key of [...session.keys()]) if (key.startsWith(STORE)) session.delete(key);
  const cancelKeys = () => [...session.keys()].filter((key) => key.startsWith(STORE)).sort();
  // A page load: the same markup, a new page with its own apiBase, and nothing known about who is signed in yet.
  const page = (apiBase) => { reset(); timers.length = 0; const c = fakeCtx(); c.apiBase = apiBase; return { c, t: init(c) }; };
  const SHARED = "5".repeat(32), LATER = "2".repeat(32), TOKEN_OP = "c5".repeat(16), ALICE_OP = "d4".repeat(16);
  const rootKey = (who, id) => keyIn(ROOT, who, id), proxiedKey = (who, id) => keyIn(PROXIED, who, id);
  const aliceRoot = rootKey(`user:${ALICE}`, SHARED), aliceProxied = proxiedKey(`user:${ALICE}`, SHARED);
  // Dashboard A sends its requests to the site root. Alice leaves SHARED release-pending there; then the tab moves on.
  const A1 = page("");
  signIn(userCaps(ALICE), A1.c, A1.t);
  const rootBody = await leaveReleasePending(SHARED, A1.c);
  assert.deepEqual(cancelKeys(), [aliceRoot]);
  assert.equal(JSON.parse(session.get(aliceRoot)).scope, ROOT);
  assert.equal(el("operation-message").textContent.split("\n").at(-1), deploymentCancelScope(`user:${ALICE}`, ROOT));
  const rootSaved = session.get(aliceRoot);
  A1.t.disconnect({ sessionEnded: false });
  // Dashboard B, on the same site and in the same tab, sends its requests under /vlite-b/api. The same account checking
  // the same operation ID is not offered A's cancel; Cancel offers only a new cancel, and declining it sends nothing.
  const B1 = page("/vlite-b/api");
  signIn(userCaps(ALICE), B1.c, B1.t);
  assert.equal(await checkShows(SHARED, B1.c), RELEASE_LOST);
  assert.equal(el("cancel").disabled, false);
  const bSent = B1.c.calls.length;
  B1.c.answer = false;
  B1.c.responses.push({ operation: stillReserved(SHARED) });
  await el("cancel").click();
  B1.c.answer = true;
  assert.deepEqual(B1.c.calls.slice(bSent).map((call) => call.method), ["GET"]);
  assert.match(B1.c.confirms.at(-1), /sends a new cancel that quotes the status just read/);
  assert.equal(el("operation-message").textContent, "Nothing was sent.");
  // B's own cancel for the same operation ID and account is filed under B's address; A's saved copy is untouched.
  const proxiedBody = await leaveReleasePending(SHARED, B1.c);
  assert.notEqual(proxiedBody.idempotency_key, rootBody.idempotency_key);
  assert.deepEqual(cancelKeys(), [aliceRoot, aliceProxied].sort());
  assert.equal(JSON.parse(session.get(aliceProxied)).scope, PROXIED);
  assert.equal(el("operation-message").textContent.split("\n").at(-1), deploymentCancelScope(`user:${ALICE}`, PROXIED));
  assert.equal(session.get(aliceRoot), rootSaved);
  // Every key names the address in encoded form and nothing else: no query, fragment or user information.
  for (const key of cancelKeys()) assert.match(key, /^vlite\.tenant-deployment\.cancel\.http%3A%2F%2Fdash\.test(%2Fvlite-b%2Fapi)?\/user:[0-9a-f]{32}\.[0-9a-f]{32}$/);
  // Reloading B: the same account resends B's own cancel exactly, and only B's copy is deleted.
  B1.t.disconnect({ sessionEnded: false });
  const B2 = page("/vlite-b/api");
  signIn(userCaps(ALICE), B2.c, B2.t);
  assert.match(await checkShows(SHARED, B2.c), /Select Cancel to resend your earlier cancel exactly/);
  assert.deepEqual(await resend(SHARED, B2.c), proxiedBody);
  assert.deepEqual(cancelKeys(), [aliceRoot]);
  // Nothing B does deletes A's records, whatever their owner: B's sign-in, its account purge, its sign-out and a token
  // rejected on B leave A's saved cancels (and A's damaged key) alone, and B's own go. A key from an older page, filed
  // under no address, cannot be attributed and is deleted by any dashboard.
  const rootToken = rootKey("admin_token", LATER), rootDamaged = rootKey("user:nope", LATER), oldFormat = `${STORE}admin_token.${LATER}`;
  for (const key of [rootToken, rootDamaged, oldFormat]) session.set(key, rootSaved);
  signIn(userCaps(ALICE), B2.c, B2.t);
  assert.deepEqual(cancelKeys(), [aliceRoot, rootDamaged, rootToken].sort());
  await leaveReleasePending(LATER, B2.c);
  assert.ok(session.has(proxiedKey(`user:${ALICE}`, LATER)));
  B2.t.forgetAccountCancels();
  assert.deepEqual(cancelKeys(), [aliceRoot, rootDamaged, rootToken].sort());
  const proxiedToken = proxiedKey("admin_token", LATER), proxiedDamaged = proxiedKey("user:nope", LATER);
  session.set(proxiedToken, rootSaved); session.set(proxiedDamaged, rootSaved);
  B2.t.disconnect({ sessionEnded: true });
  assert.deepEqual(cancelKeys(), [aliceRoot, proxiedToken, rootDamaged, rootToken].sort());
  const B3 = page("/vlite-b/api");
  B3.t.disconnect();
  B3.t.disconnect({ sessionEnded: true, rejectedToken: true });
  assert.deepEqual(cancelKeys(), [aliceRoot, rootDamaged, rootToken].sort());
  // Reloading A: Alice resends A's cancel exactly; the damaged key under A's address is deleted at sign-in.
  const A2 = page("");
  signIn(userCaps(ALICE), A2.c, A2.t);
  assert.deepEqual(cancelKeys(), [aliceRoot, rootToken].sort());
  assert.match(await checkShows(SHARED, A2.c), /Select Cancel to resend your earlier cancel exactly/);
  assert.deepEqual(await resend(SHARED, A2.c), rootBody);
  assert.deepEqual(cancelKeys(), [rootToken]);
  session.delete(rootToken);

  // ---- A token rejected before the page knew who was signed in ----
  // Alice and the bootstrap admin token each leave a cancel release-pending on A, and the tab reloads.
  const aliceOp = rootKey(`user:${ALICE}`, ALICE_OP), tokenOp = rootKey("admin_token", TOKEN_OP);
  const aliceOpBody = await leaveReleasePending(ALICE_OP, A2.c);
  A2.t.disconnect({ sessionEnded: false });
  const A3 = page("");
  signIn(tokenCaps, A3.c, A3.t);
  await leaveReleasePending(TOKEN_OP, A3.c);
  A3.t.disconnect({ sessionEnded: false });
  assert.deepEqual(cancelKeys(), [aliceOp, tokenOp].sort());
  const elsewhereToken = proxiedKey("admin_token", TOKEN_OP), unknownRoot = rootKey("user:nope", TOKEN_OP), oldToken = `${STORE}admin_token.${TOKEN_OP}`;
  for (const key of [elsewhereToken, unknownRoot, oldToken]) session.set(key, session.get(tokenOp));
  // A fresh page: connect first clears the page (no options), then the typed token is refused (401) before
  // capabilities() ever ran. The token's cancels on this address go, with every unattributable key; Alice's cancel
  // (her password session was not what was refused) and the other address's records stay.
  const A4 = page("");
  A4.t.disconnect();
  assert.deepEqual(cancelKeys(), [aliceOp, elsewhereToken, oldToken, tokenOp, unknownRoot].sort());
  A4.t.disconnect({ sessionEnded: true, rejectedToken: true });
  assert.deepEqual(cancelKeys(), [aliceOp, elsewhereToken].sort());
  // Signed in with the right token, nothing is offered: the release is reported lost, and Cancel offers only a new cancel.
  signIn(tokenCaps, A4.c, A4.t);
  assert.equal(await checkShows(TOKEN_OP, A4.c), RELEASE_LOST);
  const tokenSent = A4.c.calls.length;
  A4.c.answer = false;
  A4.c.responses.push({ operation: stillReserved(TOKEN_OP) });
  await el("cancel").click();
  A4.c.answer = true;
  assert.deepEqual(A4.c.calls.slice(tokenSent).map((call) => call.method), ["GET"]);
  assert.match(A4.c.confirms.at(-1), /sends a new cancel that quotes the status just read/);
  // Alice, whose session never ended, still resends hers exactly after signing in again.
  signIn(userCaps(ALICE), A4.c, A4.t);
  assert.deepEqual(await resend(ALICE_OP, A4.c), aliceOpBody);
  assert.deepEqual(cancelKeys(), [elsewhereToken]);
  // A sign-out on a fresh page that never learned who was signed in deletes every unattributable key on this
  // address and the older pages' keys, but no account's cancel (it cannot tell whose session that sign-out ended).
  session.set(tokenOp, session.get(elsewhereToken)); session.set(aliceOp, session.get(elsewhereToken));
  session.set(unknownRoot, "{}"); session.set(oldToken, "{}"); session.set(`${STORE}${TOKEN_OP}`, "{}");
  const A5 = page("");
  A5.t.disconnect({ sessionEnded: true });
  assert.deepEqual(cancelKeys(), [aliceOp, elsewhereToken, tokenOp].sort());
  // The rejected-token purge needs exactly true; anything else is an ordinary session end.
  for (const notTrue of [false, "yes", 1]) {
    page("").t.disconnect({ sessionEnded: true, rejectedToken: notTrue });
    assert.ok(session.has(tokenOp), String(notTrue));
  }
  // Leaving the page keeps everything, even if a rejection is claimed.
  page("").t.disconnect({ sessionEnded: false, rejectedToken: true });
  assert.ok(session.has(tokenOp));
  for (const key of cancelKeys()) session.delete(key);

  // ---- An API address the page cannot establish ----
  // If apiBase holds user information, a query or a fragment (or does not resolve), nothing is saved, read or deleted
  // under any address; the cancel lives only in the page's memory and the page says so.
  for (const base of ["https://user:pw@api.test/v", "/vlite-b/api?key=secret"]) {
    const kept = [rootKey(`user:${ALICE}`, ALICE_OP), proxiedKey(`user:${ALICE}`, ALICE_OP)];
    for (const key of kept) session.set(key, rootSaved);
    const U = page(base);
    signIn(userCaps(ALICE), U.c, U.t);
    const memoryBody = await leaveReleasePending(ALICE_OP, U.c);
    assert.deepEqual(cancelKeys(), kept.sort(), base);
    assert.equal(el("operation-message").textContent.split("\n").at(-1), deploymentCancelScope(`user:${ALICE}`, null));
    assert.deepEqual(await resend(ALICE_OP, U.c), memoryBody);
    U.t.forgetAccountCancels();
    U.t.disconnect({ sessionEnded: true, rejectedToken: true });
    assert.deepEqual(cancelKeys(), kept.sort(), base);
    for (const key of kept) session.delete(key);
  }
}

// ---- DD-002 first-credential delivery: pure helpers, then the panel against a fake backend. ----
async function deliveryTests() {
  const { deliveryGrant, deliveryState, deliveryRequest, deliveryMask, deliveryBound, DELIVERY_OPS, DELIVERY_HINTS, DELIVERY_UNKNOWN, DEPLOY_HINTS } = utils;
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const fail = (status, code) => Object.assign(new Error(`HTTP ${status}: ${code}: x`), { status, code });
  const A = "a".repeat(32), B = "b".repeat(32), C = "e".repeat(32), T = "c".repeat(32), DAY = 86400000;
  const op = (id, observed = {}, extra = {}) => ({ operation_id: id, kind: "create", tenant_id: T, phase: "reserved", next_step: "x",
    operation_generation: 4, lifecycle_generation: 2, receipt_digest: null, created_unix_ms: 0, desired: { kind: "create", name: "acme" },
    observed: { journal_steps: 1, uncertain_steps: 0, terminal: false, reserved: true, credential_delivery: null, ...observed }, ...extra });
  const cand = (generation, credential_id, acknowledged = false) => ({ credential_delivery: { generation, credential_id, acknowledged } });

  // The grant mirrors the server's candidate rules; every refusal happens before anything is sent.
  assert.deepEqual(plain(DELIVERY_OPS), ["read", "search", "search_build", "write", "import", "index", "collections", "diagnostics", "backup", "graph_read", "graph_write"]);
  assert.deepEqual(plain(deliveryGrant({ name: " first ", operations: ["search", "read"], graphs: " ", days: "30" }, 1000)),
    { name: "first", operations: ["read", "search"], expires_unix_ms: 1000 + 30 * DAY });
  assert.deepEqual(plain(deliveryGrant({ name: "g", operations: ["graph_read"], graphs: "g1, g-2\nz_3", days: "1" }, 0)),
    { name: "g", operations: ["graph_read"], graphs: ["g1", "g-2", "z_3"], expires_unix_ms: DAY });
  assert.deepEqual(plain(deliveryGrant({ name: "g", operations: ["graph_write"], graphs: "*", days: "365" }, 0)).graphs, ["*"]);
  for (const [input, message] of [
    [{ name: "", operations: ["read"], days: "30" }, /Credential name is required/],
    [{ name: "\u00e9".repeat(33), operations: ["read"], days: "30" }, /up to 64 characters/],
    [{ name: "a\u0007", operations: ["read"], days: "30" }, /no control characters/],
    [{ name: "k", operations: [], days: "30" }, /at least one operation/],
    [{ name: "k", operations: ["admin"], days: "30" }, /unknown operation/],
    [{ name: "k", operations: ["graph_read"], graphs: "", days: "30" }, /needs graph names/],
    [{ name: "k", operations: ["read"], graphs: "g1", days: "30" }, /apply only with Graph read or Graph write/],
    [{ name: "k", operations: ["graph_read"], graphs: "*, g1", days: "30" }, /Graphs must be \* alone/],
    [{ name: "k", operations: ["graph_read"], graphs: "g1,g1", days: "30" }, /Graphs must be/],
    [{ name: "k", operations: ["graph_read"], graphs: "G1", days: "30" }, /Graphs must be/],
    [{ name: "k", operations: ["graph_read"], graphs: `a${"b".repeat(28)}`, days: "30" }, /Graphs must be/],
    [{ name: "k", operations: ["graph_read"], graphs: Array.from({ length: 65 }, (_, i) => `g${i}`).join(","), days: "30" }, /Graphs must be/],
    ...["", "0", "366", "1.5", "-1", "x"].map((days) => [{ name: "k", operations: ["read"], days }, /1 to 365 days/]),
  ]) assert.throws(() => deliveryGrant(input, 0), (error) => message.test(error.message) && /Nothing was sent\.$/.test(error.message), JSON.stringify(input));

  // Delivery is open only for an uncancelled, receipt-less create that holds its reservation.
  assert.deepEqual(plain(deliveryState(op(A))), { open: true, reason: "", delivery: null });
  assert.deepEqual(plain(deliveryState(op(A, cand(2, "cred_2")))).delivery, { generation: 2, credentialId: "cred_2", acknowledged: false });
  for (const [value, reason] of [
    [op(A, {}, { kind: "retire" }), /only for create operations/],
    [op(A, { terminal: true }, { phase: "cancelled" }), /has ended/],
    [op(A, { cancellation_requested: true }), /Cancellation was requested/],
    [op(A, {}, { receipt_digest: "d".repeat(64) }), /already activated its route/],
    [op(A, { reserved: false }), /does not hold its tenant's reservation/],
    [op(A, cand(0, "cred_0")), /unexpected delivery record/],
    [op(A, cand(1, "bad id!")), /unexpected delivery record/],
    [op(A, { credential_delivery: { generation: 1, credential_id: "c" } }), /unexpected delivery record/],
    [null, /only for create operations/],
  ]) { const state = deliveryState(value); assert.equal(state.open, false); assert.match(state.reason, reason); }

  // Each action sends exactly the fields the server takes for it (ActionRequest refuses any other).
  const grant = { name: "k", operations: ["read"], expires_unix_ms: 5 };
  const candidate = { generation: 3, credentialId: "cred_3", acknowledged: false };
  const tokens = { idempotency_key: "K", expected_operation_generation: 4, expected_lifecycle_generation: 2 };
  assert.deepEqual(plain(deliveryRequest(op(A), "K", "issue-credentials", { grant })),
    { path: `/v1/admin/tenant-deployment-operations/${A}/issue-credentials`, body: { ...tokens, grant } });
  assert.deepEqual(plain(deliveryRequest(op(A), "K", "acknowledge-delivery", { grant, delivery: candidate })),
    { path: `/v1/admin/tenant-deployment-operations/${A}/acknowledge-delivery`, body: { ...tokens, delivery_generation: 3, credential_id: "cred_3" } });
  assert.deepEqual(plain(deliveryRequest(op(A), "K", "replace-credentials", { grant, delivery: candidate })),
    { path: `/v1/admin/tenant-deployment-operations/${A}/replace-credentials`, body: { ...tokens, delivery_generation: 3, credential_id: "cred_3", grant, ack_irreversible: true } });
  assert.throws(() => deliveryRequest(op(A), "K", "acknowledge-delivery", {}), /No recorded candidate/);
  assert.throws(() => deliveryRequest(op(A), "K", "replace-credentials", { delivery: candidate }), /No grant to send/);
  assert.throws(() => deliveryRequest(op("x"), "K", "issue-credentials", { grant }), /unexpected operation status/);
  assert.throws(() => deliveryRequest(op(A), "K", "cancel", { grant }), /Unknown delivery action/);

  // The mask never shows the secret part.
  const SECRET = "Zq9Secret0123456789abcdefghijklmnopqrstuvw";
  const TOKEN = `vlk_abcdefghijk2_${SECRET}`;
  assert.equal(deliveryMask(TOKEN), `vlk_abcdefghijk2_${"\u2022".repeat(12)} (${SECRET.length}-character secret hidden)`);
  assert.ok(!deliveryMask("odd-token-shape").includes("odd"));

  // A token is accepted only beside exactly its own candidate: the generation the action produces, the same candidate
  // in the returned status, and the credential ID inside the token itself.
  const ID1 = "abcdefghijk2", ID2 = "mnopqrstuvw3";
  const dv = (generation, credential_id) => ({ generation, credential_id });
  const c3 = { generation: 3, credentialId: ID1 };
  for (const [verb, candidate, delivery, observed, token, bound] of [
    ["issue", null, dv(1, ID1), dv(1, ID1), TOKEN, true],
    ["issue", null, dv(1, ID1), dv(1, ID1), undefined, true],
    ["issue", null, dv(1, ID2), dv(1, ID2), TOKEN, false],          // the token of one candidate beside another's ID
    ["issue", null, dv(2, ID1), dv(2, ID1), TOKEN, false],          // an issue never produces generation 2
    ["issue", null, dv(1, ID1), dv(2, ID2), TOKEN, false],          // the status names a newer candidate
    ["issue", null, dv(1, ID1), null, TOKEN, false],
    ["issue", null, dv(1, ID1), dv(1, ID1), "odd-token-shape", false],
    ["issue", null, dv(1, ID1), dv(1, ID1), `vlk_${ID1}_`, false],
    ["replace", c3, dv(4, ID2), dv(4, ID2), `vlk_${ID2}_x`, true],
    ["replace", c3, dv(4, ID2), dv(4, ID2), TOKEN, false],
    ["replace", c3, dv(5, ID2), dv(5, ID2), `vlk_${ID2}_x`, false], // a later replacement overtook this one
    ["replace", c3, dv(4, ID1), dv(4, ID1), TOKEN, false],
    ["acknowledge", c3, dv(3, ID1), dv(3, ID1), undefined, true],
    ["acknowledge", c3, dv(3, ID2), dv(3, ID2), undefined, false],
    ["acknowledge", c3, dv(4, ID1), dv(4, ID1), undefined, false],
    ["acknowledge", c3, dv(3, ID1), dv(3, ID1), TOKEN, false],
  ]) assert.equal(deliveryBound(verb, candidate, delivery, observed, token), bound, JSON.stringify([verb, delivery, observed, token]));

  // Delivery codes are explained, specific to delivery where the general text speaks of cancels or tenant records.
  for (const code of ["insecure_transport", "seed_unrecorded", "delivery_candidate_exists", "delivery_stale", "credential_view_unpublished",
    "delivery_conflict", "credential_candidate_exists", "credential_limit", "candidate_revocation_unconfirmed"]) {
    assert.ok(Object.hasOwn(DEPLOY_HINTS, code), code);
    assert.equal(DELIVERY_HINTS[code], DEPLOY_HINTS[code], code);
  }
  for (const [code, hint] of Object.entries(DELIVERY_HINTS)) assert.ok(typeof hint === "string" && hint.length > 20 && !/[<>]/.test(hint), code);
  assert.match(DELIVERY_HINTS.insecure_transport, /needs HTTPS[\s\S]*cannot bypass/);
  assert.match(DELIVERY_HINTS.seed_unrecorded, /^No first database \(seed\) is recorded[\s\S]*Nothing was issued or published\.[\s\S]*seed-writer step[\s\S]*automatically/);
  assert.doesNotMatch(DELIVERY_HINTS.seed_unrecorded, /switched off|needs cloud execution/);
  const deliveryMarkup = fs.readFileSync("src/dashboard/index.html", "utf8").match(/<details id="tenant-deployment-credentials">[\s\S]*?<p class="field-help">([\s\S]*?)<\/p>/);
  assert.ok(deliveryMarkup, "static delivery help");
  const deliveryStatic = deliveryMarkup[1].replace(/<[^>]+>/g, "");
  assert.match(deliveryStatic, /refuses Issue \(seed_unrecorded\) until the tenant's first database \(seed\) is recorded\.[\s\S]*seed-writer step[\s\S]*automatically/);
  assert.doesNotMatch(deliveryStatic, /OD-002|cloud execution|switched off/);
  assert.notEqual(DELIVERY_HINTS.candidate_superseded, DEPLOY_HINTS.candidate_superseded);
  assert.match(DELIVERY_HINTS.candidate_superseded, /replaced or cancelled[\s\S]*no token is shown[\s\S]*Check status/);
  for (const code of ["invalid_input", "operation_generation_stale", "operation_indeterminate", "internal_error"]) assert.notEqual(DELIVERY_HINTS[code], DEPLOY_HINTS[code], code);
  for (const code of ["operation_indeterminate", "internal_error"]) assert.ok(DELIVERY_HINTS[code].includes(DELIVERY_UNKNOWN), code);
  for (const hint of Object.values(DELIVERY_HINTS)) assert.doesNotMatch(hint, /same request key|without changing anything/);

  // ---- Wiring ----
  reset(); timers.length = 0;
  const ctx = fakeCtx();
  const caps = { role: "admin", identity: { kind: "user", user_id: "a1".repeat(16), account_role: "super_admin", label: "x" }, features: { tenant_deployments: true }, routes: [] };
  ctx.caps = caps;
  const tools = init(ctx);
  tools.capabilities(caps);
  const el = (id) => elements[`tenant-deployment-${id}`];
  const sessionBefore = JSON.stringify([...session]);
  const sent = () => ctx.calls.length;
  const choose = (name, ops, days = "30", graphs = "") => {
    el("grant-name").value = name; el("grant-days").value = days; el("grant-graphs").value = graphs;
    for (const o of DELIVERY_OPS) el(`grant-op-${o}`).checked = ops.includes(o);
  };
  const tick = (box, on = true) => { el(box).checked = on; el(box).change(); };
  const issueAnswer = (id, generation, credential_id, token, revoked = []) => ({ action: "issue-credentials", operation: op(id, cand(generation, credential_id)),
    delivery: { generation, credential_id, acknowledged: false, revoked }, ...(token === undefined ? {} : { token }) });
  const NO_TOKEN = "No credential token on this page.";

  // Nothing is offered until a create's status is shown; the token box starts empty and cannot be copied.
  assert.equal(el("token").textContent, NO_TOKEN);
  assert.deepEqual([el("token-copy").disabled, el("token-dismiss").disabled, el("issue").disabled, el("acknowledge").disabled, el("replace").disabled,
    el("ack-confirm").disabled, el("replace-confirm").disabled, el("grant-name").disabled], [true, true, true, true, true, true, true, false]);
  assert.match(el("delivery-help").textContent, /^Enter a create operation's ID above and select Check status/);
  assert.equal(sent(), 0);

  // A non-create operation: delivery stays off and says why.
  el("operation").value = B; el("operation").input();
  ctx.responses.push({ operation: op(B, {}, { kind: "retire" }) });
  await el("check").click();
  assert.equal(el("issue").disabled, true);
  assert.equal(el("delivery-help").textContent, "Credential delivery is only for create operations.");

  // A reserved create with no candidate: Issue is offered, and the help says the server refuses it until a seed is recorded.
  el("operation").value = A; el("operation").input();
  ctx.responses.push({ operation: op(A) });
  await el("check").click();
  assert.equal(el("issue").disabled, false);
  assert.equal(el("ack-confirm").disabled, true);
  assert.match(el("delivery-help").textContent, /^No credential issued yet[\s\S]*needs HTTPS[\s\S]*seed_unrecorded[\s\S]*seed-writer step[\s\S]*automatically/);
  assert.doesNotMatch(el("delivery-help").textContent, /switched off|needs cloud execution/);

  // An invalid grant is refused before any request, even the status read.
  choose("", ["read"]);
  let before = sent();
  await el("issue").click();
  assert.equal(sent(), before);
  assert.match(el("delivery-message").textContent, /^Credential name is required[\s\S]*Nothing was sent\.$/);

  // Issue reads the status first; declining the confirmation sends nothing else.
  choose("first", ["search", "read"]);
  ctx.answer = false;
  ctx.responses.push({ operation: op(A) });
  before = sent();
  await el("issue").click();
  assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET"]);
  assert.match(ctx.confirms.at(-1), /^Issue the first credential for tenant c{32} \(operation a{32}\)\?\nGrant: name "first"; operations read, search; expires [^;]+; every collection of the tenant\.\n[\s\S]*shown once[\s\S]*stored nowhere[\s\S]*does not route the tenant, deploy anything or enable production provisioning/);
  assert.equal(el("delivery-message").textContent, "Nothing was sent.");
  ctx.answer = true;

  // Real refusals are shown as the server sent them, with an explanation; each click is a new request (new key).
  const keys = [];
  for (const [error, hint, unknown] of [
    [fail(409, "seed_unrecorded"), /No first database \(seed\) is recorded[\s\S]*seed-writer step[\s\S]*automatically/, false],
    [fail(409, "pending_validation_read_only"), /select read.*search and graph_read.*unacknowledged key.*Replace/, false],
    [fail(403, "insecure_transport"), /needs HTTPS[\s\S]*cannot bypass this/, false],
    [fail(422, "invalid_input"), /refused the grant/, false],
    [fail(503, "operation_store_unavailable"), /./, true],
    [fail(500, "internal_error"), /internal error/, true],
  ]) {
    ctx.responses.push({ operation: op(A) }, error);
    before = sent();
    await el("issue").click();
    const post = ctx.calls.at(-1);
    assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET", "POST"]);
    assert.equal(post.path, `/v1/admin/tenant-deployment-operations/${A}/issue-credentials`);
    assert.deepEqual(Object.keys(post.body).sort(), ["expected_lifecycle_generation", "expected_operation_generation", "grant", "idempotency_key"]);
    assert.deepEqual(plain(post.options), { data: false, sensitive: true, inspectorSummary: { action: "issue-credentials", operation: A, grant: plain(post.body.grant) } });
    keys.push(post.body.idempotency_key);
    const text = el("delivery-message").textContent;
    assert.ok(text.startsWith(error.message), text);
    assert.match(text, hint);
    assert.equal(text.includes(DELIVERY_UNKNOWN), unknown, error.code);
    assert.equal(el("token").textContent, NO_TOKEN);
  }
  assert.equal(new Set(keys).size, keys.length, "every Issue click is a new request; none is resent");
  assert.deepEqual(plain(ctx.calls.at(-1).body.grant), { name: "first", operations: ["read", "search"], expires_unix_ms: ctx.calls.at(-1).body.grant.expires_unix_ms });
  assert.ok(Math.abs(ctx.calls.at(-1).body.grant.expires_unix_ms - (Date.now() + 30 * DAY)) < 60000);

  // An answer that does not name this operation is not trusted: any token in it is discarded.
  ctx.responses.push({ operation: op(A) }, issueAnswer(B, 1, "abcdefghijk2", TOKEN));
  await el("issue").click();
  assert.match(el("delivery-message").textContent, /did not confirm this delivery[\s\S]*discarded/);
  assert.ok(el("delivery-message").textContent.includes(DELIVERY_UNKNOWN));
  assert.equal(el("token").textContent, NO_TOKEN);

  // A token beside a candidate other than its own (a concurrent replacement), or beside a generation this issue could
  // not have produced, is never shown; nor is any token the server withheld as superseded.
  for (const answer of [
    issueAnswer(A, 1, "mnopqrstuvw3", TOKEN),
    issueAnswer(A, 2, "abcdefghijk2", TOKEN),
    { ...issueAnswer(A, 1, "abcdefghijk2", TOKEN), operation: op(A, cand(2, "mnopqrstuvw3")) },
  ]) {
    ctx.responses.push({ operation: op(A) }, answer);
    await el("issue").click();
    assert.match(el("delivery-message").textContent, /exactly the candidate this request acted on[\s\S]*discarded/);
    assert.ok(el("delivery-message").textContent.includes(DELIVERY_UNKNOWN));
    assert.equal(el("token").textContent, NO_TOKEN);
  }
  ctx.responses.push({ operation: op(A) }, fail(409, "candidate_superseded"));
  await el("issue").click();
  assert.match(el("delivery-message").textContent, /^HTTP 409: candidate_superseded: x\nAnother request replaced or cancelled this candidate/);
  assert.equal(el("delivery-message").textContent.includes(DELIVERY_UNKNOWN), false);
  assert.equal(el("token").textContent, NO_TOKEN);

  // Success: the token appears only in the token box (masked), with its generation and credential ID.
  ctx.responses.push({ operation: op(A) }, issueAnswer(A, 1, "abcdefghijk2", TOKEN));
  await el("issue").click();
  assert.equal(el("token").textContent.includes(SECRET), false);
  assert.match(el("token").textContent, /^One-time credential token for tenant c{32}, generation 1, credential ID abcdefghijk2: vlk_abcdefghijk2_\u2022+ \(\d+-character secret hidden\)\. Shown once and stored nowhere/);
  assert.match(el("delivery-message").textContent, /^Issued: candidate generation 1, credential ID abcdefghijk2\. Copy its token[\s\S]*Issuing a credential does not activate a route/);
  assert.deepEqual([el("token-copy").disabled, el("token-dismiss").disabled, el("issue").disabled, el("ack-confirm").disabled, el("replace-confirm").disabled,
    el("acknowledge").disabled, el("replace").disabled], [false, false, true, false, false, true, true]);
  assert.equal(el("ack-text").textContent, "I have stored the token of generation 1, credential ID abcdefghijk2 safely.");
  assert.match(el("delivery-help").textContent, /^Candidate generation 1, credential ID abcdefghijk2 is not acknowledged yet/);

  // Re-rendering (gating, another Check status) never sends anything new and keeps the token.
  before = sent();
  tools.gate();
  assert.equal(sent(), before);
  ctx.responses.push({ operation: op(A, cand(1, "abcdefghijk2")) });
  await el("check").click();
  assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET"]);
  assert.match(el("token").textContent, /generation 1, credential ID abcdefghijk2/);

  // Copy needs the Clipboard API; without it the token is still never shown in full.
  await el("token-copy").click();
  assert.match(el("delivery-message").textContent, /^Clipboard unavailable/);
  assert.equal(el("token").textContent.includes(SECRET), false);
  const copied = [];
  sandbox.navigator = { clipboard: { writeText: async (text) => { copied.push(text); } } };
  await el("token-copy").click();
  delete sandbox.navigator;
  assert.deepEqual(copied, [TOKEN]);
  assert.match(el("delivery-message").textContent, /^Token copied to the clipboard/);

  // Acknowledge needs the box ticked for the exact candidate; Dismiss removes the token from the page.
  await el("token-dismiss").click();
  assert.equal(el("token").textContent, NO_TOKEN);
  assert.deepEqual([el("token-copy").disabled, el("token-dismiss").disabled], [true, true]);
  assert.match(el("delivery-message").textContent, /^Token removed from this page/);
  tick("ack-confirm");
  assert.equal(el("acknowledge").disabled, false);
  tick("ack-confirm", false);
  assert.equal(el("acknowledge").disabled, true);
  tick("ack-confirm");
  ctx.responses.push({ operation: op(A, cand(1, "abcdefghijk2")) }, { action: "acknowledge-delivery", operation: op(A, cand(1, "abcdefghijk2", true)),
    delivery: { generation: 1, credential_id: "abcdefghijk2", acknowledged: true, revoked: [] } });
  before = sent();
  await el("acknowledge").click();
  const ack = ctx.calls.at(-1);
  assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET", "POST"]);
  assert.equal(ack.path, `/v1/admin/tenant-deployment-operations/${A}/acknowledge-delivery`);
  assert.deepEqual(plain(ack.body), { idempotency_key: ack.body.idempotency_key, expected_operation_generation: 4, expected_lifecycle_generation: 2, delivery_generation: 1, credential_id: "abcdefghijk2" });
  assert.deepEqual(plain(ack.options), { data: false, sensitive: true, inspectorSummary: { action: "acknowledge-delivery", operation: A, delivery_generation: 1, credential_id: "abcdefghijk2" } });
  assert.match(ctx.confirms.at(-1), /^Acknowledge credential ID abcdefghijk2 \(generation 1\) for tenant c{32}\?/);
  assert.match(ctx.confirms.at(-1), /separate operator approval.*platform checks/);
  assert.match(el("delivery-message").textContent, /^Acknowledged generation 1, credential ID abcdefghijk2\. Delivery for this operation is done/);
  assert.deepEqual([el("issue").disabled, el("acknowledge").disabled, el("replace").disabled, el("ack-confirm").checked, el("ack-confirm").disabled], [true, true, true, false, true]);
  assert.match(el("delivery-help").textContent, /is acknowledged\. Delivery for this operation is done\./);

  // A lost token: Replace needs its own box ticked for the exact candidate, and a candidate that changed sends nothing.
  el("operation").value = B; el("operation").input();
  ctx.responses.push({ operation: op(B, cand(3, "cred_3")) });
  await el("check").click();
  assert.deepEqual([el("issue").disabled, el("replace-confirm").disabled, el("replace").disabled], [true, false, true]);
  assert.match(el("replace-text").textContent, /^I lost the token of generation 3, credential ID cred_3: revoke it for good/);
  tick("replace-confirm");
  assert.equal(el("replace").disabled, false);
  choose("second", ["read"]);
  ctx.responses.push({ operation: op(B, cand(4, "cred_4")) });
  before = sent();
  await el("replace").click();
  assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET"]);
  assert.match(el("delivery-message").textContent, /not the one you confirmed[\s\S]*Nothing was sent\.$/);
  assert.deepEqual([el("replace-confirm").checked, el("replace").disabled], [false, true]);
  // ...and the same for Acknowledge.
  tick("ack-confirm");
  ctx.responses.push({ operation: op(B, cand(5, "cred_5")) });
  before = sent();
  await el("acknowledge").click();
  assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET"]);
  assert.match(el("delivery-message").textContent, /not the one you confirmed/);

  // Replace names the irreversible revocation and the next generation; declining sends nothing.
  tick("replace-confirm");
  ctx.answer = false;
  ctx.responses.push({ operation: op(B, cand(5, "cred_5")) });
  before = sent();
  await el("replace").click();
  assert.deepEqual(ctx.calls.slice(before).map((c) => c.method), ["GET"]);
  assert.match(ctx.confirms.at(-1), /^Replace credential ID cred_5 \(generation 5\) for tenant c{32}\?\nThis revokes it for good[\s\S]*cannot be restored\.\nA new candidate \(generation 6\)[\s\S]*name "second"/);
  ctx.answer = true;
  const TOKEN2 = `vlk_mnopqrstuvw3_${SECRET}2`;
  ctx.responses.push({ operation: op(B, cand(5, "cred_5")) }, { action: "replace-credentials", operation: op(B, cand(6, "mnopqrstuvw3")),
    delivery: { generation: 6, credential_id: "mnopqrstuvw3", acknowledged: false, revoked: ["cred_5"] }, token: TOKEN2 });
  await el("replace").click();
  const replace = ctx.calls.at(-1);
  assert.equal(replace.path, `/v1/admin/tenant-deployment-operations/${B}/replace-credentials`);
  assert.deepEqual(plain(replace.body), { idempotency_key: replace.body.idempotency_key, expected_operation_generation: 4, expected_lifecycle_generation: 2,
    delivery_generation: 5, credential_id: "cred_5", grant: plain(replace.body.grant), ack_irreversible: true });
  assert.equal(replace.options.sensitive, true);
  assert.match(el("delivery-message").textContent, /^Replaced: candidate generation 6, credential ID mnopqrstuvw3\. Revoked: cred_5\./);
  assert.match(el("token").textContent, /generation 6, credential ID mnopqrstuvw3/);
  assert.deepEqual([el("replace-confirm").checked, el("replace").disabled], [false, true]);

  // Another operation in the box removes the token from the page.
  el("operation").value = A; el("operation").input();
  assert.equal(el("token").textContent, NO_TOKEN);

  // A repeated request answered without a token shows none and says how to recover.
  el("operation").value = B; el("operation").input();
  ctx.responses.push({ operation: op(B, cand(6, "mnopqrstuvw3")) });
  await el("check").click();
  tick("replace-confirm");
  ctx.responses.push({ operation: op(B, cand(6, "mnopqrstuvw3")) }, { action: "replace-credentials", operation: op(B, cand(7, "cred_7")),
    delivery: { generation: 7, credential_id: "cred_7", acknowledged: false, revoked: ["mnopqrstuvw3"] } });
  await el("replace").click();
  assert.match(el("delivery-message").textContent, /^The server answered without a token[\s\S]*returned only once[\s\S]*replace it\.$/);
  assert.equal(el("token").textContent, NO_TOKEN);
  // Acknowledging an unpublished candidate is explained (replace it instead).
  tick("ack-confirm");
  ctx.responses.push({ operation: op(B, cand(7, "cred_7")) }, fail(409, "credential_view_unpublished"));
  await el("acknowledge").click();
  assert.match(el("delivery-message").textContent, /^HTTP 409: credential_view_unpublished: x\n[\s\S]*Replace it instead\.$/);
  assert.equal(el("delivery-message").textContent.includes(DELIVERY_UNKNOWN), false);

  // The activated Create has a separate application key. Never quote the validator as its predecessor.
  const active = (key, extra = {}) => op(B, { ...cand(1, "validator234", true), terminal: true, routed: true, reserved: false,
    release_pending: false, cancellation_requested: false, application_key: key, ...extra }, { phase: "succeeded", receipt_digest: "b".repeat(64) });
  const application = (key, token) => ({ action: key.generation === 1 ? "issue-application-key" : "replace-application-key",
    operation: active(key), application_key: key, token });
  assert.equal(el("application").hidden, true);
  for (const invalid of [active(undefined), active(null, { routed: false }), active(null, { reserved: true }), active(dv(1, "validator234"))]) {
    ctx.responses.push({ operation: invalid });
    await el("check").click();
    assert.equal(el("application").disabled, true);
  }
  ctx.responses.push({ operation: active(null) });
  await el("check").click();
  assert.equal(el("application").disabled, false);
  assert.equal(el("issue").disabled, true);
  choose("customer", ["collections", "write", "read"]);
  ctx.responses.push({ operation: active(null) }, application(dv(1, ID1), TOKEN));
  await el("application").click();
  const issued = ctx.calls.at(-1);
  assert.equal(issued.path, `/v1/admin/tenant-deployment-operations/${B}/issue-application-key`);
  assert.equal(issued.body.expected_receipt, "b".repeat(64));
  assert.equal(issued.body.credential_id, undefined);
  assert.equal(issued.options.sensitive, true);
  assert.match(el("delivery-message").textContent, /Application key generation 1/);
  assert.match(el("token").textContent, /abcdefghijk2/);
  assert.ok(!el("token").textContent.includes(SECRET));
  assert.equal(el("acknowledge").disabled, true);
  await el("token-copy").click();
  assert.match(el("delivery-message").textContent, /replace the application key later/);
  sandbox.navigator = { clipboard: { writeText: async (text) => { copied.push(text); } } };
  await el("token-copy").click();
  delete sandbox.navigator;
  assert.equal(copied.at(-1), TOKEN);
  assert.match(el("delivery-message").textContent, /then Dismiss\.$/);
  ctx.responses.push({ operation: active(dv(1, ID1)) }, application(dv(2, ID2), `vlk_${ID2}_${SECRET}`));
  await el("application").click();
  const rotated = ctx.calls.at(-1);
  assert.equal(rotated.path, `/v1/admin/tenant-deployment-operations/${B}/replace-application-key`);
  assert.deepEqual([rotated.body.delivery_generation, rotated.body.credential_id, rotated.body.ack_irreversible], [1, ID1, true]);
  assert.match(ctx.confirms.at(-1), /Permanently revoke application credential ID abcdefghijk2/);
  assert.match(el("token").textContent, /generation 2, credential ID mnopqrstuvw3/);
  before = sent();
  ctx.responses.push({ operation: active(dv(3, ID1)) });
  await el("application").click();
  assert.equal(sent(), before + 1);
  assert.equal(el("token").textContent, NO_TOKEN);
  assert.match(el("delivery-message").textContent, /access changed/);
  ctx.responses.push({ operation: active(dv(3, ID1)) }, application(dv(4, ID2), TOKEN));
  await el("application").click();
  assert.equal(el("token").textContent, NO_TOKEN);
  assert.match(el("delivery-message").textContent, /discarded.*\n.*application key/);
  assert.equal(JSON.stringify([...session]), sessionBefore);
  before = sent();
  ctx.responses.push(() => {
    el("operation").value = C; el("operation").input();
    return { operation: active(dv(3, ID1)) };
  });
  await el("application").click();
  assert.equal(sent(), before + 1);
  assert.equal(el("operation").value, C);
  assert.equal(el("token").textContent, NO_TOKEN);

  // A token answer arriving after sign-out is dropped; sign-out also clears the grant.
  el("operation").value = C; el("operation").input();
  ctx.responses.push({ operation: op(C) });
  await el("check").click();
  choose("third", ["read", "graph_read"], "7", "g1");
  ctx.responses.push({ operation: op(C) }, () => { tools.disconnect({ sessionEnded: true }); ctx.isConnected = false; return issueAnswer(C, 1, "abcdefghijk2", TOKEN); });
  await el("issue").click();
  assert.equal(el("token").textContent, NO_TOKEN);
  assert.deepEqual([el("grant-name").value, el("grant-graphs").value, el("grant-days").value, el("grant-op-read").checked, el("grant-op-graph_read").checked], ["", "", "30", false, false]);
  assert.deepEqual([el("issue").disabled, el("grant-name").disabled], [true, true]);
  // ...and a token on the page is removed by sign-out too.
  ctx.isConnected = true;
  tools.capabilities(caps);
  el("operation").value = C; el("operation").input();
  ctx.responses.push({ operation: op(C) });
  await el("check").click();
  choose("third", ["read"]);
  ctx.responses.push({ operation: op(C) }, issueAnswer(C, 1, "abcdefghijk2", TOKEN));
  await el("issue").click();
  assert.match(el("token").textContent, /credential ID abcdefghijk2/);
  tools.capabilities(caps);
  assert.equal(el("token").textContent, NO_TOKEN);
  // ...and by a sign-out.
  ctx.responses.push({ operation: op(C) });
  await el("check").click();
  choose("third", ["read"]);
  ctx.responses.push({ operation: op(C) }, issueAnswer(C, 1, "abcdefghijk2", TOKEN));
  await el("issue").click();
  assert.match(el("token").textContent, /credential ID abcdefghijk2/);
  tools.disconnect({ sessionEnded: true });
  assert.equal(el("token").textContent, NO_TOKEN);

  // Review finding: a status refresh still naming the token's candidate but with its delivery closed (cancelled,
  // released, ended or activated: the server revoked it or no longer offers it) removes the token, so it cannot be copied.
  ctx.isConnected = true;
  tools.capabilities(caps);
  el("operation").value = C; el("operation").input();
  for (const [closed, help] of [
    [{ observed: { cancellation_requested: true } }, /^Cancellation was requested for this operation/],
    [{ observed: { reserved: false } }, /^This create does not hold its tenant's reservation/],
    [{ observed: { terminal: true }, phase: "cancelled" }, /^This operation has ended/],
    [{ receipt_digest: "f".repeat(64) }, /^This create already activated its route/],
  ]) {
    ctx.responses.push({ operation: op(C) });
    await el("check").click();
    choose("third", ["read"]);
    ctx.responses.push({ operation: op(C) }, issueAnswer(C, 1, "abcdefghijk2", TOKEN));
    await el("issue").click();
    assert.match(el("token").textContent, /credential ID abcdefghijk2/);
    const { observed = {}, ...extra } = closed;
    ctx.responses.push({ operation: op(C, { ...cand(1, "abcdefghijk2"), ...observed }, extra) });
    await el("check").click();
    assert.equal(el("token").textContent, NO_TOKEN, JSON.stringify(closed));
    assert.deepEqual([el("token-copy").disabled, el("token-dismiss").disabled], [true, true]);
    assert.match(el("delivery-help").textContent, help);
  }

  // The secret never left the token box: not in storage, messages, statuses, confirmations, errors or request summaries.
  assert.equal(JSON.stringify([...session]), sessionBefore);
  const seen = JSON.stringify([Object.values(elements).map((e) => [e.textContent, e.value, e.attributes]), ctx.statuses, ctx.confirms,
    ctx.errors.map((e) => String(e?.message ?? e)), ctx.calls.map((c) => [c.path, c.body, c.options])]);
  assert.equal(seen.includes(SECRET), false);
  assert.equal(ctx.errors.filter((e) => /Clipboard unavailable|did not confirm|HTTP/.test(String(e?.message))).length > 0, true);
}

// Dedicated ACA create on the main Tenants panel (ITEM-024/010): the signed-in administrator's capabilities list single-use
// writer+reader slots; the admin picks one, names the tenant and may lower its limit. The reader settings are reused, not retyped.
async function dedicatedCreateTests() {
  const { deploymentDedicatedProfiles, deploymentDedicatedSubmission, deploymentDedicatedReceipt, deploymentDedicatedExplain, deploymentView } = utils;
  const nodeSha = (data) => require("node:crypto").createHash("sha256").update(data).digest("hex");
  const plain = (value) => JSON.parse(JSON.stringify(value));
  const fail = (status, code) => Object.assign(new Error(`HTTP ${status}: ${code}: x`), { status, code });
  const ALICE = "a1".repeat(16), BOB = "b2".repeat(16), T = "c".repeat(32), RC = "d".repeat(64), ACTOR = `user:${ALICE}`;
  const capsFor = (profiles, id = ALICE, extra = {}) => ({ role: "admin", identity: { kind: "user", user_id: id, account_role: "super_admin", label: "x" },
    features: { tenant_deployments: true }, routes: [], ...(profiles === undefined ? {} : { dedicated_aca_profiles: profiles }), ...extra });
  const operationOf = (actor, key) => nodeSha(`vlite.tenant-operation/1\0${actor}\0${key}`).slice(0, 32);
  const appOf = (operation, label) => `${label}-${nodeSha(`vlite.app-name/1\0${operation}\0${label}`).slice(0, 16)}`;
  const identity = {
    resource_id: "/subscriptions/12345678-1234-1234-1234-123456789abc/resourceGroups/rg/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a",
    client_id: "11111111-2222-4333-8444-55555555abcd",
  };
  const domain = "blue-1.westus2.azurecontainerapps.io";
  const K1 = "abcdef12-3456-4789-abcd-ef1234567890", K2 = "12345678-9abc-4def-8123-456789abcdef", K3 = "0fedcba9-8765-4321-8fed-cba987654321";
  const slot = (n, key, extra = {}, actor = ACTOR) => {
    const operation_id = n.repeat(32), reader_operation_id = operationOf(actor, key);
    return { profile_id: n.repeat(64), label: `Team ${n} slot`, operation_id, writer_app: appOf(operation_id, "writer"),
      reader_app: appOf(reader_operation_id, "reader"), reader_operation_id, max_vectors: 1000000,
      reader: { request_id: key, identity: { ...identity }, environment_default_domain: domain, min_replicas: 1, max_replicas: 3, capacity_bytes: 1073741824 }, ...extra };
  };
  const S1 = slot("1", K1), S2 = slot("2", K2, { max_vectors: null });

  // ---- Slots: only exact, consistent entries pinned to the signed-in administrator are offered ----
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor(undefined), ACTOR)), { configured: false, slots: [], invalid: 0 });
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor([]), ACTOR)), { configured: true, slots: [], invalid: 0 });
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor([S1, S2]), ACTOR)), { configured: true, slots: [S1, S2], invalid: 0 });
  // Without a verified account nothing can be checked against it; a list that is not an array is unreadable.
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor([S1]), null)), { configured: true, slots: [], invalid: 1 });
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor({ 0: S1 }), ACTOR)), { configured: true, slots: [], invalid: 1 });
  const without = (key) => { const copy = plain(S1); delete copy[key]; return copy; };
  const changed = (path, value) => { const copy = plain(S1); let at = copy; for (const key of path.slice(0, -1)) at = at[key]; at[path.at(-1)] = value; return copy; };
  for (const bad of [
    null, "slot", [], without("label"), without("reader"), without("max_vectors"), { ...S1, extra: 1 },
    changed(["profile_id"], "1".repeat(63)), changed(["profile_id"], "A".repeat(64)),
    changed(["label"], ""), changed(["label"], "  "), changed(["label"], "a\nb"), changed(["label"], 5),
    changed(["operation_id"], "1".repeat(31)), changed(["operation_id"], "G".repeat(32)),
    changed(["writer_app"], appOf("3".repeat(32), "writer")), changed(["writer_app"], S1.writer_app.toUpperCase()),
    changed(["reader_app"], appOf(S1.operation_id, "reader")), changed(["reader_operation_id"], S1.operation_id),
    slot("4", K1, {}, `user:${BOB}`),
    changed(["max_vectors"], 0), changed(["max_vectors"], -1), changed(["max_vectors"], 1.5), changed(["max_vectors"], "5"), changed(["max_vectors"], 2 ** 53),
    changed(["reader", "request_id"], K1.toUpperCase()), changed(["reader", "request_id"], "abcdef12-3456-1789-abcd-ef1234567890"),
    changed(["reader", "identity", "resource_id"], "/subscriptions/x"), changed(["reader", "identity", "client_id"], "00000000-0000-0000-0000-000000000000"),
    changed(["reader", "identity", "client_id"], identity.client_id.toUpperCase()), changed(["reader", "identity", "extra"], 1),
    changed(["reader", "environment_default_domain"], `https://${domain}`), changed(["reader", "min_replicas"], 0), changed(["reader", "min_replicas"], 4),
    changed(["reader", "max_replicas"], 0), changed(["reader", "max_replicas"], 17), changed(["reader", "environment_default_domain"], "a-.westus2.azurecontainerapps.io"),
    changed(["reader", "capacity_bytes"], 0), changed(["reader", "capacity_bytes"], 1073741825),
    changed(["reader", "capacity_bytes"], 2 ** 53), changed(["reader", "capacity_bytes"], 1.5), changed(["reader", "extra"], 1),
  ]) {
    assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor([bad, S2]), ACTOR)), { configured: true, slots: [S2], invalid: 1 }, JSON.stringify(bad));
  }
  // Ambiguous slots (a repeated slot, operation, app or reader request) are never offered.
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor([S1, { ...slot("5", K3), profile_id: S1.profile_id }, S2]), ACTOR)), { configured: true, slots: [S2], invalid: 2 });
  assert.deepEqual(plain(deploymentDedicatedProfiles(capsFor([S1, slot("5", K2), S2]), ACTOR)), { configured: true, slots: [S1], invalid: 2 });

  // ---- The request: exactly the slot, the name and an optional limit no higher than the slot's ceiling ----
  const first = deploymentDedicatedSubmission(S1, { name: "Acme é", maxVectors: "" });
  assert.equal(first.path, "/v1/admin/tenant-deployments");
  assert.deepEqual(Object.keys(first.body), ["dedicated_profile", "name"]);
  assert.deepEqual(plain(first.body), { dedicated_profile: S1.profile_id, name: "Acme é" });
  for (const part of ['"Acme é"', `"${S1.label}"`, S1.writer_app, S1.reader_app, "1 to 3 replicas", "1073741824 bytes per copy", S1.operation_id, S1.reader_operation_id,
    "Vector limit: 1000000 (the slot's ceiling).", "used once", "same slot, name and limit", "no second tenant", "separate checks",
    "records the separate reader request after the writer's readiness is verified"]) assert.ok(first.confirm.includes(part), part);
  assert.deepEqual(plain(deploymentDedicatedSubmission(S1, { name: "Acme", maxVectors: " 1000000 " }).body), { dedicated_profile: S1.profile_id, name: "Acme", max_vectors: 1000000 });
  assert.deepEqual(Object.keys(deploymentDedicatedSubmission(S1, { name: "Acme", maxVectors: "5" }).body), ["dedicated_profile", "name", "max_vectors"]);
  assert.match(deploymentDedicatedSubmission(S1, { name: "Acme", maxVectors: "5" }).confirm, /\nVector limit: 5\.\n/);
  assert.match(deploymentDedicatedSubmission(S2, { name: "Acme", maxVectors: "" }).confirm, /\nVector limit: none \(the slot sets no ceiling\)\.\n/);
  assert.equal(deploymentDedicatedSubmission(S2, { name: "Acme", maxVectors: "9007199254740991" }).body.max_vectors, 9007199254740991);
  for (const [name, limit, pattern] of [["", "", /Tenant name is required/], ["   ", "", /Tenant name is required/], ["a\nb", "", /control characters/], ["x".repeat(65), "", /at most 64/],
    ["Acme", "0", /whole number above 0/], ["Acme", "-1", /whole number above 0/], ["Acme", "1.5", /whole number above 0/], ["Acme", "01", /whole number above 0/],
    ["Acme", "abc", /whole number above 0/], ["Acme", "1000001", /above this slot's ceiling of 1000000/]]) {
    assert.throws(() => deploymentDedicatedSubmission(S1, { name, maxVectors: limit }), pattern, `${name}/${limit}`);
  }
  assert.throws(() => deploymentDedicatedSubmission(S2, { name: "Acme", maxVectors: "9007199254740993" }), /at most 9007199254740991/);

  // ---- The receipt must name this slot's Create, both apps, the reader request, the name and the effective limit ----
  const acaOf = (s, recorded = false) => ({ profile_id: s.profile_id, writer_app: s.writer_app, reader_app: s.reader_app, reader_operation_id: s.reader_operation_id,
    min_replicas: s.reader.min_replicas, max_replicas: s.reader.max_replicas, capacity_bytes: s.reader.capacity_bytes, reader_recorded: recorded });
  const created = (s, desired, extra = {}) => ({ operation_id: s.operation_id, kind: "create", tenant_id: T, phase: "reserved",
    next_step: "wait for the controller to verify the writer", operation_generation: 1, lifecycle_generation: 1, receipt_digest: null, created_unix_ms: 0,
    request_digest: RC, desired: { kind: "create", ...desired }, observed: { reserved: true, routed: false, terminal: false, cancellation_requested: false,
      release_pending: false, journal_steps: 0, uncertain_steps: 0 }, dedicated_aca: acaOf(s), ...extra });
  const answer = (op, duplicate = false) => ({ duplicate, operation: op });
  const good = created(S1, { name: "Acme é", max_vectors: 1000000 });
  assert.equal(deploymentDedicatedReceipt(answer(good), S1, first.body), good);
  assert.equal(deploymentDedicatedReceipt(answer(good, true), S1, first.body), good);
  const limited = { dedicated_profile: S1.profile_id, name: "Acme é", max_vectors: 5 };
  assert.equal(deploymentDedicatedReceipt(answer(created(S1, { name: "Acme é", max_vectors: 5 })), S1, limited)?.operation_id, S1.operation_id);
  const open = { dedicated_profile: S2.profile_id, name: "Open" };
  for (const desired of [{ name: "Open" }, { name: "Open", max_vectors: null }]) assert.ok(deploymentDedicatedReceipt(answer(created(S2, desired)), S2, open), JSON.stringify(desired));
  assert.equal(deploymentDedicatedReceipt(answer(created(S2, { name: "Open", max_vectors: 5 })), S2, open), null);
  const aca = (patch) => ({ dedicated_aca: { ...acaOf(S1), ...patch } });
  const named = { name: "Acme é", max_vectors: 1000000 };
  for (const bad of [
    answer(created(S1, named, { operation_id: S2.operation_id })), answer(created(S1, named, { kind: "set_readers" })),
    answer(created(S1, named, { tenant_id: "C".repeat(32) })), answer(created(S1, { name: "Acme", max_vectors: 1000000 })),
    answer(created(S1, { name: "Acme é", max_vectors: 999999 })), answer(created(S1, { name: "Acme é" })),
    answer(created(S1, named, { desired: undefined })), answer(created(S1, named, { dedicated_aca: undefined })),
    answer(created(S1, named, aca({ profile_id: S2.profile_id }))),
    answer(created(S1, named, aca({ writer_app: S2.writer_app }))), answer(created(S1, named, aca({ reader_app: S2.reader_app }))),
    answer(created(S1, named, aca({ reader_operation_id: S2.reader_operation_id }))), answer(created(S1, named, aca({ min_replicas: 2 }))),
    answer(created(S1, named, aca({ max_replicas: 4 }))), answer(created(S1, named, aca({ capacity_bytes: 1 }))),
    answer(created(S1, named, aca({ reader_recorded: "yes" }))), answer(created(S1, named, aca({ extra: 1 }))),
    { duplicate: "no", operation: good }, { operation: good }, null, "x",
  ]) assert.equal(deploymentDedicatedReceipt(bad, S1, first.body), null, JSON.stringify(bad));

  // ---- Check status shows both apps; a recorded reader request is not a running reader ----
  const factsOf = (op) => Object.fromEntries(deploymentView(op).facts);
  assert.equal(factsOf(good)["Dedicated apps"], `Writer ${S1.writer_app}; reader ${S1.reader_app} (a separate app)`);
  assert.equal(factsOf(good)["Planned reader replicas"], "1 to 3; 1073741824 bytes per copy");
  assert.equal(factsOf(good)["Reader request"], `Not recorded yet (operation ${S1.reader_operation_id}). The controller records it after the writer's readiness is verified.`);
  const recorded = created(S1, named, { dedicated_aca: acaOf(S1, true) });
  assert.equal(factsOf(recorded)["Reader request"], `Recorded (operation ${S1.reader_operation_id}). Recorded or approved does not mean the reader app runs or serves.`);
  assert.equal(factsOf({ ...good, dedicated_aca: { writer_app: 1 } })["Dedicated apps"], "Unrecognized (the server sent unexpected details)");
  assert.equal(factsOf({ ...good, dedicated_aca: { ...acaOf(S1), capacity_bytes: 1073741825 } })["Dedicated apps"], "Unrecognized (the server sent unexpected details)");
  assert.equal("Dedicated apps" in factsOf(created(S1, named, { dedicated_aca: undefined })), false);

  // ---- Explanations: an unknown outcome repeats the same slot; a used slot is refused, not resent ----
  const sent = (error) => Object.assign(error, { dedicatedSent: true });
  for (const error of [sent(new Error("Failed to fetch")), sent(fail(503, "operation_indeterminate")), sent(fail(500, "internal_error")), sent(fail(429, "rate_limited"))]) {
    const text = deploymentDedicatedExplain(error);
    assert.match(text, /Select Create dedicated tenant again without changing the slot, name or limit[\s\S]*no second tenant/, error.message);
    assert.doesNotMatch(text, /request key|UUID/, error.message);
  }
  const conflict = deploymentDedicatedExplain(sent(fail(409, "operation_request_conflict")));
  assert.match(conflict, /already used with a different tenant name or vector limit[\s\S]*nothing new was recorded/);
  assert.doesNotMatch(conflict, /without changing/);
  assert.match(deploymentDedicatedExplain(sent(fail(422, "invalid_input"))), /fails the same way until the cause is fixed/);
  assert.doesNotMatch(deploymentDedicatedExplain(sent(fail(422, "invalid_input"))), /request key|UUID/);
  assert.equal(deploymentDedicatedExplain(new Error("Tenant name is required (1..64 UTF-8 bytes); no request sent")), "Tenant name is required (1..64 UTF-8 bytes); no request sent");

  // ---- Wiring against synthetic capabilities and the fake API ----
  reset(); timers.length = 0;
  const ctx = fakeCtx();
  ctx.caps = capsFor(undefined);
  const tools = init(ctx);
  tools.capabilities(ctx.caps);
  const signIn = (next) => { ctx.caps = next; tools.capabilities(next); };
  const d = (id) => elements[`tenant-dedicated-${id}`];
  const el = (id) => elements[`tenant-deployment-${id}`];
  const choose = (s) => { d("profile").value = s ? s.profile_id : ""; d("profile").change(); };
  const type = (id, value) => { d(id).value = value; d(id).input(); };
  const shownFacts = () => Object.fromEntries(d("facts").children.map((row) => [row.children[0].textContent, row.children[1].textContent]));

  // Not configured (an older server or another administrator): nothing new appears and nothing is requested.
  assert.equal(d("create").hidden, true);
  assert.equal(d("submit").disabled, true);
  assert.equal(el("dedicated-reader").hidden, true);
  assert.equal(ctx.calls.length, 0);

  // Configured for this administrator: both slots are offered and none is chosen for you.
  signIn(capsFor([S1, S2]));
  assert.equal(d("create").hidden, false);
  assert.deepEqual(d("profile").children.map((o) => [o.value, o.textContent]), [["", "Choose a prepared slot"],
    [S1.profile_id, `${S1.label} (${S1.writer_app} + ${S1.reader_app})`], [S2.profile_id, `${S2.label} (${S2.writer_app} + ${S2.reader_app})`]]);
  assert.equal(d("profile").value, "");
  assert.equal(d("facts").hidden, true);
  assert.deepEqual([d("profile").disabled, d("name").disabled, d("max-vectors").disabled, d("submit").disabled], [false, false, false, true]);
  assert.equal(d("status").textContent, "2 prepared slots are available for your account.");
  choose(S1);
  assert.equal(d("submit").disabled, false);
  assert.deepEqual(shownFacts(), {
    "Writer app": S1.writer_app, "Reader app (separate)": S1.reader_app, "Reader replicas": "1 to 3", "Capacity per reader copy": "1073741824 bytes",
    "Vector limit ceiling": "1000000 (used when the limit is blank)", "Create operation ID": S1.operation_id, "Reader request operation ID": S1.reader_operation_id,
  });
  choose(S2);
  assert.equal(shownFacts()["Vector limit ceiling"], "None: a blank limit means no limit");
  // An entry that cannot be verified is counted, not offered.
  signIn(capsFor([S1, changed(["reader_app"], S2.reader_app)]));
  assert.deepEqual(d("profile").children.map((o) => o.value), ["", S1.profile_id]);
  assert.equal(d("status").textContent, "1 prepared slot is available for your account. 1 more slot could not be verified and is not offered; ask the server operator to check it.");
  signIn(capsFor([]));
  assert.equal(d("create").hidden, false);
  assert.deepEqual([d("profile").disabled, d("submit").disabled], [true, true]);
  assert.equal(d("status").textContent, "No prepared slot is available for your account. Ask the server operator to prepare one.");

  // Other sign-ins keep it hidden and locked: a reader, open access, or a server without tenant deployments.
  for (const next of [{ ...capsFor([S1]), role: "read_only" }, capsFor([S1], ALICE, { identity: { kind: "open", label: "Open access" } }),
    capsFor([S1], ALICE, { features: { tenants: true } })]) {
    signIn(next);
    assert.deepEqual([d("create").hidden, d("submit").disabled], [true, true], JSON.stringify(next));
  }
  assert.equal(ctx.calls.length, 0);

  // Signing out clears the slots, the form and the message.
  signIn(capsFor([S1, S2]));
  choose(S1); type("name", "Typed"); type("max-vectors", "7");
  tools.disconnect();
  assert.deepEqual([d("create").hidden, d("profile").children.length, d("profile").value, d("name").value, d("max-vectors").value, d("message").textContent],
    [true, 0, "", "", "", ""]);

  // A new sign-in shows the new slots and asks again; another administrator also starts with an empty form.
  signIn(capsFor([S1, S2]));
  choose(S2); type("name", "Kept");
  signIn(capsFor([S2]));
  assert.deepEqual([d("profile").children.map((o) => o.value), d("profile").value, d("name").value], [["", S2.profile_id], "", "Kept"]);
  const S3 = slot("3", K3, {}, `user:${BOB}`);
  signIn(capsFor([S3], BOB));
  assert.deepEqual([d("profile").children.map((o) => o.value), d("name").value], [["", S3.profile_id], ""]);

  // Refusals before anything is sent.
  signIn(capsFor([S1, S2]));
  await d("submit").click();
  assert.match(d("message").textContent, /^Choose a prepared slot first; nothing was sent\./);
  choose(S1); type("name", "Acme é"); type("max-vectors", "1000001");
  await d("submit").click();
  assert.match(d("message").textContent, /above this slot's ceiling of 1000000/);
  type("max-vectors", "");
  ctx.answer = false;
  await d("submit").click();
  assert.equal(d("message").textContent, "Nothing was sent.");
  ctx.answer = () => { type("name", "Other"); return true; };
  await d("submit").click();
  assert.match(d("message").textContent, /^The slot, name or limit changed while you were confirming; nothing was sent\./);
  ctx.answer = true;
  type("name", "Acme é");
  assert.equal(ctx.calls.length, 0);
  assert.equal(ctx.confirms.at(-1).split("\n")[0], 'Create dedicated tenant "Acme é" from slot "Team 1 slot"?');

  // An unknown outcome keeps the form so the same slot, name and limit can be sent again.
  const request = { method: "POST", path: "/v1/admin/tenant-deployments", body: { dedicated_profile: S1.profile_id, name: "Acme é" },
    options: { data: false, inspectorSummary: { action: "dedicated-create", dedicated_profile: S1.profile_id } } };
  ctx.responses.push(new Error("Failed to fetch"));
  await d("submit").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), request);
  assert.match(d("message").textContent, /^Failed to fetch\n[\s\S]*without changing the slot, name or limit/);
  assert.deepEqual([d("profile").value, d("name").value, d("max-vectors").value, el("operation").value], [S1.profile_id, "Acme é", "", ""]);
  // An answer for another slot's apps is not accepted, and nothing is selected.
  ctx.responses.push(answer({ ...good, dedicated_aca: acaOf(S2) }));
  await d("submit").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), request);
  assert.match(d("message").textContent, /did not confirm this dedicated create[\s\S]*same slot, name and limit/);
  assert.equal(el("operation").value, "");
  // The matching receipt selects the Create for the existing first key, readiness and reader steps.
  ctx.responses.push(answer(good));
  await d("submit").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), request);
  assert.equal(ctx.calls.length, 3);
  assert.equal(el("operation").value, S1.operation_id);
  assert.equal(el("operation-status").textContent, "Create tenant: Reserved, waiting for cloud execution");
  const done = d("message").textContent;
  for (const part of ["Recorded. The server added the tenant now, without a route.", `Tenant ID ${T}`, `Operation ID ${S1.operation_id}`,
    `Writer app ${S1.writer_app}; reader app ${S1.reader_app} (a separate app) with 1 to 3 replicas.`, "Vector limit: 1000000.",
    `Reader request ${S1.reader_operation_id} is not recorded yet; the controller records it after the writer's readiness is verified.`,
    "This request did not launch either app or route traffic.", "selected under Dedicated ACA provisioning",
    "Next step: wait for the controller to verify the writer"]) assert.ok(done.includes(part), part);
  assert.doesNotMatch(done, /\b(running|serving|ready)\b/i);
  assert.deepEqual([d("profile").value, d("name").value, d("max-vectors").value], ["", "", ""]);
  assert.ok(el("operation-facts").children.some((row) => row.children[0].textContent === "Dedicated apps"));
  assert.match(el("delivery-help").textContent, /^No credential issued yet/);
  // Until the controller records the reader request, there is nothing to review or replay.
  assert.deepEqual([el("dedicated-reader").hidden, el("dedicated-reader").disabled], [true, true]);
  // A lost answer resent with the same slot, name and limit returns the same operation.
  choose(S1); type("name", "Acme é");
  ctx.responses.push(answer(recorded, true));
  await d("submit").click();
  assert.match(d("message").textContent, /^Already recorded earlier with this slot, name and limit: the server returned the same operation and created no second tenant\./);
  assert.doesNotMatch(d("message").textContent, /Nothing was launched or routed/);
  assert.ok(d("message").textContent.includes(`Reader request ${S1.reader_operation_id} is recorded. Recorded or approved does not mean the reader app runs or serves.`));
  assert.deepEqual([el("dedicated-reader").hidden, el("dedicated-reader").disabled], [false, false]);
  // Another name for a used slot is refused.
  choose(S1); type("name", "Someone else");
  ctx.responses.push(fail(409, "operation_request_conflict"));
  await d("submit").click();
  assert.match(d("message").textContent, /already used with a different tenant name or vector limit/);
  assert.equal(d("name").value, "Someone else");
  // A late answer after signing out is dropped.
  choose(S2); type("name", "Late");
  ctx.responses.push(() => { tools.disconnect(); return answer(created(S2, { name: "Late" })); });
  await d("submit").click();
  assert.deepEqual([d("message").textContent, el("operation").value], ["", ""]);
  // Only the planned body ever reaches the server: no shared tenant route, no query, no other fields.
  assert.deepEqual(ctx.calls.map((c) => [c.method, c.path, Object.keys(c.body)]),
    Array.from({ length: 6 }, () => ["POST", "/v1/admin/tenant-deployments", ["dedicated_profile", "name"]]));

  // ---- Review and idempotently replay the controller's recorded reader request on its selected Create ----
  signIn(capsFor([S1, S2]));
  assert.ok(el("dedicated-reader").hidden && el("dedicated-reader").disabled);
  // Not recorded yet: the controller records it after the writer's readiness is verified, so nothing is offered.
  el("operation").value = S1.operation_id; el("operation").input();
  ctx.responses.push({ operation: good });
  await el("check").click();
  assert.deepEqual([el("dedicated-reader").hidden, el("dedicated-reader").disabled], [true, true]);
  ctx.responses.push({ operation: recorded });
  await el("check").click();
  assert.deepEqual([el("dedicated-reader").hidden, el("dedicated-reader").disabled], [false, false]);
  // A draft in the reader form is never overwritten.
  const calls = ctx.calls.length;
  el("readers-max").value = "5";
  await el("dedicated-reader").click();
  assert.equal(el("readers-max").value, "5");
  assert.match(el("readers-message").textContent, /already holds a different draft[\s\S]*nothing was filled in/);
  el("readers-max").value = "";
  el("reader-text").value = "manual profile";
  await el("dedicated-reader").click();
  assert.deepEqual([el("reader-text").value, el("readers-tenant").value], ["manual profile", ""]);
  el("reader-text").value = "";
  const READER_FORM = ["readers-tenant", "readers-mode", "readers-routing", "readers-origin", "readers-request-id", "readers-min", "readers-max",
    "reader-identity", "reader-client", "reader-domain", "reader-capacity"];
  const filled = { "readers-tenant": T, "readers-mode": "present", "readers-routing": "writer_only", "readers-origin": "", "readers-request-id": K1,
    "readers-min": "1", "readers-max": "3", "reader-identity": identity.resource_id, "reader-client": identity.client_id, "reader-domain": domain,
    "reader-capacity": "1073741824" };
  await el("dedicated-reader").click();
  assert.deepEqual(Object.fromEntries(READER_FORM.map((id) => [id, el(id).value])), filled);
  assert.equal(ctx.calls.length, calls);
  assert.deepEqual([el("readers-present").hidden, elements["tenant-deployment-readers-form"].open, elements["tenant-deployment-reader-plan-form"].open], [false, true, true]);
  assert.equal(el("readers-plan-help").textContent, `Planned reader app: ${S1.reader_app} (operation ${S1.reader_operation_id}). Check that the profile names this app before recording.`);
  const filledMessage = el("readers-message").textContent;
  for (const part of [`"${S1.label}"`, `tenant ${T}`, S1.reader_app, "1 to 3 replicas", "Nothing was sent.", "The controller recorded this reader request",
    "Prepare reader profile", "Record reader request", "replays that same recorded request", "Approve first reader plan",
    "does not start the reader app or route customers"]) assert.ok(filledMessage.includes(part), part);
  // Filling again with nothing different changes nothing.
  await el("dedicated-reader").click();
  assert.deepEqual(Object.fromEntries(READER_FORM.map((id) => [id, el(id).value])), filled);

  // The existing Prepare -> Record (the same request the server may already hold) -> Approve chain, without retyping.
  const appId = (name) => `/subscriptions/12345678-1234-1234-1234-123456789abc/resourceGroups/rg/providers/Microsoft.App/containerApps/${name}`;
  const endpoint = `https://${S1.reader_app}.internal.${domain}`, bounds = { min_replicas: 1, max_replicas: 3 };
  const body = { request_id: K1, identity, environment_default_domain: domain, ...bounds, capacity_bytes: 1073741824 };
  const storage = { kind: "storage_target", content: { client_id: identity.client_id } };
  const reader = JSON.stringify({ schema: "vlite.reader-profile/1-aca-internal", reader_app_id: appId(S1.reader_app),
    resources: [{ id: appId(S1.reader_app), ownership: "owned", body: { identity: { type: "UserAssigned", userAssignedIdentities: { [identity.resource_id]: {} } } } }],
    tenant_id: T, endpoint, files: [{ kind: "reader_apply", content: { capacity_bytes: body.capacity_bytes } }, storage, storage] });
  const scaling = JSON.stringify({ schema: "vlite.reader-scaling/1", reader_app_id: appId(S1.reader_app), ...bounds });
  const digests = { reader_profile: nodeSha(reader), scaling_rule: nodeSha(scaling) };
  const submission = { idempotency_key: K1, contents: [reader, scaling],
    request: { kind: "set_readers", tenant_id: T, fleet: { state: "present", ...bounds, ...digests, read_routing: "writer_only" } } };
  const plan = { stage: "reader_plan", reader_operation_id: S1.reader_operation_id, submission,
    approval_draft: { deployment_id: "blue", generation: 1, approval: { tenant_id: T, reader_app_id: appId(S1.reader_app), ...digests, identity, endpoint } },
    expected_writer_projection: { role: "writer", deployment_id: "blue", projection_sha256: RC } };
  ctx.responses.push({ operation_id: S1.operation_id, tenant_id: T, reader_plan: plan });
  await el("reader-plan").click();
  assert.deepEqual(plain(ctx.calls.at(-1)), { method: "POST", path: `/v1/admin/tenant-deployment-operations/${S1.operation_id}/reader-plan`, body,
    options: { data: false, inspectorSummary: { action: "reader-plan", operation: S1.operation_id } } });
  assert.deepEqual([el("reader-text").value, el("scaling-text").value], [reader, scaling]);
  // Filling again after Prepare keeps the prepared documents.
  await el("dedicated-reader").click();
  assert.deepEqual([el("reader-text").value, el("scaling-text").value], [reader, scaling]);
  const readerStatus = { operation_id: S1.reader_operation_id, kind: "set_readers", tenant_id: T, phase: "accepted", next_step: "x",
    operation_generation: 1, lifecycle_generation: 1, receipt_digest: null, created_unix_ms: 0, desired: { kind: "set_readers", fleet: submission.request.fleet },
    observed: { reserved: false, routed: false, terminal: false, cancellation_requested: false, release_pending: false, journal_steps: 0, uncertain_steps: 0 } };
  ctx.responses.push({ duplicate: true, operation: readerStatus }, { operations: [], next_after: null });
  await el("readers").click();
  assert.deepEqual(plain(ctx.calls.at(-2)).body, submission);
  assert.match(el("readers-message").textContent, /^Reused the same operation\.\n/);
  assert.equal(el("approve-readers").hidden, false);
  const receipt = { operation_id: S1.operation_id, reader_operation_id: S1.reader_operation_id, tenant_id: T, deployment_id: "blue", generation: 1, ...digests, duplicate: false };
  ctx.responses.push({ reader_approval: receipt });
  await el("approve-readers").click();
  assert.match(ctx.confirms.at(-1), /^Approve the first reader plan/);
  assert.deepEqual(plain(ctx.calls.at(-1)), { method: "POST", path: `/v1/admin/tenant-deployment-operations/${S1.operation_id}/approve-readers`,
    body: { reader: body, reader_operation_id: S1.reader_operation_id, writer_projection_sha256: RC, approval_draft: plan.approval_draft },
    options: { data: false, inspectorSummary: { action: "approve-readers", operation: S1.operation_id } } });
  assert.equal(el("readers-message").textContent, `Approved first reader plan ${S1.reader_operation_id}. No app was deployed or route changed.`);

  // Not offered for a Create whose reader request is not recorded, whose apps differ from its slot, that ended or is being
  // cancelled, or whose slot is no longer listed.
  for (const op of [good, { ...recorded, dedicated_aca: acaOf(S2, true) }, { ...recorded, dedicated_aca: undefined },
    { ...recorded, dedicated_aca: { ...recorded.dedicated_aca, profile_id: S2.profile_id } },
    { ...recorded, phase: "cancelled", observed: { ...recorded.observed, terminal: true } }, { ...recorded, phase: "cancelling" },
    { ...recorded, observed: { ...recorded.observed, cancellation_requested: true } }, { ...recorded, tenant_id: null }]) {
    el("operation").value = S1.operation_id; el("operation").input();
    ctx.responses.push({ operation: op });
    await el("check").click();
    assert.deepEqual([el("dedicated-reader").hidden, el("dedicated-reader").disabled], [true, true], JSON.stringify(op));
  }
  signIn(capsFor([S2]));
  el("operation").value = S1.operation_id; el("operation").input();
  ctx.responses.push({ operation: recorded });
  await el("check").click();
  assert.deepEqual([el("dedicated-reader").hidden, el("dedicated-reader").disabled], [true, true]);
  tools.disconnect();
  assert.deepEqual([el("dedicated-reader").hidden, d("create").hidden], [true, true]);
  // The shared create keeps its own route and body (covered above); the dedicated form never stores anything in the tab.
  assert.equal([...session.keys()].some((key) => /dedicated|profile/i.test(key)), false);
}
