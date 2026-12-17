"""Offline replay of retained synthetic standalone collector evidence."""

import hashlib
import json
from pathlib import Path
import re
import tempfile
import zlib

from observe_process import MAX_LAUNCHES, LaunchLedger, WriterWitness, check_expected, reconcile, unique


_ROLES = ("writer", "gateway")


def _role_map(value):
    if not isinstance(value, dict) or set(value) != set(_ROLES):
        raise ValueError
    return value


def _same_json(retained, replayed):
    if type(retained) is not type(replayed):
        return False
    if isinstance(replayed, dict):
        return retained.keys() == replayed.keys() and all(
            _same_json(retained[key], value) for key, value in replayed.items())
    if isinstance(replayed, list):
        return len(retained) == len(replayed) and all(
            _same_json(a, b) for a, b in zip(retained, replayed))
    return retained == replayed


def replay_collector(*, receipt_root, permit_root, expected, snapshots, evidence) -> dict:
    """Return fresh unqualified writer and gateway reports, or raise a sanitized ValueError.

    The roots are trusted local Paths. Supply independent identity pins and
    chronological minimumLaunches lists per role, and duplicate-key-checked
    JSON evidence. Replay does not authenticate the export or prove completeness.
    """
    try:
        _role_map(expected)
        _role_map(snapshots)
        if not isinstance(evidence, dict):
            raise ValueError
        pins = _role_map(evidence["pins"])
        rosters = _role_map(evidence["rosters"])
        grants = _role_map(evidence["grants"])
        retained = _role_map(evidence["reports"])
        for role in _ROLES:
            pin = expected[role]
            if not isinstance(pin, dict) or not isinstance(snapshots[role], list):
                raise ValueError
            check_expected(pin)
            if pin["role"] != role or not _same_json(pins[role], pin):
                raise ValueError
        writer, gateway = expected["writer"], expected["gateway"]
        if writer["deployment"] != gateway["deployment"] or writer["app"] == gateway["app"]:
            raise ValueError

        witness = WriterWitness.replay(evidence["published"], evidence["observed"])
        reports = {}
        for role in _ROLES:
            receipts, permits = receipt_root / role, permit_root / role
            if receipts.is_symlink() or permits.is_symlink():
                raise ValueError
            causal = role == "writer"
            ledger = LaunchLedger.replay(permits, expected[role], grants[role], causal=causal)
            roster = dict(ledger.roster)
            if not _same_json(rosters[role], roster):
                raise ValueError
            report = reconcile(receipts, expected[role], roster, ledger=ledger,
                               witness=witness if causal else None, snapshots=snapshots[role])
            if not _same_json(retained[role], report):
                raise ValueError
            reports[role] = report
        return reports
    except (KeyError, OSError, RecursionError, TypeError, ValueError):
        pass
    # Do not carry parser errors, paths, or evidence keys in the exception context.
    raise ValueError("invalid collector replay evidence")


def _restore_roles(root, files):
    for role, rows in _role_map(files).items():
        if not isinstance(rows, dict) or not 0 < len(rows) <= MAX_LAUNCHES:
            raise ValueError
        directory = root / role
        directory.mkdir(parents=True)
        for name, text in rows.items():
            if (not re.fullmatch(r"[0-9a-f]{32}\.jsonl", name)
                    or not isinstance(text, str) or len(text) > 8192):
                raise ValueError
            with (directory / name).open("xb") as stream:
                stream.write(text.encode("ascii"))


