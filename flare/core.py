"""CPU reference backend for backward specular sun-path analysis.

The module intentionally depends only on RhinoCommon and the Python standard
library. Directions point from the detector towards the scene and, after zero
or more reflections, towards the sun. Angles exposed publicly are in degrees;
Material.reflect() accepts radians for consistency with the Fresnel equations.
"""

from __future__ import print_function

import calendar
import math
import time
from datetime import datetime, timedelta

import clr
import Rhino.Geometry as rg
import scriptcontext as sc
from System import Array


DEFAULT_IOR = 1.52
DEFAULT_MIN_THROUGHPUT = 0.001
DEFAULT_MAX_BOUNCES = 3


def _clamp(value, lower, upper):
    return max(lower, min(upper, value))


def _finite(value, name):
    value = float(value)
    if not math.isfinite(value):
        raise ValueError("%s must be finite" % name)
    return value


def _model_tolerance():
    try:
        return float(sc.doc.ModelAbsoluteTolerance)
    except Exception:
        return 1.0e-6


def _unit_vector(value, name="direction"):
    vector = rg.Vector3d(value)
    if not vector.IsValid or not vector.Unitize():
        raise ValueError("%s must be a non-zero valid vector" % name)
    return vector


def _dot(first, second):
    return first.X * second.X + first.Y * second.Y + first.Z * second.Z


def _distance_squared(first, second):
    """Squared distance in double arithmetic.

    Mesh vertices come back as Point3f, whose own DistanceToSquared works in
    single precision and calls two different diagonals equal as soon as they
    differ by less than about 1e-7 relative.
    """
    dx = first.X - second.X
    dy = first.Y - second.Y
    dz = first.Z - second.Z
    return dx * dx + dy * dy + dz * dz


class AnalysisCancelled(Exception):
    """Raised when the caller requests cancellation."""


class Material(object):
    """Angular reflectance of one smooth surface or plate."""

    MODELS = ("fresnel_single", "fresnel_plate", "constant")

    def __init__(self, tag, model="fresnel_single", value=DEFAULT_IOR):
        self.tag = str(tag)
        if model not in self.MODELS:
            raise ValueError("Unknown material model: %s" % model)
        self.model = model
        self.value = _finite(value, "material value")
        if model == "constant":
            if not 0.0 <= self.value <= 1.0:
                raise ValueError("Constant reflectance must be within [0, 1]")
        elif self.value <= 0.0:
            raise ValueError("Refractive index must be positive")

    @classmethod
    def fresnel(cls, tag, ior=DEFAULT_IOR, double_surface=False):
        model = "fresnel_plate" if double_surface else "fresnel_single"
        return cls(tag, model, ior)

    @classmethod
    def constant(cls, tag, reflectance):
        return cls(tag, "constant", reflectance)

    def __repr__(self):
        return "Material<%s:%s:%g>" % (self.tag, self.model, self.value)

    def _single_fresnel(self, cos_incident):
        n_t = self.value
        sin_i_squared = max(0.0, 1.0 - cos_incident * cos_incident)
        sin_t_squared = sin_i_squared / (n_t * n_t)
        if sin_t_squared >= 1.0:
            return 1.0
        cos_t = math.sqrt(1.0 - sin_t_squared)
        perpendicular = ((cos_incident - n_t * cos_t) /
                         (cos_incident + n_t * cos_t))
        parallel = ((n_t * cos_incident - cos_t) /
                    (n_t * cos_incident + cos_t))
        reflectance = 0.5 * (perpendicular * perpendicular +
                             parallel * parallel)
        return _clamp(reflectance, 0.0, 1.0)

    def reflect(self, angle_i):
        """Return reflectance for an incidence angle in radians."""
        angle_i = _finite(angle_i, "incidence angle")
        if angle_i < 0.0 or angle_i > math.pi * 0.5 + 1.0e-12:
            raise ValueError("Incidence angle must be within [0, pi/2]")
        if self.model == "constant":
            return self.value
        cosine = _clamp(math.cos(angle_i), 0.0, 1.0)
        reflectance = self._single_fresnel(cosine)
        if self.model == "fresnel_plate":
            reflectance = 2.0 * reflectance / (1.0 + reflectance)
        return _clamp(reflectance, 0.0, 1.0)

    def reflect_from_cosine(self, cos_incident):
        cos_incident = _clamp(_finite(cos_incident, "incidence cosine"), 0.0, 1.0)
        return self.reflect(math.acos(cos_incident))


