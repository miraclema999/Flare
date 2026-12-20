"""Glare event construction and continuous-time impact analysis.

Pure Python 3 with no RhinoCommon dependency: reduced UniquePath objects are
consumed by duck typing, so the module also runs outside Rhino. Angles are
stored in degrees. Path illuminance is rho*E, so event luminance follows
B = rho*E/pi, i.e. B = path.illuminance / math.pi.
"""

import math
from datetime import timedelta


ACCEPTABLE = 0
SLIGHT = 1
STRONG = 2

SEVERITY_NAMES = ("acceptable", "slight", "strong")

WINDOW_TYPE = "window"
DRIVER_TYPE = "driver"

# Window rule: continuous glare needs reflections at or above the horizon and
# no higher than 45 degrees elevation; a merged run must exceed 30 minutes.
WINDOW_ELEVATION_MIN = 0.0
WINDOW_ELEVATION_MAX = 45.0
WINDOW_CONTINUOUS_MINUTES = 30.0

# Driver rule: any single qualifying event prohibits immediately; there is no
# minimum continuous duration.
DRIVER_HORIZONTAL_LIMIT = 30.0
DRIVER_VERTICAL_LIMIT = 20.0
DRIVER_DISTANCE_MIN = 0.0
DRIVER_DISTANCE_MAX = 100.0

_HOY_TOLERANCE = 1.0e-9


def _clamp(value, lower, upper):
    return max(lower, min(upper, value))


def _unit3(value, name):
    vector = (float(value[0]), float(value[1]), float(value[2]))
    length = math.sqrt(sum(component * component for component in vector))
    if length <= 1.0e-15:
        raise ValueError("%s must be non-zero" % name)
    return tuple(component / length for component in vector)


def _dot3(first, second):
    return (first[0] * second[0] + first[1] * second[1] +
            first[2] * second[2])


def _cross3(first, second):
    return (first[1] * second[2] - first[2] * second[1],
            first[2] * second[0] - first[0] * second[2],
            first[0] * second[1] - first[1] * second[0])


def _angle_degrees(first, second):
    """Angle between two unit vectors in degrees."""
    return math.degrees(math.acos(_clamp(_dot3(first, second), -1.0, 1.0)))


def _jsonable(value):
    """Best-effort conversion of event payloads into JSON-safe values."""
    if isinstance(value, (tuple, list)):
        return [_jsonable(item) for item in value]
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    return str(value)


def classify_glare(theta, B):
    """Classify severity from the viewing angle (deg) and luminance (cd/m2).

    Below 15 degrees the limits are 1500/2000; between 15 and 30 degrees
    (inclusive) they relax to 2000/4000; beyond 30 degrees any luminance is
    acceptable.
    """
    theta = float(theta)
    B = float(B)
    # Prevent pi*E/pi round-off from crossing a classification boundary.
    tolerance = 1.0e-12 * max(1.0, abs(B))
    if theta < 15.0:
        if B < 1500.0 - tolerance:
            return ACCEPTABLE
        if B < 2000.0 - tolerance:
            return SLIGHT
        return STRONG
    if theta <= 30.0:
        if B < 2000.0 - tolerance:
            return ACCEPTABLE
        if B < 4000.0 - tolerance:
            return SLIGHT
        return STRONG
    return ACCEPTABLE