def _clock_span(doc):
    from collector_clock import MAX_DIVERGENCE_NS, MAX_ELAPSED_BOOTTIME_NS, MAX_INTERVAL_NS

    for field, cap in (("max_clock_intervals_ns", MAX_INTERVAL_NS), ("clock_divergence_ns", MAX_DIVERGENCE_NS - 1)):
        values = doc[field]
        if not isinstance(values, list) or len(values) != 3 or not all(type(n) is int and 0 <= n <= cap for n in values):
            raise ValueError
    start, end = doc["monotonic_start_ns"], doc["monotonic_end_ns"]
    elapsed, intervals, spread = doc["elapsed_boottime_ns"], doc["max_clock_intervals_ns"], doc["clock_divergence_ns"]
    if (type(start) is not int or type(end) is not int or not 0 < start < end
            or type(elapsed) is not int or not 0 < elapsed < MAX_ELAPSED_BOOTTIME_NS
            or abs(end - start - elapsed) > spread[2] or spread[1]
            or not 0 < intervals[1] <= end - start or not 0 < intervals[2] <= elapsed
            or any(abs(intervals[i] - intervals[1]) > spread[i] for i in (0, 2))
            or not all(start <= t <= end for t in doc["published"].values())
            or not all(start <= pair[1] <= end for seen in doc["observed"].values() for pair in seen.values())):
        raise ValueError
    return start, end


def replay_export(*, archive, sha256, plan, snapshots, records):
    """Replay a closed, independently digest-checked controller export against operator records."""
    import causal_window
    from collect import MAX_BYTES, gateway_url, sequence_floor

    try:
        gateway_url(plan)
        if (not isinstance(archive, bytes) or len(archive) > MAX_BYTES
                or hashlib.sha256(archive).hexdigest() != sha256):
            raise ValueError
        decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
        raw = decoder.decompress(archive, MAX_BYTES + 1)
        if len(raw) > MAX_BYTES or not decoder.eof or decoder.unused_data:
            raise ValueError
        doc = json.loads(raw.decode("ascii"), object_pairs_hook=unique)
        if (doc["qualified"] is not False or not all(_same_json(doc[k], v) for k, v in plan.items())
                or set(doc["cycles"]) != {"manual", "scheduled"} or set(records) != set(doc["cycles"])):
            raise ValueError
        with tempfile.TemporaryDirectory() as private:
            receipts, permits = Path(private, "receipts"), Path(private, "permits")
            _restore_roles(receipts, doc["receipts"])
            _restore_roles(permits, doc["permits"])
            reports = replay_collector(receipt_root=receipts, permit_root=permits, expected=plan["pins"],
                                       snapshots=snapshots, evidence=doc)
        start, end = _clock_span(doc)
        verdicts = {}
        previous_sequence = 0
        for epoch, phase in enumerate(("manual", "scheduled"), 1):
            cycle = doc["cycles"][phase]
            record = records[phase]
            journal = record["journal"]
            sequence = cycle.pop("candidate_sequence")
            if (not _same_json(cycle["high_water"], record["high_water"]) or cycle["high_water"][0] != epoch
                    or cycle["high_water"][1] < previous_sequence
                    or cycle["operation_id"] != record["operation_id"]
                    or cycle.pop("cut_revision") != journal["cut_revision"]
                    or not _same_json(sequence, journal["candidate"]["sequence"])
                    or (phase == "manual" and journal["cut_revision"] != record["expected_revision"])
                    or (phase == "scheduled" and (cycle["operation_id"] == records["manual"]["operation_id"]
                        or journal["cut_revision"] == records["manual"]["expected_revision"]))
                    or causal_window._ns(cycle["origin"])[0] < start
                    or causal_window._ns(cycle["observed_end"])[1] > end):
                raise ValueError
            verdicts[phase] = causal_window.evaluate_causal_window(
                writer_report=reports["writer"], gateway_report=reports["gateway"], journal=journal, **cycle)
            # Joining outstanding requests precedes the next cycle, not just its stop timestamp.
            start = max(causal_window._ns(t)[1] for t in [cycle["observed_end"], *(s["t1"] for s in cycle["samples"])])
            if start > end:
                raise ValueError
            previous_sequence = sequence_floor(sequence, cycle["samples"])
        return verdicts
    except (IndexError, KeyError, OSError, OverflowError, RecursionError, TypeError, ValueError, zlib.error):
        pass
    raise ValueError("invalid collector export")