class SceneHit(object):
    def __init__(self, point, distance, triangle_index, material_index,
                 normal, source_mesh, source_face):
        self.point = point
        self.distance = distance
        self.triangle_index = triangle_index
        self.material_index = material_index
        self.normal = normal
        self.source_mesh = source_mesh
        self.source_face = source_face


class Scene(object):
    """Triangulated mesh scene with one material index per source face.

    Every quad becomes two triangles along its shorter diagonal, the choice
    MeshFaces.ConvertQuadsToTriangles makes; an exact tie keeps the A-C
    diagonal. A planar quad is one plane either way, and a warped one is only
    defined once it is split, so following Rhino keeps the scene identical to
    the mesh a user would triangulate by hand. Face numbers and materials stay
    those of the input mesh: both triangles of a quad belong to its face.
    """

    def __init__(self, meshes, materials, face_materials=None, tolerance=None):
        self.materials = list(materials)
        self.tolerance = (_model_tolerance() if tolerance is None else
                          _finite(tolerance, "tolerance"))
        if self.tolerance <= 0.0:
            raise ValueError("tolerance must be positive")
        self.epsilon = max(2.0 * self.tolerance, 1.0e-9)
        self.mesh = rg.Mesh()
        self.triangle_materials = []
        self.source_faces = []
        self.face_counts = []
        self.face_offsets = []
        self.mesh_ranges = []
        self._material_indices = []

        meshes = [] if meshes is None else list(meshes)
        if meshes and not self.materials:
            raise ValueError("At least one material is required when meshes exist")
        for material in self.materials:
            if not isinstance(material, Material):
                raise TypeError("materials must contain Material objects")
        face_offset = 0
        for mesh in meshes:
            if mesh is None:
                raise ValueError("meshes contains None")
            self.face_counts.append(mesh.Faces.Count)
            self.face_offsets.append(face_offset)
            face_offset += mesh.Faces.Count
        self._face_material_map = self._expand_face_materials(
            face_materials, meshes)
        for mesh_index, mesh in enumerate(meshes):
            self._append_mesh(mesh, mesh_index)
        self._face_material_map = None

    @property
    def triangle_count(self):
        return len(self.triangle_materials)

    @property
    def source_face_count(self):
        return sum(self.face_counts)

    def _expand_face_materials(self, specification, meshes):
        if not meshes:
            return []
        total_faces = sum(self.face_counts)
        mesh_count = len(meshes)
        if specification is None:
            flat = [0] * total_faces
        elif (isinstance(specification, (list, tuple)) and specification and
              isinstance(specification[0], (list, tuple))):
            if len(specification) != mesh_count:
                raise ValueError("Nested face materials need one branch per mesh")
            flat = []
            for mesh_index, values in enumerate(specification):
                values = list(values)
                count = self.face_counts[mesh_index]
                if len(values) == 1:
                    values = values * count
                if len(values) != count:
                    raise ValueError(
                        "Material branch %d has %d values; expected 1 or %d" %
                        (mesh_index, len(values), count))
                flat.extend(values)
        else:
            values = list(specification)
            if len(values) == 1:
                flat = values * total_faces
            elif len(values) == total_faces:
                flat = values
            elif len(values) == mesh_count:
                flat = []
                for mesh_index, value in enumerate(values):
                    flat.extend([value] * self.face_counts[mesh_index])
            else:
                raise ValueError(
                    "Face materials need 1, %d (per mesh), or %d (per face) values" %
                    (mesh_count, total_faces))
        result = []
        for value in flat:
            try:
                index = int(value)
            except Exception:
                raise ValueError("Material indices must be integers")
            if index != float(value) or not 0 <= index < len(self.materials):
                raise ValueError("Material index out of range: %s" % value)
            result.append(index)
        return result

    def _append_triangle(self, first, second, third, material_index,
                         mesh_index, face_index):
        edge_one = second - first
        edge_two = third - first
        cross = rg.Vector3d.CrossProduct(edge_one, edge_two)
        if cross.SquareLength <= max(self.tolerance ** 2, 1.0e-24) ** 2:
            raise ValueError("Degenerate face at mesh %d, face %d" %
                             (mesh_index, face_index))
        base = self.mesh.Vertices.Count
        self.mesh.Vertices.Add(first)
        self.mesh.Vertices.Add(second)
        self.mesh.Vertices.Add(third)
        self.mesh.Faces.AddFace(base, base + 1, base + 2)
        self.triangle_materials.append(material_index)
        self.source_faces.append((mesh_index, face_index))

    def _append_mesh(self, mesh, mesh_index):
        first_triangle = self.triangle_count
        for face_index in range(mesh.Faces.Count):
            face = mesh.Faces[face_index]
            material_index = self._face_material_map[
                self.face_offsets[mesh_index] + face_index]
            a = mesh.Vertices[face.A]
            b = mesh.Vertices[face.B]
            c = mesh.Vertices[face.C]
            if not face.IsQuad:
                self._append_triangle(a, b, c, material_index,
                                      mesh_index, face_index)
            elif _distance_squared(mesh.Vertices[face.D], b) < _distance_squared(c, a):
                # Shorter diagonal B-D: triangles (A, B, D) and (B, C, D).
                d = mesh.Vertices[face.D]
                self._append_triangle(a, b, d, material_index,
                                      mesh_index, face_index)
                self._append_triangle(b, c, d, material_index,
                                      mesh_index, face_index)
            else:
                # Diagonal A-C, also when both are equally long.
                d = mesh.Vertices[face.D]
                self._append_triangle(a, b, c, material_index,
                                      mesh_index, face_index)
                self._append_triangle(a, c, d, material_index,
                                      mesh_index, face_index)
        self.mesh_ranges.append(
            (first_triangle, self.triangle_count - first_triangle))

    def triangle_normal(self, triangle_index, direction=None):
        face = self.mesh.Faces[triangle_index]
        first = self.mesh.Vertices[face.A]
        second = self.mesh.Vertices[face.B]
        third = self.mesh.Vertices[face.C]
        normal = rg.Vector3d.CrossProduct(second - first, third - first)
        if not normal.Unitize():
            raise ValueError("Cannot compute a normal for triangle %d" % triangle_index)
        if direction is not None and _dot(normal, direction) > 0.0:
            normal.Reverse()
        return normal

    def intersect(self, origin, direction):
        if self.triangle_count == 0:
            return None
        direction = _unit_vector(direction)
        ray = rg.Ray3d(origin, direction)
        indices = clr.StrongBox[Array[int]]()
        distance = rg.Intersect.Intersection.MeshRay(self.mesh, ray, indices)
        if not math.isfinite(distance) or distance <= 1.0e-9:
            return None
        if indices.Value is None or len(indices.Value) == 0:
            return None
        triangle_index = int(indices.Value[0])
        point = origin + direction * distance
        source_mesh, source_face = self.source_faces[triangle_index]
        return SceneHit(
            point,
            distance,
            triangle_index,
            self.triangle_materials[triangle_index],
            self.triangle_normal(triangle_index, direction),
            source_mesh,
            source_face,
        )


