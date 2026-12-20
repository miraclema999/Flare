"""Small, explicit GPU-vs-RhinoCommon-CPU path comparisons inside Rhino 8."""

import io
import json
import math
import os
import sys

import Rhino.Geometry as rg

HERE = os.path.dirname(os.path.abspath(__file__))
PARENT = os.path.dirname(HERE)
if PARENT not in sys.path:
    sys.path.insert(0, PARENT)

from contracts import TraceOptions
from core import Material, Scene
from cpu import RhinoCpuBackend
from native import (create_native_scene, load_engine, pack_detectors, pack_scene,
                    trace_native)
from sampling import HemisphereSampler, detectors_from_points


def close(actual, expected, tolerance, message):
    if abs(actual - expected) > tolerance:
        raise AssertionError("%s: %r != %r" % (message, actual, expected))


def vertical_quad(y=1.0, half=1000.0):
    mesh = rg.Mesh()
    mesh.Vertices.Add(-half, y, -half)
    mesh.Vertices.Add(half, y, -half)
    mesh.Vertices.Add(half, y, half)
    mesh.Vertices.Add(-half, y, half)
    mesh.Faces.AddFace(0, 1, 2, 3)
    return mesh


def compare_records(cpu_records, gpu_records):
    if len(cpu_records) != len(gpu_records):
        raise AssertionError("GPU/CPU path counts differ")
    for cpu, gpu in zip(cpu_records, gpu_records):
        if cpu.sample.ray_id != gpu.sample.ray_id:
            raise AssertionError("GPU/CPU ray IDs differ")
        if cpu.status != gpu.status or cpu.hit_faces != gpu.hit_faces:
            raise AssertionError(
                "Path state differs at ray %d: CPU %s/%r, GPU %s/%r" %
                (cpu.sample.ray_id, cpu.status, cpu.hit_faces,
                 gpu.status, gpu.hit_faces))
        close(cpu.throughput, gpu.throughput, 2.0e-6, "throughput")
        if cpu.hit_faces:
            close(cpu.visible_distance, gpu.visible_distance, 1.0e-4,
                  "visible distance")
        if cpu.escape_direction is None or gpu.escape_direction is None:
            if cpu.escape_direction is not gpu.escape_direction:
                raise AssertionError("Escape availability differs")
        else:
            for index in range(3):
                close(cpu.escape_direction[index], gpu.escape_direction[index],
                      3.0e-5, "escape direction")


def main():
    engine = load_engine(r"D:\Flare\dist")
    capabilities = engine.capabilities()
    if not capabilities["supports_ray_tracing"]:
        raise RuntimeError("The selected native engine has no ray-query support")
    detectors = detectors_from_points([(0, 0, 0)], [(0, 1, 0)])
    sampler = HemisphereSampler(detectors, 16, seed=3)
    if len(pack_detectors(detectors)) != 32:
        raise AssertionError("Detector binary layout is not 32 bytes")

    options = TraceOptions(max_bounces=2, min_throughput=0.0, batch_rays=7)
    comparisons = 0
    for material in [
            Material.constant("mirror", 0.5),
            Material.fresnel("single", 1.52, False),
            Material.fresnel("plate", 1.52, True)]:
        scene = Scene([vertical_quad()], [material], tolerance=1.0e-6)
        if len(pack_scene(scene)["instances"]) != 80:
            raise AssertionError("Instance binary layout is not 80 bytes")
        native_scene = create_native_scene(engine, scene)
        cpu_records, _ = RhinoCpuBackend().trace(scene, sampler, options)
        gpu_records, summary = trace_native(
            native_scene, scene, sampler, options, compact_valid=False)
        compare_records(cpu_records, gpu_records)
        if summary["rays"] != 16 or summary["batches"] != 3:
            raise AssertionError("Native batching summary is incorrect")
        comparisons += len(gpu_records)

    scene = Scene([vertical_quad(1.0), vertical_quad(-1.0)],
                  [Material.constant("first", 0.5),
                   Material.constant("second", 0.8)], [0, 1], tolerance=1.0e-6)
    packed = pack_scene(scene)
    if len(packed["instances"]) != 160 or len(packed["materials"]) != 32:
        raise AssertionError("Multi-mesh native arrays are misaligned")
    native_scene = create_native_scene(engine, scene)
    cpu_records, _ = RhinoCpuBackend().trace(scene, sampler, options)
    gpu_records, _ = trace_native(
        native_scene, scene, sampler, options, compact_valid=False)
    compare_records(cpu_records, gpu_records)
    comparisons += len(gpu_records)

    tiled, _ = trace_native(
        native_scene, scene, sampler,
        TraceOptions(max_bounces=2, min_throughput=0.0, batch_rays=5),
        compact_valid=False)
    whole, _ = trace_native(
        native_scene, scene, sampler,
        TraceOptions(max_bounces=2, min_throughput=0.0, batch_rays=16),
        compact_valid=False)
    compare_records(tiled, whole)
    comparisons += len(tiled)

    empty = Scene([], [], tolerance=1.0e-6)
    native_empty = create_native_scene(engine, empty)
    cpu_empty, _ = RhinoCpuBackend().trace(empty, sampler, options)
    gpu_empty, empty_summary = trace_native(
        native_empty, empty, sampler, options, compact_valid=False)
    compare_records(cpu_empty, gpu_empty)
    comparisons += len(gpu_empty)
    if empty_summary["backend"] != "vulkan-empty-escape":
        raise AssertionError("Empty scene did not use its explicit native branch")

    output = os.path.join(HERE, "gpu_cpu_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({
            "status": "PASS",
            "device": capabilities["name"],
            "compared_records": comparisons,
            "materials": ["constant", "fresnel_single", "fresnel_plate"],
            "multi_mesh": True,
            "batch_invariance": True,
            "empty_scene": True,
            "scope": "small deterministic path comparison, not a performance benchmark",
        }, indent=2, ensure_ascii=False))
    print("PASS GPU/CPU comparison for %d records" % comparisons)
    print(output)


main()