class GlareEvent(object):
    """One reflected-glare observation for one detector, target and instant.

    Interval coverage is [when, when + (end_minute - start_minute)]; the
    minute fields follow start_minute = hoy*60 with hoy the annual hour of
    year (0-based from Jan 1st 00:00), so they stay consistent with the
    datetime.
    """

    def __init__(self, detector_index, detector_id, target_id, target_type,
                 time_index, when, hoy, start_minute, end_minute, theta,
                 horizontal_elevation, B, severity, visible_distance=None,
                 driver_horizontal=None, driver_vertical=None, ray_id=None,
                 hit_faces=(), source_path=None):
        self.detector_index = int(detector_index)
        self.detector_id = detector_id
        self.target_id = target_id
        if target_type not in (WINDOW_TYPE, DRIVER_TYPE):
            raise ValueError("target_type must be 'window' or 'driver'")
        self.target_type = target_type
        self.time_index = None if time_index is None else int(time_index)
        self.when = when
        self.hoy = float(hoy)
        self.start_minute = float(start_minute)
        self.end_minute = float(end_minute)
        self.theta = float(theta)
        self.horizontal_elevation = float(horizontal_elevation)
        self.B = float(B)
        self.severity = int(severity)
        self.visible_distance = (None if visible_distance is None
                                 else float(visible_distance))
        self.driver_horizontal = (None if driver_horizontal is None
                                  else float(driver_horizontal))
        self.driver_vertical = (None if driver_vertical is None
                                else float(driver_vertical))
        self.ray_id = None if ray_id is None else int(ray_id)
        self.hit_faces = tuple(hit_faces)
        self.source_path = source_path

    @property
    def duration_minutes(self):
        return self.end_minute - self.start_minute

    def to_dict(self):
        """JSON-ready snapshot; when is ISO-8601 text."""
        return {
            "detector_index": self.detector_index,
            "detector_id": _jsonable(self.detector_id),
            "target_id": _jsonable(self.target_id),
            "target_type": self.target_type,
            "time_index": self.time_index,
            "when": None if self.when is None else self.when.isoformat(),
            "hoy": self.hoy,
            "start_minute": self.start_minute,
            "end_minute": self.end_minute,
            "theta": self.theta,
            "horizontal_elevation": self.horizontal_elevation,
            "B": self.B,
            "severity": self.severity,
            "severity_name": SEVERITY_NAMES[self.severity],
            "visible_distance": self.visible_distance,
            "driver_horizontal": self.driver_horizontal,
            "driver_vertical": self.driver_vertical,
            "ray_id": self.ray_id,
            "hit_faces": _jsonable(self.hit_faces),
            "source_path": _jsonable(self.source_path),
        }


def _broadcast_vectors(values, count, name):
    """Accept one shared direction or one direction per detector."""
    if values is None:
        raise ValueError("%s must not be None" % name)
    if (isinstance(values, (list, tuple)) and len(values) > 0 and
            isinstance(values[0], (list, tuple))):
        if len(values) == count:
            return [tuple(vector) for vector in values]
        if len(values) == 1:
            return [tuple(values[0])] * count
        raise ValueError("%s needs one vector or one per detector (%d)" %
                         (name, count))
    vector = tuple(values)
    if len(vector) != 3:
        raise ValueError("%s must contain three numeric values" % name)
    return [vector] * count


def _broadcast_values(values, count, name):
    """Accept one shared scalar or one scalar per detector."""
    if values is None:
        raise ValueError("%s must not be None" % name)
    if isinstance(values, (list, tuple)):
        if len(values) == count:
            return list(values)
        if len(values) == 1:
            return list(values) * count
        raise ValueError("%s needs one value or one per detector (%d)" %
                         (name, count))
    return [values] * count


def _driver_view_angles(direction, forward):
    """Absolute horizontal/vertical angles of a ray in the driver view frame.

    forward is the unit gaze direction and +Z is up. The local frame is the
    horizontal part of forward, right = normalize(cross(forward_h, +Z)) and
    up = normalize(cross(right, forward)); horizontal = atan2(dot(d, right),
    dot(d, forward_h)) and vertical = atan2(dot(d, up), dot(d, forward)), so
    the vertical angle follows the gaze pitch instead of the world horizon.
    A fully vertical gaze has no horizontal projection, so +X stands in for
    it instead of normalizing a zero vector; a fully vertical ray has no
    azimuth and reports (horizontal 0, vertical 90). Only absolute angles
    are returned because the rules compare magnitudes.
    """
    horizontal_forward = (forward[0], forward[1], 0.0)
    length = math.sqrt(horizontal_forward[0] ** 2 +
                       horizontal_forward[1] ** 2)
    if length <= 1.0e-15:
        horizontal_forward = (1.0, 0.0, 0.0)
    else:
        horizontal_forward = (horizontal_forward[0] / length,
                              horizontal_forward[1] / length, 0.0)
    right = _unit3(_cross3(horizontal_forward, (0.0, 0.0, 1.0)), "right axis")
    up = _unit3(_cross3(right, forward), "up axis")
    horizontal = math.degrees(math.atan2(
        _dot3(direction, right), _dot3(direction, horizontal_forward)))
    vertical = math.degrees(math.atan2(
        _dot3(direction, up), _dot3(direction, forward)))
    return abs(horizontal), abs(vertical)


