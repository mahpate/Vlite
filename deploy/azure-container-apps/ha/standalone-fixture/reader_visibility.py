"""C-04 / TEST-006 / MEAS-002: one unqualified synthetic reader observation."""

import json
import math
import re
import struct
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field


_U64_MAX = (1 << 64) - 1
_EPOCH = "x-vlite-epoch"
_LINEAGE = "x-vlite-lineage"
_SEQUENCE = "x-vlite-applied-sequence"
_AGE = "x-vlite-applied-age-ms"
_READ_HEADERS = {_EPOCH, _LINEAGE, _SEQUENCE, _AGE}
_MISSING = {"error": {"code": "not_found", "message": "vector not found"}}


class VisibilityError(RuntimeError):
    """The observation failed; a dispatched PUT may still have committed."""


@dataclass(frozen=True)
class Response:
    status: int
    headers: Sequence[tuple[str, str]] = field(repr=False)
    body: bytes = field(repr=False)


def _call(callback, failure, *args):
    try:
        return callback(*args)
    except Exception:
        # Callback exceptions may contain credentials, origins or diagnostics.
        pass
    raise VisibilityError(failure)


def _uint(text):
    if type(text) is str and re.fullmatch(r"0|[1-9][0-9]{0,19}", text):
        value = int(text)
        if value <= _U64_MAX:
            return value
    raise VisibilityError("invalid unsigned REST value")


def _headers(response, wanted):
    found = {}
    if not isinstance(response.headers, Sequence):
        raise VisibilityError("invalid REST headers")
    for pair in response.headers:
        if (not isinstance(pair, (tuple, list)) or len(pair) != 2
                or any(type(item) is not str for item in pair)):
            raise VisibilityError("invalid REST header")
        name, value = pair
        name = name.lower()
        if name in wanted:
            if name in found:
                raise VisibilityError("duplicate VLite header")
            found[name] = value
    if found.keys() != wanted:
        raise VisibilityError("missing VLite headers")
    return found