class SunMatch(object):
    def __init__(self, sample_index, sample, angle_error, path_gain):
        self.sample_index = sample_index
        self.sample = sample
        self.angle_error = angle_error
        self.path_gain = path_gain
        self.illuminance = sample.illuminance * path_gain


class RayResult(object):
    def __init__(self, origin, initial_direction):
        self.origin = rg.Point3d(origin)
        self.initial_direction = _unit_vector(initial_direction)
        self.points = [rg.Point3d(origin)]
        self.hit_triangles = []
        self.hit_faces = []
        self.hit_materials = []
        self.reflectances = []
        self.throughput = 1.0
        self.escape_direction = None
        self.status = "unfinished"
        self.matches = []

    @property
    def total_illuminance(self):
        return sum(match.illuminance for match in self.matches)

    def path_points(self, tail_length=0.0):
        points = [rg.Point3d(point) for point in self.points]
        if self.escape_direction is not None and tail_length > 0.0:
            points.append(points[-1] + self.escape_direction * tail_length)
        return points

    def to_polyline(self, tail_length=0.0):
        points = self.path_points(tail_length)
        if len(points) < 2:
            return None
        return rg.Polyline(points)


class BackwardRayTracer(object):
    def __init__(self, scene, max_bounces=DEFAULT_MAX_BOUNCES,
                 min_throughput=DEFAULT_MIN_THROUGHPUT):
        self.scene = scene
        self.max_bounces = int(max_bounces)
        if self.max_bounces < 0:
            raise ValueError("max_bounces must be non-negative")
        self.min_throughput = _finite(min_throughput, "min_throughput")
        if not 0.0 <= self.min_throughput <= 1.0:
            raise ValueError("min_throughput must be within [0, 1]")

    @staticmethod
    def _check_cancel(cancel):
        if cancel is not None and cancel():
            raise AnalysisCancelled()

    def trace(self, origin, initial_direction, cancel=None):
        result = RayResult(origin, initial_direction)
        point = rg.Point3d(origin)
        direction = rg.Vector3d(result.initial_direction)
        bounce_count = 0

        while True:
            self._check_cancel(cancel)
            start = point + direction * self.scene.epsilon
            hit = self.scene.intersect(start, direction)
            if hit is None:
                result.escape_direction = rg.Vector3d(direction)
                result.status = "escaped"
                break

            result.points.append(hit.point)
            result.hit_triangles.append(hit.triangle_index)
            result.hit_faces.append((hit.source_mesh, hit.source_face))
            result.hit_materials.append(hit.material_index)
            if bounce_count >= self.max_bounces:
                result.status = "max_bounces"
                break

            reflectance = self.scene.materials[
                hit.material_index].reflect_from_cosine(abs(_dot(direction, hit.normal)))
            result.reflectances.append(reflectance)
            result.throughput *= reflectance
            if result.throughput < self.min_throughput:
                result.status = "below_threshold"
                break

            direction = direction - 2.0 * _dot(direction, hit.normal) * hit.normal
            if not direction.Unitize():
                result.status = "invalid_reflection"
                break
            point = hit.point + hit.normal * self.scene.epsilon
            bounce_count += 1

        return result

    def trace_all(self, points, directions, cancel=None, progress=None):
        points = list(points)
        directions = list(directions)
        if len(points) != len(directions):
            raise ValueError("points and directions must have equal lengths")
        results = []
        total = len(points)
        for index, (point, direction) in enumerate(zip(points, directions)):
            self._check_cancel(cancel)
            results.append(self.trace(point, direction, cancel))
            if progress is not None:
                progress(index + 1, total)
        return results


