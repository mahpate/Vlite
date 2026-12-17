"""Offline verdict for one strict, overlapping, encrypted ACA cutover (TEST-ONLY, never qualifies).

The trusted caller has already replayed both closed role directories with
observe_process.reconcile (independent launch ledgers; the writer with its
causal witness). This helper only relates those reports to one finalized
maintenance journal and one overlapping CutoverSampler run on the witness
host's CLOCK_MONOTONIC. It reuses observe_process.causal_writer_gap and the
strict local-topology.py evaluate_cutover, and keeps no secret, body,
transport or sampler error text, or raw sample in its summary.
"""
import importlib.util
import math
import re
from fractions import Fraction
from pathlib import Path

import observe_process

_SPEC = importlib.util.spec_from_file_location("local_topology", Path(__file__).resolve().parent / "local-topology.py")
topology = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(topology)

NS = 10**9
HEX32 = re.compile(r"[0-9a-f]{32}")
TIMES = ("t0", "t1", "wall_start", "wall_finish")
GATEWAY_EXIT = ("started", "shutdown", "unparsed", "returncode", "fallbacks", "drain_timeouts")
STRICT_FIELDS = ("samples", "valid_samples", "gap_valid_samples", "past_bound_valid_samples", "position_regressions",
                 "completion_regressions", "below_floor", "below_candidate", "writer_served_200", "max_applied_age_ms",
                 "max_start_interval_s", "max_wall_start_interval_s", "wall_clock_backwards_intervals",
                 "writer_hold_s")


def _ns(t):
    """Integer ns bounds of a float read of the same monotonic clock (CPython float seconds err < 2 ulp)."""
    exact = Fraction(t) * NS
    pad = 2 * math.ceil(math.ulp(t) * NS) + 1
    return math.floor(exact) - pad, math.ceil(exact) + pad


def _time(value):
    return type(value) in (int, float) and 0 < value < 2**64 / NS


def _u64(value):
    return type(value) is int and 0 < value < 2**64


def _processes(report, role):
    processes = report.get("processes") if isinstance(report, dict) else None
    if (not isinstance(processes, list) or not processes or report.get("qualified") is not False
            or report.get("role") != role
            or not all(isinstance(p, dict) and isinstance(p.get("launch"), str) and HEX32.fullmatch(p["launch"])
                       and isinstance(p.get("exit"), dict) for p in processes)
            or len({p["launch"] for p in processes}) != len(processes)):
        raise ValueError(f"malformed {role} report")
    return processes


def _gateway(report):
    processes = _processes(report, "gateway")
    for row in (p["exit"] for p in processes):
        if (any(type(row.get(k)) is not int for k in GATEWAY_EXIT) or row["started"] != 1 or row["shutdown"] != 1
                or row["unparsed"] or row["returncode"] or row["drain_timeouts"] or row["fallbacks"] < 0):
            raise ValueError("incomplete gateway report")
    fallbacks = sum(p["exit"]["fallbacks"] for p in processes)
    if type(report.get("fallbacks")) is not int or report["fallbacks"] != fallbacks:
        raise ValueError("incomplete gateway report")
    return fallbacks, len(processes)


def _journal(journal, operation_id, predecessor, floor_sequence):
    """Successor epoch, candidate sequence and reclaimed bytes of the matching compacted journal."""
    facts = [journal.get(k) for k in ("source", "candidate")] if isinstance(journal, dict) else [None]
    if (not all(isinstance(f, dict) and _u64(f.get("sequence")) and _u64(f.get("bytes")) for f in facts)
            or journal.get("schema") != "vlite.maintenance-journal/1" or journal.get("step") != "finalized"
            or journal.get("outcome") != "compacted" or journal.get("operation_id") != operation_id
            or not topology.planned_revision(journal)
            or not _u64(journal.get("frozen_epoch")) or journal["frozen_epoch"] != predecessor + 1
            or type(journal.get("reclaimed_bytes")) is not int):
        raise ValueError("journal does not finalize a compacted successor for this operation")
    source, candidate = facts
    reclaimed = journal["reclaimed_bytes"]
    if (source["sequence"] != candidate["sequence"] or candidate["sequence"] < floor_sequence
            or source["bytes"] - candidate["bytes"] != reclaimed or reclaimed < topology.MIN_RECLAIMED):
        raise ValueError("journal does not finalize a compacted successor for this operation")
    return journal["frozen_epoch"], candidate["sequence"], reclaimed


