"""Domain-separated, content-based fingerprints for Flare caches."""

from __future__ import print_function

import hashlib
import math
import struct


class _Hash(object):
    def __init__(self, domain):
        self._hash = hashlib.sha256()
        self._hash.update(b"FLARE\0" + domain.encode("utf-8") + b"\0")

    def value(self, value):
        if value is None:
            self._hash.update(b"N")
        elif isinstance(value, bool):
            self._hash.update(b"B1" if value else b"B0")
        elif isinstance(value, int):
            self._hash.update(b"I" + str(value).encode("ascii") + b";")
        elif isinstance(value, float):
            if not math.isfinite(value):
                raise ValueError("Fingerprints require finite numbers")
            self._hash.update(b"F" + struct.pack("<d", value))
        elif isinstance(value, str):
            encoded = value.encode("utf-8")
            self._hash.update(b"S" + str(len(encoded)).encode("ascii") + b":" + encoded)
        elif hasattr(value, "isoformat"):
            self.value(value.isoformat())
        elif isinstance(value, dict):
            keys = sorted(value, key=lambda key: str(key))
            self._hash.update(b"D" + str(len(keys)).encode("ascii") + b"{")
            for key in keys:
                self.value(str(key))
                self.value(value[key])
            self._hash.update(b"}")
        elif isinstance(value, (list, tuple)):
            self._hash.update(b"L" + str(len(value)).encode("ascii") + b"[")
            for item in value:
                self.value(item)
            self._hash.update(b"]")
        else:
            try:
                self.value(float(value))
            except Exception:
                raise TypeError("Unsupported fingerprint value: %r" % (value,))
        return self

    def finish(self):
        return self._hash.hexdigest()


def value_fingerprint(domain, value):
    return _Hash(domain).value(value).finish()


def mesh_geometry_fingerprint(meshes):
    meshes = list(meshes or [])
    geometry = _Hash("mesh.geometry")
    geometry.value(len(meshes))
    for mesh in meshes:
        if mesh is None:
            raise ValueError("meshes contains None")
        geometry.value(mesh.Vertices.Count)
        for point in mesh.Vertices:
            geometry.value((float(point.X), float(point.Y), float(point.Z)))
        geometry.value(mesh.Faces.Count)
        for face in mesh.Faces:
            geometry.value((int(face.A), int(face.B), int(face.C),
                            int(face.D) if face.IsQuad else -1))
    return geometry.finish()


def material_fingerprint(materials, face_materials):
    values = [(material.tag, material.model, float(material.value))
              for material in materials]
    return value_fingerprint("scene.materials", (values, face_materials))


def detector_fingerprint(detectors):
    values = [(detector.detector_id, detector.position, detector.axis)
              for detector in detectors]
    return value_fingerprint("detectors", values)


def scene_fingerprints(meshes, materials, face_materials, tolerance):
    geometry = mesh_geometry_fingerprint(meshes)
    material = material_fingerprint(materials, face_materials)
    scene = value_fingerprint(
        "scene.cpu", (geometry, material, float(tolerance)))
    return {"geometry": geometry, "material": material, "scene": scene}