def day_of_year(year, month, day):
    return datetime(int(year), int(month), int(day)).timetuple().tm_yday


def solar_declination(annual_day, year):
    """Declination in radians, using the equation supplied with the article."""
    annual_day = int(annual_day)
    year = int(year)
    n_0 = (79.6764 + 0.2422 * (year - 1985) -
           math.floor((year - 1985) / 4.0))
    theta = 2.0 * math.pi * (annual_day - n_0) / 365.2422
    delta_degrees = (
        0.3723 + 23.2567 * math.sin(theta) + 0.1149 * math.sin(2.0 * theta) -
        0.1712 * math.sin(3.0 * theta) - 0.758 * math.cos(theta) +
        0.3656 * math.cos(2.0 * theta) + 0.0201 * math.cos(3.0 * theta)
    )
    return math.radians(delta_degrees)


def equation_of_time(annual_day):
    """Equation of time in minutes."""
    tau = math.radians(360.0 * (int(annual_day) - 1) / 365.0)
    return 2.2918 * (
        0.0075 + 0.1868 * math.cos(tau) - 3.2077 * math.sin(tau) -
        1.4615 * math.cos(2.0 * tau) - 4.089 * math.sin(2.0 * tau)
    )


def solar_hour_angle(local_standard_time, longitude, standard_meridian,
                     equation_time_minutes):
    apparent_solar_time = (float(local_standard_time) +
                           equation_time_minutes / 60.0 +
                           (float(longitude) - float(standard_meridian)) / 15.0)
    return math.radians(15.0 * (apparent_solar_time - 12.0))


