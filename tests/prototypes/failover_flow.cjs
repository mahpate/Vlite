// HA:ITEM-044 slice 5: a test-only, non-actuating dashboard flow prototype for
// manual failover. It drives the test-only prototype routes through an injected
// fetch, keeps no storage and renders plain text. It is not shipped in
// src/dashboard, is not a failover, grants no authority and qualifies nothing.
"use strict";

const contract = require("../fixtures/ha/failover-prototype-contract.json");

const explanations = Object.freeze({
  admin_auth_required: "Admin authentication is not configured; nothing was done.",
  unauthorized: "The token was missing or wrong; nothing was done.",
  read_only: "A read-only token may only view the operation.",
  invalid_json: "The request had unknown or missing fields; nothing was done.",
  invalid_arguments: "A value was not in its exact form; nothing was done.",
  failover_ack_mismatch: "The acknowledgement did not match the exact report shown.",
  failover_report_stale: "The fake authority changed since the report; request a new report.",
  failover_fence_unconfirmed: "The writer fence was not confirmed by the server; nothing was dispatched.",
  failover_already_dispatched: "A transfer was already sent; only reconciliation can follow.",
  failover_not_dispatched: "Nothing was dispatched, so there is nothing to reconcile.",
  failover_cancelled: "The operation was cancelled before dispatch.",
  failover_already_transferred: "The transfer was already reconciled.",
  failover_conflict: "Another successor won on the fake authority; stop and inspect.",
  failover_operation_terminal: "This operation is sealed and over; it never reruns.",
  failover_authority_invalid: "The fake authority record was invalid; stop and inspect.",
  failover_target_unserialized: "The target is not serialized; nothing was dispatched.",
  lifecycle_reserved: "Another lifecycle operation holds the slot; nothing was done.",
  failover_indeterminate: "The outcome is unknown; stop and inspect, never retry.",
  failover_journal_unavailable: "The journal is unavailable; stop and inspect.",
});

// Codes after which the flow stops and only re-reads the operation. An
// indeterminate transfer may still be reconciled, never resent.
const HALTING = new Set([
  "failover_conflict",
  "failover_authority_invalid",
  "failover_journal_unavailable",
  "failover_indeterminate",
]);
const ACK_FIELDS = ["report_digest", "report_generation", "epoch", "revision"];
const [LABEL_HEADER, LABEL_VALUE] = contract.header;

function createFailoverFlow({ fetch, token }) {
  const state = {
    phase: "ready",
    operation: null,
    refused: null,
    halted: null,
    transferAttempted: false,
  };

  function halt(reason) {
    state.phase = "halted";
    state.halted = reason;
    return { refused: "halted" };
  }

  async function call(method, path, body) {
    let response;
    let text;
    try {
      response = await fetch(path, {
        method,
        headers: {
          authorization: `Bearer ${token}`,
          ...(body === undefined ? {} : { "content-type": "application/json" }),
        },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
      text = await response.text();
    } catch {
      return halt("the request failed");
    }
    if (response.headers.get(LABEL_HEADER) !== LABEL_VALUE) {
      return halt("the response was not labelled non-actuating");
    }
    let json;
    try {
      json = JSON.parse(text);
    } catch {
      return halt("the response was not JSON");
    }
    if (!json || typeof json !== "object" || Array.isArray(json)) {
      return halt("the response was not an object");
    }
    for (const [key, value] of Object.entries(contract.envelope)) {
      if (json[key] !== value) return halt(`the response envelope misstated ${key}`);
    }
    if (json.operation !== undefined && !contract.states.includes(json.operation?.state)) {
      return halt("the response named an unknown state");
    }
    if (json.error !== undefined) {
      const code = json.error?.code;
      if (!Object.hasOwn(contract.refusals, code) || contract.refusals[code] !== response.status) {
        return halt("the response carried an unknown refusal");
      }
      state.refused = code;
      if (json.operation) state.operation = json.operation;
      if (HALTING.has(code) && !(code === "failover_indeterminate" && state.transferAttempted)) {
        halt(explanations[code]);
      }
      return { refused: code };
    }
    if (![200, 202].includes(response.status) || !json.operation) {
      return halt("the response was not a known outcome");
    }
    state.refused = null;
    state.operation = json.operation;
    return { operation: json.operation };
  }

  function guard() {
    return state.phase === "halted" ? { refused: "halted" } : null;
  }

  function post(action, body) {
    return guard() ?? call("POST", `/prototype/failover/${action}`, body);
  }

  return {
    state: () => structuredClone(state),
    // Re-reading is always allowed, even halted: it changes nothing.
    load: () => call("GET", "/prototype/failover"),
    report: () => post("report"),
    async acknowledge(input) {
      const blocked = guard();
      if (blocked) return blocked;
      if (Object.keys(input ?? {}).some((key) => !ACK_FIELDS.includes(key))) {
        return { refused: "invalid_arguments" };
      }
      const shown = state.operation?.report;
      const expected = shown && {
        report_digest: shown.digest,
        report_generation: shown.generation,
        epoch: shown.epoch,
        revision: shown.revision,
      };
      // Exact operator-entered strings only: no trimming, parsing or numbers.
      if (!expected || ACK_FIELDS.some((field) => typeof input[field] !== "string" || input[field] !== expected[field])) {
        return { refused: "failover_ack_mismatch" };
      }
      return post("acknowledge", expected);
    },
    async transfer() {
      if (state.transferAttempted) return { refused: "failover_already_dispatched" };
      const blocked = guard();
      if (blocked) return blocked;
      const digest = state.operation?.report?.digest;
      if (typeof digest !== "string") return { refused: "failover_ack_mismatch" };
      // Set before sending: whatever happens next, a transfer is never resent.
      state.transferAttempted = true;
      const result = await post("transfer", { report_digest: digest });
      if (state.phase !== "halted") state.phase = "reconcile_only";
      return result;
    },
    async reconcile() {
      const result = await post("reconcile");
      if (state.phase === "reconcile_only" && state.operation?.state === "transfer_prepared") {
        state.phase = "reconciled";
      }
      return result;
    },
    async cancel() {
      if (state.transferAttempted) return { refused: "failover_already_dispatched" };
      return post("cancel");
    },
    release: () => post("release"),
    render() {
      const lines = [
        "PROTOTYPE - non-actuating, fake in-memory authority (HA:ITEM-044 slice 5).",
        "This is not a failover and is not qualified; no writer was fenced and no authority was written.",
      ];
      const op = state.operation;
      if (op) {
        lines.push(`State: ${op.state}`);
        if (op.report) {
          lines.push(
            `Report: digest ${op.report.digest}, generation ${op.report.generation}, epoch ${op.report.epoch}, revision ${op.report.revision}`,
          );
        }
        if (op.state === "reconciling") {
          lines.push("Transfer sent to the fake port; outcome unknown until reconciled.");
        }
        const terminal = op.terminal_on_fake_authority;
        if (op.state === "transfer_prepared" && terminal) {
          lines.push(
            `transfer_prepared on the fake authority: epoch ${terminal.epoch}, phase ${terminal.phase}, writer ${terminal.writer_id ?? "none"}.`,
          );
        }
        if (op.replacement_started === false) lines.push("Replacement not started.");
      }
      if (state.refused) lines.push(`Refused: ${state.refused} - ${explanations[state.refused]}`);
      if (state.phase === "halted") lines.push(`Stop and inspect the authority: ${state.halted}`);
      return lines.join("\n");
    },
  };
}

module.exports = { contract, createFailoverFlow, explanations };
