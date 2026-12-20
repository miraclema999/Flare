"""Wall-clock stage timing for Flare components.

Timing is measurement only: nothing here feeds a numerical result, a cache
key or a run_id. A component keeps one StageTimer per solve, appends a
readable block to its report and, unless FLARE_TIMING=0, appends one JSON
line to <FLARE_TIMING_DIR>/flare_timing_history.jsonl so the run can be read
back afterwards without re-running it. All file writes are best effort: a
timing log must never break a solve.
"""

from __future__ import print_function

import json
import os
import time
from datetime import datetime


SCHEMA = "flare-timing-1"
DEFAULT_TIMING_DIR = r"D:\Flare\.runs\timing"
HISTORY_FILE = "flare_timing_history.jsonl"


def timing_directory():
    """Directory for timing logs, or None when logging is disabled."""
    value = os.environ.get("FLARE_TIMING", "").strip().lower()
    if value in ("0", "off", "false", "no"):
        return None
    configured = os.environ.get("FLARE_TIMING_DIR", "").strip()
    return configured or DEFAULT_TIMING_DIR


class _Stage(object):
    """Context manager form of timer.start(name) / timer.stop()."""

    def __init__(self, timer, name):
        self._timer = timer
        self._name = name

    def __enter__(self):
        self._timer.start(self._name)
        return self

    def __exit__(self, *exception):
        self._timer.stop()
        return False


class StageTimer(object):
    """Accumulate disjoint wall-clock stages plus nested details.

    `stages` is meant to be a partition of the solve: each entry measures a
    piece of the run that no other stage overlaps, so the sum approaches the
    wall time. Nested or library-internal numbers go to `details` instead and
    never enter the partition. `unattributed()` is what is left over.
    """

    def __init__(self, component):
        self.component = str(component)
        self.created = time.perf_counter()
        self.stages = {}
        self.details = {}
        self.counts = {}
        self.flags = {}
        self._open = []
        # Stages must not nest: a start() while another stage is open means
        # two stages overlap and the partition would double count that time.
        self.overlaps = 0
        # Optional audit trail (FLARE_TIMING_TRACE=1): when each stage opened,
        # closed or received time, in seconds since the timer was created.
        self.events = [] if os.environ.get("FLARE_TIMING_TRACE") else None

    def start(self, name):
        started = time.perf_counter()
        if self._open:
            self.overlaps += 1
        self._open.append((name, started))
        if self.events is not None:
            self.events.append(["start", name, started - self.created])

    def stop(self):
        if not self._open:
            raise RuntimeError("StageTimer.stop() without a matching start()")
        name, started = self._open.pop()
        ended = time.perf_counter()
        if self.events is not None:
            self.events.append(["stop", name, started - self.created,
                                ended - self.created])
        self.add(name, ended - started)

    def stage(self, name):
        return _Stage(self, name)

    def add(self, name, seconds):
        seconds = max(0.0, float(seconds))
        self.stages[name] = self.stages.get(name, 0.0) + seconds
        if self.events is not None and seconds > 0.0:
            self.events.append(["add", name, seconds, time.perf_counter() - self.created])

    def relocate(self, source, target, seconds):
        """Move time that was measured inside `source` over to `target`."""
        if source not in self.stages or seconds <= 0.0:
            return
        moved = min(self.stages[source], float(seconds))
        self.stages[source] -= moved
        self.add(target, moved)
        if self.events is not None:
            self.events.append(["relocate", source, target, moved])

    def detail(self, name, value):
        self.details[name] = value

    def merge(self, prefix, values):
        for key in sorted(values):
            self.details[prefix + key] = values[key]

    def count(self, name, value=1):
        self.counts[name] = self.counts.get(name, 0) + value

    def flag(self, name, value):
        self.flags[name] = value

    def wall(self):
        return time.perf_counter() - self.created

    def attributed(self):
        return sum(self.stages.values())

    def unattributed(self):
        return self.wall() - self.attributed()

    def lines(self, title="Stage seconds"):
        wall = self.wall()
        rows = ["%s (wall %.6f s; disjoint, sums to wall):" % (title, wall)]
        entries = list(self.stages.items()) + [("unattributed", self.unattributed())]
        for name, seconds in entries:
            share = (100.0 * seconds / wall) if wall > 0.0 else 0.0
            rows.append("  %-30s %10.6f s  %5.1f%%" % (name, seconds, share))
        return rows

    def record(self, **extra):
        output = {
            "schema": SCHEMA,
            "component": self.component,
            "written": datetime.now().isoformat(),
            "wall_seconds": self.wall(),
            "stages": self.stages,
            "unattributed_seconds": self.unattributed(),
            "overlaps": self.overlaps,
            "details": self.details,
            "counts": self.counts,
            "flags": self.flags,
        }
        if self.events is not None:
            output["events"] = self.events
        tag = os.environ.get("FLARE_TIMING_TAG", "").strip()
        if tag:
            output["tag"] = tag
        output.update(extra)
        return output


# Why the last write failed; a failed log must be visible, not look disabled.
LAST_LOG_ERROR = None


def write_timing_record(record):
    """Append one JSON line to the history; return the path or None."""
    global LAST_LOG_ERROR
    directory = timing_directory()
    if not directory:
        return None
    LAST_LOG_ERROR = None
    history = os.path.join(directory, HISTORY_FILE)
    try:
        if not os.path.isdir(directory):
            os.makedirs(directory)
        line = json.dumps(record, sort_keys=True, default=str)
        with open(history, "a", encoding="utf-8") as handle:
            handle.write(line + "\n")
        latest = os.path.join(
            directory, "%s_latest.json" % record.get("component", "component"))
        with open(latest, "w", encoding="utf-8") as handle:
            handle.write(json.dumps(record, indent=2, sort_keys=True, default=str))
        return history
    except Exception as error:
        LAST_LOG_ERROR = "%s: %s" % (type(error).__name__, error)
        return None


def timing_log_status(path):
    """Report text for a write result: the path, why logging is off, or the failure."""
    if path:
        return str(path)
    if timing_directory() is None:
        return "disabled (FLARE_TIMING=0)"
    return "FAILED; " + str(LAST_LOG_ERROR)


def process_working_set_mb():
    """Working set of the current process in MB (Windows); None if unknown.

    This is the whole host process, Rhino included, so it only shows how much
    a solve moved memory, not what Flare alone occupies.
    """
    try:
        import ctypes
        from ctypes import wintypes

        class _Counters(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
                (name, ctypes.c_size_t) for name in (
                    "PeakWorkingSetSize", "WorkingSetSize",
                    "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage",
                    "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage",
                    "PagefileUsage", "PeakPagefileUsage")]

        kernel32 = ctypes.windll.kernel32
        psapi = ctypes.windll.psapi
        kernel32.GetCurrentProcess.restype = wintypes.HANDLE
        psapi.GetProcessMemoryInfo.argtypes = [
            wintypes.HANDLE, ctypes.POINTER(_Counters), wintypes.DWORD]
        psapi.GetProcessMemoryInfo.restype = wintypes.BOOL
        counters = _Counters()
        counters.cb = ctypes.sizeof(_Counters)
        if not psapi.GetProcessMemoryInfo(
                kernel32.GetCurrentProcess(), ctypes.byref(counters), counters.cb):
            return None
        return counters.WorkingSetSize / 1048576.0
    except Exception:
        return None