def solar_position(latitude, declination, hour_angle):
    """Return altitude, azimuth and ground-to-sun unit vector.

    Azimuth follows the supplied convention: zero points south, negative is
    east and positive is west. +Y is north and +Z is up.
    """
    latitude = math.radians(float(latitude))
    sin_altitude = (math.sin(latitude) * math.sin(declination) +
                    math.cos(latitude) * math.cos(declination) *
                    math.cos(hour_angle))
    altitude = math.asin(_clamp(sin_altitude, -1.0, 1.0))
    cos_altitude = max(math.cos(altitude), 1.0e-15)
    sin_azimuth = math.cos(declination) * math.sin(hour_angle) / cos_altitude
    cos_azimuth = ((math.cos(hour_angle) * math.cos(declination) *
                    math.sin(latitude) - math.sin(declination) *
                    math.cos(latitude)) / cos_altitude)
    azimuth = math.atan2(sin_azimuth, cos_azimuth)
    direction = rg.Vector3d(
        -math.sin(azimuth) * math.cos(altitude),
        -math.cos(azimuth) * math.cos(altitude),
        math.sin(altitude),
    )
    if not direction.Unitize():
        raise ValueError("Could not construct solar direction")
    return math.degrees(altitude), math.degrees(azimuth), direction


def sun_direct_normal_illuminance(altitude_degrees):
    """Clear-sky direct normal illuminance in lux, from the supplied model."""
    altitude_degrees = _finite(altitude_degrees, "solar altitude")
    if altitude_degrees <= 0.0:
        return 0.0
    return 137000.0 * math.exp(
        -0.223 / math.sin(math.radians(altitude_degrees)))


class SunSample(object):
    def __init__(self, when, altitude, azimuth, direction):
        self.when = when
        self.altitude = float(altitude)
        self.azimuth = float(azimuth)
        self.direction = _unit_vector(direction, "solar direction")
        self.illuminance = sun_direct_normal_illuminance(self.altitude)

    @property
    def hoy(self):
        """Fractional Ladybug-style hour of year for this instant."""
        return ((self.when.timetuple().tm_yday - 1) * 24.0 +
                self.when.hour + self.when.minute / 60.0 +
                self.when.second / 3600.0 +
                self.when.microsecond / 3600000000.0)

    @property
    def iso_time(self):
        return self.when.isoformat()


class SolarCatalog(object):
    def __init__(self, samples, time_step_minutes=None):
        self.samples = list(samples)
        self.time_step_minutes = time_step_minutes

    def __len__(self):
        return len(self.samples)

    def __iter__(self):
        return iter(self.samples)

    def __getitem__(self, index):
        return self.samples[index]

    @staticmethod
    def _values(values, default):
        if values is None:
            return list(default)
        if isinstance(values, (int, float)):
            return [int(values)]
        return [int(value) for value in values]

    @classmethod
    def generate(cls, year, latitude, longitude, timezone, months=None,
                 days=None, hours=None, minutes=None, min_altitude=0.0,
                 cancel=None, progress=None, time_step_minutes=None):
        year = int(year)
        latitude = _finite(latitude, "latitude")
        longitude = _finite(longitude, "longitude")
        timezone = _finite(timezone, "timezone")
        min_altitude = _finite(min_altitude, "min_altitude")
        if not -90.0 <= latitude <= 90.0:
            raise ValueError("latitude must be within [-90, 90]")
        if not -180.0 <= longitude <= 180.0:
            raise ValueError("longitude must be within [-180, 180]")
        if not -12.0 <= timezone <= 14.0:
            raise ValueError("timezone must be within [-12, 14]")
        if not 0.0 <= min_altitude < 90.0:
            raise ValueError("min_altitude must be within [0, 90)")

        months = cls._values(months, range(1, 13))
        hours = cls._values(hours, range(24))
        if time_step_minutes is not None:
            if minutes is not None:
                raise ValueError("Use either minutes or time_step_minutes, not both")
            step = _finite(time_step_minutes, "time_step_minutes")
            if not 0.0 < step <= 60.0:
                raise ValueError("time_step_minutes must be within (0, 60]")
            # Integer tick count, never repeated float accumulation: values
            # stay exact multiples for fractional steps too.
            ticks = int(math.ceil((60.0 - 1.0e-9) / step))
            minutes = [step * index for index in range(max(1, ticks))]
        elif minutes is None:
            minutes = [0.0]
        else:
            minutes = [float(value) for value in minutes]
        standard_meridian = 15.0 * timezone
        samples = []

        for month in months:
            if not 1 <= month <= 12:
                raise ValueError("months must be within 1..12")
            month_days = cls._values(
                days, range(1, calendar.monthrange(year, month)[1] + 1))
            for day in month_days:
                when_date = datetime(year, month, day)
                annual_day = when_date.timetuple().tm_yday
                declination = solar_declination(annual_day, year)
                et = equation_of_time(annual_day)
                for hour in hours:
                    if not 0 <= hour <= 23:
                        raise ValueError("hours must be within 0..23")
                    for minute in minutes:
                        if not math.isfinite(minute) or not 0.0 <= minute < 60.0:
                            raise ValueError("minutes must be within [0, 60)")
                        BackwardRayTracer._check_cancel(cancel)
                        local_time = hour + minute / 60.0
                        hour_angle = solar_hour_angle(
                            local_time, longitude, standard_meridian, et)
                        altitude, azimuth, direction = solar_position(
                            latitude, declination, hour_angle)
                        if altitude > min_altitude:
                            samples.append(SunSample(
                                datetime(year, month, day, hour) +
                                timedelta(minutes=float(minute)),
                                altitude, azimuth, direction))
            if progress is not None:
                progress(months.index(month) + 1, len(months))
        return cls(samples, time_step_minutes=time_step_minutes)