def build_events(unique_paths, detectors, eye_directions, target_ids,
                 target_types, time_step_minutes, include_direct=False):
    """Build GlareEvent objects from reduced unique reflection paths.

    Each path supplies path.record.sample (detector_index/detector_id/
    origin/direction/ray_id), path.match.sample.when and
    path.match.sample_index, plus path.illuminance. Paths without a usable
    match or when are skipped; paths with empty hit_faces are direct hits
    and produce no event unless include_direct is set. Events keep the
    input order of unique_paths. eye_directions, target_ids and
    target_types accept one shared value or one value per detector.
    """
    time_step_minutes = float(time_step_minutes)
    if not math.isfinite(time_step_minutes) or time_step_minutes <= 0.0:
        raise ValueError("time_step_minutes must be positive")
    detector_count = len(list(detectors))
    eyes = [_unit3(vector, "eye direction") for vector in
            _broadcast_vectors(eye_directions, detector_count, "eye_directions")]
    ids = _broadcast_values(target_ids, detector_count, "target_ids")
    types = _broadcast_values(target_types, detector_count, "target_types")
    for target_type in types:
        if target_type not in (WINDOW_TYPE, DRIVER_TYPE):
            raise ValueError(
                "target_type must be 'window' or 'driver': %r" % (target_type,))

    events = []
    for path in unique_paths:
        record = getattr(path, "record", None)
        sample = getattr(record, "sample", None)
        if record is None or sample is None:
            continue
        hit_faces = getattr(path, "hit_faces", None)
        if hit_faces is None:
            hit_faces = getattr(record, "hit_faces", ())
        if not hit_faces and not include_direct:
            continue  # direct sun paths carry no reflective source face
        match = getattr(path, "match", None)
        when = getattr(getattr(match, "sample", None), "when", None)
        if when is None:
            continue  # without a solar instant the event cannot be placed
        detector_index = int(sample.detector_index)
        if not 0 <= detector_index < detector_count:
            raise ValueError(
                "detector_index %d is outside the detector list" %
                detector_index)
        eye = _unit3(eyes[detector_index], "eye direction")
        direction = _unit3(sample.direction, "initial ray direction")
        theta = _angle_degrees(eye, direction)
        # Elevation of the ray from the sample point towards the source face.
        elevation = math.degrees(math.asin(_clamp(direction[2], -1.0, 1.0)))
        # path.illuminance is rho*E, so luminance divides by pi (B = rho*E/pi).
        luminance = float(path.illuminance) / math.pi
        target_type = types[detector_index]
        driver_horizontal = driver_vertical = None
        if target_type == DRIVER_TYPE:
            driver_horizontal, driver_vertical = _driver_view_angles(
                direction, eye)
        # Annual HOY: whole elapsed days plus the wall-clock fraction, so
        # the same clock time on different dates never shares an instant.
        hoy = ((when.timetuple().tm_yday - 1) * 24.0 + when.hour +
               when.minute / 60.0 + when.second / 3600.0 +
               when.microsecond / 3.6e9)
        start_minute = hoy * 60.0
        source_path = getattr(path, "source_path", None)
        if source_path is None:
            source_path = getattr(path, "key", None)
        events.append(GlareEvent(
            detector_index=detector_index,
            detector_id=sample.detector_id,
            target_id=ids[detector_index],
            target_type=target_type,
            time_index=getattr(match, "sample_index", None),
            when=when,
            hoy=hoy,
            start_minute=start_minute,
            end_minute=start_minute + time_step_minutes,
            theta=theta,
            horizontal_elevation=elevation,
            B=luminance,
            severity=classify_glare(theta, luminance),
            visible_distance=getattr(record, "visible_distance", None),
            driver_horizontal=driver_horizontal,
            driver_vertical=driver_vertical,
            ray_id=getattr(sample, "ray_id", None),
            hit_faces=hit_faces,
            source_path=source_path,
        ))
    return events


