"""Print Flare timing records as stage tables.

Reads the JSON-lines history written by the Solver, Annual and HOY
components (default D:\\Flare\\.runs\\timing, override with FLARE_TIMING_DIR
or --dir). Every solve appends one line; Grasshopper normally solves a
component twice per solution and the second pass is a cache hit, so the
default view is the latest cold solve of each component.

Examples:
    python summarize_timing.py                 # latest cold solver + latest annual/hoy
    python summarize_timing.py --last 5        # the last five solver records, warm ones included
    python summarize_timing.py --component annual --last 3
    python summarize_timing.py --record path\\to\\solver_latest.json
"""
from __future__ import print_function

import argparse
import io
import json
import os
import sys

COMPONENTS = ("solver", "annual", "hoy")


def load_history(directory):
    path = os.path.join(directory, "flare_timing_history.jsonl")
    if not os.path.isfile(path):
        return path, []
    rows = []
    with io.open(path, "r", encoding="utf-8") as handle:
        for number, line in enumerate(handle, 1):
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except ValueError:
                print("warning: skipped a malformed line %d in %s" % (number, path),
                      file=sys.stderr)
    return path, rows


def is_cold(record):
    flags = record.get("flags", {})
    if record.get("component") == "solver":
        return bool(flags.get("cold_build"))
    return True


def print_record(record):
    wall = float(record.get("wall_seconds", 0.0))
    stages = record.get("stages", {})
    rest = float(record.get("unattributed_seconds", 0.0))
    print("=== %s | %s | wall %.4f s | stages %.4f s | unattributed %+.6f s | overlaps %s | %s ===" % (
        record.get("component"), record.get("tag", "real case"),
        wall, sum(stages.values()), rest, record.get("overlaps", "n/a"),
        record.get("run_id", "")))
    print("    written %s" % record.get("written", "?"))
    for name, seconds in sorted(stages.items(), key=lambda item: -item[1]):
        share = (100.0 * seconds / wall) if wall > 0.0 else 0.0
        print("  stage   %-26s %11.6f s  %5.1f%%" % (name, seconds, share))
    print("  stage   %-26s %11.6f s  %5.1f%%" % (
        "unattributed", rest, (100.0 * rest / wall) if wall > 0.0 else 0.0))
    details = record.get("details", {})
    groups = []
    for name in sorted(details):
        prefix = name.split(".")[0] if "." in name else None
        if prefix not in groups:
            groups.append(prefix)
    for prefix in groups:
        print("  detail  %s" % (prefix or "general"))
        for name in sorted(details):
            if (name.split(".")[0] if "." in name else None) != prefix:
                continue
            value = details[name]
            text = ("%.6f" % value) if isinstance(value, float) else repr(value)
            label = name[len(prefix) + 1:] if prefix else name
            print("    %-40s %s" % (label, text))
    counts = record.get("counts", {})
    if counts:
        print("  counts  " + "  ".join("%s=%s" % (name, counts[name])
                                       for name in sorted(counts)))
    flags = record.get("flags", {})
    if flags:
        print("  flags   " + "  ".join("%s=%s" % (name, flags[name])
                                       for name in sorted(flags)))
    extra = [(name, record[name]) for name in (
        "model_tolerance", "time_step_minutes", "time_block", "batch_rays",
        "samples_per_point", "max_bounces") if name in record]
    if extra:
        print("  inputs  " + "  ".join("%s=%s" % item for item in extra))
    print("")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--dir", default=os.environ.get(
        "FLARE_TIMING_DIR") or r"D:\Flare\.runs\timing",
        help="timing log directory (default: FLARE_TIMING_DIR or D:\\Flare\\.runs\\timing)")
    parser.add_argument("--record", help="print one record file instead of the history")
    parser.add_argument("--component", choices=COMPONENTS,
                        help="one component only (default: solver, annual and hoy)")
    parser.add_argument("--last", type=int, default=1,
                        help="how many records per component to show (default 1)")
    parser.add_argument("--all", action="store_true",
                        help="include warm (cache-hit) solver passes")
    parser.add_argument("--tag", help="only records carrying this tag")
    options = parser.parse_args()

    if options.record:
        with io.open(options.record, "r", encoding="utf-8") as handle:
            print_record(json.load(handle))
        return
    path, rows = load_history(options.dir)
    if not rows:
        print("No timing records in %s" % path)
        return
    if options.tag:
        rows = [row for row in rows if row.get("tag") == options.tag]
    components = [options.component] if options.component else list(COMPONENTS)
    shown = 0
    for component in components:
        selected = [row for row in rows
                    if row.get("component") == component and
                    (options.all or is_cold(row))]
        for record in selected[-max(1, options.last):]:
            print_record(record)
            shown += 1
    if not shown:
        print("No matching records in %s" % path)


if __name__ == "__main__":
    main()