class SunMatcher(object):
    def __init__(self, catalog, angle_tolerance=1.0):
        if len(catalog) == 0:
            raise ValueError("No sun samples are above the altitude threshold")
        self.catalog = catalog
        self.angle_tolerance = _finite(angle_tolerance, "angle_tolerance")
        if not 0.0 < self.angle_tolerance <= 180.0:
            raise ValueError("angle_tolerance must be within (0, 180]")
        self.tolerance_radians = math.radians(self.angle_tolerance)
        self.search_radius = 2.0 * math.sin(self.tolerance_radians * 0.5)
        self.tree = rg.RTree()
        for index, sample in enumerate(catalog):
            direction = sample.direction
            self.tree.Insert(rg.Point3d(direction.X, direction.Y, direction.Z), index)

    def match(self, direction, path_gain=1.0):
        direction = _unit_vector(direction)
        indices = []

        def on_search(sender, event):
            indices.append(int(event.Id))

        center = rg.Point3d(direction.X, direction.Y, direction.Z)
        self.tree.Search(rg.Sphere(center, self.search_radius), on_search, indices)
        matches = []
        for index in sorted(set(indices)):
            sample = self.catalog[index]
            dot = _clamp(_dot(direction, sample.direction), -1.0, 1.0)
            angle_error = math.degrees(math.acos(dot))
            if angle_error <= self.angle_tolerance + 1.0e-10:
                matches.append(SunMatch(index, sample, angle_error, path_gain))
        matches.sort(key=lambda match: (match.angle_error, match.sample_index))
        return matches


def run_analysis(scene, catalog, points, directions, max_bounces=DEFAULT_MAX_BOUNCES,
                 min_throughput=DEFAULT_MIN_THROUGHPUT, angle_tolerance=1.0,
                 cancel=None, progress=None):
    started = time.perf_counter()
    tracer = BackwardRayTracer(scene, max_bounces, min_throughput)
    results = tracer.trace_all(points, directions, cancel, progress)
    matcher = SunMatcher(catalog, angle_tolerance)
    match_count = 0
    for result in results:
        BackwardRayTracer._check_cancel(cancel)
        if result.escape_direction is not None and result.throughput > 0.0:
            result.matches = matcher.match(result.escape_direction, result.throughput)
            match_count += len(result.matches)
    report = {
        "source_faces": scene.source_face_count,
        "triangles": scene.triangle_count,
        "sun_samples": len(catalog),
        "rays": len(results),
        "matches": match_count,
        "elapsed_seconds": time.perf_counter() - started,
    }
    return results, report
