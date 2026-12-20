"""Stage timing: partition arithmetic, log files, native split, namespace hygiene.

Phase "timing": the Solver, Annual and HOY components measure disjoint
wall-clock stages and log one JSON line per solve. Timing must be complete
(the stages sum to the wall time), must not leak between cache hits, and must
not disturb the combined GH source namespace.
"""

import ast
import io
import json
import math
import os
import re
import shutil
import sys
import time
from datetime import datetime, timedelta

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
ROOT = os.path.dirname(PARENT)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

os.environ.setdefault("FLARE_TIMING_DIR", os.path.join(ROOT, ".runs", "timing_test"))

from contracts import TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from native import (MODULE_SUFFIX, NATIVE_ABI, create_native_scene, load_engine,
                    trace_native, trace_targets_native)
from sampling import HemisphereSampler, detectors_from_points
from targeting import PlaneRegistry, build_targets, stream_target_candidates
from timing import (StageTimer, timing_directory, timing_log_status,
                    write_timing_record)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return vector


def axis_quad(y, x0, x1):
    mesh = rg.Mesh()
    for x, z in ((x0, -100.0), (x1, -100.0), (x1, 100.0), (x0, 100.0)):
        mesh.Vertices.Add(x, y, z)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def catalog_for(count):
    directions = [unit((0.5, 1.0, 0.25)) if index % 2 == 0
                  else unit((-0.5, -1.0, 0.25)) for index in range(count)]
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12) + timedelta(minutes=index),
        math.degrees(math.asin(s.Z)), 0.0, s) for index, s in enumerate(directions)])


def half_planes():
    return Scene([axis_quad(1.0, -100.0, -0.25), axis_quad(-1.0, 0.25, 100.0)],
                 [Material.constant("upper", 0.5), Material.constant("lower", 0.8)],
                 [0, 1], tolerance=1.0e-6)


@test
def test_stage_timer_is_a_disjoint_partition():
    timer = StageTimer("unit")
    with timer.stage("first"):
        time.sleep(0.01)
    timer.start("second")
    timer.stop()
    timer.start("second")  # restarting the same name accumulates
    timer.stop()
    if set(timer.stages) != {"first", "second"}:
        raise AssertionError("Unexpected stage names: %r" % sorted(timer.stages))
    if timer.stages["first"] < 0.005 or timer.stages["second"] <= 0.0:
        raise AssertionError("Stages did not accumulate: %r" % timer.stages)
    wall = timer.wall()
    attributed = timer.attributed()
    if attributed > wall:
        raise AssertionError("Stages exceed the wall time")
    # unattributed() takes its own, later wall sample, so it may only have grown.
    rest = timer.unattributed()
    if not wall - attributed <= rest <= wall - attributed + 1.0e-3:
        raise AssertionError("unattributed is not wall minus stages: %r vs %r" %
                             (rest, wall - attributed))
    second_before = timer.stages["second"]
    timer.relocate("second", "moved", 0.001)
    # relocate moves the requested time, or all the stage has if that is less.
    expected = min(second_before, 0.001)
    if abs(timer.stages["moved"] - expected) > 1.0e-12:
        raise AssertionError("relocate did not move the requested time")
    if abs(timer.stages["second"] - (second_before - expected)) > 1.0e-12:
        raise AssertionError("relocate left the wrong amount behind")
    if abs(sum(timer.stages.values()) - timer.attributed()) > 1.0e-12:
        raise AssertionError("relocate changed the partition total")
    lines = timer.lines()
    # header, one row per stage (first, second, moved), unattributed
    if len(lines) != 5 or "wall" not in lines[0] or "unattributed" not in lines[-1]:
        raise AssertionError("Unexpected report block: %r" % lines)
    record = timer.record(run_id="unit-run")
    if record["schema"] != "flare-timing-1" or record["run_id"] != "unit-run":
        raise AssertionError("Record header is wrong: %r" % record)
    if record["overlaps"] != 0:
        raise AssertionError("Disjoint stages were reported as overlapping")
    json.dumps(record)  # must be JSON-serialisable
    nested = StageTimer("unit")
    nested.start("outer")
    nested.start("inner")
    nested.stop()
    nested.stop()
    if nested.record()["overlaps"] != 1:
        raise AssertionError("A nested stage was not reported as an overlap")


