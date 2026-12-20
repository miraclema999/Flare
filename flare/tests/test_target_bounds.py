"""Explicit bounds for target counts and unknown target ray ids.

Covers phase 1.3: an explicit max_targets cap, zero-target/empty-catalog
behavior, the u32 contract guard in pack_targets, and the explicit error for
native records whose ray_id has no matching target.
"""

import io
import json
import math
import os
import struct
import sys
from datetime import datetime

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from native import create_native_scene, decode_target_records, load_engine, pack_targets, trace_targets_native
from sampling import detectors_from_points
from targeting import PlaneRegistry, TargetRay, build_targets, trace_targets_cpu


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return vector


def axis_quad(y, x0=-100.0, x1=100.0, z0=-100.0, z1=100.0, flip=False):
    mesh = rg.Mesh()
    for x, z in ((x0, z0), (x1, z0), (x1, z1), (x0, z1)):
        mesh.Vertices.Add(x, y, z)
    if flip:
        mesh.Faces.AddFace(3, 2, 1, 0)
    else:
        mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def catalog_for(directions):
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12, index), math.degrees(math.asin(unit(direction).Z)),
        0.0, unit(direction)) for index, direction in enumerate(directions)])


def two_target_setup():
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([(0.5, 1.0, 0.25), (-0.5, -1.0, 0.25)])
    scene = Scene([axis_quad(1.0, x0=-100.0, x1=-0.25),
                   axis_quad(-1.0, x0=0.25, x1=100.0)],
                  [Material.constant("upper", 0.5), Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)
    return scene, detectors, catalog


@test
def test_max_targets_cap_and_validation():
    scene, detectors, catalog = two_target_setup()
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if len(targets) != 2:
        raise AssertionError("Setup changed: %d targets" % len(targets))
    try:
        build_targets(scene, detectors, catalog, [], registry, max_targets=1)
    except ValueError as error:
        if "max_targets=1" not in str(error):
            raise AssertionError("Unclear cap message: %s" % error)
    else:
        raise AssertionError("max_targets=1 did not reject two targets")
    exact, _ = build_targets(scene, detectors, catalog, [], registry, max_targets=2)
    if len(exact) != 2:
        raise AssertionError("max_targets=2 rejected a fitting target set")
    for bad in (0, -3):
        try:
            build_targets(scene, detectors, catalog, [], registry, max_targets=bad)
        except ValueError:
            continue
        raise AssertionError("max_targets=%d was accepted" % bad)


@test
def test_zero_targets_and_empty_catalog():
    scene, detectors, _ = two_target_setup()
    registry = PlaneRegistry(scene)
    empty_catalog = SolarCatalog([])
    targets, sequences = build_targets(scene, detectors, empty_catalog, [], registry)
    if targets:
        raise AssertionError("An empty catalog generated targets")
    if sequences != {(0,), (1,)}:
        raise AssertionError("Plane-group sequences must not depend on the catalog")
    records, summary = trace_targets_cpu(scene, [], detectors, TraceOptions())
    if records or summary["targets"] != 0:
        raise AssertionError("Empty CPU target trace produced records")
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    gpu_records, gpu_summary = trace_targets_native(
        native, scene, detectors, [], TraceOptions(), compact_valid=False)
    if gpu_records:
        raise AssertionError("Empty GPU target trace produced records")
    if gpu_summary["targets"] != 0 or gpu_summary["target_count"] != 0 or \
            gpu_summary["record_count"] != 0:
        raise AssertionError("Empty GPU summary counts are wrong: %r" % gpu_summary)


@test
def test_pack_targets_rejects_counts_beyond_u32():
    scene, detectors, catalog = two_target_setup()
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    rows, meta, flat = pack_targets(targets)
    if len(rows) != 64 or len(meta) != 16 or len(flat) != 8:
        raise AssertionError("Target packing layout changed: %d/%d/%d bytes" %
                             (len(rows), len(meta), len(flat)))
    real_len = len
    try:
        import builtins
        original = builtins.len

        def fake_len(values):
            if isinstance(values, list) and values and isinstance(values[0], TargetRay):
                return 0x1_0000_0000
            return original(values)

        builtins.len = fake_len
        try:
            pack_targets([targets[0]])
        except ValueError as error:
            if "32-bit" not in str(error):
                raise AssertionError("Unclear u32 message: %s" % error)
        else:
            raise AssertionError("pack_targets ignored the u32 contract")
    finally:
        builtins.len = original


@test
def test_unknown_ray_id_fails_explicitly():
    scene, detectors, catalog = two_target_setup()
    registry = PlaneRegistry(scene)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    # A record whose ray_id is absent from the submitted targets: 7.
    header = struct.pack("<4I5f", 7, 0, 0, 0, 0.0, 0.0, 1.0, 1.0, 0.0)

    class FakeResult(object):
        def records_bytes(self):
            return header

        def hit_faces_bytes(self):
            return b""

    try:
        decode_target_records(FakeResult(), scene, detectors, targets)
    except ValueError as error:
        if "no matching target" not in str(error):
            raise AssertionError("Unclear unknown-ray message: %s" % error)
        return
    raise AssertionError("Unknown ray id was accepted silently")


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
    output = os.path.join(HERE, "target_bounds_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d target-bounds tests passed" % len(records))
    print(output)


main()
