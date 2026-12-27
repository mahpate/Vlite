"use strict";
(() => {
  const U64_MAX = 18446744073709551615n;
  const CONTROL = /[\u0000-\u001f\u007f-\u009f]/;
  const LONE_SURROGATE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;
  const object = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
  const utf8Length = (value) => { let bytes = 0; for (const char of value) { const point = char.codePointAt(0); bytes += point < 0x80 ? 1 : point < 0x800 ? 2 : point < 0x10000 ? 3 : 4; } return bytes; };
  function tenantName(value) {
    if (typeof value !== "string" || value === "") throw new Error("Tenant name is required (1..64 UTF-8 bytes); no request sent");
    if (LONE_SURROGATE.test(value)) throw new Error("Tenant name contains invalid Unicode; no request sent");
    if (CONTROL.test(value)) throw new Error("Tenant name must not contain control characters (tabs, newlines, U+0000..U+001F, U+007F..U+009F); no request sent");
    const bytes = utf8Length(value);
    if (bytes > 64) throw new Error(`Tenant name is ${bytes} UTF-8 bytes; the server allows at most 64. No request sent`);
    return value;
  }
  function maxVectors(value) {
    const text = typeof value === "string" ? value.trim() : value;
    if (text === "" || text === null || text === undefined) return null;
    if (typeof text !== "string" || !/^(0|[1-9][0-9]*)$/.test(text)) throw new Error("Max vectors must be blank (unlimited) or a canonical non-negative integer; no request sent");
    const big = BigInt(text);
    if (big > U64_MAX) throw new Error("Max vectors exceeds the u64 maximum 18446744073709551615; no request sent");
    if (big > BigInt(Number.MAX_SAFE_INTEGER)) throw new Error(`Max vectors above ${Number.MAX_SAFE_INTEGER} cannot be sent exactly from the dashboard; leave it blank (unlimited) or use the REST API with an exact integer. No request sent`);
    return Number(big);
  }
  function tenantId(value) {
    const text = typeof value === "string" ? value.trim() : "";
    if (!/^[0-9a-fA-F]{32}$/.test(text)) throw new Error("Tenant ID must be the 32-character hexadecimal ID returned by List or Create; no request sent");
    return text.toLowerCase();
  }
  const utcTime = (ms) => Number.isSafeInteger(ms) ? new Date(ms).toISOString().replace("T", " ").replace(/:\d\d\.\d{3}Z$/, " UTC") : "--";
  function tenantDeploymentAvailability(caps, connected = true) {
    const role = caps?.role;
    const features = object(caps?.features) ? caps.features : {};
    if (!connected || !object(caps)) return { allowed: false, reason: "Sign in first." };
    const notAdmin = (what) => `${what} requires a super admin: a super-admin account or the bootstrap admin token (current role: ${role ?? "unknown"}). Editors, viewers, read-only and scoped credentials cannot use it.`;
    if (role !== "admin") return { allowed: false, reason: `${notAdmin("Tenant deployments")} The HA gateway also refuses admin routes: sign in to the server directly.` };
    const open = object(caps.identity) && caps.identity.kind === "open";
    const needsToken = (what) => `${what} needs configured admin authentication. This server has no admin token, so it refuses these requests. Restart it with an admin token (VLITE_AUTH_TOKEN), then sign in.`;
    if (open) return { allowed: false, reason: needsToken("Tenant deployments") };
    if (features.tenant_deployments !== true) return { allowed: false, reason: "This server does not offer tenant deployments. Restart vlite-server with --tenant-deployments-file <json> (the managed control-state source) to switch them on, then sign in again. An older server version never reports this capability: upgrade it first." };
    return { allowed: true, reason: "" };
  }
  // ---- Tenant deployments (Administration > Users): recorded operations, plus create, readers, retire and cancel (EPIC-011) ----
  const DEPLOY_OPERATIONS = "/v1/admin/tenant-deployment-operations";
  const DEPLOY_PAGE = 20;
  const DEPLOY_KINDS = {
    create: "Create tenant", set_readers: "Change reader replicas", migrate: "Move tenant", retire: "Retire tenant",
    transfer: "Transfer writer (command line only)",
  };
  const DEPLOY_PHASES = {
    accepted: "Recorded, nothing reserved yet",
    reserved: "Reserved, waiting for cloud execution",
    cancelling: "Cancelling, not finished",
    activated: "Active",
    succeeded: "Finished",
    cancelled: "Cancelled",
    retired: "Retired: route removed, data kept",
  };
  const deployLabel = (map, value) => typeof value === "string" && Object.hasOwn(map, value) ? map[value] : `Unrecognized (${String(value ?? "missing")})`;
  // Refusals that mean "not available here", not a failure: shown as the panel status.
  const DEPLOY_BLOCKED = {
    tenant_deployments_not_configured: "Tenant deployments are off on this server. They need the server started with --tenant-deployments-file. Nothing is wrong with your sign-in.",
    read_only: "Read-only credentials cannot use tenant deployments. Sign in as a super admin.",
    forbidden_scope: "This credential cannot use admin routes. Sign in as a super admin.",
    gateway_tenant_required: "The HA gateway does not serve admin routes. Sign in to the server directly to use tenant deployments.",
    not_found: "This server does not offer tenant deployments (an older version, or the HA gateway). Sign in to an up-to-date server directly.",
  };
  // One plain explanation per refusal code the tenant deployment routes can answer (kept in sync with the server by tests).
  const DEPLOY_HINTS = {
    ...DEPLOY_BLOCKED,
    admin_auth_required: "Sign in with a super-admin account or the bootstrap admin token.",
    admin_dir_busy: "Another process (the server or a CLI command) holds this admin directory. Use either the server or the CLI, not both at once.",
    tenants_disabled: "Create needs tenants switched on: the server must run with admin token authentication and an admin directory (VLITE_ADMIN_DIR). Nothing was recorded.",
    invalid_query: "The page request was not accepted. Select Load operations to start again from the first page.",
    invalid_json: "The server could not read the request, so nothing was recorded. Reload the page and try again.",
    invalid_input: "The server may already have recorded the request, but it could not add the tenant record; the first line says why (for example, the tenant limit is reached). Resending the same request fails the same way until that is fixed.",
    internal_error: "The server hit an internal error. Select Load operations to see whether anything was recorded, and check the server log.",
    operation_store_unavailable: "The operation store could not be read or written right now. Try again shortly.",
    operation_indeterminate: "The operation store did not give a definite answer. Try again shortly.",
    operation_state_invalid: "A stored operation record is damaged. Nothing changed; check the server log.",
    seed_review_unbound: "Use the administrator account that created this tenant. The controller needs the matching writer publication approval.",
    seed_review_stale: "The operation changed during review. Check status again before reviewing the report.",
    writer_review_unbound: "Use the administrator account that created this tenant. The controller needs the original publication approval and local transfer decision.",
    writer_review_stale: "The operation changed during review. Check status again before reviewing the writer.",
    capacity_review_unbound: "Use the administrator account that created this tenant. The controller needs the retained publication, transfer and configuration decisions.",
    capacity_review_stale: "The operation changed while calculating storage. Check status before reviewing it again.",
    compute_review_unbound: "Use the original Create administrator. The controller needs the retained publication, transfer and configuration decisions.",
    compute_review_stale: "The operation changed during the quota check. Check status before reviewing it again.",
    preflight_record_invalid: "Ask the operator to check the controller's preflight record.",
    qualification_missing: "Ask the operator to check that the current preflight record covers this environment and writer image.",
    quota_unproven: "Check the app allowance and whether the controller identity has Microsoft.App/managedEnvironments/usages/read on this environment. The controller needs one unambiguous Consumption core meter.",
    budget_unapproved: "The operator's approved budget must cover this subscription and the writer's peak including revision overlap.",
    successor_deployment_mismatch: "The deployment may already have started or the review has changed. Check the operation with the operator before proceeding.",
    successor_approval_missing: "The writer configuration has no recorded approval. Ask the server operator to review the original handoff.",
    successor_approval_mismatch: "The writer no longer matches its approved configuration. Ask the server operator to check the approval and claim.",
    seed_successor_capacity_unsupported: "The writer size has no supported storage allowance. Ask the server operator to review the writer configuration.",
    seed_successor_capacity_insufficient: "The writer cannot fit the restore, first write or restart within the configured limits. Ask the operator to review the storage requirements.",
    reader_plan_unbound: "Use the original Create administrator and operation ID. The controller needs the matching writer renewal.",
    reader_approval_mismatch: "The recorded request no longer matches this first reader plan. Review the original Create, writer projection and reader settings again.",
    reader_approval_conflict: "A different approval already exists for these reader documents. Ask the operator to reconcile it before proceeding.",
    reader_identity_shared: "Choose a managed identity distinct from the writer and controller.",
    reader_capacity_exceeded: "The encrypted data exceeds the per-copy capacity. Review the reader size and prepare the profile again.",
    reader_storage_insufficient: "The reader's storage cannot fit initialization. Review the replica size and available space.",
    seed_bootstrap_mismatch: "The reserved create, seed, validator or archive policy no longer matches the original handoff. Ask the server operator to reconcile the operation.",
    operation_input_unavailable: "A profile file stored with this operation is missing or damaged. Do not edit operation records by hand; check the server log.",
    seed_key_custody_unproven: "The server cannot verify the original writer key. Check the operation and contact the administrator. Do not generate a replacement key.",
    writer_storage_conflict: "The writer needs its own storage mapping and file share. The request may already be recorded. Select Load operations and have the administrator check both reservations. Do not reuse or delete the share.",
    seed_key_provenance_unproven: "The writer delivery does not match the recorded seed and key. Do not submit a new Create. Give the operation ID to the administrator.",
    seed_artifact_unverified: "The stored seed could not be verified. Keep the existing files and ask the administrator to check the operation.",
    seed_handoff_unconfigured: "The server has no valid seed publication location. Check the operation before retrying the same request.",
    deployment_operation_mismatch: "The deployment belongs to a different Create operation. Check the binding and operation ID with the administrator.",
    reader_trust_unavailable: "Paired reader trust is not available for this request: it needs a linked encrypted installer with a control projection, and the server no longer offers it once writer key delivery has started. The Create may already be recorded under its planned request UUID; select Load operations. Do not use a new request UUID or new keys to obtain trust; ask the administrator.",
    reader_trust_mismatch: "The reader trust the server holds for this installer does not match its recorded keys, so no bundle was returned. Do not use a new request UUID or new keys. Give the operation ID to the administrator to reconcile the original operation and its inputs.",
    archive_target_namespace_mismatch: "The binding's archive and control prefixes must lie under tenants/ followed by its own deployment_id and / (exact case, whole segment); paired reader trust needs both there. Nothing was recorded. Fix the binding and plan it again.",
    actuator_fence_unproven: "Another worker may still hold this operation. Check its status and do not start another deployment.",
    operation_not_found: "No operation with this ID is recorded on this server. Copy the ID from the list (Use this operation) and try again.",
    tenant_deployment_action_unknown: "This server does not offer that operation action. Nothing was recorded.",
    operation_request_invalid: "The server refused a field (the first line says which). Nothing was recorded. Fix the form and submit again.",
    operation_request_conflict: "This request key was already used for a different request, so nothing new was recorded. Submit again: the dashboard then uses a new key.",
    action_request_conflict: "This cancel's request key was already used with different details, so nothing was recorded. Select Check status, then Cancel again.",
    operation_generation_stale: "The operation changed after its status was read, so nothing was recorded. Select Check status to read it again, then Cancel again if you still want to.",
    tenant_id_conflict: "A different or deleted tenant already has the ID this request chose, so no tenant was added. The request itself stays recorded (Load operations lists it) but reserves nothing and does nothing. Select Create again: the dashboard then sends a new request, which picks a new ID.",
    tenants_commit_indeterminate: "The tenant record was written, but the server could not confirm it is safely stored. Select Load operations and refresh the Tenants list to see whether it is there, then select the same button again: it repeats the same request key, so the tenant is added at most once.",
    lifecycle_conflict: "Another change to this tenant happened at the same moment. Try again shortly.",
    tenant_suspended: "This tenant is suspended, so no credential can be issued for it. Resume the tenant first, then retry the operation.",
    pin_scope_unproven: "Reader replicas are not available yet (ITEM-008), so this cannot run. The recorded request stays as it is; Cancel withdraws it.",
    retirement_required: "This tenant is already active, so Cancel cannot undo it. Use Retire tenant instead (it keeps all data).",
    operation_terminal: "This operation has already finished or was withdrawn, so it cannot change any more. Nothing changed; select Check status to see how it ended.",
    operation_cancelled: "Cancellation was already requested for this operation, so it will not go ahead.",
    operation_not_terminal: "The operation has not finished yet. Check its status and wait, or cancel it.",
    operation_terminal_conflict: "The operation's stored outcome does not match the tenant's lifecycle. Nothing changed; check the server log.",
    operation_not_provisionable: "This operation does not hold a reservation of an unrouted tenant, so it cannot run. Nothing changed.",
    operation_journal_conflict: "The operation's step record changed at the same moment. Check its status, then try again.",
    operation_journal_rolled_back: "The server's step record for this operation was restored from an older copy (it is older than the server's record of who last ran it), so the server refuses to use it. Nothing changed. Do not edit operation records by hand; check the server log and report the operation ID to the server operator.",
    operation_step_conflict: "The operation's recorded step does not match. Check its status, then try again.",
    create_name_spent: "This operation already created a resource with that name, and a name is never created twice (a changed profile or a create after a delete cannot reuse it). Nothing was sent to Azure; check the operation status and the server log.",
    serving_freshness_unproven: "The writer is ready, but the tenant is not routed: a routed writer serves only under a qualified clock proof, which the server does not have yet. Nothing was routed; this is expected today.",
    prior_action_unknown: "An earlier step's outcome is not known yet. Nothing new runs until it is settled; check the server log.",
    cleanup_pending: "The operation cannot end yet. Either a recorded step's outcome is still unresolved, or a cleanup it needs is not done (an app it created is not deleted, an update or stop it sent is not proven finished, or its lifecycle guard is not released); selecting the same button again ends it only once that is settled. A cancel never ends an encrypted create once a writer key delivery was started for it: that delivery may have created a live writer this operation has no authority to delete. Its cancel stays recorded, the tenant stays reserved and the operation stays open; sending Cancel again refuses the same way. Do not edit records by hand; check the server log and report the operation ID to the server operator.",
    readers_in_progress: "A reader change for this tenant already started and must be finished first. The cancel may stay recorded on the server, but it changed nothing.",
    retirement_in_progress: "The retirement of this tenant already started and must be finished first. The cancel may stay recorded on the server, but it changed nothing.",
    withdrawal_capacity: "The server already keeps the maximum number of withdrawn requests (1,024), so it cannot withdraw this one. The cancel may stay recorded on the server, but it changed nothing.",
    transition_unavailable: "That change is not possible for this operation now. For example, a create that has not reserved its tenant yet cannot be cancelled. Nothing was recorded.",
    irreversible_ack_required: "This action is irreversible and needs an explicit acknowledgement, which was not given. Nothing was recorded.",
    insecure_transport: "Issuing or replacing a credential needs HTTPS: the server must confirm the connection (native TLS, or VLITE_TRUSTED_PROXY=1 behind a proxy that sets X-Forwarded-Proto: https) and have user accounts set up. Nothing was issued. Open the dashboard over HTTPS; the dashboard cannot bypass this.",
    seed_unrecorded: "No first database (seed) is recorded for this tenant yet. Nothing was issued or published. The server's seed-writer step can run automatically for linked encrypted installers. Check the original Create request or ask the administrator to run seed-writer with the retained key.",
    delivery_candidate_exists: "A credential was already issued for this operation, so no new one was issued (an earlier or repeated request may have issued it). Select Check status: if you have its token, acknowledge it; if you do not, replace it.",
    delivery_stale: "The credential named here is no longer the operation's current unacknowledged candidate, so nothing changed. Select Check status to read the current one.",
    credential_view_unpublished: "This candidate is recorded but was never published as a live credential, so its token cannot work and it cannot be acknowledged. Replace it instead.",
    delivery_conflict: "The delivery record changed too often at the same moment. Select Check status, then try again shortly.",
    credential_candidate_exists: "A credential with the candidate's ID is already published. Select Check status; if a candidate is listed and you do not have its token, replace it.",
    credential_limit: "The control state is full. Revoked and expired keys still count. No key was published by this attempt. Ask the operator to review credential capacity.",
    candidate_revocation_unconfirmed: "The candidate being replaced is bound to another tenant and would stay live, so it was not replaced. Check the server log and report the operation ID to the server operator.",
    lifecycle_anchor_changed: "The tenant's lifecycle changed after this operation was planned. Nothing changed; check its status.",
    lifecycle_not_reserved: "The operation does not hold this tenant's reservation. Nothing changed; check its status.",
    lifecycle_reserved: "Another operation holds this tenant right now. Wait for it to finish or cancel it, then try again.",
    lifecycle_transition_unavailable: "The tenant's current routing does not allow this change. Nothing changed.",
    route_epoch_regression: "The server refused this change because it would lower the authority epoch of the tenant's published route or take writer authority away from it. This is not expected from this panel. Nothing was published by this attempt. Select Check status first, then send the request again only if it is still needed; if it happens again, check the server log.",
    retirement_receipt_mismatch: "The receipt does not match the tenant's current route. Copy the receipt from the tenant's latest finished operation (Check status shows it), then submit a new retirement.",
    transfer_cli_only: "Writer transfers run only from the command line: their work and cancel act on the target's coordination store, which this server does not connect to. Nothing was recorded. Run vlite-server tenant-deployment work or cancel with --operation set to this operation's ID and --authority-target-file naming that store.",
    control_state_missing: "The control-state object named in --tenant-deployments-file does not exist yet. Initialize it first (see the HA guide).",
    control_state_unavailable: "The control-state store could not be reached. Try again shortly.",
    control_state_indeterminate: "The control-state store did not give a definite answer. Try again shortly.",
    control_state_conflict: "The control state changed at the same moment. Try again shortly.",
    control_state_invalid: "The stored control state is damaged. Nothing changed; check the server log.",
    control_state_stale: "The server read an older control state than it already saw. Try again shortly; if it keeps happening, check the server log.",
    control_state_regressed: "The stored control state went backwards. Nothing changed; check the server log.",
    activation_clock_regressed: "The clock moved backwards during activation, so the step stopped. Check the operation status and system clock before retrying.",
    candidate_generation_invalid: "The new credential generation does not match the recorded revocations, so it was not published. Check the server log and control-state records.",
    candidate_superseded: "A same or newer credential generation is already published, so this candidate was not published. Check the operation status before retrying.",
    control_state_generation_mismatch: "The stored control state does not match its generation. Nothing changed; check the server log.",
    application_key_unavailable: "Use the original administrator and the successful Create after writer activation. Wait for any reader change to release the tenant, then check status.",
    application_key_stale: "Check status for the current application key. If you lost its token, explicitly replace that key. This never replaces the validator.",
  };
  // Delivery actions: the same codes as above where they apply, with delivery-specific wording where the general text
  // speaks of tenant records or cancels. A failed issue or replace may still have recorded a candidate whose token
  // nobody received; only Replace recovers that, never a resend.
  const DELIVERY_UNKNOWN = "If this was Issue or Replace, a candidate may have been recorded without its token reaching this page. Select Check status: if an unacknowledged candidate is listed and you do not hold its token, replace it.";
  const DELIVERY_HINTS = {
    ...DEPLOY_HINTS,
    pending_validation_read_only: "For this encrypted installer, select read. Only search and graph_read are optional. If Check status shows an unsuitable unacknowledged key, use Replace with the corrected grant before acknowledging it.",
    invalid_input: "The server refused the grant (the first line says why: name, operations, graphs or expiry). Nothing was issued. Fix the grant and try again.",
    operation_generation_stale: "The operation changed after its status was read, so nothing was recorded. Select Check status, then try again.",
    operation_not_provisionable: "This create does not hold an uncancelled, unactivated reservation, so no credential can be delivered for it. Nothing changed.",
    transition_unavailable: "Credential delivery is only for create operations. Nothing was recorded.",
    operation_indeterminate: `The server could not confirm the outcome. ${DELIVERY_UNKNOWN}`,
    tenants_commit_indeterminate: `The server could not confirm the outcome. ${DELIVERY_UNKNOWN}`,
    internal_error: `The server hit an internal error; check the server log. ${DELIVERY_UNKNOWN}`,
    tenant_suspended: "This tenant is suspended, so no credential can be issued for it. Resume the tenant first.",
    candidate_superseded: "Another request replaced or cancelled this candidate before its token reached this page, so no token is shown (it would not work). Select Check status to read the current candidate.",
  };
  // Check writer readiness (ITEM-010): the server reads the writer back and never routes the tenant.
  // The explicit pending publisher's refusals speak only for this check, never for the tenant or another publisher.
  const READY_STATUS_FIRST = "Select Check status first.";
  const READY_NO_RETRY = "Do not retry a cancelled or withdrawn operation.";
  const READY_UNPUBLISHED = `This check did not publish its pending admission or route the tenant. ${READY_STATUS_FIRST} ${READY_NO_RETRY}`;
  const READY_HINTS = {
    ...DEPLOY_HINTS,
    operation_request_invalid: "The server refused a field (the first line says which): only a create can be checked, with its writer app's resource ID and a 12-character validator credential ID. Nothing was published.",
    tenant_deployments_ready_not_configured: "Readiness checks are off on this server: its --tenant-deployments-file has no ready setting. Nothing was published.",
    ready_successor_unbound: "Check the operation ID and validator credential ID. If both are correct, ask the server operator to check the configured pending writer renewals.",
    seed_successor_capacity_unproven: "The writer claim does not prove enough storage for this database. Ask the server operator to check the original capacity record.",
    projection_stale: "The pending admission is stale. Check status and have the server operator verify renewal before checking readiness again.",
    projection_pending_changed: `The expected pending admission is missing, withdrawn or different. ${READY_STATUS_FIRST} ${READY_NO_RETRY}`,
    ready_trust_invalid: "The server's configured gateway trust file is not readable or valid. Nothing was published; report it to the server operator.",
    ready_trust_unbound: "The server's configured gateway trust file is not this tenant's control projection. Nothing was published; report it to the server operator.",
    ready_projection_unbound: "The server's configured stores are not the ones this create is bound to. Nothing was published; report it to the server operator.",
    ready_target_unbound: "The server's configured authority store is not the one this create is bound to. Nothing was published; report it to the server operator.",
    writer_unbound: "That writer app is not the one this operation created. Enter the writer app this create made.",
    writer_absent: "The writer app does not exist (yet). Check the operation status and try again after it is created.",
    writer_unobserved: "The writer app could not be read back as this operation's app, so it is treated as unknown and never adopted. Check the operation status and the server log.",
    writer_unready: "The writer did not report ready as a writer yet. Wait and select Check writer readiness again.",
    readiness_unproven: "The writer, archive, authority or policy state does not prove readiness yet. Wait and try again; if it persists, check the server log.",
    served_endpoint_unproven: "The writer app has no internal-only, HTTPS-only ingress at its own name, so its endpoint is not proven. Nothing was routed.",
    projection_freshness_unproven: "The writer has not yet confirmed the pending admission. Wait and select Check writer readiness again.",
    seed_mismatch: "A different first database (seed) is already recorded for this operation. Nothing was routed; check the server log.",
    authority_identity_mismatch: "The authority store belongs to another installation, scope, lineage or writer profile. Nothing was routed; check the server log.",
    step_conflict: "The operation's step record changed at the same moment. Check its status, then try again.",
    // Refused before the pending admission is published.
    seed_install_unauthorized: "The server has no recorded, authorized install of this create's first database (seed) into its writer, so readiness cannot be proven. Nothing was published. Do not edit records by hand; report the operation ID to the server operator.",
    validator_unbound: "That validator credential ID is not this create's current candidate credential (issued for this tenant and operation, published and still live). Nothing was published. Select Check status and enter the credential ID of the candidate it lists; if none is listed, issue one first.",
    validator_signer_unscoped: "The server's configured validator signer does not hold this tenant's validator key. Nothing was published; report it to the server operator.",
    // Refused after the pending admission is published: the tenant is still not routed.
    seed_install_unobserved: "The writer has not reported that it finished installing this create's first database (seed), so readiness is not proven. The pending admission may already be published, but the tenant is not routed. If the first line says the validator signer is needed, the server has no validator signer for this tenant: report it to the server operator. Otherwise wait and select Check writer readiness again; if it persists, report the operation ID to the server operator.",
    validator_unauthenticated: "The writer refused a request signed with this tenant's validator key (for example, it does not trust that signer). The pending admission may already be published, but the tenant is not routed. Report the operation ID to the server operator; checking again does not help until the writer trusts the validator signer.",
    // Publishing the pending admission itself.
    projection_source_changed: `The control state changed. ${READY_UNPUBLISHED}`,
    projection_conflict: `A concurrent publisher changed the control projection. ${READY_UNPUBLISHED}`,
    projection_indeterminate: `This check may have published its pending admission but did not route the tenant. ${READY_STATUS_FIRST} Have the server operator reconcile the projection before retrying. ${READY_NO_RETRY}`,
  };
  const READY_APP = /^\/subscriptions\/[^/]+\/resourceGroups\/[^/]+\/providers\/Microsoft\.App\/containerApps\/[^/]+$/i;
  const READY_VALIDATOR = /^[a-z2-7]{12}$/;
  // The request names only the writer app and the validator; the server takes every file from its own configuration.
  function deploymentReadyRequest(id, writerApp, validator) {
    if (!OPERATION_ID.test(id ?? "")) throw new Error("Operation ID must be the 32-character ID of a create; nothing was sent");
    const app = String(writerApp ?? "").trim(), check = String(validator ?? "").trim();
    if (!READY_APP.test(app)) throw new Error("Writer app must be its Azure resource ID: /subscriptions/…/resourceGroups/…/providers/Microsoft.App/containerApps/…; nothing was sent");
    if (!READY_VALIDATOR.test(check)) throw new Error("Validator must be a 12-character credential ID (lowercase letters and digits 2 to 7); nothing was sent");
    return { path: `/v1/admin/tenant-deployment-operations/${id}/ready`, body: { writer_app: app, validator: check } };
  }
  // The readiness report, checked before it is shown. Activation is reported, never attempted, by this route.
  function deploymentReadyReport(value, id) {
    const proof = value?.proof, activation = value?.activation;
    const successor = value?.stage === "writer_observed";
    if (!object(value) || value.operation_id !== id || !object(proof) || typeof proof.digest !== "string"
      || !Number.isSafeInteger(proof.epoch) || !["causal", "clock"].includes(proof.freshness)
      || !object(activation) || !["refused", "eligible"].includes(activation.state)
      || (successor && (value.admission !== "pending" || value.activated !== false || value.deployable !== false
        || proof.epoch !== value.epoch || proof.validation !== "authenticated" || proof.freshness !== "causal"
        || activation.state !== "refused" || activation.code !== "serving_freshness_unproven"))) {
      throw new Error("The server's answer did not confirm a readiness proof for this operation.");
    }
    return [
      successor
        ? `The successor writer for operation ${id} authenticated the validator under pending admission (proof ${proof.digest}, authority epoch ${proof.epoch}). This is not deployment approval.`
        : `The writer of operation ${id} is ready (proof ${proof.digest}, authority epoch ${proof.epoch}, ${proof.freshness} freshness).`,
      activation.state === "refused"
        ? `Route activation is refused: ${typeof activation.code === "string" ? activation.code : "--"}${typeof activation.message === "string" ? ` (${activation.message})` : ""}. The tenant is not routed.`
        : "Route activation is eligible, but this check never activates the route.",
    ].join("\n");
  }
  const DEPLOY_RETRY = "The server may already have recorded this, or part of it. Select the same button again without changing anything: it repeats the same request key, so the server records it at most once and finishes what it started. Changes require a new request. If you planned the request, use a new UUID and matching profile.";
  // invalid_input may also follow a recorded request, so the key is kept; but resending at once fails the same way.
  const DEPLOY_RETRY_AFTER_FIX = "Resending does not help until the cause is fixed. \"tenant capacity reached\" means the server already holds 1,024 tenant records; deleted tenants still count, so deleting one does not free a slot: report it to the server operator. This page keeps the request key: once the cause is fixed, select the same button again without changing the form. That repeats the same request key, so the request is recorded at most once and the server finishes what it started. Changes require a new request (a new UUID and matching profile for a planned request); the earlier one then stays listed under Load operations, reserving nothing.";
  const OPERATION_ID = /^[0-9a-f]{32}$/;
  function deploymentListPath(after = null, limit = DEPLOY_PAGE) {
    if (!Number.isInteger(limit) || limit < 1 || limit > 100) throw new Error("The page size must be 1 to 100.");
    if (after !== null && typeof after !== "string") throw new Error("The page position is not a valid continuation token. Select Load operations to start again.");
    return `${DEPLOY_OPERATIONS}?limit=${limit}${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
  }
  // Plain-language summary of what an operation asked for; server values are only ever shown as text.
  function deploymentRequest(kind, desired) {
    const d = object(desired) ? desired : {};
    if (kind === "create") return `Name ${typeof d.name === "string" ? d.name : "--"}; vector limit ${Number.isSafeInteger(d.max_vectors) ? d.max_vectors : "none"}`;
    if (kind === "set_readers") {
      const fleet = object(d.fleet) ? d.fleet : {};
      if (fleet.state === "absent") return "No reader replicas";
      if (fleet.state === "present") {
        const count = (value) => Number.isSafeInteger(value) && value >= 0 ? value : "?";
        return `${count(fleet.min_replicas)} to ${count(fleet.max_replicas)} reader replicas; reads go to ${deployLabel({ readers: "the readers", writer_only: "the writer only" }, fleet.read_routing)}`;
      }
      if (fleet.state !== undefined) return `Reader replicas: ${deployLabel({}, fleet.state)}`;
    }
    if (kind === "retire") return "Remove the route and stop the apps; all data is kept";
    if (kind === "migrate") return "Move the tenant to another writer";
    if (kind === "transfer") {
      const text = (value) => typeof value === "string" && value !== "" ? value : "--";
      const target = object(d.target) ? d.target : {};
      const ack = object(d.acknowledgement) ? d.acknowledgement : {};
      return `Hand the writer over to managed target ${text(target.target_id)}, accepting loss report ${text(ack.report_id)}; runs only from the command line`;
    }
    return "--";
  }
  function deploymentView(op) {
    const o = object(op) ? op : {};
    const observed = object(o.observed) ? o.observed : {};
    const text = (value) => typeof value === "string" && value ? value : "--";
    const steps = Number.isSafeInteger(observed.journal_steps)
      ? `${observed.journal_steps}${Number.isSafeInteger(observed.uncertain_steps) && observed.uncertain_steps > 0 ? ` (${observed.uncertain_steps} not confirmed)` : ""}`
      : "--";
    const facts = [
      ["Request", deploymentRequest(o.kind, o.desired)],
      ["Next step", text(o.next_step)],
      ["Requested", utcTime(o.created_unix_ms)],
      ["Operation ID", text(o.operation_id)],
      ["Tenant ID", text(o.tenant_id)],
      ["Recorded steps", steps],
    ];
    const receipt = typeof o.receipt_digest === "string" && /^[0-9a-f]{64}$/.test(o.receipt_digest) ? o.receipt_digest : null;
    if (o.kind === "create" && typeof o.request_digest === "string" && HEX64.test(o.request_digest)) {
      facts.push(["Request SHA-256 for operator approval", o.request_digest]);
    }
    if (receipt) facts.push(["Receipt (needed to retire this tenant)", receipt]);
    if (o.kind === "create") facts.push(...deploymentDedicatedFacts(o.dedicated_aca));
    return {
      headline: `${deployLabel(DEPLOY_KINDS, o.kind)}: ${deployLabel(DEPLOY_PHASES, o.phase)}`,
      facts,
      operation: typeof o.operation_id === "string" && OPERATION_ID.test(o.operation_id) ? o.operation_id : null,
      tenant: typeof o.tenant_id === "string" && OPERATION_ID.test(o.tenant_id) ? o.tenant_id : null,
      receipt,
      kind: typeof o.kind === "string" ? o.kind : null,
      phase: typeof o.phase === "string" ? o.phase : null,
      terminal: deploymentTerminal(o),
      reserved: observed.reserved === true,
      releasePending: deploymentReleasePending(o),
    };
  }
  // A repeated continuation token would keep returning the same page forever.
  function deploymentList(value, after = null) {
    if (!object(value) || !Array.isArray(value.operations) || !(value.next_after === null || typeof value.next_after === "string")
      || (after !== null && value.next_after !== null && value.next_after === after)) {
      throw new Error("The server sent an unexpected tenant deployment list.");
    }
    return { items: value.operations.map(deploymentView), next: value.next_after };
  }
  // Any 404 means the route is not offered here (an older server or the HA gateway).
  const deploymentBlocked = (error) => error?.status === 404 ? DEPLOY_BLOCKED.not_found
    : typeof error?.code === "string" && error.code !== "not_found" && Object.hasOwn(DEPLOY_BLOCKED, error.code) ? DEPLOY_BLOCKED[error.code] : "";
  // `hints` maps error codes to explanations; a caller that knows more (the release-recovery cancel) passes its own table.
  function deploymentExplain(error, hints = DEPLOY_HINTS) {
    const message = String(error?.message ?? error);
    const code = typeof error?.code === "string" ? error.code : "";
    const hint = code === "quota_exceeded" && error?.status === 409 ? "The writer's peak including revision overlap exceeds the current ACA headroom. Check the environment quota and app allowance."
      : code && code !== "not_found" && Object.hasOwn(hints, code) ? hints[code]
      : error?.status === 404 ? DEPLOY_BLOCKED.not_found
      : code ? "The dashboard has no explanation for this code. Select Load operations to see what is recorded; if it keeps failing, check the server log for this code."
      : "";
    const retry = error?.deployRetry !== true ? "" : code === "invalid_input" ? DEPLOY_RETRY_AFTER_FIX : DEPLOY_RETRY;
    return [message, hint, retry].filter(Boolean).join("\n");
  }

  // SHA-256 (FIPS 180-4) in plain JS: crypto.subtle only exists on HTTPS or localhost, and the
  // dashboard is also served over plain HTTP. Profiles are at most 1 MiB, so speed does not matter.
  const SHA_K = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);
  const SHA_H = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  // Lowercase hex SHA-256 of a string (as UTF-8) or of a Uint8Array.
  function sha256Hex(input) {
    const data = typeof input === "string" ? new TextEncoder().encode(input) : input;
    if (!(data instanceof Uint8Array)) throw new TypeError("sha256Hex needs a string or a Uint8Array");
    const length = data.length;
    const total = Math.ceil((length + 9) / 64) * 64;
    const block = new Uint8Array(total);
    block.set(data);
    block[length] = 0x80;
    const view = new DataView(block.buffer);
    view.setUint32(total - 8, Math.floor(length / 0x20000000));
    view.setUint32(total - 4, (length * 8) >>> 0);
    const h = Uint32Array.from(SHA_H);
    const w = new Uint32Array(64);
    const ror = (x, n) => (x >>> n) | (x << (32 - n));
    for (let offset = 0; offset < total; offset += 64) {
      for (let i = 0; i < 16; i++) w[i] = view.getUint32(offset + i * 4);
      for (let i = 16; i < 64; i++) {
        const s0 = ror(w[i - 15], 7) ^ ror(w[i - 15], 18) ^ (w[i - 15] >>> 3);
        const s1 = ror(w[i - 2], 17) ^ ror(w[i - 2], 19) ^ (w[i - 2] >>> 10);
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
      }
      let [a, b, c, d, e, f, g, k] = h;
      for (let i = 0; i < 64; i++) {
        const t1 = (k + (ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)) + ((e & f) ^ (~e & g)) + SHA_K[i] + w[i]) | 0;
        const t2 = ((ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
        k = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
      }
      h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += k;
    }
    return Array.from(h, (x) => x.toString(16).padStart(8, "0")).join("");
  }

  // ---- Building tenant deployment submissions (pure, so tests can check the exact bodies) ----
  const DEPLOY_SUBMIT = "/v1/admin/tenant-deployments";
  const DEPLOY_CONTENT_MAX = 1048576;
  const DEPLOY_LIST_MAX = 64;
  const U32_MAX = 4294967295;
  const HEX64 = /^[0-9a-f]{64}$/;
  const NO_EFFECT = "This only records the request on this server. Submission does not change Azure apps or routes.";
  const READERS_BLOCKED = "Production reader routing requires verified storage permissions and a healthy reader fleet (ITEM-008).";
  // Mirrors the server's text check: not empty, at most `max` UTF-8 bytes, no control characters.
  function deploymentText(value, label, max = 2048) {
    const text = typeof value === "string" ? value.trim() : "";
    if (text === "") throw new Error(`${label} is required; no request sent`);
    if (LONE_SURROGATE.test(text)) throw new Error(`${label} contains invalid Unicode; no request sent`);
    if (CONTROL.test(text)) throw new Error(`${label} must not contain tabs, line breaks or other control characters; no request sent`);
    const bytes = utf8Length(text);
    if (bytes > max) throw new Error(`${label} is ${bytes} bytes; at most ${max} are allowed. No request sent`);
    return text;
  }
  // One entry per line; blank lines are ignored and an empty box means an empty list.
  function deploymentLines(value, label) {
    const lines = String(value ?? "").split(/\r\n|\n|\r/).map((line) => line.trim()).filter(Boolean);
    if (lines.length > DEPLOY_LIST_MAX) throw new Error(`${label} has ${lines.length} lines; at most ${DEPLOY_LIST_MAX} are allowed. No request sent`);
    return lines.map((line, i) => deploymentText(line, `${label} line ${i + 1}`));
  }
  // The exact profile text the server stores, and the SHA-256 of its UTF-8 bytes.
  function deploymentContent(text, label) {
    if (typeof text !== "string" || text === "") throw new Error(`${label} is required: choose the file or paste its text; no request sent`);
    if (text.trim() === "") throw new Error(`${label} contains only spaces or blank lines: choose the file or paste its text; no request sent`);
    if (LONE_SURROGATE.test(text)) throw new Error(`${label} contains invalid Unicode; no request sent`);
    const bytes = new TextEncoder().encode(text);
    if (bytes.length > DEPLOY_CONTENT_MAX) throw new Error(`${label} is ${bytes.length} bytes; at most ${DEPLOY_CONTENT_MAX} (1 MiB) are allowed. No request sent`);
    return { text, bytes: bytes.length, digest: sha256Hex(bytes) };
  }
  // Each distinct text once: the server refuses repeated contents.
  const deploymentContents = (items) => [...new Map(items.map((item) => [item.digest, item.text])).values()];
  const contentLine = (label, item) => `${label}: ${item.bytes} bytes, SHA-256 ${item.digest}`;
  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  const ARCHIVE_LOCATION = ["account", "container", "coordination_container", "prefix"];
  const ARCHIVE_GUID = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
  const ARCHIVE_CLIENT_ID = new RegExp(`^${ARCHIVE_GUID}$`);
  const ARCHIVE_IDENTITY = new RegExp(`^/subscriptions/${ARCHIVE_GUID}/resourceGroups/([a-z0-9_.()-]{1,90})/providers/Microsoft\\.ManagedIdentity/userAssignedIdentities/[a-z0-9][a-z0-9_-]{2,127}$`, "i");
  const TD_REQUEST_UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
  // Matches Rust Operations::operation_id for the verified API actor.
  const deploymentPlannedOperation = (principal, requestId) => sha256Hex(`vlite.tenant-operation/1\0${principal}\0${requestId}`).slice(0, 32);
  const boundAppName = (operation, label) => `${label}-${sha256Hex(`vlite.app-name/1\0${operation}\0${label}`).slice(0, 16)}`;
  const archiveError = (reason) => new Error(`Archive target ${reason}; no request sent`);
  function archiveObject(value, fields, label) {
    if (!object(value)) throw archiveError(`${label} must be a JSON object`);
    if (Object.keys(value).some((key) => !fields.includes(key))) throw archiveError(`${label} has an unsupported field; use only ${fields.join(", ")}`);
  }
  function archiveLocation(value, label) {
    const { account, container, coordination_container, prefix } = value;
    const containerName = (name) => typeof name === "string" && /^[a-z0-9](?:[a-z0-9-]{1,61})[a-z0-9]$/.test(name) && !name.includes("--");
    if (typeof account !== "string" || !/^[a-z0-9]{3,24}$/.test(account)) throw archiveError(`${label} account must have 3 to 24 lowercase letters or digits`);
    if (!containerName(container)) throw archiveError(`${label} container must be a valid Azure container name (3 to 63 lowercase letters, digits or single hyphens)`);
    if (coordination_container !== undefined && (!containerName(coordination_container) || coordination_container === container)) {
      throw archiveError(`${label} coordination_container must be a valid, different Azure container name, or omitted`);
    }
    if (typeof prefix !== "string" || !/^[a-z0-9._/-]{1,200}$/.test(prefix) || !prefix.endsWith("/") ||
        prefix.slice(0, -1).split("/").some((part) => part === "" || part === "." || part === "..")) {
      throw archiveError(`${label} prefix must end in /, contain only lowercase letters, digits, '.', '_', '-' and '/', and have no empty, '.' or '..' segments (at most 200 characters)`);
    }
    return { account, container, ...(coordination_container === undefined ? {} : { coordination_container }), prefix };
  }
  // Only rebuild the non-secret ArchiveTarget wire fields. Never forward the pasted document.
  function deploymentArchiveTarget(input) {
    if (input === undefined || (typeof input === "string" && input.trim() === "")) return undefined;
    if (typeof input !== "string" || input.length > 16384) throw archiveError("binding must be JSON text of at most 16384 characters");
    let value;
    try { value = JSON.parse(input); }
    catch { throw archiveError("binding must be valid JSON"); }
    archiveObject(value, ["generation", ...ARCHIVE_LOCATION, "writer_identities", "deployment_id", "control_projection"], "binding");
    const { generation, deployment_id } = value;
    if (!Number.isInteger(generation) || generation < 1 || generation > 1000000) throw archiveError("generation must be an integer from 1 to 1000000");
    if (typeof deployment_id !== "string" || !/^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,63}$/.test(deployment_id) || deployment_id.endsWith(".")) {
      throw archiveError("deployment_id must be the DeploymentId (1 to 64 letters, digits, '_', '.' or '-', starting with a letter or digit and not ending in '.')");
    }
    const location = archiveLocation(value, "writer archive");
    if (!Array.isArray(value.writer_identities) || value.writer_identities.length < 1 || value.writer_identities.length > 16) {
      throw archiveError("writer_identities must list 1 to 16 user-assigned managed identities");
    }
    const resourceIds = new Set(), clientIds = new Set();
    const writer_identities = value.writer_identities.map((identity) => {
      archiveObject(identity, ["resource_id", "client_id"], "writer identity");
      const { resource_id, client_id } = identity;
      const match = typeof resource_id === "string" && ARCHIVE_IDENTITY.exec(resource_id);
      if (!match || match[1].endsWith(".") || typeof client_id !== "string" || !ARCHIVE_CLIENT_ID.test(client_id)) {
        throw archiveError("writer identities need a user-assigned managed identity ARM resource_id and a lowercase client_id GUID");
      }
      const id = resource_id.toLowerCase();
      if (resourceIds.has(id) || clientIds.has(client_id)) throw archiveError("writer identities must have distinct resource IDs and client IDs");
      resourceIds.add(id);
      clientIds.add(client_id);
      return { resource_id, client_id };
    });
    let projection;
    if (value.control_projection !== undefined) {
      archiveObject(value.control_projection, ARCHIVE_LOCATION, "control_projection");
      projection = archiveLocation(value.control_projection, "control_projection");
      const archiveContainers = [location.container, location.coordination_container];
      if (projection.account === location.account && [projection.container, projection.coordination_container].some((name) => name && archiveContainers.includes(name))) {
        throw archiveError("control_projection must not share either writer archive container in the same account");
      }
    }
    return { generation, ...location, writer_identities, deployment_id, ...(projection ? { control_projection: projection } : {}) };
  }
  function deploymentArchivePlan(key, principal, writer, archive, secrets) {
    const requestId = typeof key === "string" ? key.trim() : "";
    if (!archive) {
      if (requestId) throw archiveError("request UUID cannot be used without an archive target binding");
      return undefined;
    }
    if (!TD_REQUEST_UUID.test(requestId)) {
      throw archiveError("binding requires the lowercase v4 request UUID used to plan this writer");
    }
    if (!TD_PRINCIPAL.test(principal)) throw archiveError("binding requires a verified administrator identity");
    let profile;
    try { profile = JSON.parse(writer); }
    catch { throw archiveError("binding requires an encrypted writer profile in JSON"); }
    const encryption = profile?.seed_configuration?.encryption;
    if (encryption?.mode !== "secret_reference") {
      throw archiveError("binding requires an encrypted writer profile with seed encryption mode secret_reference");
    }
    const operation = deploymentPlannedOperation(principal, requestId);
    const reference = `s${sha256Hex(`vlite.seed-key/1\0${operation}`).slice(0, 16)}-g1@${operation}`;
    if (encryption.secretRef !== reference) throw archiveError("writer profile does not match the request UUID and signed-in administrator");
    if (secrets.filter((item) => item === reference).length !== 1) {
      throw archiveError("binding requires Secret versions to list the writer's seed key reference exactly once");
    }
    return { requestId, operation };
  }
  // Paired reader trust (ITEM-024/010): an opt-in on a planned encrypted create; the server pins and returns only the
  // PUBLIC reader verification bundle.
  const DEPLOY_READER_TRUST = "?reader_trust=true";
  const READER_TRUST_CONFIRM = "Request paired reader trust: the server pins and returns the PUBLIC reader verification bundle (the operator key and this tenant's validator key). This creates no reader, approval, activation or deployment.";
  const READER_TRUST_ZERO_CLIENT = "00000000-0000-0000-0000-000000000000";
  const READER_TRUST_KID = /^[a-z0-9_-]{1,64}$/;
  const READER_TRUST_KEY = /^[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]$/;
  function deploymentReaderTrustEligible(plan, archive) {
    const refuse = (reason) => new Error(`Paired reader trust ${reason}; no request sent`);
    if (!plan || !archive) throw refuse("needs a planned encrypted create: an archive target binding, its request UUID and the encrypted writer profile");
    if (!archive.control_projection) throw refuse("needs the binding's control_projection");
    const namespace = `tenants/${archive.deployment_id}/`;
    if (!archive.prefix.startsWith(namespace) || !archive.control_projection.prefix.startsWith(namespace)) {
      throw refuse(`needs the archive and control_projection prefixes under ${namespace} (exact case, whole segment)`);
    }
    if (archive.writer_identities.some((identity) => identity.client_id === READER_TRUST_ZERO_CLIENT)) {
      throw refuse("needs each writer identity's real client_id, not the zero GUID");
    }
  }
  const exact = (item, keys) => object(item) && Object.keys(item).length === keys.length && keys.every((key) => Object.hasOwn(item, key));
  function reviewCandidate(op, steps) {
    const seen = op?.observed;
    return op?.kind === "create" && op.phase === "reserved" && op.receipt_digest === null
      && typeof op.tenant_id === "string" && OPERATION_ID.test(op.tenant_id)
      && typeof op.request_digest === "string" && HEX64.test(op.request_digest)
      && seen?.reserved === true && seen.terminal === false && seen.routed === false
      && seen.release_pending === false && seen.cancellation_requested === false
      && seen.journal_steps === steps && seen.uncertain_steps === 0 && deliveryState(op).delivery?.acknowledged === true;
  }
  function seedReviewText(value, selected) {
    const op = value?.operation, review = value?.seed_review;
    const report = review?.report, ack = review?.acknowledgement, head = report?.archived;
    const valid = (value, pattern) => typeof value === "string" && pattern.test(value);
    if (!reviewCandidate(op, 2) || op.operation_id !== selected.operation_id || op.tenant_id !== selected.tenant_id
      || op.request_digest !== selected.request_digest || !exact(review, ["report", "acknowledgement"])
      || !exact(report, ["report_id", "scope_id", "lineage", "epoch", "revision", "phase", "writer_id_prefix", "archived",
        "archived_unix_ms", "archive_status", "observation", "loss"])
      || report.scope_id !== op.tenant_id || report.epoch !== "1" || report.phase !== "serving"
      || !valid(report.report_id, HEX64) || !valid(report.revision, OPERATION_ID) || !valid(report.lineage, /^[0-9a-f]{16}$/)
      || !valid(report.writer_id_prefix, /^[0-9a-f]{8}$/) || report.archived_unix_ms !== null || report.archive_status !== null
      || report.observation !== null || !exact(report.loss, ["kind"]) || report.loss.kind !== "unknown"
      || !exact(head, ["epoch", "set_id", "manifest_sha256", "index_sha256", "sequence", "chain_sha256"])
      || head.epoch !== report.epoch || head.index_sha256 !== null || !valid(head.set_id, /^\d{8}T\d{6}Z-[0-9a-f]{16}$/)
      || !valid(head.manifest_sha256, HEX64) || !valid(head.chain_sha256, HEX64)
      || !valid(head.sequence, /^(0|[1-9]\d{0,19})$/) || BigInt(head.sequence) > U64_MAX
      || !exact(ack, ["report_id", "expected_epoch", "expected_revision"]) || ack.report_id !== report.report_id
      || ack.expected_epoch !== report.epoch || ack.expected_revision !== report.revision) {
      throw new Error("The server did not return a matching seed loss report. Check status before reviewing again.");
    }
    return [
      "Possible data loss: unknown. There is no independent source observation. This does not mean zero loss.",
      `Tenant ${report.scope_id} · Lineage ${report.lineage} · Writer prefix ${report.writer_id_prefix}`,
      `Archived sequence: ${head.sequence} · Set: ${head.set_id}`,
      `Manifest SHA-256: ${head.manifest_sha256}`, `Chain SHA-256: ${head.chain_sha256}`,
      `Report ID: ${report.report_id}`, `Epoch: ${report.epoch} · Revision: ${report.revision}`,
      "Review only. No loss was accepted and no writer was transferred or deployed. Transfer requires a separate operator decision.",
    ].join("\n");
  }
  function writerReviewText(value, selected) {
    const op = value?.operation, review = value?.writer_review;
    const draft = review?.approval_draft, files = review?.projection_sha256;
    const paths = ["trust.json", "public-keys.json", "control-target.json", "archive-target.json", "archive-policy.json"];
    const app = draft?.app_resource_id, match = typeof app === "string" && TD_APP_ID.exec(app);
    const label = match && /^([a-z][a-z0-9-]{0,14})-[0-9a-f]{16}$/.exec(match[2])?.[1];
    const listed = (resources) => Array.isArray(resources) && resources.some((id) => typeof id === "string" && id.toLowerCase() === app.toLowerCase());
    const digest = (v) => typeof v === "string" && HEX64.test(v);
    if (!exact(value, ["operation", "writer_review"]) || !reviewCandidate(op, 3)
      || op.operation_id !== selected.operation_id || op.tenant_id !== selected.tenant_id || op.request_digest !== selected.request_digest
      || !exact(review, ["epoch", "deployable", "authority_revision", "approval_draft", "projection_sha256"])
      || review.epoch !== 2 || review.deployable !== false
      || typeof review.authority_revision !== "string" || !OPERATION_ID.test(review.authority_revision)
      || !exact(draft, ["app_resource_id", "config_digest", "receipt", "binding_sha256"])
      || !label || label.endsWith("-") || label.includes("--") || match[1].endsWith(".")
      || match[2] !== boundAppName(op.operation_id, label)
      || !listed(selected.desired?.resources) || !listed(op.desired?.resources)
      || ![draft.config_digest, draft.receipt, draft.binding_sha256].every(digest)
      || !exact(files, paths) || !paths.every((path) => digest(files[path]))) {
      throw new Error("The server did not return a matching writer configuration. Check status before reviewing again.");
    }
    return [
      `Tenant ${op.tenant_id} · Epoch 2 · Unclaimed writer · Revision ${review.authority_revision}`,
      `Reserved app: ${app}`, `Transfer receipt: ${draft.receipt}`, `Configuration SHA-256: ${draft.config_digest}`,
      `Review binding SHA-256: ${draft.binding_sha256}`, "Projected files (SHA-256):",
      ...paths.map((path) => `${path}: ${files[path]}`),
      "Preview only. Compare these values with the operator's writer plan. This does not approve, deploy or route the writer.",
    ].join("\n");
  }
  function matchingSizing(value, selected, field, fields) {
    const op = value?.operation, review = value?.[field];
    return exact(value, ["operation", field]) && reviewCandidate(op, 3)
      && op.operation_id === selected.operation_id && op.tenant_id === selected.tenant_id && op.request_digest === selected.request_digest
      && exact(review, ["epoch", "qualified", "deployable", "authority_revision", "approval_sha256", ...fields])
      && review.epoch === 2 && review.qualified === false && review.deployable === false
      && typeof review.authority_revision === "string" && OPERATION_ID.test(review.authority_revision)
      && typeof review.approval_sha256 === "string" && HEX64.test(review.approval_sha256);
  }
  function computeReviewText(value, selected) {
    const review = value?.compute_review, peak = review?.peak;
    if (!matchingSizing(value, selected, "compute_review", ["peak"])
      || !exact(peak, ["apps", "cores_milli", "memory_mib"]) || peak.apps !== 1
      || ![500, 1000, 2000, 4000].includes(peak.cores_milli) || peak.memory_mib !== peak.cores_milli * 2048 / 1000) {
      throw new Error("The server did not return matching writer compute requirements. Check status before reviewing again.");
    }
    return [
      `Tenant ${selected.tenant_id} · Epoch 2 · Unclaimed writer · Revision ${review.authority_revision}`,
      `Peak including revision overlap: 1 app, ${peak.cores_milli} millicores and ${peak.memory_mib} MiB`,
      `Configuration approval SHA-256: ${review.approval_sha256}`,
      "The peak fit the environment quota and operator budget at the time of the check. No quota was reserved. Storage is not qualified and no writer was deployed.",
    ].join("\n");
  }
  function capacityReviewText(value, selected) {
    const op = value?.operation, review = value?.capacity_review;
    const positive = (n) => Number.isSafeInteger(n) && n > 0;
    const peak = (item) => exact(item, ["additional_bytes", "additional_inodes"])
      && positive(item.additional_bytes) && positive(item.additional_inodes);
    if (!matchingSizing(value, selected, "capacity_review", ["emptydir_allowance_bytes", "restore_floor_bytes",
        "writer_floor_bytes", "minimum_budget_bytes", "before_download", "before_claim"])
      || ![review.restore_floor_bytes, review.writer_floor_bytes, review.minimum_budget_bytes, review.emptydir_allowance_bytes].every(positive)
      || review.restore_floor_bytes > review.writer_floor_bytes || review.writer_floor_bytes > review.minimum_budget_bytes
      || review.minimum_budget_bytes > review.emptydir_allowance_bytes
      || !peak(review.before_download) || !peak(review.before_claim)
      || review.before_download.additional_bytes > review.emptydir_allowance_bytes
      || review.before_claim.additional_bytes > review.before_download.additional_bytes
      || review.before_claim.additional_inodes > review.before_download.additional_inodes) {
      throw new Error("The server did not return matching writer storage requirements. Check status before reviewing again.");
    }
    const space = (item) => `${item.additional_bytes} bytes and ${item.additional_inodes} inodes`;
    return [
      `Tenant ${op.tenant_id} · Epoch 2 · Unclaimed writer · Revision ${review.authority_revision}`,
      `Minimum storage budget including restart: ${review.minimum_budget_bytes} bytes`,
      `Documented replica allowance: ${review.emptydir_allowance_bytes} bytes, shared with the container`,
      `Restore minimum: ${review.restore_floor_bytes} bytes · Initial writer minimum: ${review.writer_floor_bytes} bytes`,
      `Additional space before download: ${space(review.before_download)}`,
      `Additional space before claim: ${space(review.before_claim)}`,
      `Configuration approval SHA-256: ${review.approval_sha256}`,
      "Estimate only. This does not measure free space, qualify storage or deploy the writer.",
    ].join("\n");
  }
  // A matching terminal replay carries no bundle. A reserved Create must include both public keys.
  function deploymentPairedReceipt(value, request) {
    const op = value?.operation;
    const observed = op?.observed;
    if (!object(op) || op.kind !== "create" || typeof op.tenant_id !== "string" || !OPERATION_ID.test(op.tenant_id)
      || typeof op.request_digest !== "string" || !HEX64.test(op.request_digest) || !object(observed)) return null;
    // The operation ID binds the principal and UUID, not the writer inputs. Compare the redacted receipt in request order.
    const matches = (actual, expected) => {
      if (Array.isArray(expected)) return Array.isArray(actual) && actual.length === expected.length && expected.every((v, i) => matches(actual[i], v));
      if (!object(expected)) return actual === expected;
      const keys = Object.keys(expected);
      return exact(actual, keys) && keys.every((key) => matches(actual[key], expected[key]));
    };
    if (!matches(op.desired, { ...request, secret_versions: request.secret_versions.length })) return null;
    if (observed.terminal === true) {
      return exact(value, ["duplicate", "operation"]) && value.duplicate === true && ["cancelled", "succeeded"].includes(op.phase)
        ? { bundle: null } : null;
    }
    if (!exact(value, ["duplicate", "operation", "reader_trust"]) || typeof value.duplicate !== "boolean"
      || op.phase !== "reserved" || op.receipt_digest !== null
      || observed.reserved !== true || observed.routed !== false || observed.terminal !== false
      || observed.cancellation_requested !== false || observed.release_pending !== false || observed.uncertain_steps !== 0) return null;
    const trust = value.reader_trust;
    if (!exact(trust, ["schema_version", "delivery_generation", "keys"]) || trust.schema_version !== 1
      || !Number.isSafeInteger(trust.delivery_generation) || trust.delivery_generation < 1
      || !Array.isArray(trust.keys) || trust.keys.length !== 2) return null;
    const keys = trust.keys.map((key) => (exact(key, ["kid", "public_key"]) && typeof key.kid === "string" && READER_TRUST_KID.test(key.kid)
      && typeof key.public_key === "string" && READER_TRUST_KEY.test(key.public_key) ? { kid: key.kid, public_key: key.public_key } : null));
    const [operator, validator] = keys;
    if (!operator || !validator || operator.kid.startsWith("validator-") || validator.kid !== `validator-${op.tenant_id}`
      || operator.public_key === validator.public_key) return null;
    return { bundle: { schema_version: 1, delivery_generation: trust.delivery_generation, keys } };
  }
  function deploymentCreateSubmission(form) {
    const name = tenantName(form?.name);
    const limit = maxVectors(form?.maxVectors ?? "");
    if (limit === 0) throw new Error("Vector limit must be blank (no limit) or a whole number above 0; no request sent");
    const writer = deploymentContent(form?.writer, "Writer profile");
    const initialization = deploymentContent(form?.initialization, "Initialization settings");
    const resources = deploymentLines(form?.resources, "Azure resources");
    const secrets = deploymentLines(form?.secrets, "Secret versions");
    const archive = deploymentArchiveTarget(form?.archiveTarget);
    const plan = deploymentArchivePlan(form?.archiveRequestId, form?.principal, writer.text, archive, secrets);
    const readerTrust = form?.readerTrust === true;
    if (readerTrust) deploymentReaderTrustEligible(plan, archive);
    const request = {
      kind: "create", name, ...(limit === null ? {} : { max_vectors: limit }),
      writer_profile: writer.digest, initialization: initialization.digest, resources, secret_versions: secrets,
      ...(archive ? { archive_target: archive } : {}),
    };
    return {
      path: readerTrust ? `${DEPLOY_SUBMIT}${DEPLOY_READER_TRUST}` : DEPLOY_SUBMIT, request, contents: deploymentContents([writer, initialization]),
      ...(plan ? { plan } : {}),
      ...(readerTrust ? { readerTrust } : {}),
      confirm: [
        `Record a request to create tenant "${name}" (vector limit ${limit === null ? "none" : limit})?`,
        "The server adds the tenant now under a new random ID, with no route, and reserves it for this request. Each new Create request adds another tenant record now, which counts toward the tenant limit and stays even if the request is later cancelled.",
        "Submission does not issue credentials, deploy a writer or activate a route.",
        ...(archive ? [
          `Bind deployment ${archive.deployment_id} to archive generation ${archive.generation}: ${archive.account}/${archive.container}/${archive.prefix}`,
          archive.control_projection
            ? `Reader control projection: ${archive.control_projection.account}/${archive.control_projection.container}/${archive.control_projection.prefix}`
            : "No reader control projection will be bound.",
          "If configured, the server can publish the encrypted seed for this installer. Retry the same request unchanged if publication is interrupted. The binding does not verify access or approve readers.",
        ] : []),
        ...(readerTrust ? [READER_TRUST_CONFIRM] : []),
        contentLine("Writer profile", writer),
        contentLine("Initialization settings", initialization),
        `${plural(resources.length, "Azure resource", "Azure resources")} and ${plural(secrets.length, "secret version", "secret versions")} listed.`,
        "Cancellation can leave the reservation in place if writer delivery has started.",
      ].join("\n"),
    };
  }
  function replicas(value, label, min) {
    const text = typeof value === "string" ? value.trim() : String(value ?? "");
    if (!/^[0-9]+$/.test(text) || Number(text) < min || Number(text) > U32_MAX) throw new Error(`${label} must be a whole number from ${min} to ${U32_MAX}; no request sent`);
    return Number(text);
  }
  const TD_APP_ID = new RegExp(`^/subscriptions/${ARCHIVE_GUID}/resourceGroups/([a-z0-9_.()-]{1,90})/providers/Microsoft\\.App/containerApps/([^/]+)$`, "i");
  function deploymentReadersPlan(requestId, principal, origin = "") {
    if (origin !== "" && (typeof origin !== "string" || !OPERATION_ID.test(origin))) {
      throw new Error("Original reader creation operation ID must be 32 lowercase hexadecimal characters; no request sent");
    }
    if (origin && !requestId) throw new Error("Scaling an existing reader requires a new request UUID; no request sent");
    if (requestId === undefined || requestId === "") return undefined;
    if (typeof requestId !== "string" || requestId.length !== 36 || !TD_REQUEST_UUID.test(requestId)) {
      throw new Error("Planned reader request UUID must be a lowercase v4 UUID; no request sent");
    }
    if (!TD_PRINCIPAL.test(principal)) throw new Error("A planned reader request requires a verified administrator identity; no request sent");
    const operation = deploymentPlannedOperation(principal, requestId);
    if (origin === operation) throw new Error("Scaling an existing reader requires a new request UUID; no request sent");
    // Rust aca::bound_app_name with the reader label.
    const appName = boundAppName(origin || operation, "reader");
    return { requestId, operation, appName, origin };
  }
  function plannedReaderApp(profile, plan) {
    const id = profile?.reader_app_id;
    const match = typeof id === "string" && TD_APP_ID.exec(id);
    const owned = Array.isArray(profile?.resources) ? profile.resources.filter((resource) => resource?.ownership === "owned") : [];
    return match && !match[1].endsWith(".") && match[2] === plan.appName && owned.length === 1 && owned[0].id === id ? owned[0] : null;
  }
  function deploymentCheckReaderPlan(reader, plan) {
    let profile;
    try { profile = JSON.parse(reader); }
    catch { throw new Error("A planned reader request requires a reader profile in JSON; no request sent"); }
    if (!plannedReaderApp(profile, plan)) {
      const source = plan.origin ? "the original creation operation" : "this UUID and signed-in administrator";
      throw new Error(`Reader profile must name ${plan.appName} as its owned reader app for ${source}; no request sent`);
    }
  }
  function deploymentReadersSubmission(form) {
    const tenant = tenantId(form?.tenant);
    const path = `/v1/admin/tenant-deployments/${tenant}/readers`;
    const withdraw = "Cancel on this operation withdraws the request while it is still waiting.";
    if (form?.mode === "absent") {
      return {
        path, request: { kind: "set_readers", tenant_id: tenant, fleet: { state: "absent" } }, contents: [],
        confirm: [`Record a request to remove all reader replicas from tenant ${tenant}?`, NO_EFFECT, withdraw].join("\n"),
      };
    }
    if (form?.mode !== "present") throw new Error("Choose whether the tenant should have reader replicas; no request sent");
    const plan = deploymentReadersPlan(form?.readersRequestId, form?.principal, form?.readerOrigin);
    const min = replicas(form?.min, "Minimum readers", 0);
    const max = replicas(form?.max, "Maximum readers", 1);
    if (min > max) throw new Error("Minimum readers must not be more than maximum readers; no request sent");
    const routing = form?.routing ?? "writer_only";
    if (routing !== "writer_only" && routing !== "readers") throw new Error("Choose where reads go; no request sent");
    const reader = deploymentContent(form?.reader, "Reader profile");
    const scaling = deploymentContent(form?.scaling, "Scaling rule");
    if (plan) deploymentCheckReaderPlan(reader.text, plan);
    return {
      path,
      request: {
        kind: "set_readers", tenant_id: tenant,
        fleet: { state: "present", min_replicas: min, max_replicas: max, reader_profile: reader.digest, scaling_rule: scaling.digest, read_routing: routing },
      },
      contents: deploymentContents([reader, scaling]),
      ...(plan ? { plan } : {}),
      confirm: [
        `Record a request for ${min} to ${max} reader replicas on tenant ${tenant}, with reads going to ${routing === "readers" ? "the readers" : "the writer only"}?`,
        NO_EFFECT, READERS_BLOCKED,
        ...(plan ? [`Planned reader app: ${plan.appName} (operation ${plan.operation}). This does not approve readers or change routing.`] : []),
        contentLine("Reader profile", reader),
        contentLine("Scaling rule", scaling),
        withdraw,
      ].join("\n"),
    };
  }
  function firstReaderDocuments(value, id, tenant, body, plan) {
    const result = value?.reader_plan, submission = result?.submission, request = submission?.request;
    const fleet = request?.fleet, approval = result?.approval_draft?.approval, witness = result?.expected_writer_projection;
    const invalid = () => new Error("The server did not return a matching first reader plan. No documents were filled in.");
    if (value?.operation_id !== id || value.tenant_id !== tenant || result?.stage !== "reader_plan"
      || result.reader_operation_id !== plan.operation || submission?.idempotency_key !== plan.requestId
      || request?.kind !== "set_readers" || request.tenant_id !== tenant || fleet?.state !== "present"
      || fleet.read_routing !== "writer_only" || fleet.min_replicas !== body.min_replicas || fleet.max_replicas !== body.max_replicas
      || approval?.tenant_id !== tenant || approval.identity?.client_id !== body.identity.client_id
      || approval.identity?.resource_id !== body.identity.resource_id || approval.endpoint !== `https://${plan.appName}.internal.${body.environment_default_domain}`
      || witness?.role !== "writer" || typeof witness.deployment_id !== "string" || !witness.deployment_id
      || witness.deployment_id !== result.approval_draft.deployment_id
      || !Number.isSafeInteger(result.approval_draft.generation) || result.approval_draft.generation < 1
      || typeof witness.projection_sha256 !== "string" || !HEX64.test(witness.projection_sha256)
      || !Array.isArray(submission.contents) || submission.contents.length !== 2) throw invalid();
    const [reader, scaling] = submission.contents;
    if (typeof reader !== "string" || typeof scaling !== "string" || reader.includes("\r") || scaling.includes("\r")) throw invalid();
    let profile, rule, readerDigest, scalingDigest;
    try {
      readerDigest = deploymentContent(reader, "Reader profile").digest;
      scalingDigest = deploymentContent(scaling, "Scaling rule").digest;
      profile = JSON.parse(reader);
      rule = JSON.parse(scaling);
    }
    catch { throw invalid(); }
    const identity = plannedReaderApp(profile, plan)?.body?.identity;
    const storage = Array.isArray(profile?.files) ? profile.files.filter((file) => file?.kind === "storage_target") : [];
    if (profile?.schema !== "vlite.reader-profile/1-aca-internal" || profile.tenant_id !== tenant
      || profile.reader_app_id !== approval.reader_app_id || profile.endpoint !== approval.endpoint
      || identity?.type !== "UserAssigned" || !object(identity.userAssignedIdentities)
      || Object.keys(identity.userAssignedIdentities).length !== 1 || !Object.hasOwn(identity.userAssignedIdentities, body.identity.resource_id)
      || storage.length !== 2 || storage.some((file) => file.content?.client_id !== body.identity.client_id)
      || profile.files.find((file) => file?.kind === "reader_apply")?.content?.capacity_bytes !== body.capacity_bytes
      || rule?.schema !== "vlite.reader-scaling/1" || rule.reader_app_id !== profile.reader_app_id
      || rule.min_replicas !== body.min_replicas || rule.max_replicas !== body.max_replicas
      || fleet.reader_profile !== approval.reader_profile || fleet.scaling_rule !== approval.scaling_rule
      || readerDigest !== fleet.reader_profile || scalingDigest !== fleet.scaling_rule) throw invalid();
    return { reader, scaling, approval: { reader: body, reader_operation_id: plan.operation,
      writer_projection_sha256: witness.projection_sha256, approval_draft: result.approval_draft } };
  }
  // ---- Dedicated ACA create (ITEM-024/010): a single-use writer+reader slot the operator prepared for one administrator ----
  // GET /v1/capabilities lists the slots (dedicated_aca_profiles) only to that administrator on an enabled controller. Each names
  // its Create operation, its writer app, its separate reader app and the reader request that the controller records itself once
  // the writer's readiness is verified. The create body is only the slot, the tenant name and an optional lower vector limit.
  const DEDICATED_KEYS = ["profile_id", "label", "operation_id", "writer_app", "reader_app", "reader_operation_id", "max_vectors", "reader"];
  const DEDICATED_READER_KEYS = ["request_id", "identity", "environment_default_domain", "min_replicas", "max_replicas", "capacity_bytes"];
  const DEDICATED_ACA_KEYS = ["profile_id", "writer_app", "reader_app", "reader_operation_id", "min_replicas", "max_replicas", "capacity_bytes", "reader_recorded"];
  // A reader copy holds one database, so its capacity is at most the engine's MAX_DATABASE_BYTES.
  const READER_CAPACITY_MAX = 1073741824;
  const READER_DOMAIN = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.[a-z][a-z0-9]{0,62}\.azurecontainerapps\.io$/;
  const replicaCount = (n, min) => Number.isSafeInteger(n) && n >= min && n <= 16;
  const readerCapacity = (n) => Number.isSafeInteger(n) && n >= 1 && n <= READER_CAPACITY_MAX;
  // One slot exactly as listed and consistent with the signed-in administrator, or null.
  function dedicatedSlot(item, actor) {
    const reader = item?.reader, identity = reader?.identity;
    const group = typeof identity?.resource_id === "string" ? ARCHIVE_IDENTITY.exec(identity.resource_id) : null;
    if (!actor || !exact(item, DEDICATED_KEYS) || !exact(reader, DEDICATED_READER_KEYS) || !exact(identity, ["resource_id", "client_id"])
      || typeof item.profile_id !== "string" || !HEX64.test(item.profile_id)
      || typeof item.label !== "string" || item.label.trim() === "" || CONTROL.test(item.label) || LONE_SURROGATE.test(item.label)
      || typeof item.operation_id !== "string" || !OPERATION_ID.test(item.operation_id)
      || typeof reader.request_id !== "string" || !TD_REQUEST_UUID.test(reader.request_id)
      // Pinned to this administrator: the reader request is the account's own planned operation (Rust Operations::operation_id).
      || item.reader_operation_id !== deploymentPlannedOperation(actor, reader.request_id) || item.reader_operation_id === item.operation_id
      || item.writer_app !== boundAppName(item.operation_id, "writer") || item.reader_app !== boundAppName(item.reader_operation_id, "reader")
      || !(item.max_vectors === null || (Number.isSafeInteger(item.max_vectors) && item.max_vectors > 0))
      || !group || group[1].endsWith(".") || typeof identity.client_id !== "string" || !ARCHIVE_CLIENT_ID.test(identity.client_id)
      || identity.client_id === READER_TRUST_ZERO_CLIENT
      || typeof reader.environment_default_domain !== "string" || !READER_DOMAIN.test(reader.environment_default_domain)
      || !replicaCount(reader.min_replicas, 1) || !replicaCount(reader.max_replicas, reader.min_replicas) || !readerCapacity(reader.capacity_bytes)) return null;
    return {
      profile_id: item.profile_id, label: item.label, operation_id: item.operation_id, writer_app: item.writer_app, reader_app: item.reader_app,
      reader_operation_id: item.reader_operation_id, max_vectors: item.max_vectors,
      reader: { request_id: reader.request_id, identity: { resource_id: identity.resource_id, client_id: identity.client_id },
        environment_default_domain: reader.environment_default_domain, min_replicas: reader.min_replicas, max_replicas: reader.max_replicas,
        capacity_bytes: reader.capacity_bytes },
    };
  }
  // { configured, slots, invalid }: configured when the server lists slots at all; invalid counts entries not offered.
  function deploymentDedicatedProfiles(caps, principal) {
    const listed = object(caps) ? caps.dedicated_aca_profiles : undefined;
    if (listed === undefined || listed === null) return { configured: false, slots: [], invalid: 0 };
    if (!Array.isArray(listed)) return { configured: true, slots: [], invalid: 1 };
    const actor = typeof principal === "string" && TD_PRINCIPAL.test(principal) ? principal : null;
    const parsed = listed.map((item) => dedicatedSlot(item, actor));
    // A slot that repeats another one's slot ID, operation, app or reader request is ambiguous: neither is offered.
    const names = (slot) => [slot.profile_id, slot.operation_id, slot.reader_operation_id, slot.writer_app, slot.reader_app, slot.reader.request_id];
    const uses = new Map();
    for (const slot of parsed) if (slot) for (const name of names(slot)) uses.set(name, (uses.get(name) ?? 0) + 1);
    const slots = parsed.filter((slot) => slot && names(slot).every((name) => uses.get(name) === 1));
    return { configured: true, slots, invalid: listed.length - slots.length };
  }
  function deploymentDedicatedSlotFacts(slot) {
    const reader = slot.reader;
    return [
      ["Writer app", slot.writer_app],
      ["Reader app (separate)", slot.reader_app],
      ["Reader replicas", `${reader.min_replicas} to ${reader.max_replicas}`],
      ["Capacity per reader copy", `${reader.capacity_bytes} bytes`],
      ["Vector limit ceiling", slot.max_vectors === null ? "None: a blank limit means no limit" : `${slot.max_vectors} (used when the limit is blank)`],
      ["Create operation ID", slot.operation_id],
      ["Reader request operation ID", slot.reader_operation_id],
    ];
  }
  // Blank uses the slot's ceiling (or no limit when it has none); a typed limit may only lower it.
  function dedicatedLimit(value, ceiling) {
    const text = typeof value === "string" ? value.trim() : "";
    if (text === "") return null;
    const blank = ceiling === null ? "blank for no limit" : `blank for the slot's ceiling of ${ceiling}`;
    if (!/^[1-9][0-9]*$/.test(text)) throw new Error(`Vector limit must be a whole number above 0, or ${blank}; no request sent`);
    const limit = Number(text);
    if (!Number.isSafeInteger(limit)) throw new Error(`Vector limit must be at most ${Number.MAX_SAFE_INTEGER}; no request sent`);
    if (ceiling !== null && limit > ceiling) {
      throw new Error(`Vector limit ${limit} is above this slot's ceiling of ${ceiling}. Enter at most ${ceiling}, or leave it blank to use the ceiling; no request sent`);
    }
    return limit;
  }
  function deploymentDedicatedSubmission(slot, form) {
    const name = tenantName(form?.name);
    if (!name.trim()) throw new Error("Tenant name is required; no request sent");
    const limit = dedicatedLimit(form?.maxVectors, slot.max_vectors);
    const reader = slot.reader;
    return {
      path: DEPLOY_SUBMIT,
      body: { dedicated_profile: slot.profile_id, name, ...(limit === null ? {} : { max_vectors: limit }) },
      confirm: [
        `Create dedicated tenant "${name}" from slot "${slot.label}"?`,
        `Vector limit: ${limit !== null ? limit : slot.max_vectors !== null ? `${slot.max_vectors} (the slot's ceiling)` : "none (the slot sets no ceiling)"}.`,
        `Writer app: ${slot.writer_app} (its own Azure Container App).`,
        `Reader app: ${slot.reader_app} (a separate Azure Container App) with ${reader.min_replicas} to ${reader.max_replicas} replicas and ${reader.capacity_bytes} bytes per copy.`,
        `Operation ID: ${slot.operation_id}. Reader request: ${slot.reader_operation_id}.`,
        "This slot can be used once. If the answer is lost, select Create dedicated tenant again with the same slot, name and limit: the server returns the same operation and creates no second tenant. Another name or limit for a used slot is refused.",
        "This records the request: the server adds the tenant now, without a route. The controller records the separate reader request after the writer's readiness is verified. Starting either app and routing customers depend on separate checks, not on this request.",
      ].join("\n"),
    };
  }
  const dedicatedAcaMatches = (d, slot) => exact(d, DEDICATED_ACA_KEYS) && d.profile_id === slot.profile_id
    && d.writer_app === slot.writer_app && d.reader_app === slot.reader_app
    && d.reader_operation_id === slot.reader_operation_id && d.min_replicas === slot.reader.min_replicas
    && d.max_replicas === slot.reader.max_replicas && d.capacity_bytes === slot.reader.capacity_bytes && typeof d.reader_recorded === "boolean";
  // The answer's Create must be this slot's, with both apps, the reader request and settings, the name and the effective limit.
  function deploymentDedicatedReceipt(value, slot, body) {
    const op = value?.operation, desired = op?.desired;
    if (!object(value) || typeof value.duplicate !== "boolean" || !object(op) || op.operation_id !== slot.operation_id || op.kind !== "create"
      || typeof op.tenant_id !== "string" || !OPERATION_ID.test(op.tenant_id) || !object(desired) || desired.name !== body.name
      || !dedicatedAcaMatches(op.dedicated_aca, slot)) return null;
    const limit = body.max_vectors ?? slot.max_vectors;
    return (limit === null ? desired.max_vectors === undefined || desired.max_vectors === null : desired.max_vectors === limit) ? op : null;
  }
  function dedicatedAcaShape(d) {
    return exact(d, DEDICATED_ACA_KEYS) && typeof d.profile_id === "string" && HEX64.test(d.profile_id)
      && typeof d.writer_app === "string" && /^writer-[0-9a-f]{16}$/.test(d.writer_app)
      && typeof d.reader_app === "string" && /^reader-[0-9a-f]{16}$/.test(d.reader_app)
      && typeof d.reader_operation_id === "string" && OPERATION_ID.test(d.reader_operation_id)
      && replicaCount(d.min_replicas, 1) && replicaCount(d.max_replicas, d.min_replicas) && readerCapacity(d.capacity_bytes)
      && typeof d.reader_recorded === "boolean";
  }
  // Status facts of a dedicated Create. A recorded (or approved) reader request is not a running reader.
  function deploymentDedicatedFacts(d) {
    if (d === undefined || d === null) return [];
    if (!dedicatedAcaShape(d)) return [["Dedicated apps", "Unrecognized (the server sent unexpected details)"]];
    return [
      ["Dedicated apps", `Writer ${d.writer_app}; reader ${d.reader_app} (a separate app)`],
      ["Planned reader replicas", `${d.min_replicas} to ${d.max_replicas}; ${d.capacity_bytes} bytes per copy`],
      ["Reader request", d.reader_recorded
        ? `Recorded (operation ${d.reader_operation_id}). Recorded or approved does not mean the reader app runs or serves.`
        : `Not recorded yet (operation ${d.reader_operation_id}). The controller records it after the writer's readiness is verified.`],
    ];
  }
  function deploymentDedicatedRecorded(value, op) {
    const d = op.dedicated_aca, limit = op.desired.max_vectors;
    return [
      value.duplicate === true
        ? "Already recorded earlier with this slot, name and limit: the server returned the same operation and created no second tenant."
        : "Recorded. The server added the tenant now, without a route.",
      `${deploymentView(op).headline} · Tenant ID ${op.tenant_id} · Operation ID ${op.operation_id}`,
      `Writer app ${d.writer_app}; reader app ${d.reader_app} (a separate app) with ${d.min_replicas} to ${d.max_replicas} replicas.`,
      `Vector limit: ${Number.isSafeInteger(limit) ? limit : "none"}.`,
      d.reader_recorded
        ? `Reader request ${d.reader_operation_id} is recorded. Recorded or approved does not mean the reader app runs or serves.`
        : `Reader request ${d.reader_operation_id} is not recorded yet; the controller records it after the writer's readiness is verified.`,
      "This request did not launch either app or route traffic. Starting each app and routing customers depend on separate checks.",
      "This create is now selected under Dedicated ACA provisioning (Check or cancel an operation) for the first key, writer readiness and the reader review.",
      `Next step: ${typeof op.next_step === "string" ? op.next_step : "--"}`,
    ].join("\n");
  }
  const DEDICATED_HINTS = {
    operation_request_conflict: "This slot was already used with a different tenant name or vector limit. A slot creates one tenant only, so nothing new was recorded. Under Dedicated ACA provisioning, select Load operations to find that tenant, or ask the server operator for a new slot.",
  };
  const DEDICATED_RETRY = "The outcome is unknown: the server may already have recorded it. Select Create dedicated tenant again without changing the slot, name or limit. The slot always names the same operation, so the server returns it and creates no second tenant.";
  const DEDICATED_RETRY_AFTER_FIX = "Sending it again fails the same way until the cause is fixed (for \"tenant capacity reached\", report it to the server operator). Then select Create dedicated tenant again without changing the slot, name or limit: the server returns the same operation and creates no second tenant.";
  // A request that was sent (dedicatedSent) and may be recorded says how to repeat exactly it; the slot is its idempotency.
  function deploymentDedicatedExplain(error) {
    const text = deploymentExplain(error, { ...DEPLOY_HINTS, ...DEDICATED_HINTS });
    if (error?.dedicatedSent !== true || !deploymentRetryable(error)) return text;
    return `${text}\n${error.code === "invalid_input" ? DEDICATED_RETRY_AFTER_FIX : DEDICATED_RETRY}`;
  }
  function deploymentRetireSubmission(form) {
    const tenant = tenantId(form?.tenant);
    const receipt = typeof form?.receipt === "string" ? form.receipt.trim().toLowerCase() : "";
    if (!HEX64.test(receipt)) throw new Error("Receipt must be the 64-character receipt shown on the tenant's latest finished operation; no request sent");
    const reason = deploymentText(form?.reason, "Reason", 512);
    return {
      path: `/v1/admin/tenant-deployments/${tenant}/retire`,
      request: { kind: "retire", tenant_id: tenant, expected_receipt: receipt, reason, data_disposition: "retain" },
      contents: [],
      confirm: [
        `Record a request to retire tenant ${tenant}?`,
        "When it runs, retiring removes the tenant's route and stops its apps. All data is kept.",
        NO_EFFECT,
        `Reason: ${reason}`,
        "Cancel on this operation withdraws the request while it is still waiting.",
      ].join("\n"),
    };
  }
  const deploymentTerminal = (op) => object(op) && (["succeeded", "cancelled", "retired"].includes(op.phase) || op.observed?.terminal === true);
  // Cancel seals the outcome first and then releases the tenant; if the release failed, an exact resend of
  // that same cancel (same key and body, same signed-in account) or a new cancel quoting the current status finishes it.
  // The server's observed.release_pending decides when present (it also checks the cancel was requested and no receipt
  // exists); any non-boolean value fails closed. Only an older server that omits it falls back to `reserved`.
  const deploymentReleasePending = (op) => object(op) && op.phase === "cancelled" && object(op.observed)
    && ("release_pending" in op.observed ? op.observed.release_pending === true : op.observed.reserved === true);
  // The cancel body quotes the tokens from the status just read, so a change in between is refused, not overridden.
  function deploymentCancelRequest(op, key) {
    if (!object(op) || typeof op.operation_id !== "string" || !OPERATION_ID.test(op.operation_id)
      || !Number.isSafeInteger(op.operation_generation) || !Number.isSafeInteger(op.lifecycle_generation)) {
      throw new Error("The server sent an unexpected operation status. Select Check status to read it again; nothing was sent.");
    }
    return {
      path: `/v1/admin/tenant-deployment-operations/${op.operation_id}/cancel`,
      body: {
        idempotency_key: key,
        expected_operation_generation: op.operation_generation,
        expected_lifecycle_generation: op.lifecycle_generation,
        ...(typeof op.receipt_digest === "string" ? { expected_receipt: op.receipt_digest } : {}),
      },
    };
  }
  // DD-002 first-credential delivery for a reserved create. The grant mirrors the server's candidate rules
  // (credentials::candidate_grant): the candidate always covers every collection of the tenant, so only its name,
  // operations, graphs and expiry are chosen here.
  const DELIVERY_OPS = ["read", "search", "search_build", "write", "import", "index", "collections", "diagnostics", "backup", "graph_read", "graph_write"];
  const DELIVERY_GRAPH = /^[a-z][a-z0-9_-]{0,27}$/;
  const DELIVERY_CREDENTIAL = /^[A-Za-z0-9._-]{1,128}$/;
  function deliveryGrant(input, now) {
    const name = typeof input?.name === "string" ? input.name.trim() : "";
    if (!name || utf8Length(name) > 64 || /[\u0000-\u001f\u007f-\u009f]/.test(name)) throw new Error("Credential name is required: up to 64 characters (accented letters count as more than one), no control characters. Nothing was sent.");
    const chosen = Array.isArray(input?.operations) ? input.operations : [];
    if (chosen.some((op) => !DELIVERY_OPS.includes(op))) throw new Error("An unknown operation was chosen. Nothing was sent.");
    const operations = DELIVERY_OPS.filter((op) => chosen.includes(op));
    if (!operations.length) throw new Error("Choose at least one operation the credential may use. Nothing was sent.");
    const graphs = String(input?.graphs ?? "").split(/[,\n]/).map((g) => g.trim()).filter(Boolean);
    const graphOps = operations.includes("graph_read") || operations.includes("graph_write");
    if (graphOps && !graphs.length) throw new Error("Graph read or Graph write needs graph names (or * for all of the tenant's graphs). Nothing was sent.");
    if (!graphOps && graphs.length) throw new Error("Graph names apply only with Graph read or Graph write; clear them or choose one of those. Nothing was sent.");
    if (graphs.length && !(graphs.length === 1 && graphs[0] === "*")
      && (graphs.length > 64 || new Set(graphs).size !== graphs.length || !graphs.every((g) => DELIVERY_GRAPH.test(g)))) {
      throw new Error("Graphs must be * alone, or up to 64 different names: lowercase letter first, then lowercase letters, digits, _ or -, at most 28 characters. Nothing was sent.");
    }
    const days = String(input?.days ?? "").trim();
    if (!/^[0-9]+$/.test(days) || Number(days) < 1 || Number(days) > 365) throw new Error("Expiry must be 1 to 365 days; the credential always expires. Nothing was sent.");
    if (!Number.isSafeInteger(now)) throw new Error("The page clock is unavailable. Nothing was sent.");
    return { name, operations, ...(graphs.length ? { graphs } : {}), expires_unix_ms: now + Number(days) * 86400000 };
  }
  // Where delivery stands for an operation, from its status only. `delivery` is the recorded candidate (or null);
  // `open` says whether the server could accept a delivery action at all, and `reason` why not.
  function deliveryState(op) {
    const o = object(op) ? op : {};
    const observed = object(o.observed) ? o.observed : {};
    const raw = observed.credential_delivery;
    const delivery = object(raw) && Number.isSafeInteger(raw.generation) && raw.generation > 0 && typeof raw.credential_id === "string"
      && DELIVERY_CREDENTIAL.test(raw.credential_id) && typeof raw.acknowledged === "boolean"
      ? { generation: raw.generation, credentialId: raw.credential_id, acknowledged: raw.acknowledged } : null;
    const reason = o.kind !== "create" ? "Credential delivery is only for create operations."
      : deploymentTerminal(o) ? "This operation has ended, so no credential can be delivered for it."
      : observed.cancellation_requested === true ? "Cancellation was requested for this operation, so no credential can be delivered for it."
      : typeof o.receipt_digest === "string" ? "This create already activated its route, so its delivery is closed."
      : observed.reserved !== true ? "This create does not hold its tenant's reservation, so no credential can be delivered for it."
      : raw !== null && raw !== undefined && delivery === null ? "The server sent an unexpected delivery record. Select Check status to read it again."
      : "";
    return { open: reason === "", reason, delivery };
  }
  // Absence means unavailable (including old servers). Only an explicit null offers initial issuance.
  function applicationState(op) {
    const seen = op?.observed, key = seen?.application_key;
    if (op?.kind !== "create" || op.phase !== "succeeded" || !OPERATION_ID.test(op.tenant_id ?? "")
      || !/^[0-9a-f]{64}$/.test(op.receipt_digest ?? "") || seen?.routed !== true || seen.reserved !== false
      || seen.terminal !== true || seen.release_pending !== false || seen.cancellation_requested !== false
      || !deliveryState(op).delivery?.acknowledged) return null;
    if (key === null) return { delivery: null };
    if (!object(key) || !Number.isSafeInteger(key.generation) || key.generation <= 0
      || typeof key.credential_id !== "string" || !/^[a-z2-7]{12}$/.test(key.credential_id)
      || key.credential_id === seen.credential_delivery.credential_id) return null;
    return { delivery: { generation: key.generation, credentialId: key.credential_id } };
  }
  // The body quotes the status just read (stale generations are refused) and only the fields the action takes.
  function deliveryRequest(op, key, action, { grant, delivery } = {}) {
    if (!object(op) || typeof op.operation_id !== "string" || !OPERATION_ID.test(op.operation_id)
      || !Number.isSafeInteger(op.operation_generation) || !Number.isSafeInteger(op.lifecycle_generation)) {
      throw new Error("The server sent an unexpected operation status. Select Check status to read it again; nothing was sent.");
    }
    if (!["issue-credentials", "acknowledge-delivery", "replace-credentials", "issue-application-key", "replace-application-key"].includes(action)) throw new Error(`Unknown delivery action ${action}.`);
    const application = action.endsWith("-application-key");
    const quoted = !action.startsWith("issue-");
    if (application && !applicationState(op)) throw new Error("Check the status of the activated Create. Nothing was sent.");
    if (quoted && !(object(delivery) && Number.isSafeInteger(delivery.generation) && delivery.generation > 0 && DELIVERY_CREDENTIAL.test(delivery.credentialId ?? ""))) {
      throw new Error("No recorded candidate to quote. Select Check status; nothing was sent.");
    }
    if (action !== "acknowledge-delivery" && !object(grant)) throw new Error("No grant to send. Nothing was sent.");
    return {
      path: `/v1/admin/tenant-deployment-operations/${op.operation_id}/${action}`,
      body: {
        idempotency_key: key,
        expected_operation_generation: op.operation_generation,
        expected_lifecycle_generation: op.lifecycle_generation,
        ...(application ? { expected_receipt: op.receipt_digest } : {}),
        ...(quoted ? { delivery_generation: delivery.generation, credential_id: delivery.credentialId } : {}),
        ...(action !== "acknowledge-delivery" ? { grant } : {}),
        ...(action.startsWith("replace-") ? { ack_irreversible: true } : {}),
      },
    };
  }
  const deliveryGrantText = (grant) => `name "${grant.name}"; operations ${grant.operations.join(", ")}${grant.graphs ? `; graphs ${grant.graphs.join(", ")}` : ""}; expires ${utcTime(grant.expires_unix_ms)}; every collection of the tenant`;
  // Masked like the API keys panel: the credential ID prefix stays readable, the secret part never is.
  function deliveryMask(token) {
    if (typeof token !== "string" || !token) return "";
    const match = /^(vlk_[a-z2-7]{12}_)(.+)$/.exec(token);
    return match ? `${match[1]}${"\u2022".repeat(12)} (${match[2].length}-character secret hidden)` : `${"\u2022".repeat(12)} (${token.length}-character secret hidden)`;
  }
  // Whether a delivery answer names exactly the candidate this request acted on: the generation it must produce (or,
  // for acknowledge, the confirmed candidate), the same candidate in the returned status, and any token's own
  // credential ID. Anything else is refused and its token discarded, so a token is never shown beside another candidate.
  function deliveryBound(verb, candidate, delivery, observed, token) {
    const generation = verb === "issue" ? 1 : candidate?.generation + (verb === "replace" ? 1 : 0);
    if (delivery?.generation !== generation) return false;
    if (verb === "acknowledge" && delivery.credential_id !== candidate.credentialId) return false;
    if (verb === "replace" && delivery.credential_id === candidate.credentialId) return false;
    if (!object(observed) || observed.generation !== delivery.generation || observed.credential_id !== delivery.credential_id) return false;
    if (token === undefined || token === null) return true;
    const match = typeof token === "string" ? /^vlk_([a-z2-7]{12})_./.exec(token) : null;
    return verb !== "acknowledge" && match !== null && match[1] === delivery.credential_id;
  }
  const CANCEL_EFFECT = {
    accepted: "It is recorded but nothing is reserved yet, so cancelling withdraws it for good.",
    reserved: "It holds the tenant's reservation; cleanup may keep it reserved after cancellation. For a create, the tenant record stays.",
    cancelling: "Cancellation already started; this finishes it.",
  };
  function deploymentCancelConfirm(op, retrying) {
    const view = deploymentView(op);
    return [
      `Cancel operation ${view.operation}?`,
      `It is: ${deployLabel(DEPLOY_KINDS, op.kind)} for tenant ${view.tenant ?? "--"}, now ${deployLabel(DEPLOY_PHASES, op.phase)}.`,
      CANCEL_EFFECT[op.phase] ?? "The server decides whether it can still be cancelled.",
      "Cancellation does not delete a writer or undo an earlier deployment.",
      ...(retrying ? ["This repeats your earlier cancel whose outcome is unknown, with the same request key, so it counts once."] : []),
    ].join("\n");
  }
  const RELEASE_PENDING = "This operation is cancelled, but the server has not released the tenant's reservation yet (the release step failed after the cancel was recorded).";
  function deploymentReleaseConfirm(op, resending) {
    return [
      `Finish cancelling operation ${deploymentView(op).operation}?`,
      RELEASE_PENDING,
      resending ? "This resends your earlier cancel exactly, with the same request key, so the server only finishes releasing the reservation."
        : "This sends a new cancel that quotes the status just read; it only finishes releasing the reservation. If the operation changes first, or this server is older than the dashboard, the server refuses it and nothing changes.",
      "Releasing the reservation does not change Azure apps or routes.",
    ].join("\n");
  }
  // Without a saved cancel for this account, Cancel sends a new one quoting the status it reads first.
  const RELEASE_LOST = `${RELEASE_PENDING} This browser tab has no saved copy of the earlier cancel for the account signed in now under this dashboard's API address (a saved cancel stays only in the tab that sent it, only for the account that sent it, and only until that account signs out or its session ends). If another account sent it from this tab and its session has not ended, that account can sign in here again to resend it. Or select Cancel to send a new cancel: it quotes the status read just before it is sent, and the server should then finish releasing the reservation (a server older than this dashboard refuses it, and nothing changes).`;
  // The same refusal comes from a release that finished in between (a release moves no generation) and from a
  // server that predates this recovery, so the text covers both; Cancel then stays off for this operation.
  const RELEASE_REFUSED = "The server refused a new cancel for this operation. Another administrator or tab may have just finished the release: select Check status, and if the reservation is now released, nothing more is needed. If it is still held, this server is older than the dashboard and accepts only an exact resend of the cancel it recorded. If another account sent that cancel from this tab and its session has not ended, that account can sign in here again to resend it; otherwise report the operation ID to the server operator. Cancel stays off for this operation until the page reloads or someone signs in again.";
  // Explanations for a cancel sent while the release looked pending: operation_terminal then means RELEASE_REFUSED.
  const RELEASE_HINTS = { ...DEPLOY_HINTS, operation_terminal: RELEASE_REFUSED };
  // Saved cancels (sessionStorage) are filed by API address, then owner:
  // TD_CANCEL_STORE + encodeURIComponent(address) + "/" + principal + "." + operation ID.
  const TD_CANCEL_STORE = "vlite.tenant-deployment.cancel.";
  // The API address the page's requests go to: `${apiBase}/v1/...` resolved against the page, as fetch resolves it,
  // minus the "/v1/". sessionStorage is shared by every page of a site in a tab, and one site can serve dashboards for
  // several servers under different paths (the Docker image proxies its API at /api), so this, not the server's role
  // or a guess about prefixes, is what keeps their saved cancels apart. Null when it cannot be established, or when the
  // base carries credentials, a query or a fragment (never put in a key): then nothing is saved, read or deleted.
  function deploymentApiScope(apiBase, pageUrl) {
    if (typeof apiBase !== "string" || typeof pageUrl !== "string") return null;
    let url;
    try { url = new URL(`${apiBase}/v1/`, pageUrl); } catch { return null; }
    if ((url.protocol !== "http:" && url.protocol !== "https:") || url.username || url.password || url.search || url.hash
      || !url.pathname.endsWith("/v1/")) return null;
    return url.origin + url.pathname.slice(0, -"/v1/".length);
  }
  // An owner is the account the server verified for the sign-in, named as the server's actor is: a user account by
  // its ID, or the bootstrap admin token. A role alone, open access or any other identity is no account (null).
  const TD_PRINCIPAL = /^(user:[0-9a-f]{32}|admin_token)$/;
  function deploymentPrincipal(caps) {
    if (!object(caps) || caps.role !== "admin" || !object(caps.identity)) return null;
    const who = caps.identity;
    if (who.kind === "user") return who.account_role === "super_admin" && typeof who.user_id === "string" && /^[0-9a-f]{32}$/.test(who.user_id) ? `user:${who.user_id}` : null;
    return who.kind === "super_admin" ? "admin_token" : null;
  }
  // The owner named by a storage key, for a page whose API address is `scope`: undefined for keys this page does not
  // own (not a cancel key, or one filed under another API address, which is never read or deleted here); null for a
  // cancel key whose owner cannot be read (an older page's key filed under no address, or a damaged key under this
  // address), which is deleted, never used. A page without an address owns no key but still deletes older pages' keys.
  function deploymentCancelOwner(key, scope) {
    if (typeof key !== "string" || !key.startsWith(TD_CANCEL_STORE)) return undefined;
    const rest = key.slice(TD_CANCEL_STORE.length), slash = rest.indexOf("/");
    if (slash <= 0) return null;
    if (typeof scope !== "string" || rest.slice(0, slash) !== encodeURIComponent(scope)) return undefined;
    const own = rest.slice(slash + 1), dot = own.lastIndexOf(".");
    return dot > 0 && TD_PRINCIPAL.test(own.slice(0, dot)) && OPERATION_ID.test(own.slice(dot + 1)) ? own.slice(0, dot) : null;
  }
  // What the page says about how far a cancel it keeps reaches, for its owner and the page's API address.
  function deploymentCancelScope(principal, scope) {
    if (typeof principal !== "string" || !TD_PRINCIPAL.test(principal)) return "The server did not identify your account, so that cancel is not saved: it is kept only while this operation stays selected on this page, and a reload, a sign-out or another sign-in loses it.";
    if (typeof scope !== "string" || scope === "") return "The dashboard could not tell which API address it uses, so that cancel is not saved: it is kept only while this operation stays selected on this page, and a reload, a sign-out or another sign-in loses it.";
    return [
      "This tab saves that cancel (the operation ID, its request key and the values it quoted; never a password or token) for the account that sent it.",
      "After a reload, the same account signed in again can resend it, as long as its session did not end. Signing out, or the session ending, deletes it, so finish the release first.",
      "Another account signed in to this tab cannot resend it, but until it is deleted the saved copy is plain text that anyone using this tab can read.",
      "It is filed under the API address this dashboard uses; a dashboard on this site that uses another API address neither resends nor deletes it.",
      ...(principal === "admin_token" ? ["Everyone signed in with the bootstrap admin token counts as one account, and a rejected token counts as the session ending."] : []),
    ].join(" ");
  }
  // A saved cancel is used only by its owner under the API address it was sent to, and only if it is exactly the shape
  // this page sends for that operation.
  function deploymentSavedCancel(value, id, principal, scope) {
    if (typeof principal !== "string" || !TD_PRINCIPAL.test(principal) || typeof scope !== "string" || scope === "") return null;
    if (!object(value) || value.principal !== principal || value.scope !== scope || value.operation !== id || value.path !== `/v1/admin/tenant-deployment-operations/${id}/cancel`) return null;
    const body = value.body;
    if (!object(body) || typeof body.idempotency_key !== "string" || body.idempotency_key === ""
      || !Number.isSafeInteger(body.expected_operation_generation) || !Number.isSafeInteger(body.expected_lifecycle_generation)
      || (body.expected_receipt !== undefined && typeof body.expected_receipt !== "string")
      || Object.keys(body).some((k) => !["idempotency_key", "expected_operation_generation", "expected_lifecycle_generation", "expected_receipt"].includes(k))) return null;
    return { operation: id, principal, scope, path: value.path, body };
  }
  // A 2xx answer must name the operation that was asked for before the saved request is dropped.
  function deploymentAck(value, expect = {}) {
    const op = value?.operation;
    if (!object(op) || typeof op.operation_id !== "string" || !OPERATION_ID.test(op.operation_id)) return null;
    if (expect.operation !== undefined && op.operation_id !== expect.operation) return null;
    if (expect.kind !== undefined && op.kind !== expect.kind) return null;
    if (expect.tenant !== undefined && op.tenant_id !== expect.tenant) return null;
    return op;
  }
  // Codes where repeating the same key can never help: either nothing was recorded, or the server keeps the
  // record but a resend refuses the same way (tenant_id_conflict, operation_terminal and the cancel refusals
  // after its action record; their hints say so). The key is discarded. Any other failure may have recorded
  // the request part-way, so the same key is kept for an exact retry.
  const DEPLOY_SETTLED = new Set([
    "admin_auth_required", "read_only", "forbidden_scope", "gateway_tenant_required", "not_found", "invalid_json",
    "tenant_deployments_not_configured", "tenants_disabled", "operation_request_invalid", "operation_request_conflict",
    "tenant_id_conflict", "tenant_deployment_action_unknown", "operation_not_found", "action_request_conflict",
    "operation_generation_stale", "retirement_required", "operation_terminal", "transition_unavailable",
    "irreversible_ack_required", "pin_scope_unproven", "readers_in_progress", "retirement_in_progress", "withdrawal_capacity",
    "transfer_cli_only", "reader_trust_unavailable", "reader_trust_mismatch", "archive_target_namespace_mismatch",
  ]);
  function deploymentRetryable(error) {
    const status = error?.status;
    if (!Number.isInteger(status) || status === 408 || status === 429 || status >= 500) return true;
    return status !== 404 && !DEPLOY_SETTLED.has(error?.code);
  }
  // Form fields of the tenant deployment forms (cleared on sign-out) and where each form reports.
  const TD = (name) => `tenant-deployment-${name}`;
  // The dedicated create form on the main Tenants panel.
  const DED = (name) => `tenant-dedicated-${name}`;
  const TD_PROFILES = ["writer", "init", "reader", "scaling"];
  const TD_PREVIEW = ["reader-identity", "reader-client", "reader-domain", "reader-capacity"];
  const TD_FIELDS = ["operation", "name", "max-vectors", "resources", "secrets", "archive-target", "archive-request-id", "reader-trust", "readers-tenant", "readers-mode", "readers-min", "readers-max",
    "readers-routing", "readers-request-id", "readers-origin", "retire-tenant", "retire-receipt", "retire-reason", "ready-app", "ready-validator",
    ...TD_PREVIEW, ...TD_PROFILES.flatMap((p) => [`${p}-file`, `${p}-text`])].map(TD);
  const TD_BUTTONS = ["check", "seed-review", "writer-review", "capacity-review", "compute-review", "cancel", "create", "reader-plan", "readers", "approve-readers", "retire", "ready"].map(TD);
  // Delivery (DD-002): grant fields, consent boxes, action buttons and the one-time token box.
  const TD_GRANT_FIELDS = ["grant-name", "grant-days", "grant-graphs", ...DELIVERY_OPS.map((op) => `grant-op-${op}`)].map(TD);
  const TD_DELIVERY = ["issue", "application", "ack-confirm", "acknowledge", "replace-confirm", "replace", "token-copy", "token-dismiss",
    "ack-text", "replace-text", "token", "delivery-help"].map(TD);
  const TD_NOTES = TD_PROFILES.map((p) => TD(`${p}-note`));
  const TD_MESSAGES = { tdOperation: TD("operation-message"), tdCreate: TD("create-message"), tdReaders: TD("readers-message"), tdRetire: TD("retire-message"), tdDelivery: TD("delivery-message"), tdReady: TD("ready-message") };
  // Which form each field belongs to: edits invalidate automatic retries.
  const TD_FORM_FIELDS = {
    tdCreate: ["name", "max-vectors", "resources", "secrets", "archive-target", "archive-request-id", "writer-file", "writer-text", "init-file", "init-text"].map(TD),
    tdReaders: ["readers-tenant", "readers-mode", "readers-min", "readers-max", "readers-routing", "readers-request-id", "readers-origin", ...TD_PREVIEW, "reader-file", "reader-text", "scaling-file", "scaling-text"].map(TD),
    tdRetire: ["retire-tenant", "retire-receipt", "retire-reason"].map(TD),
  };
  // Profile text from the chosen file (exact bytes, UTF-8 only) or else from the paste box.
  async function deploymentProfileText(file, pasted, label) {
    if (!file) return pasted;
    if (!(file.size <= DEPLOY_CONTENT_MAX)) throw new Error(`${label}: ${file.name} is ${file.size} bytes; at most ${DEPLOY_CONTENT_MAX} (1 MiB) are allowed. No request sent`);
    const buffer = await file.arrayBuffer();
    try { return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(buffer); }
    catch { throw new Error(`${label}: ${file.name} is not UTF-8 text. Choose the text file itself; no request sent`); }
  }

  function init(ctx, ui) {
    const { $, on, show, current, need, cList, factRow, idempotencyKey, focusAfterRun, tenantGate } = ui;
    const controls = [
      "tenant-deployment-status", "tenant-deployment-list", "tenant-deployment-refresh", "tenant-deployment-next", "tenant-deployment-help", "tenant-deployment-result",
      ...TD_FIELDS, ...TD_BUTTONS, ...TD_NOTES, ...Object.values(TD_MESSAGES), ...TD_GRANT_FIELDS, ...TD_DELIVERY,
      "tenant-deployment-operation-status", "tenant-deployment-operation-facts", "tenant-deployment-operation-help",
      TD("readers-present"), TD("readers-plan-help"), TD("reader-trust-bundle"), TD("seed-report"),
      ...["create", "status", "profile", "facts", "name", "max-vectors", "submit", "message"].map(DED), TD("dedicated-reader"),
    ];
    for (const name of controls) if (!$(name)) throw new Error(`admin markup is missing control #${name}`);
    // Dedicated slots offered to this administrator, from the last capabilities (never stored). Any edit of the slot, name or
    // limit bumps the revision, so a confirmation shown for other values sends nothing.
    let dedicated = { configured: false, slots: [], invalid: 0 }, dedicatedRevision = 0;
    const readersPresent = $(TD("readers-present")), readerRequestId = $(TD("readers-request-id")), readerPlanHelp = $(TD("readers-plan-help"));
    const readerOrigin = $(TD("readers-origin"));
    // The last verified public reader bundle, shown as plain text only (never stored); cleared by any later create and on sign-out.
    const readerTrust = $(TD("reader-trust")), readerTrustBundle = $(TD("reader-trust-bundle"));
    const tdShowReaderTrust = (bundle) => {
      readerTrustBundle.textContent = bundle ? JSON.stringify(bundle, null, 2) : "";
      readerTrustBundle.hidden = !bundle;
    };
    tdShowReaderTrust(null);
    // Tenant deployments: the list is paged by operation ID and nothing loads until Load operations.
    // The forms below it only record requests (create, readers, retire) or a cancel; each asks for confirmation first.
    let tdAfter = null, tdPage = 0;
    // Request keys kept after an unknown outcome: form -> { text, key, plan }.
    let tdPending = {};
    // Remember sent plans by actor-derived operation ID, even after a different request replaces the pending retry.
    // Keep only a fingerprint, not profile text, for the lifetime of the page.
    const tdSentPlans = new Map();
    let tdReadersRevision = 0;
    let prepared = null, readerReview = null;
    function clearReaderReview() {
      readerReview = null;
      $(TD("approve-readers")).disabled = $(TD("approve-readers")).hidden = true;
    }
    function clearPrepared() {
      clearReaderReview();
      if (!prepared) return;
      for (const name of ["reader", "scaling"]) {
        const text = $(TD(`${name}-text`));
        if (text.value === prepared[name]) text.value = "";
      }
      prepared = null;
      tdReadersRevision++;
      show(TD_MESSAGES.tdReaders, "");
    }
    // The cancel kept after an unknown outcome: { operation, principal, scope, path, body } (the body includes its key).
    let tdCancelPending = null;
    // The account the server verified for this sign-in (deploymentPrincipal), and the last one, so that a session found
    // to have ended after the page already let go of it still deletes that account's saved cancels.
    let tdPrincipal = null, tdLastPrincipal = null;
    function tdShowReadersPlan() {
      try {
        const plan = deploymentReadersPlan(readerRequestId.value, tdPrincipal, readerOrigin.value);
        if (plan?.origin) {
          readerPlanHelp.textContent = `Scale ${plan.appName} (new operation ${plan.operation}). Keep the original profile and change only the replica limits.`;
          return;
        }
        readerPlanHelp.textContent = plan
          ? `Planned reader app: ${plan.appName} (operation ${plan.operation}). Check that the profile names this app before recording.`
          : "Enter a lowercase v4 UUID to see the reader app name, or leave it blank to generate one with Prepare reader profile.";
      } catch (error) { readerPlanHelp.textContent = error.message; }
    }
    // The operation whose pending release this server refused to finish with a new cancel (operation_terminal):
    // Cancel stays off for it, so the panel does not keep offering what was just refused. Cleared on sign-in and sign-out.
    let tdCancelRefused = null;
    // The API address this page's requests go to (deploymentApiScope); saved cancels are filed and found under it only.
    const tdScope = deploymentApiScope(ctx.apiBase, globalThis.document?.baseURI ?? globalThis.location?.href);
    // Each sent cancel is also kept in this tab's sessionStorage under its API address and account (it holds only the
    // operation ID, the key and the quoted values), so a cancel whose release step failed can still be resent exactly
    // after a reload by the same account through the same API address. Without a verified account or an API address
    // nothing is read or written: the cancel stays in memory only.
    const tdCancelKey = (principal, id) => `${TD_CANCEL_STORE}${encodeURIComponent(tdScope)}/${principal}.${id}`;
    const tdCancelSaved = (id) => {
      if (!tdPrincipal || !tdScope) return null;
      try { return deploymentSavedCancel(JSON.parse(globalThis.sessionStorage?.getItem(tdCancelKey(tdPrincipal, id)) ?? "null"), id, tdPrincipal, tdScope); }
      catch { return null; }
    };
    const tdCancelForget = (id) => {
      if (!tdPrincipal || !tdScope) return;
      try { globalThis.sessionStorage?.removeItem(tdCancelKey(tdPrincipal, id)); } catch { /* storage unavailable */ }
    };
    function tdCancelKeep(pending) {
      tdCancelPending = pending;
      if (!pending.principal || !pending.scope || pending.scope !== tdScope) return;
      try { globalThis.sessionStorage?.setItem(tdCancelKey(pending.principal, pending.operation), JSON.stringify(pending)); } catch { /* storage unavailable */ }
    }
    function tdCancelDrop(id) {
      if (tdCancelPending?.operation === id) tdCancelPending = null;
      tdCancelForget(id);
    }
    const tdCancelSavedFor = (id) => (tdCancelPending?.operation === id ? tdCancelPending : tdCancelSaved(id));
    const tdResendHelp = (saved, sep) => `${RELEASE_PENDING} Select Cancel to resend your earlier cancel exactly; that finishes the release.${sep}${deploymentCancelScope(saved.principal, saved.scope)}`;
    // Deletes this API address's saved cancels whose owner ends(owner), and every cancel key whose owner cannot be read
    // (an older page's or a damaged key). Another API address's saved cancels are left alone.
    function tdCancelSweep(ends) {
      try {
        const storage = globalThis.sessionStorage;
        if (!storage) return;
        const keys = [];
        for (let i = 0; i < storage.length; i++) keys.push(storage.key(i));
        for (const key of keys) {
          const owner = deploymentCancelOwner(key, tdScope);
          if (owner === null || (typeof owner === "string" && ends(owner))) storage.removeItem(key);
        }
      } catch { /* storage unavailable */ }
    }
    // The status last shown in the operation box.
    let tdOp = null;
    // DD-002: the one-time token lives only in this variable (never storage, the URL, messages or the inspector) and
    // is dropped on Dismiss, on another operation, before any new delivery action, when a status shows another candidate
    // or a closed delivery (cancelled, released, ended or activated), on sign-out and on reconnect.
    // tdAckFor / tdReplaceFor: the exact candidate (generation and credential ID) the ticked consent box named.
    let tdToken = null, tdAckFor = null, tdReplaceFor = null;
    const sameCandidate = (a, b) => object(a) && object(b) && a.generation === b.generation && a.credentialId === b.credentialId;
    function tdShowToken(value) {
      tdToken = value;
      $(TD("token")).textContent = value
        ? `One-time credential token for tenant ${value.tenant ?? "--"}, generation ${value.generation}, credential ID ${value.credentialId}: ${deliveryMask(value.value)}. Shown once and stored nowhere: select Copy token, keep it in a secret manager, then Dismiss. It cannot be shown again.`
        : "No credential token on this page.";
      $(TD("token-copy")).disabled = !value;
      $(TD("token-dismiss")).disabled = !value;
    }
    function tdStatus(text, tone) {
      $("tenant-deployment-status").textContent = text;
      $("tenant-deployment-status").setAttribute?.("data-tone", tone);
    }
    const tdOperationField = () => $(TD("operation")).value.trim().toLowerCase();
    let reviewRevision = 0;
    function clearSeedReport() {
      reviewRevision++;
      show(TD("seed-report"), "");
    }
    function tdUse(view) {
      if (!tenantGate().allowed) return;
      clearSeedReport();
      if (view.operation) {
        if (tdCancelPending?.operation !== view.operation) tdCancelPending = null;
        $(TD("operation")).value = view.operation;
      }
      if (view.tenant) {
        for (const id of [TD("readers-tenant"), TD("retire-tenant")]) $(id).value = view.tenant;
        tdFormEdited("tdReaders"); delete tdPending.tdRetire;
      }
      // A receipt left from another operation would pair this tenant with the wrong receipt.
      if (view.receipt) $(TD("retire-receipt")).value = view.receipt;
      else if (view.tenant) $(TD("retire-receipt")).value = "";
      show(TD_MESSAGES.tdOperation, `Filled in operation ${view.operation ?? "--"}${view.tenant ? ` and its tenant ID ${view.tenant} in the Readers and Retire forms` : ""}${view.receipt ? ", with its receipt" : view.tenant ? " (it has no receipt, so the Retire receipt box was emptied)" : ""}. Select Check status or Cancel.`);
      gateTenantDeployments();
    }
    const tdItem = (view) => {
      const item = document.createElement("li"), title = document.createElement("strong"), facts = document.createElement("dl");
      title.textContent = view.headline;
      facts.className = "tenant-deployment-facts";
      facts.append(...view.facts.map(factRow));
      item.append(title, facts);
      if (view.operation) {
        const use = document.createElement("button");
        use.type = "button";
        use.className = "secondary";
        use.textContent = "Use this operation";
        use.setAttribute?.("aria-label", `Use operation ${view.operation}`);
        use.addEventListener("click", () => tdUse(view));
        item.append(use);
      }
      return item;
    };
    function tdShowOperation(op) {
      clearSeedReport();
      if (prepared && prepared.operation !== op.operation_id) clearPrepared();
      if (readerReview && (readerReview.body.reader_operation_id !== op.operation_id || op.phase !== "accepted")) clearReaderReview();
      const view = deploymentView(op);
      tdOp = op;
      $(TD("operation")).value = view.operation ?? "";
      $(TD("operation-status")).textContent = view.headline;
      cList(TD("operation-facts"), view.facts, factRow);
      gateTenantDeployments();
      return view;
    }
    function gateTenantDeployments(offline = false) {
      const allowed = !offline && tenantGate().allowed;
      $("tenant-deployment-refresh").disabled = !allowed;
      $("tenant-deployment-next").disabled = !allowed || tdAfter === null;
      $("tenant-deployment-help").textContent = !allowed ? tenantGate().reason
        : tdAfter !== null ? "Next page shows the operations after the last one listed."
        : `Load operations shows the first ${DEPLOY_PAGE}. Nothing loads automatically.`;
      for (const id of [...TD_FIELDS, ...TD_BUTTONS]) $(id).disabled = !allowed;
      const shown = tdOp !== null && tdOperationField() === tdOp.operation_id;
      $(TD("approve-readers")).disabled = $(TD("approve-readers")).hidden = !allowed || !shown || !readerReview;
      const reviewable = allowed && shown && reviewCandidate(tdOp, 2);
      $(TD("seed-review")).disabled = $(TD("seed-review")).hidden = !reviewable;
      const transferred = allowed && shown && reviewCandidate(tdOp, 3);
      $(TD("writer-review")).disabled = $(TD("writer-review")).hidden = !transferred;
      $(TD("capacity-review")).disabled = $(TD("capacity-review")).hidden = !transferred;
      $(TD("compute-review")).disabled = $(TD("compute-review")).hidden = !transferred;
      const releasing = shown && deploymentReleasePending(tdOp);
      const resend = releasing && tdCancelSavedFor(tdOp.operation_id) !== null;
      const refused = releasing && !resend && tdCancelRefused === tdOp.operation_id;
      const ended = shown && !releasing && deploymentTerminal(tdOp);
      $(TD("cancel")).disabled = !allowed || ended || refused;
      $(TD("operation-help")).textContent = !allowed ? tenantGate().reason
        : releasing ? (resend ? tdResendHelp(tdCancelSavedFor(tdOp.operation_id), " ") : refused ? RELEASE_REFUSED : RELEASE_LOST)
        : ended ? "This operation has ended, so it cannot be cancelled. Enter another operation ID to cancel a different one."
        : reviewable ? "Review seed loss report checks the encrypted archive with the original administrator's publication approval. It does not accept loss or transfer the writer."
        : transferred ? "The original administrator can review the reserved app and file hashes before the writer claims the transfer. After local configuration approval, review storage or check current ACA compute quota. Neither action deploys the writer."
        : "Check status reads the operation's current state. Cancel reads it again, shows what will be cancelled and asks you to confirm.";
      gateDedicated(allowed, shown);
      gateDelivery(allowed, shown);
    }
    function gateDelivery(allowed, shown) {
      if (tdToken && tdOperationField() !== tdToken.operation) tdShowToken(null);
      for (const id of TD_GRANT_FIELDS) $(id).disabled = !allowed;
      const state = allowed && shown ? deliveryState(tdOp) : null;
      const application = allowed && shown ? applicationState(tdOp) : null;
      $(TD("application")).disabled = $(TD("application")).hidden = !application;
      $(TD("application")).textContent = application?.delivery ? "Revoke and replace application key" : "Issue application key";
      // A token whose candidate the server no longer lists (replaced elsewhere) is useless: drop it. So is one whose
      // delivery closed (cancelled, released, ended or activated): the server revokes or no longer offers it.
      if (tdToken && state && (tdToken.application ? !sameCandidate(tdToken, application?.delivery)
        : !state.open || (state.delivery && !sameCandidate(tdToken, state.delivery)))) tdShowToken(null);
      const candidate = state?.open ? state.delivery : null;
      const pending = candidate !== null && !candidate.acknowledged;
      // A consent box counts only for the candidate it named; any other status unticks it.
      if (!pending || !sameCandidate(tdAckFor, candidate)) { tdAckFor = null; $(TD("ack-confirm")).checked = false; }
      if (!pending || !sameCandidate(tdReplaceFor, candidate)) { tdReplaceFor = null; $(TD("replace-confirm")).checked = false; }
      const named = pending ? `generation ${candidate.generation}, credential ID ${candidate.credentialId}` : "the current candidate (none recorded)";
      $(TD("ack-text")).textContent = `I have stored the token of ${named} safely.`;
      $(TD("replace-text")).textContent = `I lost the token of ${named}: revoke it for good (its token stops working and cannot be restored) and issue a new one with the grant above.`;
      $(TD("issue")).disabled = !state?.open || state.delivery !== null;
      $(TD("ack-confirm")).disabled = $(TD("replace-confirm")).disabled = !pending;
      $(TD("acknowledge")).disabled = !pending || tdAckFor === null;
      $(TD("replace")).disabled = !pending || tdReplaceFor === null;
      $(TD("delivery-help")).textContent = !allowed ? tenantGate().reason
        : !shown ? "Enter a create operation's ID above and select Check status. Delivery applies only to a create that holds its tenant's reservation."
        : application ? `The read-only validator stays separate. ${application.delivery ? `Application key ${application.delivery.credentialId}, generation ${application.delivery.generation}. Replacement revokes it.` : "No application key issued yet."} Choose only the operations your application needs. Use named collections through the gateway. No acknowledgement is required.`
        : !state.open ? state.reason
        : candidate === null ? "No credential issued yet. Choose the grant, then Issue. Issue needs HTTPS and a recorded seed (seed_unrecorded). The seed-writer step can run automatically for eligible encrypted installers. For validation, include collection read and choose only read-only permissions."
        : pending ? `Candidate ${named} is not acknowledged yet. If you hold its token, tick the first box and select Acknowledge. If its token was lost, tick the second box and select Replace.`
        : `Candidate generation ${candidate.generation}, credential ID ${candidate.credentialId} is acknowledged. Delivery for this operation is done.`;
    }
    function tdClear() {
      tdAfter = null; tdPage = 0;
      cList("tenant-deployment-list", [], () => null);
    }
    async function tdLoad(mark, after) {
      need("tenantDeployments");
      let value;
      try { value = await ctx.api("GET", deploymentListPath(after), undefined, { data: false }); }
      catch (error) {
        if (!current(mark)) throw error;
        const blocked = deploymentBlocked(error);
        // A refusal or a rejected position starts over; a network or server failure keeps the page so the same button can try again.
        const retryable = !blocked && (error?.status === undefined || error.status >= 500 || error.status === 429 || error.status === 408);
        if (!retryable) tdClear();
        tdStatus(blocked || (tdPage > 0
          ? `Could not load tenant deployment operations; page ${tdPage} below is from before. Try again.`
          : "Could not load tenant deployment operations. See the message below."), "blocked");
        gateTenantDeployments();
        if (!blocked) throw error;
        show("tenant-deployment-result", deploymentExplain(error));
        ctx.status?.(blocked);
        return;
      }
      if (!current(mark)) return;
      let page;
      try { page = deploymentList(value, after); }
      catch (error) {
        tdClear();
        tdStatus("Could not load tenant deployment operations. See the message below.", "blocked");
        gateTenantDeployments();
        throw error;
      }
      tdPage = after === null ? 1 : tdPage + 1;
      tdAfter = page.next;
      cList("tenant-deployment-list", page.items, tdItem);
      const count = page.items.length;
      tdStatus(count === 0 && tdPage === 1 ? "No tenant deployment operations are recorded yet."
        : `Page ${tdPage}: ${count} operation${count === 1 ? "" : "s"}${tdAfter !== null ? "; more on the next page" : ""}. Listed in operation ID order, not by time.`, "ready");
      gateTenantDeployments();
      show("tenant-deployment-result", "");
    }
    // After a change: reload the first page; a failure there is reported below the list, not as a failed change.
    async function tdReload(mark) {
      try { await tdLoad(mark, null); }
      catch (error) { if (current(mark)) show("tenant-deployment-result", deploymentExplain(error)); }
    }
    on("tenant-deployment-refresh", "tenantDeployments", (mark) => tdLoad(mark, null), deploymentExplain);
    on("tenant-deployment-next", "tenantDeployments", async (mark) => {
      if (tdAfter === null) throw new Error("Select Load operations first.");
      await tdLoad(mark, tdAfter);
    }, deploymentExplain);
    const tdProfile = (name, label) => deploymentProfileText($(TD(`${name}-file`)).files?.[0], $(TD(`${name}-text`)).value, label);
    function tdClearForm(form) {
      for (const id of TD_FORM_FIELDS[form]) {
        if (id === TD("readers-mode")) $(id).value = "present";
        else if (id === TD("readers-routing")) $(id).value = "writer_only";
        else $(id).value = "";
      }
      if (form === "tdReaders") {
        clearPrepared();
        tdReadersRevision++;
        readersPresent.hidden = false;
        tdShowReadersPlan();
      }
      for (const p of form === "tdCreate" ? ["writer", "init"] : form === "tdReaders" ? ["reader", "scaling"] : []) $(TD(`${p}-note`)).textContent = "";
      if (form === "tdCreate") readerTrust.checked = false;
      delete tdPending[form];
    }
    // Records one request. The key is reused only while the exact same request (sent path included) is retried after an
    // unknown outcome; a planned UUID is never resent with a different body or pairing choice.
    async function tdSubmit(mark, form, build) {
      need("tenantDeployments");
      const revision = tdReadersRevision, principal = tdPrincipal;
      const submission = await build();
      if (!current(mark)) return;
      const { request, contents, plan } = submission;
      const paired = submission.readerTrust === true;
      const text = JSON.stringify([submission.path, request, contents]);
      const pending = tdPending[form];
      const retrying = pending?.text === text && pending.plan === plan?.operation && (!plan || pending.key === plan.requestId);
      const fingerprint = plan && sha256Hex(text);
      const checkPlan = () => {
        if (form === "tdCreate" && paired !== (readerTrust.checked === true)) {
          throw new Error("The paired reader trust choice changed while preparing this request. Review it and submit again; no request sent");
        }
        if (!plan) return;
        if (form === "tdReaders" && (revision !== tdReadersRevision || principal !== tdPrincipal || readerRequestId.value !== plan.requestId || readerOrigin.value !== plan.origin)) {
          throw new Error("The reader plan changed while preparing this request. Review it and submit again; no request sent");
        }
        const sent = tdSentPlans.get(plan.operation);
        if (sent && sent.fingerprint !== fingerprint) {
          const unknown = tdPending[form]?.plan === plan.operation;
          if (form === "tdCreate" && sent.paired !== paired) {
            const choice = sent.paired ? "on" : "off";
            throw new Error(`${unknown ? "The earlier request with this planned UUID has an unknown outcome. It was" : "This planned UUID was already"} sent with Request paired reader trust ${choice}. Set it back to ${choice} and select Record create request again to repeat that request unchanged; do not use a new request UUID; no request sent`);
          }
          const earlier = unknown ? "The earlier request's outcome is unknown." : "This planned UUID was already used.";
          throw new Error(`${earlier} Retry the original request unchanged or use a new request UUID and matching profile; no request sent`);
        }
      };
      checkPlan();
      const key = plan?.requestId ?? (retrying ? pending.key : idempotencyKey());
      const note = retrying ? "\nThis repeats your earlier request whose outcome is unknown, with the same request key, so it is recorded at most once." : "";
      if (!await ctx.confirm(`${submission.confirm}${note}`)) { if (current(mark)) show(TD_MESSAGES[form], "Nothing was sent."); return; }
      if (!current(mark)) return;
      checkPlan();
      if (plan) tdSentPlans.set(plan.operation, { fingerprint, paired });
      const entry = { text, key, plan: plan?.operation };
      tdPending[form] = entry;
      show(TD_MESSAGES[form], "Sending…");
      const inspectorSummary = {
        documents: contents.length, resources: request.resources?.length ?? 0, secret_versions: request.secret_versions?.length ?? 0,
        profile_digests: [request.writer_profile, request.initialization, request.fleet?.reader_profile, request.fleet?.scaling_rule].filter(Boolean),
      };
      let value;
      try { value = await ctx.api("POST", submission.path, { idempotency_key: key, request, contents }, { data: false, inspectorSummary }); }
      catch (error) {
        if (current(mark) && tdPending[form] === entry) {
          if (deploymentRetryable(error)) error.deployRetry = true;
          else delete tdPending[form];
        }
        throw error;
      }
      if (!current(mark)) return;
      // An answer that does not name this request is an unknown outcome: the key stays for an exact resend.
      const ack = deploymentAck(value, { kind: request.kind, tenant: request.tenant_id, operation: plan?.operation });
      if (!ack) {
        const error = new Error("The server's answer did not confirm this request (it did not name a matching operation).");
        if (tdPending[form] === entry) error.deployRetry = true;
        throw error;
      }
      const receipt = paired ? deploymentPairedReceipt(value, request) : null;
      if (paired && !receipt) {
        throw new Error(tdPending[form] === entry
          ? "The server's answer did not confirm the paired reader trust, so no bundle is shown. The tenant may already be recorded. Select Record create request again without changing the form: it repeats the same planned request UUID, so the tenant is created at most once. Do not use a new request UUID or new keys to obtain trust."
          : "The server's answer did not confirm the paired reader trust, so no bundle is shown.");
      }
      const bundle = receipt?.bundle;
      if (paired && !bundle) {
        if (tdPending[form] === entry) delete tdPending[form];
        const view = tdShowOperation(ack);
        throw new Error(`This Create operation has already ended (${view.headline}), so the server returns no reader trust for it and no bundle is shown. Select Check status to see how it ended.`);
      }
      const review = form === "tdReaders" && prepared && tdPending[form] === entry && principal === tdPrincipal
        && ack.phase === "accepted" && !deploymentTerminal(ack) && !ack.observed?.cancellation_requested
        && prepared.approval.reader_operation_id === ack.operation_id && prepared.approval.approval_draft.approval.tenant_id === ack.tenant_id
        && prepared.reader === contents[0] && prepared.scaling === contents[1]
        ? { create: prepared.operation, body: prepared.approval } : null;
      if (tdPending[form] === entry) tdClearForm(form);
      if (review) readerReview = review;
      const view = tdShowOperation(ack);
      show(TD_MESSAGES[form], [
        request.kind === "create"
          ? (value.duplicate === true ? "Reused the same operation. No second tenant was created." : "Recorded. Submission did not deploy a writer or activate a route.")
          : (value.duplicate === true ? "Reused the same operation." : "Recorded. Submission did not change Azure apps or routes."),
        view.headline,
        `Next step: ${typeof ack.next_step === "string" ? ack.next_step : "--"}`,
        `Operation ID: ${view.operation ?? "--"} (now in the operation box below, where Cancel withdraws it)`,
        `Tenant ID: ${view.tenant ?? "--"}`,
        ...(review ? ["Review the recorded settings with Approve first reader plan. No approval has been sent."] : []),
        ...(bundle ? [
          `Paired reader trust: the PUBLIC reader verification bundle (delivery generation ${bundle.delivery_generation}) is shown below as plain text for the reader profile. It created no reader, approval, activation or deployment.`,
          "Verify the operator key independently with the administrator before using it. The page does not keep it.",
        ] : []),
      ].join("\n"));
      if (bundle) tdShowReaderTrust(bundle);
      await tdReload(mark);
    }
    on(TD("create"), "tdCreate", (mark) => tdSubmit(mark, "tdCreate", async () => {
      tdShowReaderTrust(null);
      return deploymentCreateSubmission({
        name: $(TD("name")).value, maxVectors: $(TD("max-vectors")).value,
        writer: await tdProfile("writer", "Writer profile"), initialization: await tdProfile("init", "Initialization settings"),
        resources: $(TD("resources")).value, secrets: $(TD("secrets")).value, archiveTarget: $(TD("archive-target")).value,
        archiveRequestId: $(TD("archive-request-id")).value, principal: tdPrincipal, readerTrust: readerTrust.checked === true,
      });
    }), deploymentExplain);
    on(TD("reader-plan"), "tdReaders", async (mark) => {
      need("tenantDeployments");
      const id = tdOperationId(), tenant = tenantId($(TD("readers-tenant")).value);
      if ($(TD("readers-mode")).value !== "present" || readerOrigin.value || $(TD("readers-routing")).value !== "writer_only") {
        throw new Error("Prepare only the first reader fleet. Leave the original reader operation blank and keep searches on the writer.");
      }
      if (["reader", "scaling"].some((name) => $(TD(`${name}-file`)).files?.length || $(TD(`${name}-text`)).value)) {
        throw new Error("Clear both reader documents first. Preparing a profile cannot replace existing text or files.");
      }
      const [resource_id, client_id, domain, capacity] = TD_PREVIEW.map((name) => $(TD(name)).value.trim());
      const match = ARCHIVE_IDENTITY.exec(resource_id);
      if (!match || match[1].endsWith(".") || !ARCHIVE_CLIENT_ID.test(client_id) || client_id === READER_TRUST_ZERO_CLIENT) {
        throw new Error("Enter the reader's managed identity resource ID and nonzero lowercase client ID.");
      }
      if (!/^[a-z0-9][a-z0-9-]{0,62}\.[a-z][a-z0-9]*\.azurecontainerapps\.io$/.test(domain)) throw new Error("Enter the ACA environment default domain, not a URL.");
      if (!/^[1-9]\d*$/.test(capacity) || !Number.isSafeInteger(Number(capacity))) throw new Error("Enter a capacity from 1 to 9007199254740991 bytes.");
      const min = replicas($(TD("readers-min")).value, "Minimum readers", 1);
      const max = replicas($(TD("readers-max")).value, "Maximum readers", min);
      const principal = tdPrincipal, plan = deploymentReadersPlan(readerRequestId.value || idempotencyKey(), principal);
      const body = { request_id: plan.requestId, identity: { resource_id, client_id }, environment_default_domain: domain,
        min_replicas: min, max_replicas: max, capacity_bytes: Number(capacity) };
      const revision = ++tdReadersRevision, selection = reviewRevision;
      const selected = () => current(mark) && principal === tdPrincipal && tdReadersRevision === revision && selection === reviewRevision && tdOperationField() === id;
      let value;
      try {
        value = await ctx.api("POST", `/v1/admin/tenant-deployment-operations/${id}/reader-plan`, body,
          { data: false, inspectorSummary: { action: "reader-plan", operation: id } });
      } catch (error) {
        if (!selected()) return;
        throw error;
      }
      if (!selected()) return;
      const documents = firstReaderDocuments(value, id, tenant, body, plan);
      prepared = { ...documents, operation: id };
      readerRequestId.value = plan.requestId;
      tdShowReadersPlan();
      $(TD("reader-text")).value = documents.reader;
      $(TD("scaling-text")).value = documents.scaling;
      show(TD_MESSAGES.tdReaders, `Prepared ${plan.appName}. Expected writer projection SHA-256: ${documents.approval.writer_projection_sha256}. Review both documents before recording. Editing the settings clears the preview. Nothing was recorded or deployed.`);
    }, deploymentExplain);
    on(TD("readers"), "tdReaders", (mark) => tdSubmit(mark, "tdReaders", async () => {
      const present = $(TD("readers-mode")).value === "present";
      return deploymentReadersSubmission({
        tenant: $(TD("readers-tenant")).value, mode: $(TD("readers-mode")).value,
        min: $(TD("readers-min")).value, max: $(TD("readers-max")).value, routing: $(TD("readers-routing")).value,
        readersRequestId: readerRequestId.value, readerOrigin: readerOrigin.value, principal: tdPrincipal,
        reader: present ? await tdProfile("reader", "Reader profile") : "", scaling: present ? await tdProfile("scaling", "Scaling rule") : "",
      });
    }), deploymentExplain);
    on(TD("approve-readers"), "tdReaders", async (mark) => {
      need("tenantDeployments");
      const review = readerReview;
      if (!review || tdOperationField() !== review.body.reader_operation_id) return;
      const { create, body } = review, { reader, approval_draft: draft } = body, approved = draft.approval;
      const selected = () => current(mark) && readerReview === review && tdOperationField() === body.reader_operation_id;
      const confirmation = [
        `Approve the first reader plan for tenant ${approved.tenant_id}?`,
        `Create: ${create}. Reader: ${body.reader_operation_id}.`,
        `${approved.endpoint} with ${reader.min_replicas} to ${reader.max_replicas} replicas, ${reader.capacity_bytes} bytes per copy.`,
        `Identity: ${reader.identity.resource_id} (${reader.identity.client_id}).`,
        `Deployment: ${draft.deployment_id}, generation ${draft.generation}.`,
        `Reader profile: ${approved.reader_profile}. Scaling rule: ${approved.scaling_rule}.`,
        `Writer projection: ${body.writer_projection_sha256}.`,
        "Approval is permanent for these documents. It does not deploy an app or change routing.",
      ].join("\n");
      if (!await ctx.confirm(confirmation) || !selected()) return;
      let value;
      try {
        value = await ctx.api("POST", `/v1/admin/tenant-deployment-operations/${create}/approve-readers`, body,
          { data: false, inspectorSummary: { action: "approve-readers", operation: create } });
      } catch (error) {
        if (!selected()) return;
        throw error;
      }
      if (!selected()) return;
      const receipt = value?.reader_approval;
      if (receipt?.operation_id !== create || receipt.reader_operation_id !== body.reader_operation_id
        || receipt.tenant_id !== approved.tenant_id || receipt.deployment_id !== draft.deployment_id || receipt.generation !== draft.generation
        || receipt.reader_profile !== approved.reader_profile || receipt.scaling_rule !== approved.scaling_rule || typeof receipt.duplicate !== "boolean") {
        throw new Error("The server did not confirm this reader approval. Retry the same approval without changing the plan.");
      }
      clearReaderReview();
      show(TD_MESSAGES.tdReaders, `${receipt.duplicate ? "Already approved" : "Approved"} first reader plan ${receipt.reader_operation_id}. No app was deployed or route changed.`);
    }, deploymentExplain);
    // ---- Dedicated ACA create on the main Tenants panel (ITEM-024/010) ----
    const dedicatedSelected = () => dedicated.slots.find((slot) => slot.profile_id === $(DED("profile")).value) ?? null;
    // The listed slot of a Create whose apps and reader settings match it, once the controller recorded its reader request;
    // never for a Create that ended or is being cancelled. Prepare, Record and Approve then only review and replay that request.
    function dedicatedRecordedSlot(op) {
      if (!object(op) || op.kind !== "create" || deploymentTerminal(op) || op.phase === "cancelling" || op.observed?.cancellation_requested === true
        || typeof op.tenant_id !== "string" || !OPERATION_ID.test(op.tenant_id) || op.dedicated_aca?.reader_recorded !== true) return null;
      const slot = dedicated.slots.find((item) => item.operation_id === op.operation_id);
      return slot && dedicatedAcaMatches(op.dedicated_aca, slot) ? slot : null;
    }
    function dedicatedShow() {
      const slot = dedicatedSelected(), { configured, slots, invalid } = dedicated;
      cList(DED("facts"), slot ? deploymentDedicatedSlotFacts(slot) : [], factRow);
      const unverified = invalid ? ` ${plural(invalid, "more slot", "more slots")} could not be verified and ${invalid === 1 ? "is" : "are"} not offered; ask the server operator to check ${invalid === 1 ? "it" : "them"}.` : "";
      $(DED("status")).textContent = !configured ? ""
        : (slots.length ? `${plural(slots.length, "prepared slot is", "prepared slots are")} available for your account.`
          : "No prepared slot is available for your account. Ask the server operator to prepare one.") + unverified;
    }
    // Every sign-in lists the slots again and asks for a choice: nothing from an earlier list is used.
    function dedicatedLoad(caps) {
      dedicated = deploymentDedicatedProfiles(caps, tdPrincipal);
      dedicatedRevision++;
      const option = (value, text) => { const item = document.createElement("option"); item.value = value; item.textContent = text; return item; };
      $(DED("profile")).replaceChildren?.(...(dedicated.configured
        ? [option("", "Choose a prepared slot"), ...dedicated.slots.map((slot) => option(slot.profile_id, `${slot.label} (${slot.writer_app} + ${slot.reader_app})`))]
        : []));
      $(DED("profile")).value = "";
      show(DED("message"), "");
      dedicatedShow();
    }
    function dedicatedForget() {
      dedicated = { configured: false, slots: [], invalid: 0 };
      dedicatedRevision++;
      $(DED("profile")).replaceChildren?.();
      for (const id of [DED("profile"), DED("name"), DED("max-vectors")]) $(id).value = "";
      show(DED("message"), "");
      dedicatedShow();
    }
    function gateDedicated(allowed, shown) {
      $(DED("create")).hidden = !allowed || !dedicated.configured;
      const usable = allowed && dedicated.slots.length > 0;
      for (const id of [DED("profile"), DED("name"), DED("max-vectors")]) $(id).disabled = !usable;
      $(DED("submit")).disabled = !usable || !dedicatedSelected();
      const recorded = allowed && shown && dedicatedRecordedSlot(tdOp) !== null;
      $(TD("dedicated-reader")).disabled = $(TD("dedicated-reader")).hidden = !recorded;
    }
    $(DED("profile")).addEventListener("change", () => { dedicatedRevision++; show(DED("message"), ""); dedicatedShow(); gateTenantDeployments(); });
    for (const id of [DED("name"), DED("max-vectors")]) for (const type of ["input", "change"]) $(id).addEventListener(type, () => { dedicatedRevision++; });
    // Sends exactly { dedicated_profile, name, max_vectors? } after confirmation. The slot names one Create, so resending the same
    // slot, name and limit after an unknown outcome returns that operation; only a matching receipt selects it.
    on(DED("submit"), "tdDedicated", async (mark) => {
      need("tenantDeployments");
      const slot = dedicatedSelected();
      if (!slot) throw new Error("Choose a prepared slot first; nothing was sent.");
      const submission = deploymentDedicatedSubmission(slot, { name: $(DED("name")).value, maxVectors: $(DED("max-vectors")).value });
      const revision = dedicatedRevision, principal = tdPrincipal;
      if (!await ctx.confirm(submission.confirm)) { if (current(mark)) show(DED("message"), "Nothing was sent."); return; }
      if (!current(mark)) return;
      if (principal !== tdPrincipal || revision !== dedicatedRevision || dedicatedSelected() !== slot) {
        show(DED("message"), "The slot, name or limit changed while you were confirming; nothing was sent. Review them and select Create dedicated tenant again.");
        return;
      }
      show(DED("message"), "Sending…");
      let value;
      try {
        value = await ctx.api("POST", submission.path, submission.body,
          { data: false, inspectorSummary: { action: "dedicated-create", dedicated_profile: slot.profile_id } });
      } catch (error) {
        if (error !== null && typeof error === "object") error.dedicatedSent = true;
        throw error;
      }
      if (!current(mark)) return;
      const op = deploymentDedicatedReceipt(value, slot, submission.body);
      if (!op) {
        throw new Error("The server's answer did not confirm this dedicated create: it named another operation, apps, name or limit, so nothing is selected. Select Create dedicated tenant again with the same slot, name and limit: the server returns the existing operation and creates no second tenant.");
      }
      if (tdCancelPending?.operation !== op.operation_id) tdCancelPending = null;
      for (const id of [DED("profile"), DED("name"), DED("max-vectors")]) $(id).value = "";
      dedicatedRevision++;
      dedicatedShow();
      tdShowOperation(op);
      show(DED("message"), deploymentDedicatedRecorded(value, op));
    }, deploymentDedicatedExplain);
    // Fills the reader form from the slot of the selected Create once the controller recorded its reader request, so nothing
    // is retyped. It sends nothing and never replaces a draft. Prepare reader profile, Record reader request (an idempotent
    // replay of that same recorded request) and Approve first reader plan stay separate steps, each with its own review.
    on(TD("dedicated-reader"), "tdReaders", async () => {
      need("tenantDeployments");
      const op = tdOp, slot = op && tdOperationField() === op.operation_id ? dedicatedRecordedSlot(op) : null;
      if (!slot) throw new Error("Select Check status on a dedicated Create whose reader request the controller recorded, with its slot still listed for your account; nothing was filled in.");
      const reader = slot.reader;
      const wanted = {
        "readers-tenant": op.tenant_id, "readers-mode": "present", "readers-routing": "writer_only", "readers-origin": "",
        "readers-request-id": reader.request_id, "readers-min": String(reader.min_replicas), "readers-max": String(reader.max_replicas),
        "reader-identity": reader.identity.resource_id, "reader-client": reader.identity.client_id,
        "reader-domain": reader.environment_default_domain, "reader-capacity": String(reader.capacity_bytes),
      };
      const draft = Object.entries(wanted).some(([name, value]) => $(TD(name)).value !== "" && $(TD(name)).value !== value)
        || ["reader", "scaling"].some((name) => $(TD(`${name}-file`)).files?.length
          || ($(TD(`${name}-text`)).value !== "" && $(TD(`${name}-text`)).value !== prepared?.[name]));
      if (draft) throw new Error("The reader form already holds a different draft. Clear it first (or finish that request); nothing was filled in.");
      let edited = false;
      for (const [name, value] of Object.entries(wanted)) if ($(TD(name)).value !== value) { $(TD(name)).value = value; edited = true; }
      if (edited) tdFormEdited("tdReaders");
      readersPresent.hidden = false;
      tdShowReadersPlan();
      for (const id of [TD("readers-form"), TD("reader-plan-form")]) { const details = $(id); if (details) details.open = true; }
      show(TD_MESSAGES.tdReaders, [
        `Filled in the reader settings of slot "${slot.label}" for tenant ${op.tenant_id}: reader app ${slot.reader_app} (request ${slot.reader_operation_id}), ${reader.min_replicas} to ${reader.max_replicas} replicas, ${reader.capacity_bytes} bytes per copy, reads on the writer. Nothing was sent.`,
        "The controller recorded this reader request after verifying the writer's readiness. Select Prepare reader profile to review its documents, then Record reader request, which replays that same recorded request (the server returns it), then Approve first reader plan.",
        "Recording or approving does not start the reader app or route customers.",
      ].join("\n"));
      focusAfterRun(TD("reader-plan"));
    }, deploymentExplain);
    on(TD("retire"), "tdRetire", (mark) => tdSubmit(mark, "tdRetire", async () => deploymentRetireSubmission({
      tenant: $(TD("retire-tenant")).value, receipt: $(TD("retire-receipt")).value, reason: $(TD("retire-reason")).value,
    })), deploymentExplain);
    function tdOperationId() {
      const id = tdOperationField();
      if (!OPERATION_ID.test(id)) throw new Error("Operation ID must be the 32-character ID from the list (Use this operation fills it in) or from a result above; nothing was sent");
      return id;
    }
    // Always reads the operation first: Cancel must quote its current tokens.
    async function tdRead(mark, id) {
      clearSeedReport();
      const revision = reviewRevision;
      const value = await ctx.api("GET", `/v1/admin/tenant-deployment-operations/${id}`, undefined, { data: false });
      if (!current(mark) || revision !== reviewRevision || tdOperationField() !== id) return null;
      if (!object(value?.operation) || value.operation.operation_id !== id) throw new Error("The server sent an unexpected operation status. Select Check status to try again.");
      tdShowOperation(value.operation);
      return value.operation;
    }
    on(TD("check"), "tdOperation", async (mark) => {
      need("tenantDeployments");
      const id = tdOperationId();
      const op = await tdRead(mark, id);
      if (!op) return;
      if (deploymentReleasePending(op)) {
        const saved = tdCancelSavedFor(id);
        show(TD_MESSAGES.tdOperation, saved ? tdResendHelp(saved, "\n") : tdCancelRefused === id ? RELEASE_REFUSED : RELEASE_LOST);
        return;
      }
      show(TD_MESSAGES.tdOperation, deploymentTerminal(op) ? "This operation has ended; it cannot be cancelled." : `Next step: ${typeof op.next_step === "string" ? op.next_step : "--"}`);
    }, deploymentExplain);
    const reviewOperation = (action, query, steps, render) => on(TD(action), "tdOperation", async (mark) => {
      need("tenantDeployments");
      clearSeedReport();
      const id = tdOperationId(), selected = tdOp, revision = reviewRevision, principal = tdPrincipal;
      if (selected?.operation_id !== id || !reviewCandidate(selected, steps)) throw new Error("Check the Create status before reviewing it.");
      const selectedNow = () => current(mark) && principal === tdPrincipal && revision === reviewRevision && tdOperationField() === id;
      let value;
      try {
        value = await ctx.api("GET", `/v1/admin/tenant-deployment-operations/${id}?${query}=true`, undefined,
          { data: false, inspectorSummary: { action, operation: id } });
      } catch (error) {
        if (!selectedNow()) return;
        throw error;
      }
      if (!selectedNow()) return;
      const text = render(value, selected);
      tdShowOperation(value.operation);
      show(TD_MESSAGES.tdOperation, "");
      show(TD("seed-report"), text);
    }, deploymentExplain);
    reviewOperation("seed-review", "seed_review", 2, seedReviewText);
    reviewOperation("writer-review", "writer_review", 3, writerReviewText);
    reviewOperation("capacity-review", "capacity_review", 3, capacityReviewText);
    reviewOperation("compute-review", "compute_review", 3, computeReviewText);
    // A successor check only observes the existing admission.
    on(TD("ready"), "tdReady", async (mark) => {
      need("tenantDeployments");
      const id = tdOperationId();
      const { path, body } = deploymentReadyRequest(id, $(TD("ready-app")).value, $(TD("ready-validator")).value);
      if (!await ctx.confirm([
        `Check the writer readiness of operation ${id}?`,
        `Writer app: ${body.writer_app}. Validator credential ID: ${body.validator}.`,
        "The server checks the writer and may publish or renew pending admission. For a successor it only observes admission. It does not route the tenant or change any app.",
      ].join("\n"))) { if (current(mark)) show(TD_MESSAGES.tdReady, "Nothing was sent."); return; }
      if (!current(mark)) return;
      show(TD_MESSAGES.tdReady, "Checking…");
      const value = await ctx.api("POST", path, body, { data: false, inspectorSummary: { action: "ready", operation: id } });
      if (!current(mark)) return;
      show(TD_MESSAGES.tdReady, deploymentReadyReport(value, id));
    }, (error) => deploymentExplain(error, READY_HINTS));
    // Cancels refused while their release looked pending; their explanation comes from RELEASE_HINTS.
    const tdReleaseRefusals = new WeakSet();
    on(TD("cancel"), "tdOperation", async (mark) => {
      need("tenantDeployments");
      const id = tdOperationId();
      show(TD_MESSAGES.tdOperation, "Reading the operation's current status first…");
      const op = await tdRead(mark, id);
      if (!op) return;
      const saved = tdCancelSavedFor(id);
      const releasing = deploymentReleasePending(op);
      if (!releasing && deploymentTerminal(op)) {
        tdCancelDrop(id);
        show(TD_MESSAGES.tdOperation, "This operation has already ended, so there is nothing to cancel. Nothing was sent.");
        return;
      }
      // With no saved cancel for this account, a pending release gets a new cancel quoting the status just read.
      const pending = saved ?? { operation: id, principal: tdPrincipal, scope: tdScope, ...deploymentCancelRequest(op, idempotencyKey()) };
      if (!await ctx.confirm(releasing ? deploymentReleaseConfirm(op, saved !== null) : deploymentCancelConfirm(op, saved !== null))) { if (current(mark)) show(TD_MESSAGES.tdOperation, "Nothing was sent."); return; }
      if (!current(mark)) return;
      tdCancelKeep(pending);
      show(TD_MESSAGES.tdOperation, "Sending the cancel…");
      let value;
      try { value = await ctx.api("POST", pending.path, pending.body, { data: false }); }
      catch (error) {
        if (current(mark) && tdCancelPending === pending) {
          if (deploymentRetryable(error)) error.deployRetry = true;
          else tdCancelDrop(id);
        }
        // Refused while the release looked pending, whether the cancel was new or a saved one the server never recorded.
        const refused = releasing && error?.code === "operation_terminal";
        if (refused) tdReleaseRefusals.add(error);
        if (refused && current(mark)) { tdCancelRefused = id; gateTenantDeployments(); }
        if ((refused || error?.code === "operation_generation_stale") && current(mark)) focusAfterRun(TD("check"));
        throw error;
      }
      if (!current(mark)) return;
      // Keep the saved cancel until the answer names this operation and its reservation is released.
      const ack = deploymentAck(value, { operation: id });
      if (!ack) {
        const error = new Error("The server's answer did not confirm the cancel (it did not name this operation).");
        if (tdCancelPending === pending) error.deployRetry = true;
        throw error;
      }
      const stillReserved = deploymentReleasePending(ack);
      if (!stillReserved) tdCancelDrop(id);
      const view = tdShowOperation(ack);
      show(TD_MESSAGES.tdOperation, [
        stillReserved ? `${RELEASE_PENDING} Select Cancel again to resend the same cancel and finish the release.`
          : ack.phase === "cancelling" ? "Cancellation started but is not finished. Select Cancel again to finish it."
          : ack.phase === "cancelled" ? "Cancelled. No Azure resources were deleted by this action." : "The server answered:",
        view.headline,
        `Next step: ${typeof ack.next_step === "string" ? ack.next_step : "--"}`,
        ...(stillReserved ? [deploymentCancelScope(pending.principal, pending.scope)] : []),
      ].join("\n"));
      await tdReload(mark);
    }, (error) => deploymentExplain(error, tdReleaseRefusals.has(error) ? RELEASE_HINTS : DEPLOY_HINTS));
    // DD-002 delivery. Each click reads the status first and sends one new request (a fresh key) only after a
    // confirmation; nothing is ever resent, so a retry or re-render can never mint. A lost token is recovered only
    // by Replace, which needs the consent box ticked for the exact candidate.
    const DELIVERY_ACTIONS = { issue: "issue-credentials", acknowledge: "acknowledge-delivery", replace: "replace-credentials" };
    const deliveryExplain = (error) => {
      const text = deploymentExplain(error, DELIVERY_HINTS);
      if (error?.application) {
        const hint = "Check status for the application key. If its token was lost, replace that key, not the validator.";
        if (text.includes(DELIVERY_UNKNOWN)) return text.replace(DELIVERY_UNKNOWN, hint);
        return !Number.isInteger(error.status) || error.status >= 500 ? `${text}\n${hint}` : text;
      }
      const unknown = error?.deliveryMint === true && (!Number.isInteger(error?.status) || error.status >= 500) && !text.includes(DELIVERY_UNKNOWN);
      return unknown ? `${text}\n${DELIVERY_UNKNOWN}` : text;
    };
    async function tdDeliver(mark, verb, application = false) {
      need("tenantDeployments");
      const id = tdOperationId();
      const grant = verb === "acknowledge" ? null : deliveryGrant({
        name: $(TD("grant-name")).value, days: $(TD("grant-days")).value, graphs: $(TD("grant-graphs")).value,
        operations: DELIVERY_OPS.filter((op) => $(TD(`grant-op-${op}`)).checked),
      }, Date.now());
      show(TD_MESSAGES.tdDelivery, "Reading the operation's current status first…");
      const consent = verb === "acknowledge" ? tdAckFor : verb === "replace" ? tdReplaceFor : null;
      const selected = application && applicationState(tdOp);
      const op = await tdRead(mark, id);
      if (!op) return;
      const state = deliveryState(op), active = application && applicationState(op);
      const candidate = application ? active?.delivery : state.delivery;
      const refused = application ? (!active || !selected || (verb === "issue" ? candidate !== null : !sameCandidate(selected.delivery, candidate))
        ? "Application access changed. Check the current key before continuing." : "")
        : !state.open ? state.reason
        : verb === "issue" ? (candidate ? `A credential was already issued for this operation (generation ${candidate.generation}, credential ID ${candidate.credentialId}).` : "")
        : !candidate ? "No credential has been issued for this operation yet."
        : candidate.acknowledged ? "This candidate is already acknowledged; delivery for this operation is done."
        : !sameCandidate(consent, candidate) ? "The candidate is not the one you confirmed (it changed, or the box was unticked). Read the details above and tick the box again."
        : "";
      if (refused) { show(TD_MESSAGES.tdDelivery, `${refused} Nothing was sent.`); return; }
      const action = application ? (verb === "issue" ? "issue-application-key" : "replace-application-key") : DELIVERY_ACTIONS[verb];
      const { path, body } = deliveryRequest(op, idempotencyKey(), action, { grant, delivery: candidate });
      const tenant = typeof op.tenant_id === "string" ? op.tenant_id : "--";
      const named = candidate ? `credential ID ${candidate.credentialId} (generation ${candidate.generation})` : "";
      const confirm = application ? [
        candidate ? `Permanently revoke application ${named} and replace it for tenant ${tenant}?` : `Issue an application key for tenant ${tenant}?`,
        `Grant: ${deliveryGrantText(grant)}.`,
        "This key grants access through the gateway. The validator is unchanged. Copy the new token now; it cannot be retrieved later.",
      ] : verb === "issue" ? [
        `Issue the first credential for tenant ${tenant} (operation ${id})?`,
        `Grant: ${deliveryGrantText(grant)}.`,
        "Its token is shown once, on this page only, and is stored nowhere: copy it before you dismiss it or leave the page.",
      ] : verb === "acknowledge" ? [
        `Acknowledge ${named} for tenant ${tenant}?`,
        "Confirm only if its token is stored safely: once acknowledged, this candidate can no longer be replaced here.",
        "A configured worker may verify an existing writer and renew its validator. Creating a writer requires separate operator approval and platform checks.",
      ] : [
        `Replace ${named} for tenant ${tenant}?`,
        "This revokes it for good: its token stops working at once and cannot be restored.",
        `A new candidate (generation ${candidate.generation + 1}) is issued with this grant: ${deliveryGrantText(grant)}. Its token is shown once, on this page only.`,
      ];
      confirm.push("This does not route the tenant, deploy anything or enable production provisioning by itself.");
      if (!await ctx.confirm(confirm.join("\n"))) { if (current(mark)) show(TD_MESSAGES.tdDelivery, "Nothing was sent."); return; }
      if (!current(mark) || (application && (tdOperationField() !== id || tdOp !== op))) return;
      if (verb !== "acknowledge") tdShowToken(null);
      show(TD_MESSAGES.tdDelivery, "Sending…");
      const inspectorSummary = { action, operation: id,
        ...(candidate ? { delivery_generation: candidate.generation, credential_id: candidate.credentialId } : {}),
        ...(grant ? { grant } : {}) };
      let value;
      try { value = await ctx.api("POST", path, body, { data: false, sensitive: true, inspectorSummary }); }
      catch (error) { if (verb !== "acknowledge" && error && typeof error === "object") { error.deliveryMint = true; error.application = application; } throw error; }
      // A late answer (signed out or reconnected meanwhile) is dropped with any token in it.
      if (!current(mark) || (application && (tdOperationField() !== id || tdOp !== op))) return;
      const ack = deploymentAck(value, { operation: id });
      const d = application ? value?.application_key : value?.delivery;
      if (!ack || !object(d) || !Number.isSafeInteger(d.generation) || typeof d.credential_id !== "string" || !DELIVERY_CREDENTIAL.test(d.credential_id)
        || (application && (value.action !== action || !applicationState(ack)?.delivery || ack.tenant_id !== tenant
          || ack.receipt_digest !== op.receipt_digest || ack.lifecycle_generation !== op.lifecycle_generation
          || ack.operation_generation !== op.operation_generation || !sameCandidate(state.delivery, deliveryState(ack).delivery)))
        || !deliveryBound(verb, candidate, d, application ? ack.observed?.application_key : ack.observed?.credential_delivery, value.token)) {
        const error = new Error("The server's answer did not confirm this delivery (it did not name this operation and exactly the candidate this request acted on). Any token in it was discarded.");
        if (verb !== "acknowledge") error.deliveryMint = true;
        error.application = application;
        throw error;
      }
      tdAckFor = tdReplaceFor = null;
      tdShowOperation(ack);
      const which = `generation ${d.generation}, credential ID ${d.credential_id}`;
      const revoked = Array.isArray(d.revoked) && d.revoked.length ? ` Revoked: ${d.revoked.filter((r) => typeof r === "string").join(", ")}.` : "";
      if (verb === "acknowledge") {
        tdShowToken(null);
        show(TD_MESSAGES.tdDelivery, `Acknowledged ${which}. Delivery for this operation is done; any token shown here was removed from the page. Check writer readiness separately.`);
        return;
      }
      if (typeof value.token === "string" && value.token) {
        tdShowToken({ value: value.token, generation: d.generation, credentialId: d.credential_id, operation: id, tenant: typeof ack.tenant_id === "string" ? ack.tenant_id : null, application });
        show(TD_MESSAGES.tdDelivery, application ? `Application key ${which}. Copy the token now, store it safely, then Dismiss. The validator is unchanged.`
          : `${verb === "issue" ? "Issued" : "Replaced"}: candidate ${which}.${revoked} Copy its token from the box below now, store it safely, then Dismiss and Acknowledge. Issuing a credential does not activate a route.`);
      } else {
        show(TD_MESSAGES.tdDelivery, `The server answered without a token: this request had already been applied, and a token is returned only once. ${application ? "Application key" : "Candidate"} ${which}.${revoked} If you do not hold its token, replace it.`);
      }
    }
    for (const verb of Object.keys(DELIVERY_ACTIONS)) on(TD(verb), "tdDelivery", (mark) => tdDeliver(mark, verb), deliveryExplain);
    on(TD("application"), "tdDelivery", (mark) => tdDeliver(mark, applicationState(tdOp)?.delivery ? "replace" : "issue", true), deliveryExplain);
    const tdConsent = (box, set) => $(TD(box)).addEventListener("change", () => {
      const state = tdOp && tdOperationField() === tdOp.operation_id ? deliveryState(tdOp) : null;
      const candidate = state?.open && state.delivery && !state.delivery.acknowledged ? state.delivery : null;
      set($(TD(box)).checked && candidate ? { generation: candidate.generation, credentialId: candidate.credentialId } : null);
      gateTenantDeployments();
    });
    tdConsent("ack-confirm", (value) => { tdAckFor = value; });
    tdConsent("replace-confirm", (value) => { tdReplaceFor = value; });
    on(TD("token-copy"), "tdDelivery", async () => {
      if (!tdToken) throw new Error("No token to copy.");
      const token = tdToken;
      if (typeof navigator === "undefined" || !navigator.clipboard) throw new Error(`Clipboard unavailable (it needs HTTPS or localhost), so the token cannot be copied; it is never shown in full. If you cannot copy it, replace the ${token.application ? "application key" : "candidate"} later.`);
      await navigator.clipboard.writeText(token.value);
      if (token === tdToken) show(TD_MESSAGES.tdDelivery, `Token copied to the clipboard. Store it in a secret manager, then Dismiss${token.application ? "" : " and Acknowledge"}.`);
    }, deliveryExplain);
    on(TD("token-dismiss"), "tdDelivery", async () => {
      tdShowToken(null);
      show(TD_MESSAGES.tdDelivery, "Token removed from this page. It cannot be shown again.");
    }, deliveryExplain);
    // Choosing a file replaces the pasted text (and the other way round).
    for (const p of TD_PROFILES) {
      $(TD(`${p}-file`)).addEventListener("change", () => {
        const file = $(TD(`${p}-file`)).files?.[0];
        if (file) $(TD(`${p}-text`)).value = "";
        $(TD(`${p}-note`)).textContent = file ? `Using the file ${file.name} (${file.size} bytes) exactly as it is. Its SHA-256 appears in the confirmation before anything is sent.` : "";
      });
      $(TD(`${p}-text`)).addEventListener("input", () => {
        if ($(TD(`${p}-file`)).files?.length) { $(TD(`${p}-file`)).value = ""; $(TD(`${p}-note`)).textContent = "Using the pasted text instead of the file."; }
      });
    }
    function tdFormEdited(form) {
      if (form === "tdReaders") {
        clearPrepared();
        tdReadersRevision++;
      }
      const pending = tdPending[form];
      // Keep the exact planned retry, but don't clear edited fields on a late answer.
      if (pending?.plan) tdPending[form] = { ...pending };
      else delete tdPending[form];
    }
    for (const [form, ids] of Object.entries(TD_FORM_FIELDS)) {
      for (const id of ids) for (const type of ["input", "change"]) $(id).addEventListener(type, () => tdFormEdited(form));
    }
    for (const field of [readerRequestId, readerOrigin]) {
      field.addEventListener("input", tdShowReadersPlan);
      field.addEventListener("change", tdShowReadersPlan);
    }
    tdShowReadersPlan();
    $(TD("readers-mode")).addEventListener("change", () => { readersPresent.hidden = $(TD("readers-mode")).value !== "present"; });
    $(TD("operation")).addEventListener("input", () => {
      clearSeedReport();
      clearPrepared();
      if (tdCancelPending?.operation !== tdOperationField()) tdCancelPending = null;
      gateTenantDeployments();
    });
    function reset() {
      clearSeedReport();
      clearPrepared();
      tdAfter = null; tdPage = 0;
      tdStatus("Tenant deployment operations not loaded.", "idle");
      cList("tenant-deployment-list", [], () => null);
      tdPending = {}; tdCancelPending = null; tdOp = null; tdCancelRefused = null;
      tdShowToken(null); tdAckFor = tdReplaceFor = null; tdShowReaderTrust(null);
      $(TD("operation-status")).textContent = "No operation selected.";
      cList(TD("operation-facts"), [], () => null);
      for (const id of Object.values(TD_MESSAGES)) show(id, "");
    }
    function gate(offline = false) { gateTenantDeployments(offline); }
    return {
      reset,
      gate,
      capabilities(caps) {
        const principal = deploymentPrincipal(caps);
        if (tdPrincipal !== principal) { clearSeedReport(); clearPrepared(); }
        // Another account starts with an empty dedicated form; the same account only chooses its slot again.
        if (tdPrincipal !== principal) for (const id of [DED("name"), DED("max-vectors")]) $(id).value = "";
        tdPrincipal = tdLastPrincipal = principal;
        dedicatedLoad(caps);
        tdShowReadersPlan(); tdCancelSweep(() => false); gate();
      },
      disconnect(options = {}) {
        if (options?.sessionEnded === true) {
          const who = tdPrincipal ?? tdLastPrincipal;
          const token = options.rejectedToken === true;
          tdCancelSweep((owner) => owner === who || (token && owner === "admin_token"));
          tdLastPrincipal = null;
        }
        tdPrincipal = null; reset();
        $(TD("operation")).value = ""; $(TD("ready-app")).value = ""; $(TD("ready-validator")).value = "";
        for (const form of Object.keys(TD_FORM_FIELDS)) tdClearForm(form);
        $(TD("grant-name")).value = ""; $(TD("grant-graphs")).value = ""; $(TD("grant-days")).value = "30";
        for (const op of DELIVERY_OPS) $(TD(`grant-op-${op}`)).checked = false;
        dedicatedForget();
        gate(true);
      },
      forgetAccountCancels() { tdCancelSweep((owner) => owner.startsWith("user:")); },
    };
  }
  const utils = {
    tenantName, maxVectors, tenantId, utf8Length,
    tenantDeploymentAvailability,
    deploymentListPath, deploymentRequest, deploymentView, deploymentList, deploymentBlocked, deploymentExplain,
    sha256Hex, deploymentContent, deploymentCreateSubmission, deploymentReadersSubmission, deploymentRetireSubmission, deploymentTerminal,
    deploymentCancelRequest, deploymentCancelConfirm, deploymentRetryable, deploymentProfileText, DEPLOY_HINTS, DEPLOY_SETTLED,
    deploymentReleasePending, deploymentReleaseConfirm, deploymentSavedCancel, deploymentAck, DEPLOY_PHASES, DEPLOY_KINDS,
    RELEASE_PENDING, RELEASE_LOST, RELEASE_REFUSED, deploymentPrincipal, deploymentApiScope, deploymentCancelOwner,
    deploymentCancelScope, DEPLOY_RETRY_AFTER_FIX, deliveryGrant, deliveryState, deliveryRequest, deliveryMask,
    deliveryBound, deliveryGrantText, DELIVERY_OPS, DELIVERY_HINTS, DELIVERY_UNKNOWN, TD_MESSAGES,
    deploymentReadyRequest, deploymentReadyReport, READY_HINTS, deploymentPairedReceipt,
    deploymentDedicatedProfiles, deploymentDedicatedSubmission, deploymentDedicatedReceipt, deploymentDedicatedExplain,
  };
  const api = { init, utils };
  if (typeof window !== "undefined") window.VLiteTenantDeployments = api;
  if (typeof module !== "undefined" && module.exports) module.exports = api;
})();
