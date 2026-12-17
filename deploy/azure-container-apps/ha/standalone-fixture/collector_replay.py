"""Offline replay of retained synthetic standalone collector evidence."""

from observe_process import LaunchLedger, WriterWitness, check_expected, reconcile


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
