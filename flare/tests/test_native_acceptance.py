"""Native-side sequence acceptance must equal the Python golden filter.

Phase 2.3: when accept_sequences is on, the Vulkan target pipeline drops
non-escaped and face-sequence-mismatch records on the device, counts them, and
only surviving records reach Python. Raw mode (accept_sequences off, the
default) keeps every record for path-by-path comparison.
"""

import io
import json
import math
import os
import sys
from datetime import datetime

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import TraceOptions
from core import Material, Scene, SolarCatalog, SunSample
from native import create_native_scene, load_engine, trace_targets_native
from sampling import detectors_from_points
from targeting import (PlaneRegistry, TargetRay, collect_target_candidates,
                       build_targets, acceptance_from_candidates)


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def unit(values):
    vector = rg.Vector3d(*values)
    vector.Unitize()
    return vector


def axis_quad(y, x0, x1, flip=False):
    mesh = rg.Mesh()
    for x, z in ((x0, -100.0), (x1, -100.0), (x1, 100.0), (x0, 100.0)):
        mesh.Vertices.Add(x, y, z)
    if flip:
        mesh.Faces.AddFace(3, 2, 1, 0)
    else:
        mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def catalog_for(directions):
    return SolarCatalog([SunSample(
        datetime(2023, 6, 1, 12, index),
        math.degrees(math.asin(unit(direction).Z)), 0.0, unit(direction))
        for index, direction in enumerate(directions)])


SUN_THROUGH_LOWER = (0.5, 1.0, 0.25)
SUN_THROUGH_UPPER = (-0.5, -1.0, 0.25)


def candidates_of(records, targets, registry, catalog):
    candidates, rejected = collect_target_candidates(
        records, targets, registry, catalog)
    return {key: [tuple(entry) for entry in entries]
            for key, entries in candidates.items()}, rejected


@test
def test_accept_mode_equals_python_golden_filter():
    scene = Scene([axis_quad(1.0, -100.0, -0.25), axis_quad(-1.0, 0.25, 100.0)],
                  [Material.constant("upper", 0.5),
                   Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if len(targets) != 2:
        raise AssertionError("Expected two targets")
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    raw_records, raw_summary = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False)
    accept_records, accept_summary = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False,
        accept_sequences=True, registry=registry)
    raw_candidates, raw_rejected = candidates_of(
        raw_records, targets, registry, catalog)
    accept_candidates, accept_rejected = candidates_of(
        accept_records, targets, registry, catalog)
    if raw_candidates != accept_candidates or raw_rejected or accept_rejected:
        raise AssertionError(
            "Native filtering changed the candidates: raw %d keys/%d rejected, "
            "accept %d keys/%d rejected" %
            (len(raw_candidates), raw_rejected, len(accept_candidates),
             accept_rejected))
    if accept_summary["acceptance_accepted"] != 2 or \
            accept_summary["acceptance_sequence_rejected"] != 0 or \
            len(accept_records) != 2:
        raise AssertionError("Native acceptance counts are wrong: %r" %
                             accept_summary)
    paths_raw, summary_raw = acceptance_from_candidates(
        raw_candidates, catalog, detectors, 0.266)
    paths_accept, summary_accept = acceptance_from_candidates(
        accept_candidates, catalog, detectors, 0.266)
    if len(paths_raw) != len(paths_accept) or summary_accept["accepted"] != 2:
        raise AssertionError("Accept-mode paths differ from the raw golden")


@test
def test_mixed_scene_native_filter_matches_python():
    # Upper half-plane provides one valid single-bounce path; a mirrored pair
    # on the same +Y plane far to the right turns the lower-group target into
    # a two-hit sequence the native side must reject.
    scene = Scene([axis_quad(1.0, -100.0, -0.25),
                   axis_quad(1.0, 1.0, 100.0),
                   axis_quad(-1.0, 0.25, 100.0)],
                  [Material.constant("upper_half", 0.5),
                   Material.constant("upper_cavity", 0.6),
                   Material.constant("lower", 0.8)],
                  [0, 1, 2], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    if len(registry.groups) != 2:
        raise AssertionError("Expected two plane groups, got %d" %
                             len(registry.groups))
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    if len(targets) != 2:
        raise AssertionError("Expected two targets, got %d" % len(targets))
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    raw_records, _ = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False)
    accept_records, accept_summary = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False,
        accept_sequences=True, registry=registry)
    if len(raw_records) != 2 or len(accept_records) != 1:
        raise AssertionError(
            "Record counts wrong: raw %d, accept %d" %
            (len(raw_records), len(accept_records)))
    raw_candidates, raw_rejected = candidates_of(
        raw_records, targets, registry, catalog)
    accept_candidates, accept_rejected = candidates_of(
        accept_records, targets, registry, catalog)
    if raw_candidates != accept_candidates:
        raise AssertionError("Native filter diverged from the Python filter")
    # The lower-target ray ends max_bounces; non-escaped records leave before
    # the sequence check by long-standing semantics, natively and in Python.
    if raw_rejected != 0 or accept_rejected != 0:
        raise AssertionError("Rejection counts wrong: raw %d, accept %d" %
                             (raw_rejected, accept_rejected))
    if accept_summary["acceptance_sequence_rejected"] != 0 or \
            accept_summary["acceptance_accepted"] != 1:
        raise AssertionError("Native acceptance counts wrong: %r" %
                             accept_summary)
    if accept_summary["status_counts"].get("max_bounces", 0) != 1:
        raise AssertionError("Non-escaped record lost from status counts")
    paths, summary = acceptance_from_candidates(
        accept_candidates, catalog, detectors, 0.266)
    if len(paths) != 1 or paths[0].hit_faces[0][0] != 0:
        raise AssertionError("Only the upper half-plane path may survive")


