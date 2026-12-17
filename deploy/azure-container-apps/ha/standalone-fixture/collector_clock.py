"""One synthetic collector clock for launch and reader evidence, not ACA qualification."""

import observe_process

SECOND = 1_000_000_000
MAX_INTERVAL_NS = SECOND
MAX_DIVERGENCE_NS = 100_000_000
MAX_ELAPSED_BOOTTIME_NS = 3600 * SECOND
KEYS = ("wall_ns", "monotonic_ns", "boottime_ns")


class CollectorClock:
    """Single sampler thread. Any clock failure or bound violation refuses every later call."""

    def __init__(self):
        self._valid = True
        self._start = self._last = self._low = self._high = None
        self._intervals = (0, 0, 0)

    def tick(self):
        if not self._valid:
            raise ValueError("collector clock refused")
        self._valid = False
        try:
            sample = observe_process.stamp()
            observe_process.check_clock(sample)
            if type(sample) is not dict:
                raise TypeError
            now = tuple(sample[key] for key in KEYS)
        except (AttributeError, KeyError, OSError, OverflowError, RuntimeError, TypeError, ValueError):
            raise ValueError("invalid collector clock sample") from None
        # Offsets of wall and BOOTTIME relative to monotonic; the first tick is the start.
        offsets = (now[0] - now[1], 0, now[2] - now[1])
        if self._start is None:
            self._start, self._low, self._high = now, offsets, offsets
        else:
            steps = tuple(b - a for a, b in zip(self._last, now))
            if not all(0 <= value <= MAX_INTERVAL_NS for value in steps):
                raise ValueError("collector clock interval out of bounds")
            self._intervals = tuple(map(max, self._intervals, steps))
            self._low = tuple(map(min, self._low, offsets))
            self._high = tuple(map(max, self._high, offsets))
        if any(high - low >= MAX_DIVERGENCE_NS for low, high in zip(self._low, self._high)):
            raise ValueError("collector clock divergence out of bounds")
        if now[2] - self._start[2] >= MAX_ELAPSED_BOOTTIME_NS:
            raise ValueError("collector clock elapsed BOOTTIME out of bounds")
        self._last = now
        self._valid = True

    def summary(self):
        """A JSON snapshot; positive elapsed monotonic time implies at least two ticks."""
        if not self._valid:
            raise ValueError("collector clock refused")
        if self._start is None or self._last[1] <= self._start[1]:
            raise ValueError("collector clock has no positive monotonic interval")
        return {
            "max_clock_intervals_ns": list(self._intervals),
            "clock_divergence_ns": [high - low for low, high in zip(self._low, self._high)],
            "monotonic_start_ns": self._start[1],
            "monotonic_end_ns": self._last[1],
            "elapsed_boottime_ns": self._last[2] - self._start[2],
        }