def _object(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("duplicate JSON field")
    return obj


def _json(body):
    try:
        return json.loads(body.decode("utf-8"), object_pairs_hook=_object)
    except (ValueError, RecursionError):
        pass
    raise VisibilityError("invalid reader JSON")


def _exact_f32(value):
    if type(value) not in (int, float):
        return False
    try:
        rounded, = struct.unpack("!f", struct.pack("!f", value))
    except (OverflowError, struct.error):
        return False
    return math.isfinite(rounded) and rounded == value


def measure_reader_visibility(
    *,
    request: Callable[[str, str, dict[str, list[float]] | None, int], Response],
    monotonic_ns: Callable[[], int],
    sleep_ns: Callable[[int], None],
    collection: str,
    sentinel_id: int,
    vector: list[float] | tuple[float, ...],
    lineage: str,
    epoch: int,
    max_age_ms: int,
    timeout_ns: int,
    poll_interval_ns: int,
    min_sequence: int = 0,
) -> dict:
    """Measure a single insert using GET/PUT on the named collection route.

    The caller reserves a unique, never-written synthetic ID and vector with
    the collection's dimension and exactly representable f32 components. It
    owns auth, origin, stable reader/writer continuity and strict reader-only
    gateway policy (headers alone cannot prove these). The callback takes
    (method, relative path, JSON object or None, remaining ns), makes exactly
    one bounded attempt without redirects, cache or retries, and returns the
    complete response, preserving duplicate header pairs and raw body bytes.
    GET must use the strict gateway; PUT must reach the fenced writer.
    The sleeper waits at least the requested ns on the same monotonic clock.

    Commit is bracketed by PUT start and receipt of a valid ACK. With one
    continuous reader and no competing writes to the sentinel, visibility is
    no earlier than either PUT start or the last absent GET's *start* (the
    exact lookup could be anywhere within that request), and no later than
    the first present GET's completion. Subtract opposite endpoints and clip
    the lower lag bound at zero. All offsets are relative to the run start;
    header age is archive-head confirmation age, not a commit/lag timestamp.
    This does not test readiness refusal or qualify a staleness bound.
    """
    if (type(collection) is not str or not re.fullmatch(r"[A-Za-z0-9_-]+", collection)
            or type(lineage) is not str or not re.fullmatch(r"[0-9a-f]{16}", lineage)
            or any(type(n) is not int or not low <= n <= _U64_MAX for n, low in (
                (sentinel_id, 0), (epoch, 1), (max_age_ms, 0),
                (timeout_ns, 1), (poll_interval_ns, 1), (min_sequence, 0),
            ))
            or not isinstance(vector, (list, tuple)) or not vector):
        raise VisibilityError("invalid visibility measurement inputs")
    expected = list(vector)
    if not all(map(_exact_f32, expected)):
        raise VisibilityError("invalid synthetic vector")

    path = f"/v1/collections/{collection}/vectors/{sentinel_id}"
    previous = None

    def sample():
        nonlocal previous
        now = _call(monotonic_ns, "clock callback failed")
        if type(now) is not int or now < 0 or (previous is not None and now < previous):
            raise VisibilityError("invalid or regressing monotonic clock")
        previous = now
        return now

    origin = sample()
    deadline = origin + timeout_ns

    def request_once(method, body=None):
        start = sample()
        if start >= deadline:
            raise VisibilityError("visibility deadline expired")
        response = _call(request, f"{method} transport failed", method, path, body, deadline - start)
        end = sample()
        if end >= deadline:
            raise VisibilityError("visibility deadline expired")
        if (not isinstance(response, Response) or type(response.status) is not int
                or type(response.body) is not bytes):
            raise VisibilityError("invalid REST response")
        return response, start, end

    def read(floor):
        response, start, end = request_once("GET")
        if response.status not in (200, 404):
            raise VisibilityError("reader returned an unexpected status")
        headers = _headers(response, _READ_HEADERS)
        if headers[_LINEAGE] != lineage or _uint(headers[_EPOCH]) != epoch:
            raise VisibilityError("reader lineage or epoch mismatch")
        position, age = _uint(headers[_SEQUENCE]), _uint(headers[_AGE])
        present = response.status == 200
        if position < floor or (present and position == floor):
            raise VisibilityError("reader position inconsistent with absence")
        if age > max_age_ms:
            raise VisibilityError("reader confirmation age exceeds bound")
        doc = _json(response.body)
        if present:
            if (not isinstance(doc, dict)
                    or doc.keys() != {"id", "vector", "payload_base64", "metadata", "revision"}
                    or doc["id"] != str(sentinel_id)
                    or doc["payload_base64"] != "" or doc["metadata"] != {}
                    or type(doc["vector"]) is not list
                    or any(type(x) not in (int, float) for x in doc["vector"])
                    or doc["vector"] != expected):
                raise VisibilityError("reader record does not match the synthetic sentinel")
            _uint(doc["revision"])
        elif doc != _MISSING:
            raise VisibilityError("reader did not return vector absence")
        return present, {
            "start_ns": start - origin, "end_ns": end - origin,
            "applied_sequence": position, "applied_age_ms": age,
        }

    present, baseline = read(min_sequence)
    if present:
        raise VisibilityError("synthetic sentinel already visible")
    response, sent, ack = request_once("PUT", {"vector": expected.copy()})
    if response.status != 204 or response.body or _uint(_headers(response, {_EPOCH})[_EPOCH]) != epoch:
        raise VisibilityError("invalid writer acknowledgment")

    last_absent = baseline
    while True:
        present, observation = read(last_absent["applied_sequence"])
        if present:
            break
        last_absent = observation
        next_start = origin + observation["start_ns"] + poll_interval_ns
        now = sample()
        if max(next_start, now) >= deadline:
            raise VisibilityError("visibility deadline expired")
        if now < next_start:
            _call(sleep_ns, "poll sleeper failed", next_start - now)
            if sample() < next_start:
                raise VisibilityError("poll sleeper did not meet cadence")

    commit_start, commit_end = sent - origin, ack - origin
    visible_start = max(commit_start, last_absent["start_ns"])
    visible_end = observation["end_ns"]
    return {
        "qualified": False,
        "epoch": epoch,
        "prewrite_absent": baseline,
        "last_absent": last_absent,
        "first_present": observation,
        "commit_window_ns": [commit_start, commit_end],
        "visibility_window_ns": [visible_start, visible_end],
        "commit_to_visible_ns": [max(0, visible_start - commit_end), visible_end - commit_start],
    }