@test
def test_timing_log_is_one_json_line_per_record_and_can_be_disabled():
    directory = os.path.join(ROOT, ".runs", "timing_log_test")
    if os.path.isdir(directory):
        shutil.rmtree(directory)
    previous = os.environ.get("FLARE_TIMING_DIR")
    previous_off = os.environ.get("FLARE_TIMING")
    try:
        os.environ["FLARE_TIMING_DIR"] = directory
        os.environ.pop("FLARE_TIMING", None)
        if timing_directory() != directory:
            raise AssertionError("FLARE_TIMING_DIR was ignored")
        first = StageTimer("unit").record(run_id="a")
        second = StageTimer("unit").record(run_id="b")
        history = write_timing_record(first)
        if write_timing_record(second) != history:
            raise AssertionError("History path changed between records")
        with io.open(history, "r", encoding="utf-8") as handle:
            rows = [json.loads(line) for line in handle.read().splitlines()]
        if [row["run_id"] for row in rows] != ["a", "b"]:
            raise AssertionError("History is not one JSON line per record")
        latest = os.path.join(directory, "unit_latest.json")
        if json.loads(io.open(latest, "r", encoding="utf-8").read())["run_id"] != "b":
            raise AssertionError("Latest snapshot was not refreshed")
        os.environ["FLARE_TIMING"] = "0"
        if timing_directory() is not None or write_timing_record(first) is not None:
            raise AssertionError("FLARE_TIMING=0 did not disable logging")
        if timing_log_status(None) != "disabled (FLARE_TIMING=0)":
            raise AssertionError("A disabled log was reported as something else")
        # An unwritable location must be reported as a failure, not as disabled.
        blocker = os.path.join(ROOT, ".runs", "timing_log_blocker")
        io.open(blocker, "w", encoding="utf-8").close()
        try:
            os.environ.pop("FLARE_TIMING", None)
            os.environ["FLARE_TIMING_DIR"] = os.path.join(blocker, "sub")
            if write_timing_record(first) is not None:
                raise AssertionError("Logging into an impossible location succeeded")
            if not timing_log_status(None).startswith("FAILED;"):
                raise AssertionError("A failed log was not reported: %r"
                                     % timing_log_status(None))
            if timing_log_status(history) != history:
                raise AssertionError("A successful log was not reported by its path")
        finally:
            os.remove(blocker)
            os.environ["FLARE_TIMING_DIR"] = directory
        with io.open(history, "r", encoding="utf-8") as handle:
            if len(handle.read().splitlines()) != 2:
                raise AssertionError("A disabled logger still appended")
    finally:
        if previous is None:
            os.environ.pop("FLARE_TIMING_DIR", None)
        else:
            os.environ["FLARE_TIMING_DIR"] = previous
        if previous_off is None:
            os.environ.pop("FLARE_TIMING", None)
        else:
            os.environ["FLARE_TIMING"] = previous_off
        if os.path.isdir(directory):
            shutil.rmtree(directory)


BASE_MODULES = ["core", "contracts", "fingerprints", "sampling", "cpu",
                "reduction", "preview", "runtime"]
COMBINED_SOURCES = {
    "solver": BASE_MODULES + ["timing", "native", "gpu_runtime", "targeting",
                              "events", "results", "workflow", "solver_component"],
    "annual": BASE_MODULES + ["timing", "events", "results", "workflow",
                              "annual_component"],
    "hoy": BASE_MODULES + ["timing", "events", "results", "workflow",
                           "hoy_component"],
}
# Identical helpers that several modules define on purpose.
ALLOWED_DUPLICATES = {"_clamp"}


def _collect(source, owned, imported):
    """Module-level names, including those bound inside top-level if/try blocks."""
    for node in source:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            owned.add(node.name)  # function bodies are locals, not module names
        elif isinstance(node, ast.Assign):
            for target in node.targets:
                for name in ast.walk(target):
                    if isinstance(name, ast.Name):
                        owned.add(name.id)
        elif isinstance(node, (ast.Import, ast.ImportFrom)):
            for alias in node.names:
                imported.add(alias.asname or alias.name.split(".")[0])
        elif isinstance(node, ast.If):
            _collect(node.body, owned, imported)
            _collect(node.orelse, owned, imported)
        elif isinstance(node, ast.Try):
            _collect(node.body, owned, imported)
            for handler in node.handlers:
                _collect(handler.body, owned, imported)
            _collect(node.orelse, owned, imported)
            _collect(node.finalbody, owned, imported)
        elif isinstance(node, (ast.With, ast.For, ast.While)):
            _collect(node.body, owned, imported)
            _collect(node.orelse, owned, imported)


def _top_level_names(source):
    text = re.sub(r"# GH_IMPORTS_BEGIN.*?# GH_IMPORTS_END", "", source, flags=re.DOTALL)
    owned, imported = set(), set()
    _collect(ast.parse(text).body, owned, imported)
    return owned, imported


