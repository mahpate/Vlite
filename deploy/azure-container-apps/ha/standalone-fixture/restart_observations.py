"""Bound a same-replica ACA main restart using offline observations."""

import re
from datetime import datetime


_UTC_TIMESTAMP = re.compile(
    r"([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2})"
    r"(?:\.([0-9]+))?(?:Z|\+00:00)"
)


def _utc_key(value):
    match = _UTC_TIMESTAMP.fullmatch(value) if isinstance(value, str) else None
    if match is None:
        raise ValueError("Expected a UTC ISO timestamp")
    try:
        second = datetime.fromisoformat(match[1])
    except ValueError:
        raise ValueError("Invalid UTC ISO timestamp") from None
    # Compare fractional seconds exactly, including ACA's sub-microsecond precision.
    return second, (match[2] or "").rstrip("0")


def evaluate_restart(observations, *, revision, replica, start_utc, end_utc):
    """Return counts and pairs of observed UTC timestamps, or raise ValueError.

    The execution window includes both endpoints; a ready baseline must precede
    it. The first Waiting sample must be in the window, but the counter change
    and ready recovery may be observed later. A single poll can show both.
    These are sample bounds, not process timestamps, downtime, or qualification.
    """
    start, end = _utc_key(start_utc), _utc_key(end_utc)
    if start >= end:
        raise ValueError("Execution window must have positive duration")
    if not all(isinstance(value, str) and value.strip() for value in (revision, replica)):
        raise ValueError("Expected a revision and a replica")
    if not isinstance(observations, list) or not observations:
        raise ValueError("Expected a nonempty list of observations")

    baseline_count = previous_count = previous_time = previous_at = None
    pre_window_ready = None
    waiting_bounds = restart_bounds = recovery_bounds = None
    last_unready_state = None
    for row in observations:
        if not isinstance(row, dict):
            raise ValueError("Expected an observation object")
        at = row.get("at")
        time = _utc_key(at)
        if previous_time is not None and time <= previous_time:
            raise ValueError("Observation timestamps must strictly increase")
        if (not isinstance(row.get("revision"), str) or row["revision"] != revision
                or not isinstance(row.get("replica"), str) or row["replica"] != replica):
            raise ValueError("Observation does not match the expected revision and replica")
        ready, count, state = row.get("ready"), row.get("restarts"), row.get("state")
        if (type(ready) is not bool or type(count) is not int or count < 0
                or not isinstance(state, str) or state not in ("Running", "Waiting")
                or (ready and state != "Running")):
            raise ValueError("Invalid observation readiness, restart count, or state")

        if time < start:
            if not ready:
                raise ValueError("Pre-window observations must be Ready Running")
            pre_window_ready = at
        elif pre_window_ready is None:
            raise ValueError("Missing pre-window Ready Running baseline")

        if not ready:
            if recovery_bounds is not None:
                raise ValueError("Readiness regressed after recovery")
            if state == "Waiting":
                if waiting_bounds is None:
                    if time > end:
                        raise ValueError("First Waiting observation is outside the execution window")
                    waiting_bounds = (previous_at, at)
                elif last_unready_state == "Running":
                    raise ValueError("State regressed to Waiting")
            last_unready_state = state

        if baseline_count is None:
            baseline_count = count
        elif count != previous_count:
            if waiting_bounds is None or restart_bounds is not None or count != baseline_count + 1:
                raise ValueError("Expected a single restart counter increment at or after Waiting")
            restart_bounds = (previous_at, at)

        if ready and last_unready_state is not None and recovery_bounds is None:
            if restart_bounds is None:
                raise ValueError("Readiness recovered without an observed restart increment")
            recovery_bounds = (previous_at, at)

        previous_count, previous_time, previous_at = count, time, at

    if recovery_bounds is None:
        raise ValueError("Missing Waiting, restart increment, or Ready Running recovery")

    return {
        "observation_count": len(observations),
        "restart_count_before": baseline_count,
        "restart_count_after": previous_count,
        "pre_window_ready_observed_at_utc": pre_window_ready,
        "waiting_observation_bounds_utc": waiting_bounds,
        "restart_count_change_bounds_utc": restart_bounds,
        "ready_recovery_bounds_utc": recovery_bounds,
    }