def _check_samples(samples, origin, observed_end, lanes):
    """Overlapping sampler output: start order, monotonic starts, completion order by t1."""
    if not isinstance(samples, list) or not samples or not all(isinstance(s, dict) for s in samples):
        raise ValueError("missing samples")
    completed = [None] * len(samples)
    in_flight = []
    for index, s in enumerate(samples):
        order = s.get("completion_order")
        if (not all(_time(s.get(k)) for k in TIMES) or s["t1"] < s["t0"] or s["wall_finish"] < s["wall_start"]
                or not origin <= s["t0"] <= observed_end
                or (not index and s["t0"] - origin > topology.CUTOVER_MAX_START_INTERVAL)
                or (index and s["t0"] < math.nextafter(samples[index - 1]["t0"] + topology.CUTOVER_INTERVAL, 0))
                or type(s.get("start_order")) is not int or s["start_order"] != index
                or type(order) is not int or not 0 <= order < len(samples) or completed[order] is not None):
            raise ValueError("malformed or regressing sample timing")
        if (any(type(s.get(k)) is not bool for k in ("reader", "lineage_ok", "vector_ok"))
                or any(s.get(k) is not None and type(s[k]) is not int
                       for k in ("status", "epoch", "sequence", "applied_age_ms"))
                or (s.get("status") == 200 and (s.get("transport") is not None or s.get("code") is not None
                                                or not _u64(s.get("sequence")) or not _u64(s.get("epoch"))))):
            raise ValueError("malformed read evidence")
        completed[order] = s["t1"]
        in_flight = [end for end in in_flight if end > s["t0"]]
        in_flight.append(s["t1"])
        due = s["t0"] + topology.CUTOVER_INTERVAL
        if len(in_flight) > lanes or (len(in_flight) == lanes and due <= observed_end and min(in_flight) >= due):
            raise ValueError("overlapping sampler exceeded lane capacity")
    if any(b < a for a, b in zip(completed, completed[1:])):
        raise ValueError("malformed or regressing sample timing")