@test
def test_combined_source_has_no_name_collisions():
    # Each .ghuser concatenates its modules into one namespace: a name owned
    # by two modules, or owned by one and imported by another, is resolved by
    # source order and silently changes behaviour (the former _dot clash).
    for component, modules in sorted(COMBINED_SOURCES.items()):
        owners, importers = {}, {}
        for name in modules:
            path = os.path.join(PARENT, name + ".py")
            if not os.path.isfile(path):
                raise AssertionError("Module %s of %s is missing" % (name, component))
            owned, imported = _top_level_names(
                io.open(path, "r", encoding="utf-8").read())
            for item in owned:
                owners.setdefault(item, set()).add(name)
            for item in imported:
                importers.setdefault(item, set()).add(name)
        clashes = []
        for item, modules_with_item in owners.items():
            if len(modules_with_item) > 1 and item not in ALLOWED_DUPLICATES:
                clashes.append("%s owned by %s" % (item, sorted(modules_with_item)))
            others = importers.get(item, set()) - modules_with_item
            if others:
                clashes.append("%s owned by %s and imported by %s" % (
                    item, sorted(modules_with_item), sorted(others)))
        if clashes:
            raise AssertionError("%s combined source clashes: %s" %
                                 (component, "; ".join(sorted(clashes))))


@test
def test_load_engine_refuses_a_foreign_build_and_recovers():
    real = sys.modules.get("_flare_engine")
    current = os.path.join(r"D:\Flare\dist", "_flare_engine" + MODULE_SUFFIX)

    def never_instantiated(label):
        def engine():
            raise AssertionError("A %s must never be instantiated" % label)
        return staticmethod(engine)

    def refuse(standing, label):
        sys.modules["_flare_engine"] = standing
        try:
            try:
                load_engine(r"D:\Flare\dist")
            except RuntimeError as error:
                if "restart Rhino" not in str(error):
                    raise AssertionError("Unclear mismatch message: %s" % error)
            else:
                raise AssertionError("A %s was accepted" % label)
        finally:
            if real is None:
                sys.modules.pop("_flare_engine", None)
            else:
                sys.modules["_flare_engine"] = real

    class Foreign(object):
        __file__ = "<foreign build standing in for the test>"
        Engine = never_instantiated("foreign build")

    refuse(Foreign(), "foreign native build")

    # A rebuilt module keeps its ABI, so the ABI alone cannot tell it from the
    # build already in memory (v7 to v8, say); the file it was loaded from can.
    class Rebuilt(object):
        __file__ = os.path.join(r"D:\Flare\dist", "_flare_engine.previous.pyd")
        FLARE_ABI = NATIVE_ABI
        Engine = never_instantiated("stale build")

    refuse(Rebuilt(), "stale native build that reports the current ABI")

    class OtherAbi(object):
        __file__ = current
        FLARE_ABI = NATIVE_ABI + 1
        Engine = never_instantiated("build with another ABI")

    refuse(OtherAbi(), "native build with another ABI")

    module = sys.modules.get("_flare_engine")
    if module is None or getattr(module, "FLARE_ABI", None) != NATIVE_ABI:
        raise AssertionError("The test engine does not report ABI %d" % NATIVE_ABI)
    if os.path.normcase(os.path.abspath(module.__file__)) != \
            os.path.normcase(os.path.abspath(current)):
        raise AssertionError("The test engine was loaded from %s, not from %s"
                             % (module.__file__, current))
    load_engine(r"D:\Flare\dist")  # the real build is accepted again


@test
def test_native_summaries_carry_a_complete_split():
    engine = load_engine(r"D:\Flare\dist")
    scene = half_planes()
    registry = PlaneRegistry(scene)
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    options = TraceOptions(max_bounces=3, min_throughput=0.0, batch_rays=3)

    sampler = HemisphereSampler(detectors, 8, seed=3)
    native = create_native_scene(engine, scene)
    _, coarse = trace_native(native, scene, sampler, options, compact_valid=False)
    for key in ("pack", "native", "decode"):
        if key not in coarse["timing"]:
            raise AssertionError("Coarse summary lacks timing.%s" % key)
    for key in ("buffer_seconds", "dispatch_seconds", "readback_seconds",
                "assemble_seconds", "submit_count", "submit_wait_seconds"):
        if key not in coarse["rust"]:
            raise AssertionError("Coarse summary lacks rust.%s" % key)
    if coarse["rust"]["submit_count"] < 2 or coarse["rust"]["dispatch_seconds"] <= 0.0:
        raise AssertionError("Native counters are not populated: %r" % coarse["rust"])

    catalog = catalog_for(6)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if not targets:
        raise AssertionError("No targets for the split test")
    _, summary = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False,
        accept_sequences=True, registry=registry)
    split = summary["timing"]
    if min(split["pack"], split["native"], split["decode"]) < 0.0:
        raise AssertionError("Negative split values: %r" % split)
    if set(summary["timing_split"]) != {
            "pack_targets_seconds", "face_group_seconds"}:
        raise AssertionError("timing_split keys changed: %r" % summary["timing_split"])
    rust = summary["rust"]
    if rust["submit_count"] < 2 * int(summary["batches"]):
        raise AssertionError("Too few GPU submissions for %d batches: %r" %
                             (summary["batches"], rust))
    # Every submission waits on the fence: uploads, the dispatch and both
    # readbacks alike, so the waits may not exceed those three together.
    submitted = (rust["buffer_seconds"] + rust["dispatch_seconds"] +
                 rust["readback_seconds"])
    if rust["submit_wait_seconds"] > submitted + 1.0e-6:
        raise AssertionError("Fence wait exceeds buffer, dispatch and readback time")
    inner = (rust["buffer_seconds"] + rust["dispatch_seconds"] +
             rust["readback_seconds"] + rust["assemble_seconds"])
    if inner > split["native"] + 0.05:
        raise AssertionError(
            "Native internals (%.6f s) exceed the native call (%.6f s)" %
            (inner, split["native"]))


