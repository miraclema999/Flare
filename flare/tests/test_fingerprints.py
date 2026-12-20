"""Small tests for content fingerprints and scene cache invalidation."""

import io
import json
import os
import sys

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from core import Material
from fingerprints import (detector_fingerprint, mesh_geometry_fingerprint,
                          scene_fingerprints)
from runtime import AnalysisSession
from sampling import detectors_from_points


TESTS = []


def test(function):
    TESTS.append(function)
    return function


def quad(offset=0.0):
    mesh = rg.Mesh()
    mesh.Vertices.Add(offset, 0, 0)
    mesh.Vertices.Add(offset + 1, 0, 0)
    mesh.Vertices.Add(offset + 1, 1, 0)
    mesh.Vertices.Add(offset, 1, 0)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


@test
def test_mesh_content_not_object_identity_drives_geometry_key():
    first = mesh_geometry_fingerprint([quad()])
    same = mesh_geometry_fingerprint([quad()])
    moved = mesh_geometry_fingerprint([quad(1.0)])
    if first != same or first == moved:
        raise AssertionError("Mesh content fingerprint is not discriminative")


@test
def test_material_change_has_separate_domain():
    meshes = [quad()]
    materials = [Material.constant("mirror", 0.5)]
    first = scene_fingerprints(meshes, materials, [0], 1.0e-6)
    same = scene_fingerprints(meshes, materials, [0], 1.0e-6)
    changed = scene_fingerprints(
        meshes, [Material.constant("mirror", 0.6)], [0], 1.0e-6)
    if first != same:
        raise AssertionError("Equal scene content produced different keys")
    if first["geometry"] != changed["geometry"]:
        raise AssertionError("Material-only edit changed geometry fingerprint")
    if first["material"] == changed["material"] or first["scene"] == changed["scene"]:
        raise AssertionError("Material edit did not invalidate material/trace domain")


@test
def test_scene_cache_and_detector_fingerprint():
    session = AnalysisSession()
    meshes = [quad()]
    materials = [Material.constant("mirror", 0.5)]
    keys = scene_fingerprints(meshes, materials, [0], 1.0e-6)
    first, first_hit = session.scene_for(keys, lambda: "scene-a")
    second, second_hit = session.scene_for(keys, lambda: "scene-b")
    if first != "scene-a" or second != "scene-a" or first_hit or not second_hit:
        raise AssertionError("Scene cache did not reuse identical content")
    changed = scene_fingerprints(
        meshes, [Material.constant("mirror", 0.7)], [0], 1.0e-6)
    third, third_hit = session.scene_for(changed, lambda: "scene-c")
    if third != "scene-c" or third_hit:
        raise AssertionError("Material edit did not rebuild the CPU scene")
    if session.geometry_key != keys["geometry"]:
        raise AssertionError("Material edit changed the recorded geometry key")
    detectors = detectors_from_points([(0, 0, 0), (1, 0, 0)], [(0, 0, 1)])
    original = detector_fingerprint(detectors)
    if original != detector_fingerprint(detectors):
        raise AssertionError("Detector fingerprint is not stable")
    moved = detectors_from_points([(0, 0, 0), (2, 0, 0)], [(0, 0, 1)])
    if original == detector_fingerprint(moved):
        raise AssertionError("Detector position edit was not fingerprinted")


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
    output = os.path.join(HERE, "fingerprint_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(records, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d fingerprint tests passed" % len(records))
    print(output)


main()