def evaluate_causal_window(*, writer_report, gateway_report, operation_id, origin, cycle_start, observed_end, wall_end,
                           high_water, journal, samples, lanes, thread_error, thread_alive, thread_stopped):
    """Bounded, nonsecret verdict; raises ValueError on malformed, missing or inconsistent input."""
    if not isinstance(operation_id, str) or not HEX32.fullmatch(operation_id):
        raise ValueError("invalid operation id")
    gateway_fallbacks, gateway_processes = _gateway(gateway_report)
    _processes(writer_report, "writer")
    if not all(_time(t) for t in (origin, cycle_start, observed_end, wall_end)) or not origin < cycle_start < observed_end:
        raise ValueError("invalid observation times")
    if not isinstance(high_water, (tuple, list)) or len(high_water) != 2 or not all(_u64(x) for x in high_water):
        raise ValueError("invalid reader high-water")
    predecessor, floor_sequence = high_water
    successor, candidate, reclaimed = _journal(journal, operation_id, predecessor, floor_sequence)
    if type(lanes) is not int or lanes != 4 or not (thread_error is None or isinstance(thread_error, str)) or not all(
            type(flag) is bool for flag in (thread_alive, thread_stopped)):
        raise ValueError("invalid sampler health")
    _check_samples(samples, origin, observed_end, lanes)

    # The same gap must hold for every ns reading of both float observation times.
    (start_lo, start_hi), (end_lo, end_hi) = _ns(cycle_start), _ns(observed_end)
    try:
        gap = observe_process.causal_writer_gap(writer_report, operation_id, start_lo, end_hi)
        if gap != observe_process.causal_writer_gap(writer_report, operation_id, start_hi, end_lo):
            raise ValueError("writer gap depends on clock rounding")
    except (KeyError, TypeError, AttributeError):
        raise ValueError("malformed writer report") from None
    exit_upper, restart_lower = gap["exit_upper_ns"], gap["restart_lower_ns"]
    refused = restart_lower < gap["successor_lower_ns"]
    hold_ns = restart_lower - exit_upper
    bound = exit_upper + topology.READER_STALENESS_MS * 10**6
    epochs = {predecessor, successor}
    past_bound = sum(1 for s in samples if topology.cutover_valid(s, {predecessor}) and s["sequence"] == candidate
                     and _ns(s["t0"])[0] > bound and _ns(s["t1"])[1] < restart_lower)
    baseline = samples[0]["t1"] < cycle_start and topology.cutover_converged(samples[0], predecessor, floor_sequence)
    # Subtract exact witness times in the shared evaluator; separately rounding the
    # endpoints inward can shorten a hold of exactly 20 seconds by one float step.
    marks = [("exit", Fraction(exit_upper, NS))]
    if refused:
        marks.append(("launch", Fraction(restart_lower, NS)))
    marks.append(("launch", Fraction(gap["successor_lower_ns"], NS)))
    strict = topology.evaluate_cutover(
        samples, origin=origin, cycle_start=cycle_start, observed_end=observed_end, wall_end=wall_end,
        floor=(predecessor, floor_sequence), predecessor=predecessor, successor=successor, candidate=candidate,
        writer_marks=marks, fallbacks=(0, gateway_fallbacks), thread_error=thread_error, thread_alive=thread_alive,
        thread_stopped=thread_stopped, planned_cut=True)

    failures = []
    if hold_ns < topology.PLANNED_MIN_GAP * NS:
        failures.append(f"writer hold below {topology.PLANNED_MIN_GAP}s from causal exit to first restart attempt")
    if not past_bound:
        failures.append("no complete fresh valid read strictly inside the hold past the reader staleness bound")
    if not baseline:
        failures.append("no converged predecessor read completed before the cycle")
    if any(s["epoch"] == successor and _ns(s["t1"])[0] <= gap["successor_lower_ns"]
           or s["epoch"] == predecessor and s["sequence"] > candidate
           for s in samples if topology.cutover_valid(s, epochs)):
        failures.append("reader position inconsistent with the sealed cut or successor launch")
    if gateway_fallbacks:
        failures.append("gateway reader fallbacks observed")
    if thread_error is not None or not thread_alive or not thread_stopped:
        failures.append("sampler thread unhealthy")
    if not strict["passed"]:
        failures.append("strict cutover checks failed")
    return {"qualified": False, "passed": not failures, "failures": failures, "failure_count": len(failures),
            "operation_id": operation_id, "predecessor_launch": gap["predecessor"],
            "successor_launch": gap["successor"], "predecessor_epoch": predecessor, "successor_epoch": successor,
            "high_water_sequence": floor_sequence, "candidate_sequence": candidate, "reclaimed_bytes": reclaimed,
            "hold_ns": hold_ns, "refused_restart": refused, "past_bound_valid_samples": past_bound,
            "gateway_processes": gateway_processes, "gateway_fallbacks": gateway_fallbacks,
            "sampler": {"alive_at_stop": thread_alive, "stopped": thread_stopped, "error": thread_error is not None},
            "strict": {"passed": strict["passed"], "failure_count": strict["failure_count"],
                       **{k: strict.get(k) for k in STRICT_FIELDS}}}