@test
def test_stream_timing_is_complete_and_matches_calls():
    scene = half_planes()
    registry = PlaneRegistry(scene)
    detectors = detectors_from_points([(0, 0, 0), (0.1, 0, 0.2)], [(0, 0, 1)])
    catalog = catalog_for(9)
    options = TraceOptions(max_bounces=3, min_throughput=0.0, batch_rays=64)
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)

    def trace_block(block):
        return trace_targets_native(native, scene, detectors, block, options,
                                    accept_sequences=True, registry=registry)

    _, summary = stream_target_candidates(
        scene, detectors, catalog, [], registry, options, time_block=2,
        trace_block=trace_block)
    measured = summary["timing"]
    if set(measured) != {"generate", "overhead", "pack", "native", "decode",
                         "collect", "trace_other"}:
        raise AssertionError("Stream timing keys changed: %r" % sorted(measured))
    if summary["native_calls"] != summary["blocks"] or summary["blocks"] == 0:
        raise AssertionError("Native call bookkeeping is wrong: %r" % summary)
    if summary["work_units"] != 2 * 2 * 5:
        raise AssertionError("Work units must be detectors x sequences x blocks")
    total = sum(measured.values())
    if total > summary["streaming_seconds"] + 1.0e-3:
        raise AssertionError("Measured pieces exceed the streaming wall time")
    if summary["streaming_seconds"] - total > 0.05 * summary["streaming_seconds"] + 0.01:
        raise AssertionError("More than 5%% of the target stage is unmeasured: %.6f of %.6f" %
                             (summary["streaming_seconds"] - total, summary["streaming_seconds"]))
    if measured["generate"] <= 0.0 or measured["native"] <= 0.0:
        raise AssertionError("Generation or native time was not measured: %r" % measured)
    detail = summary["timing_detail"]
    if detail.get("submit_count", 0) < detail.get("batches", 0):
        raise AssertionError("Rust details were not accumulated: %r" % detail)


# Modules of the three-battery workflow. time.time() steps in ~1 ms on
# Windows and is adjustable by the system clock, so it must not measure a
# duration; results.py keeps it for the ResultStore timestamp only.
DURATION_MODULES = [
    "core", "contracts", "fingerprints", "sampling", "cpu", "reduction",
    "preview", "runtime", "timing", "native", "gpu_runtime", "targeting",
    "events", "results", "workflow", "solver_component", "annual_component",
    "hoy_component",
]


@test
def test_durations_use_a_monotonic_high_resolution_clock():
    for name in DURATION_MODULES:
        path = os.path.join(PARENT, name + ".py")
        text = io.open(path, "r", encoding="utf-8").read()
        for number, line in enumerate(text.splitlines(), 1):
            if "time.time()" in line and "created_unix" not in line:
                raise AssertionError(
                    "%s:%d measures with time.time(): %s" % (name, number, line.strip()))
    info = time.get_clock_info("perf_counter")
    if not info.monotonic or info.resolution > 1.0e-5:
        raise AssertionError("perf_counter is not a fine monotonic clock: %r" % (info,))


def main():
    records = []
    failure = None
    for function in TESTS:
        try:
            function()
            records.append({"test": function.__name__, "status": "PASS"})
            print("PASS %s" % function.__name__)
        except Exception as error:
            records.append({"test": function.__name__, "status": "FAIL",
                            "error": str(error)})
            print("FAIL %s: %s" % (function.__name__, error))
            failure = error
            break
    output = os.path.join(HERE, "timing_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d timing tests passed" % len(records))
    print(output)


main()