@test
def test_cavity_drops_every_record_and_counts_rejections():
    scene = Scene([axis_quad(1.0, -100.0, 100.0), axis_quad(-1.0, -100.0, 100.0)],
                  [Material.constant("upper", 0.5),
                   Material.constant("lower", 0.8)],
                  [0, 1], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_LOWER, SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    raw_records, _ = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False)
    accept_records, accept_summary = trace_targets_native(
        native, scene, detectors, targets, options, compact_valid=False,
        accept_sequences=True, registry=registry)
    if not raw_records:
        raise AssertionError("Raw mode lost the cavity records")
    if any(record.valid_escape for record in raw_records):
        raise AssertionError("Cavity rays escaped unexpectedly")
    if accept_records:
        raise AssertionError("Accept mode kept %d cavity records" %
                             len(accept_records))
    if accept_summary["acceptance_sequence_rejected"] != 0:
        raise AssertionError("Non-escaped drops must stay out of the "
                             "sequence counter")
    if accept_summary["acceptance_accepted"] != 0:
        raise AssertionError("No cavity record may be accepted")
    if accept_summary["status_counts"].get("max_bounces", 0) != len(targets):
        raise AssertionError("Cavity terminations lost from status counts")

@test
def test_acceptance_does_not_depend_on_the_batch_size():
    # v7 read past its sequence table in every batch after the first: valid
    # paths beyond the first batch were dropped and a mismatch could pass.
    scene = Scene([axis_quad(1.0, -100.0, 100.0)],
                  [Material.constant("upper", 0.5)], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    group = registry.group_of_triangle[0]
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    # Thirteen aimed rays: eleven mirror off the face, one carries an
    # expected sequence its hit cannot match, one leaves without a hit.
    targets = []
    for index in range(13):
        direction = (0.0, -1.0, 0.0) if index == 12 else (0.0, 1.0, 0.0)
        expected = (group + 1,) if index == 11 else (group,)
        targets.append(TargetRay(index, 0, detectors[0].detector_id, 0,
                                 (0.0, 0.0, 0.0), direction, expected))
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    for batch_rays in (1, 5, 13, 500000):
        records, summary = trace_targets_native(
            native, scene, detectors, targets, TraceOptions(3, 0.0, batch_rays),
            compact_valid=False, accept_sequences=True, registry=registry)
        if summary["batches"] != -(-13 // batch_rays):
            raise AssertionError("batch_rays %d: %d batches" % (
                batch_rays, summary["batches"]))
        if (summary["acceptance_accepted"] != 11 or
                summary["acceptance_sequence_rejected"] != 1):
            raise AssertionError("batch_rays %d: native acceptance counts are %r"
                                 % (batch_rays, summary))
        if sorted(record.sample.ray_id for record in records) != list(range(11)):
            raise AssertionError("batch_rays %d: the device kept other records" % batch_rays)


@test
def test_accept_mode_requires_face_groups():
    scene = Scene([axis_quad(1.0, -100.0, -0.25)],
                  [Material.constant("upper", 0.5)], tolerance=1.0e-6)
    registry = PlaneRegistry(scene)
    detectors = detectors_from_points([(0, 0, 0)], [(0, 0, 1)])
    catalog = catalog_for([SUN_THROUGH_UPPER])
    options = TraceOptions(max_bounces=3, min_throughput=0.0)
    targets, _ = build_targets(scene, detectors, catalog, [], registry)
    engine = load_engine(r"D:\Flare\dist")
    native = create_native_scene(engine, scene)
    try:
        trace_targets_native(native, scene, detectors, targets, options,
                             accept_sequences=True)
    except Exception as error:
        if "face_groups" not in str(error):
            raise AssertionError("Unclear error: %s" % error)
        return
    raise AssertionError("Accept mode without face groups did not fail")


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
    output = os.path.join(HERE, "native_acceptance_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d native-acceptance tests passed" % len(records))
    print(output)


main()