def merge_intervals(intervals):
    """Union [start, end] pairs; overlapping or touching intervals combine.

    Bounds may be datetimes or plain numbers, but a single call must not mix
    kinds. Returns a list of (start, end) tuples in ascending order.
    """
    merged = []
    for start, end in sorted(intervals):
        if end < start:
            raise ValueError("interval end precedes its start")
        if merged and start <= merged[-1][1]:
            if end > merged[-1][1]:
                merged[-1] = (merged[-1][0], end)
        else:
            merged.append((start, end))
    return merged


def _interval_minutes(start, end):
    span = end - start
    if hasattr(span, "total_seconds"):
        return span.total_seconds() / 60.0
    return float(span)


def _event_interval(event):
    """Absolute [when, when + duration] coverage of one event."""
    when = event.when
    if when is None:
        raise ValueError("continuous analysis needs events with a when")
    return when, when + timedelta(minutes=event.duration_minutes)


def _union_minutes(intervals):
    return sum(_interval_minutes(start, end)
               for start, end in merge_intervals(intervals))


def driver_prohibited(event):
    """True when one driver event alone justifies a prohibition.

    Qualifying events have at least slight severity, stay within +/-30 deg
    horizontal and +/-20 deg vertical of the gaze, and lie within 0-100 m of
    the driver. Unknown distances never qualify.
    """
    if event.severity < SLIGHT:
        return False
    if event.driver_horizontal is None or event.driver_vertical is None:
        return False
    if abs(event.driver_horizontal) > DRIVER_HORIZONTAL_LIMIT:
        return False
    if abs(event.driver_vertical) > DRIVER_VERTICAL_LIMIT:
        return False
    if event.visible_distance is None:
        return False
    return DRIVER_DISTANCE_MIN <= event.visible_distance <= DRIVER_DISTANCE_MAX


def _window_report(group):
    """Merge qualifying window events per calendar day, never across nights."""
    by_date = {}
    for event in group:
        if (event.severity >= SLIGHT and
                WINDOW_ELEVATION_MIN <= event.horizontal_elevation
                <= WINDOW_ELEVATION_MAX):
            intervals = by_date.setdefault(event.when.date(), [])
            intervals.append(_event_interval(event))
    segments = []
    over30_count = 0
    max_continuous_minutes = 0.0
    for date in sorted(by_date):
        for start, end in merge_intervals(by_date[date]):
            minutes = _interval_minutes(start, end)
            segments.append((start, end, minutes))
            max_continuous_minutes = max(max_continuous_minutes, minutes)
            if minutes > WINDOW_CONTINUOUS_MINUTES:
                over30_count += 1
    return {
        "target_type": WINDOW_TYPE,
        "over30_count": over30_count,
        "max_continuous_minutes": max_continuous_minutes,
        "segments": segments,
    }


def _driver_report(group):
    """Instant prohibition plus the union of qualifying intervals."""
    qualifying = [_event_interval(event) for event in group
                  if driver_prohibited(event)]
    segments = [(start, end, _interval_minutes(start, end))
                for start, end in merge_intervals(qualifying)]
    return {
        "target_type": DRIVER_TYPE,
        "prohibited": bool(qualifying),
        "segments": segments,
    }


def event_qualifies(event):
    """True when one event passes its target-type rule (phase 4.2).

    Window targets: at least slight impact with the source-ray elevation in
    0-45 degrees. Driver targets: driver_prohibited(event). These are the
    same rules the per-target reports use, exposed per event so the detector
    level can report rule-qualified minutes separately from all impact.
    """
    if event.target_type == WINDOW_TYPE:
        return (event.severity >= SLIGHT and
                WINDOW_ELEVATION_MIN <= event.horizontal_elevation
                <= WINDOW_ELEVATION_MAX)
    return driver_prohibited(event)


def continuous_analysis(events):
    """Union-based impact minutes per detector and per-target statistics.

    Returns {"detectors": {...}, "targets": {...}}. Detector entries hold
    slight_minutes (severity == slight), strong_minutes (severity == strong)
    and total_minutes (severity >= slight); each is an interval union, so
    simultaneous events never double count and slight + strong can exceed
    total when the categories overlap in time. max_B is the peak luminance
    over all events at the detector, acceptable ones included. Window
    targets merge qualifying events (severity >= slight, elevation within
    0..45 degrees) per calendar day, so nights split segments;
    over30_count and max_continuous_minutes use the merged durations.
    Driver targets report prohibited plus the union of qualifying intervals
    as segments. Segments are (start, end, minutes) tuples of datetimes.
    """
    detector_groups = {}
    target_groups = {}
    for event in events:
        detector_groups.setdefault(
            (event.detector_index, event.detector_id), []).append(event)
        target_groups.setdefault(event.target_id, []).append(event)

    detector_report = {}
    seen_indices = {}
    for (detector_index, detector_id), group in detector_groups.items():
        if seen_indices.setdefault(detector_id, detector_index) != detector_index:
            raise ValueError(
                "detector_id %r appears with several indices" % (detector_id,))
        slight = [_event_interval(event) for event in group
                  if event.severity == SLIGHT]
        strong = [_event_interval(event) for event in group
                  if event.severity == STRONG]
        impact = [_event_interval(event) for event in group
                  if event.severity >= SLIGHT]
        qualified = [_event_interval(event) for event in group
                     if event_qualifies(event)]
        detector_report[detector_id] = {
            "detector_index": detector_index,
            "slight_minutes": _union_minutes(slight),
            "strong_minutes": _union_minutes(strong),
            "total_minutes": _union_minutes(impact),
            "rule_qualified_minutes": _union_minutes(qualified),
            "max_B": max(event.B for event in group),
        }

    target_report = {}
    for target_id, group in target_groups.items():
        target_types = set(event.target_type for event in group)
        if len(target_types) != 1:
            raise ValueError("target %r mixes target types" % (target_id,))
        if target_types.pop() == WINDOW_TYPE:
            target_report[target_id] = _window_report(group)
        else:
            target_report[target_id] = _driver_report(group)
    return {"detectors": detector_report, "targets": target_report}


def hoy_summary(events, detector_count, hoys):
    """Per requested HOY and detector: one representative event's fields.

    hoys keep their input order, duplicates included. The representative is
    the worst-severity event, resolving ties towards the larger B and then
    the input order; B_max, severity, theta, ray_id and hit_faces all come
    from that single event, so the fields stay self-consistent. Detectors
    with no events at that HOY report None fields, severity ACCEPTABLE and
    an event count of zero.
    """
    detector_count = int(detector_count)
    if detector_count <= 0:
        raise ValueError("detector_count must be positive")
    buckets = {}
    for order, event in enumerate(events):
        index = int(event.detector_index)
        if not 0 <= index < detector_count:
            raise ValueError(
                "detector_index %d is outside detector_count" % index)
        bucket = int(round(event.hoy / _HOY_TOLERANCE))
        buckets.setdefault((index, bucket), []).append((order, event))
    summary = []
    for hoy in hoys:
        hoy = float(hoy)
        detectors = {}
        center = int(round(hoy / _HOY_TOLERANCE))
        for index in range(detector_count):
            candidates = []
            for bucket in (center - 1, center, center + 1):
                candidates.extend(buckets.get((index, bucket), ()))
            matching = [event for _, event in sorted(candidates)
                        if abs(event.hoy - hoy) <= _HOY_TOLERANCE]
            if matching:
                worst = max(matching,
                            key=lambda event: (event.severity, event.B))
                entry = {
                    "B_max": worst.B,
                    "severity": worst.severity,
                    "theta": worst.theta,
                    "event_count": len(matching),
                    "ray_id": worst.ray_id,
                    "hit_faces": worst.hit_faces,
                }
            else:
                entry = {"B_max": None, "severity": ACCEPTABLE,
                         "theta": None, "event_count": 0,
                         "ray_id": None, "hit_faces": ()}
            detectors[index] = entry
        summary.append({"hoy": hoy, "detectors": detectors})
    return summary
