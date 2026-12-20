use std::sync::{Arc, atomic::AtomicBool};

use bytemuck::Pod;
use flare_core::{
    Backend, Detector, Instance, Material, MeshRange, PathRecord, SceneData,
    SceneHandle, TargetRay, TraceOptions, TraceOutput,
};
use flare_vulkan::VulkanBackend;
use pyo3::{
    exceptions::PyRuntimeError,
    prelude::*,
    types::{PyBytes, PyDict, PyList, PyModule},
};

/// Python-facing contract version of this module; native.py checks it so a
/// stale module in sys.modules is reported instead of being called.
/// ABI 3 adds the host-side culling entry point; every ABI 2 export stays.
const FLARE_ABI: u32 = 3;

fn python_error(error: flare_core::Error) -> PyErr {
    PyRuntimeError::new_err(error.to_string())
}

fn decode<T: Pod>(bytes: &[u8], name: &str) -> PyResult<Vec<T>> {
    let size = std::mem::size_of::<T>();
    if size == 0 || bytes.len() % size != 0 {
        return Err(PyRuntimeError::new_err(format!(
            "{name} byte length {} is not a multiple of {size}", bytes.len())));
    }
    Ok(bytes.chunks_exact(size).map(bytemuck::pod_read_unaligned).collect())
}

#[pyclass(name = "Engine")]
struct PyEngine {
    backend: Arc<VulkanBackend>,
}

#[pyclass(name = "Scene")]
struct PyScene {
    backend: Arc<VulkanBackend>,
    handle: SceneHandle,
}

#[pyclass(name = "TraceResult")]
struct PyTraceResult {
    output: TraceOutput,
    total_ray_count: u32,
    /// Submitted explicit target count; zero for ordinary sampled traces.
    target_count: u64,
    status_counts: [u64; 4],
    acceptance: flare_core::AcceptanceCounts,
}

#[pymethods]
impl PyEngine {
    #[new]
    fn new() -> PyResult<Self> {
        Ok(Self { backend: Arc::new(VulkanBackend::new().map_err(python_error)?) })
    }

    fn capabilities(&self, py: Python<'_>) -> PyResult<Py<PyDict>> {
        let capabilities = self.backend.capabilities();
        let output = PyDict::new(py);
        output.set_item("name", capabilities.name)?;
        output.set_item("hardware_acceleration", capabilities.hardware_acceleration)?;
        output.set_item("supports_ray_tracing", capabilities.supports_ray_tracing)?;
        Ok(output.unbind())
    }

    #[allow(clippy::too_many_arguments)]
    fn create_scene(
        &self,
        vertices: &[u8],
        triangles: &[u8],
        triangle_materials: &[u8],
        triangle_faces: &[u8],
        source_faces: &[u8],
        mesh_ranges: &[u8],
        face_offsets: &[u8],
        instances: &[u8],
        materials: &[u8],
        tolerance: f32,
        epsilon: f32,
    ) -> PyResult<PyScene> {
        let scene = SceneData {
            vertices: decode(vertices, "vertices")?,
            triangles: decode(triangles, "triangles")?,
            triangle_materials: decode(triangle_materials, "triangle_materials")?,
            triangle_faces: decode(triangle_faces, "triangle_faces")?,
            source_faces: decode(source_faces, "source_faces")?,
            mesh_ranges: decode::<MeshRange>(mesh_ranges, "mesh_ranges")?,
            face_offsets: decode(face_offsets, "face_offsets")?,
            instances: decode::<Instance>(instances, "instances")?,
            materials: decode::<Material>(materials, "materials")?,
            tolerance,
            epsilon,
        };
        let handle = self.backend.commit_scene(scene).map_err(python_error)?;
        Ok(PyScene { backend: Arc::clone(&self.backend), handle })
    }
}

#[pymethods]
impl PyScene {
    #[getter]
    fn revision(&self) -> u64 {
        self.handle.revision()
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature=(detectors, samples_per_point, seed=0, max_bounces=3,
                      min_throughput=0.001, batch_rays=500000, compact_valid=true))]
    fn trace(
        &self,
        py: Python<'_>,
        detectors: &[u8],
        samples_per_point: u32,
        seed: u64,
        max_bounces: u32,
        min_throughput: f32,
        batch_rays: u32,
        compact_valid: bool,
    ) -> PyResult<PyTraceResult> {
        let detectors = decode::<Detector>(detectors, "detectors")?;
        let options = TraceOptions { max_bounces, min_throughput, batch_rays };
        let backend = Arc::clone(&self.backend);
        let handle = self.handle.clone();
        let output = py.detach(|| backend.trace_committed(
            &handle,
            &detectors,
            samples_per_point,
            seed,
            options,
            &AtomicBool::new(false),
            &|_| {},
        )).map_err(python_error)?;
        let total_ray_count = output.records.len() as u32;
        let mut status_counts = [0_u64; 4];
        for record in &output.records {
            if let Some(count) = status_counts.get_mut(record.status as usize) {
                *count += 1;
            }
        }
        let status_counts = output.status_counts;
        let acceptance = output.acceptance;
        Ok(PyTraceResult {
            output: if compact_valid { output.compact_valid() } else { output },
            total_ray_count,
            target_count: 0,
            status_counts,
            acceptance,
        })
    }

    #[pyo3(signature=(targets, expected_meta, expected_flat, face_groups,
                      max_bounces=3, min_throughput=0.001,
                      batch_rays=500000, compact_valid=true,
                      accept_sequences=false))]
    fn trace_targets(
        &self,
        py: Python<'_>,
        targets: &[u8],
        expected_meta: &[u8],
        expected_flat: &[u8],
        face_groups: &[u8],
        max_bounces: u32,
        min_throughput: f32,
        batch_rays: u32,
        compact_valid: bool,
        accept_sequences: bool,
    ) -> PyResult<PyTraceResult> {
        let targets = decode::<TargetRay>(targets, "targets")?;
        if targets.len() > u32::MAX as usize {
            return Err(PyRuntimeError::new_err(format!(
                "target count {} exceeds the 32-bit contract", targets.len())));
        }
        let expected_meta = decode::<u32>(expected_meta, "expected_meta")?;
        let expected_flat = decode::<u32>(expected_flat, "expected_flat")?;
        let face_groups = decode::<u32>(face_groups, "face_groups")?;
        let options = TraceOptions { max_bounces, min_throughput, batch_rays };
        let backend = Arc::clone(&self.backend);
        let handle = self.handle.clone();
        let output = py.detach(|| backend.trace_targets(
            &handle, &targets, &expected_meta, &expected_flat, &face_groups,
            accept_sequences, options, &AtomicBool::new(false), &|_| {}, false,
        )).map_err(python_error)?;
        let status_counts = output.status_counts;
        let acceptance = output.acceptance;
        Ok(PyTraceResult {
            output: if compact_valid { output.compact_valid() } else { output },
            total_ray_count: status_counts.iter().sum::<u64>() as u32,
            target_count: targets.len() as u64,
            status_counts,
            acceptance,
        })
    }
}

fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_f32(output: &mut Vec<u8>, value: f32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn record_bytes(records: &[PathRecord]) -> (Vec<u8>, Vec<u8>) {
    // Header: ray_id, status, hit_count, hit_offset, escape_xyz, throughput, visible_distance.
    let mut headers = Vec::with_capacity(records.len() * 36);
    let mut faces = Vec::new();
    for record in records {
        push_u32(&mut headers, record.ray_id);
        push_u32(&mut headers, record.status);
        push_u32(&mut headers, record.hit_faces.len() as u32);
        push_u32(&mut headers, (faces.len() / 4) as u32);
        push_f32(&mut headers, record.escape_direction.x);
        push_f32(&mut headers, record.escape_direction.y);
        push_f32(&mut headers, record.escape_direction.z);
        push_f32(&mut headers, record.throughput);
        push_f32(&mut headers, record.visible_distance.unwrap_or(0.0));
        for face in &record.hit_faces {
            push_u32(&mut faces, *face);
        }
    }
    (headers, faces)
}

#[pymethods]
impl PyTraceResult {
    #[getter]
    fn record_count(&self) -> usize {
        self.output.records.len()
    }

    #[getter]
    fn total_ray_count(&self) -> u32 {
        self.total_ray_count
    }

    /// Explicit target count submitted for this trace; 0 for sampled traces.
    #[getter]
    fn target_count(&self) -> u64 {
        self.target_count
    }

    #[getter]
    fn status_counts(&self) -> Vec<u64> {
        self.status_counts.to_vec()
    }

    /// (accepted, sequence_rejected) from native-side target acceptance.
    #[getter]
    fn acceptance(&self) -> Vec<u64> {
        vec![self.acceptance.accepted, self.acceptance.sequence_rejected]
    }

    #[getter]
    fn batches(&self) -> u32 {
        self.output.batches
    }

    #[getter]
    fn backend(&self) -> &str {
        &self.output.backend
    }

    fn records_bytes(&self, py: Python<'_>) -> Py<PyBytes> {
        let (headers, _) = record_bytes(&self.output.records);
        PyBytes::new(py, &headers).unbind()
    }

    fn hit_faces_bytes(&self, py: Python<'_>) -> Py<PyBytes> {
        let (_, faces) = record_bytes(&self.output.records);
        PyBytes::new(py, &faces).unbind()
    }

    fn timings(&self, py: Python<'_>) -> PyResult<Py<PyDict>> {
        let output = PyDict::new(py);
        output.set_item("upload_seconds", self.output.timings.upload_seconds)?;
        output.set_item("acceleration_seconds", self.output.timings.acceleration_seconds)?;
        output.set_item("tracing_seconds", self.output.timings.tracing_seconds)?;
        output.set_item("readback_seconds", self.output.timings.readback_seconds)?;
        output.set_item("buffer_seconds", self.output.timings.buffer_seconds)?;
        output.set_item("assemble_seconds", self.output.timings.assemble_seconds)?;
        output.set_item("submit_count", self.output.timings.submit_count)?;
        output.set_item("submit_wait_seconds", self.output.timings.submit_wait_seconds)?;
        Ok(output.unbind())
    }

    fn record(&self, py: Python<'_>, index: usize) -> PyResult<Py<PyDict>> {
        let record = self.output.records.get(index)
            .ok_or_else(|| PyRuntimeError::new_err("record index out of range"))?;
        let output = PyDict::new(py);
        output.set_item("ray_id", record.ray_id)?;
        output.set_item("status", flare_core::status_name(record.status))?;
        output.set_item("throughput", record.throughput)?;
        output.set_item("escape_direction", (
            record.escape_direction.x,
            record.escape_direction.y,
            record.escape_direction.z,
        ))?;
        output.set_item("hit_faces", record.hit_faces.clone())?;
        output.set_item("visible_distance", record.visible_distance)?;
        Ok(output.unbind())
    }
}

#[pyclass(name = "CullResult")]
struct PyCullResult {
    candidates: Vec<flare_core::CullCandidate>,
}

#[pymethods]
impl PyCullResult {
    #[getter]
    fn count(&self) -> usize {
        self.candidates.len()
    }

    /// 40 bytes per candidate: 4 u32 ids, then 3 f64 direction components.
    fn candidates_bytes(&self, py: Python<'_>) -> Py<PyBytes> {
        let mut buffer = Vec::with_capacity(self.candidates.len() * 40);
        for candidate in &self.candidates {
            push_u32(&mut buffer, candidate.detector_index);
            push_u32(&mut buffer, candidate.sequence_index);
            push_u32(&mut buffer, candidate.time_index);
            push_u32(&mut buffer, candidate.triangle_index);
            for value in candidate.direction {
                buffer.extend_from_slice(&value.to_le_bytes());
            }
        }
        PyBytes::new(py, &buffer).unbind()
    }
}

fn table_error(name: &str, length: usize, stride: usize) -> PyErr {
    PyRuntimeError::new_err(format!(
        "{name} entry count {length} is not a multiple of {stride}"))
}

fn range_error(name: &str) -> PyErr {
    PyRuntimeError::new_err(format!("{name} has a range outside its flat table"))
}

fn read_table(meta: &[u32], flat: &[u32], label: &str) -> PyResult<Vec<Vec<u32>>> {
    if meta.len() % 2 != 0 {
        return Err(table_error(label, meta.len(), 2));
    }
    let mut rows = Vec::with_capacity(meta.len() / 2);
    for pair in meta.chunks_exact(2) {
        let start = pair[0] as usize;
        let end = start.checked_add(pair[1] as usize).ok_or_else(|| range_error(label))?;
        if end > flat.len() {
            return Err(range_error(label));
        }
        rows.push(flat[start..end].to_vec());
    }
    Ok(rows)
}

/// Host-side culling for one catalog; no Vulkan device is required.
///
/// Layout: detectors 6 f64 per detector (position, axis); groups 6 f64 per
/// group (normal, point); triangles 9 f64 per triangle (a, b, c); suns 3 f64
/// per time; sequence_meta / group_triangle_meta (offset, length) u32 pairs
/// into their flat u32 tables.
#[pyfunction(name = "cull_targets")]
#[pyo3(signature=(detectors, groups, sequence_meta, sequence_flat,
                  group_triangle_meta, group_triangle_flat, triangles, suns,
                  bary_epsilon=1.0e-5, denominator_epsilon=1.0e-12))]
#[allow(clippy::too_many_arguments)]
fn cull_targets_flat(
    py: Python<'_>,
    detectors: &[u8],
    groups: &[u8],
    sequence_meta: &[u8],
    sequence_flat: &[u8],
    group_triangle_meta: &[u8],
    group_triangle_flat: &[u8],
    triangles: &[u8],
    suns: &[u8],
    bary_epsilon: f64,
    denominator_epsilon: f64,
) -> PyResult<PyCullResult> {
    let detector_values = decode::<f64>(detectors, "detectors")?;
    if detector_values.len() % 6 != 0 {
        return Err(table_error("detectors", detector_values.len(), 6));
    }
    let group_values = decode::<f64>(groups, "groups")?;
    if group_values.len() % 6 != 0 {
        return Err(table_error("groups", group_values.len(), 6));
    }
    let triangle_values = decode::<f64>(triangles, "triangles")?;
    if triangle_values.len() % 9 != 0 {
        return Err(table_error("triangles", triangle_values.len(), 9));
    }
    let sun_values = decode::<f64>(suns, "suns")?;
    if sun_values.len() % 3 != 0 {
        return Err(table_error("suns", sun_values.len(), 3));
    }
    let cull_detectors: Vec<flare_core::CullDetector> = detector_values
        .chunks_exact(6)
        .map(|values| flare_core::CullDetector {
            position: [values[0], values[1], values[2]],
            axis: [values[3], values[4], values[5]],
        })
        .collect();
    let cull_groups: Vec<flare_core::CullGroup> = group_values
        .chunks_exact(6)
        .map(|values| flare_core::CullGroup {
            normal: [values[0], values[1], values[2]],
            point: [values[3], values[4], values[5]],
        })
        .collect();
    let cull_triangles: Vec<flare_core::CullTriangle> = triangle_values
        .chunks_exact(9)
        .map(|values| flare_core::CullTriangle {
            a: [values[0], values[1], values[2]],
            b: [values[3], values[4], values[5]],
            c: [values[6], values[7], values[8]],
        })
        .collect();
    let cull_suns: Vec<[f64; 3]> = sun_values
        .chunks_exact(3)
        .map(|values| [values[0], values[1], values[2]])
        .collect();
    let sequences = read_table(
        &decode::<u32>(sequence_meta, "sequence_meta")?,
        &decode::<u32>(sequence_flat, "sequence_flat")?,
        "sequence",
    )?;
    let group_triangles = read_table(
        &decode::<u32>(group_triangle_meta, "group_triangle_meta")?,
        &decode::<u32>(group_triangle_flat, "group_triangle_flat")?,
        "group_triangle",
    )?;
    if group_triangles.len() != cull_groups.len() {
        return Err(PyRuntimeError::new_err(format!(
            "group_triangle_meta has {} groups but {} groups were uploaded",
            group_triangles.len(), cull_groups.len())));
    }
    for sequence in &sequences {
        if sequence.iter().any(|group| *group as usize >= cull_groups.len()) {
            return Err(range_error("sequence group"));
        }
    }
    for triangles_in_group in &group_triangles {
        if triangles_in_group.iter().any(|triangle| *triangle as usize >= cull_triangles.len()) {
            return Err(range_error("group triangle"));
        }
    }
    let options = flare_core::CullOptions {
        denominator_epsilon,
        bary_epsilon,
        ..flare_core::CullOptions::default()
    };
    let candidates = py.detach(|| {
        let input = flare_core::CullInput {
            detectors: &cull_detectors,
            suns: &cull_suns,
            groups: &cull_groups,
            sequences: &sequences,
            group_triangles: &group_triangles,
            group_bounds: &[],
            triangles: &cull_triangles,
            options,
        };
        flare_core::cull_targets(&input)
    });
    Ok(PyCullResult { candidates })
}

#[pyclass(name = "SolarCatalog")]
struct PySolarCatalog {
    catalog: flare_core::SolarCatalog,
}

#[pymethods]
impl PySolarCatalog {
    #[getter]
    fn count(&self) -> usize {
        self.catalog.samples.len()
    }

    /// 80 bytes per sample: year, month, day, hour (u32) then minute,
    /// altitude, azimuth, direction xyz, illuminance and hoy (f64).
    fn samples_bytes(&self, py: Python<'_>) -> Py<PyBytes> {
        let mut buffer = Vec::with_capacity(self.catalog.samples.len() * 80);
        for sample in &self.catalog.samples {
            push_u32(&mut buffer, sample.year);
            push_u32(&mut buffer, sample.month);
            push_u32(&mut buffer, sample.day);
            push_u32(&mut buffer, sample.hour);
            for value in [
                sample.minute,
                sample.altitude_degrees,
                sample.azimuth_degrees,
                sample.direction[0],
                sample.direction[1],
                sample.direction[2],
                sample.illuminance,
                sample.hoy,
            ] {
                buffer.extend_from_slice(&value.to_le_bytes());
            }
        }
        PyBytes::new(py, &buffer).unbind()
    }

    /// Sky grid as [36201 u32: cell_start (32400 + 1), then times, then the
    /// number of times as one trailing u32].
    fn grid_bytes(&self, py: Python<'_>) -> Py<PyBytes> {
        let grid = &self.catalog.grid;
        let mut buffer = Vec::with_capacity((grid.cell_start.len() + grid.cell_times.len() + 1) * 4);
        for value in &grid.cell_start {
            push_u32(&mut buffer, *value);
        }
        for value in &grid.cell_times {
            push_u32(&mut buffer, *value);
        }
        push_u32(&mut buffer, grid.cell_times.len() as u32);
        PyBytes::new(py, &buffer).unbind()
    }
}

#[pyfunction(name = "solar_catalog")]
#[pyo3(signature=(year, latitude, longitude, timezone, months, days, hours, minutes,
                  min_altitude=0.0, time_step_minutes=None))]
#[allow(clippy::too_many_arguments)]
fn solar_catalog_flat(
    py: Python<'_>,
    year: i32,
    latitude: f64,
    longitude: f64,
    timezone: f64,
    months: Vec<u32>,
    days: Vec<u32>,
    hours: Vec<u32>,
    minutes: Vec<f64>,
    min_altitude: f64,
    time_step_minutes: Option<f64>,
) -> PyResult<PySolarCatalog> {
    let options = flare_core::SolarOptions {
        year,
        latitude,
        longitude,
        timezone,
        months,
        days,
        dates: Vec::new(),
        hours,
        minutes,
        min_altitude,
        time_step_minutes,
    };
    let catalog = py
        .detach(|| flare_core::generate(&options))
        .map_err(python_error)?;
    Ok(PySolarCatalog { catalog })
}

fn decode_cull_tables(
    detectors: &[u8],
    groups: &[u8],
    sequence_meta: &[u8],
    sequence_flat: &[u8],
    group_triangle_meta: &[u8],
    group_triangle_flat: &[u8],
    triangles: &[u8],
) -> PyResult<(
    Vec<flare_core::CullDetector>,
    Vec<flare_core::CullGroup>,
    Vec<Vec<u32>>,
    Vec<Vec<u32>>,
    Vec<flare_core::CullTriangle>,
)> {
    let detector_values = decode::<f64>(detectors, "detectors")?;
    if detector_values.len() % 6 != 0 {
        return Err(table_error("detectors", detector_values.len(), 6));
    }
    let group_values = decode::<f64>(groups, "groups")?;
    if group_values.len() % 6 != 0 {
        return Err(table_error("groups", group_values.len(), 6));
    }
    let triangle_values = decode::<f64>(triangles, "triangles")?;
    if triangle_values.len() % 9 != 0 {
        return Err(table_error("triangles", triangle_values.len(), 9));
    }
    let cull_detectors: Vec<flare_core::CullDetector> = detector_values
        .chunks_exact(6)
        .map(|values| flare_core::CullDetector {
            position: [values[0], values[1], values[2]],
            axis: [values[3], values[4], values[5]],
        })
        .collect();
    let cull_groups: Vec<flare_core::CullGroup> = group_values
        .chunks_exact(6)
        .map(|values| flare_core::CullGroup {
            normal: [values[0], values[1], values[2]],
            point: [values[3], values[4], values[5]],
        })
        .collect();
    let cull_triangles: Vec<flare_core::CullTriangle> = triangle_values
        .chunks_exact(9)
        .map(|values| flare_core::CullTriangle {
            a: [values[0], values[1], values[2]],
            b: [values[3], values[4], values[5]],
            c: [values[6], values[7], values[8]],
        })
        .collect();
    let sequences = read_table(
        &decode::<u32>(sequence_meta, "sequence_meta")?,
        &decode::<u32>(sequence_flat, "sequence_flat")?,
        "sequence",
    )?;
    let group_triangles = read_table(
        &decode::<u32>(group_triangle_meta, "group_triangle_meta")?,
        &decode::<u32>(group_triangle_flat, "group_triangle_flat")?,
        "group_triangle",
    )?;
    if group_triangles.len() != cull_groups.len() {
        return Err(PyRuntimeError::new_err(format!(
            "group_triangle_meta has {} groups but {} groups were uploaded",
            group_triangles.len(), cull_groups.len())));
    }
    for sequence in &sequences {
        if sequence.iter().any(|group| *group as usize >= cull_groups.len()) {
            return Err(range_error("sequence group"));
        }
    }
    for triangles_in_group in &group_triangles {
        if triangles_in_group.iter().any(|triangle| *triangle as usize >= cull_triangles.len()) {
            return Err(range_error("group triangle"));
        }
    }
    Ok((cull_detectors, cull_groups, sequences, group_triangles, cull_triangles))
}

/// Sky-grid culling for one native catalog handle; the candidate set equals
/// the brute-force culling exactly and does not round-trip the grid.
#[pyfunction(name = "cull_targets_skygrid")]
#[pyo3(signature=(detectors, groups, sequence_meta, sequence_flat,
                  group_triangle_meta, group_triangle_flat, triangles, catalog,
                  bary_epsilon=1.0e-5, denominator_epsilon=1.0e-12))]
#[allow(clippy::too_many_arguments)]
fn cull_targets_skygrid_flat(
    py: Python<'_>,
    detectors: &[u8],
    groups: &[u8],
    sequence_meta: &[u8],
    sequence_flat: &[u8],
    group_triangle_meta: &[u8],
    group_triangle_flat: &[u8],
    triangles: &[u8],
    catalog: &Bound<'_, PySolarCatalog>,
    bary_epsilon: f64,
    denominator_epsilon: f64,
) -> PyResult<PyCullResult> {
    let (cull_detectors, cull_groups, sequences, group_triangles, cull_triangles) =
        decode_cull_tables(detectors, groups, sequence_meta, sequence_flat,
                           group_triangle_meta, group_triangle_flat, triangles)?;
    let borrowed = catalog.borrow();
    let suns: Vec<[f64; 3]> = borrowed.catalog.samples.iter()
        .map(|sample| sample.direction)
        .collect();
    let grid = borrowed.catalog.grid.clone();
    drop(borrowed);
    let options = flare_core::CullOptions {
        denominator_epsilon,
        bary_epsilon,
        ..flare_core::CullOptions::default()
    };
    let candidates = py.detach(|| {
        let input = flare_core::CullInput {
            detectors: &cull_detectors,
            suns: &suns,
            groups: &cull_groups,
            sequences: &sequences,
            group_triangles: &group_triangles,
            group_bounds: &[],
            triangles: &cull_triangles,
            options,
        };
        flare_core::cull_targets_skygrid(&input, &grid)
    });
    Ok(PyCullResult { candidates })
}

#[pyclass(name = "EventStore")]
struct PyEventStore {
    store: flare_core::EventStore,
}

#[pymethods]
impl PyEventStore {
    #[getter]
    fn count(&self) -> usize {
        self.store.events.len()
    }

    #[getter]
    fn detector_count(&self) -> u32 {
        self.store.detector_count
    }

    #[getter]
    fn time_count(&self) -> u32 {
        self.store.time_count
    }

    /// Bytes held by the event columns and both counting-sort indexes.
    #[getter]
    fn memory_bytes(&self) -> usize {
        self.store.memory_bytes()
    }

    /// Drop the column arrays; called by the result-store LRU on eviction.
    fn release(&mut self) {
        self.store = flare_core::EventStore::default();
    }
}

/// Pre-filtered candidates kept for a solar-disk change without a re-trace.
/// `retained` is false when the run streamed chunks straight into events
/// (large detector counts), in which case `count` is zero.
#[pyclass(name = "CandidateStore")]
struct PyCandidateStore {
    columns: flare_core::CandidateColumns,
    retained: bool,
    detector_count: u32,
    time_count: u32,
    time_step_minutes: f64,
}

#[pymethods]
impl PyCandidateStore {
    #[getter]
    fn count(&self) -> usize {
        self.columns.len()
    }

    #[getter]
    fn retained(&self) -> bool {
        self.retained
    }

    #[getter]
    fn detector_count(&self) -> u32 {
        self.detector_count
    }

    #[getter]
    fn time_count(&self) -> u32 {
        self.time_count
    }

    #[getter]
    fn memory_bytes(&self) -> usize {
        self.columns.memory_bytes()
    }

    /// Drop the candidate columns; called by the result-store LRU on eviction.
    fn release(&mut self) {
        self.columns = flare_core::CandidateColumns::default();
        self.retained = false;
    }
}

/// Chunked native closed loop. The orchestration lives in `flare-pipeline` so
/// the PyO3 and C ABI front-ends share one implementation; this function only
/// decodes the tables, bridges the Python callbacks and wraps the handles.
///
/// `retain_candidates`: 1 keeps every candidate (solar-disk hot recompute),
/// 0 streams each chunk into events immediately, 2 keeps candidates until the
/// documented 10M-row cap and then flushes and streams.
#[pyfunction(name = "solve_glare")]
#[pyo3(signature=(scene, catalog, detectors, groups, sequence_meta, sequence_flat,
                  group_triangle_meta, group_triangle_flat, triangles, face_groups,
                  eye_directions, target_types, solar_disk_degrees=0.266,
                  time_step_minutes=1.0, max_distance=0.0,
                  retain_candidates=2, chunk_detectors=128,
                  max_bounces=3, min_throughput=0.001, batch_rays=500000,
                  cancel=None, progress=None))]
#[allow(clippy::too_many_arguments)]
fn solve_glare_flat(
    py: Python<'_>,
    scene: &Bound<'_, PyScene>,
    catalog: &Bound<'_, PySolarCatalog>,
    detectors: &[u8],
    groups: &[u8],
    sequence_meta: &[u8],
    sequence_flat: &[u8],
    group_triangle_meta: &[u8],
    group_triangle_flat: &[u8],
    triangles: &[u8],
    face_groups: &[u8],
    eye_directions: &[u8],
    target_types: Vec<u8>,
    solar_disk_degrees: f64,
    time_step_minutes: f64,
    max_distance: f64,
    retain_candidates: u8,
    chunk_detectors: u32,
    max_bounces: u32,
    min_throughput: f32,
    batch_rays: u32,
    cancel: Option<Py<PyAny>>,
    progress: Option<Py<PyAny>>,
) -> PyResult<(PyCandidateStore, PyEventStore, Py<PyDict>)> {
    let (cull_detectors, cull_groups, sequences, group_triangles, cull_triangles) =
        decode_cull_tables(detectors, groups, sequence_meta, sequence_flat,
                           group_triangle_meta, group_triangle_flat, triangles)?;
    let triangle_groups = decode::<u32>(face_groups, "face_groups")?;
    let eye_values = decode::<f64>(eye_directions, "eye_directions")?;
    if eye_values.len() % 3 != 0 {
        return Err(PyRuntimeError::new_err(
            "eye_directions must contain three values per detector"));
    }
    let eyes: Vec<[f64; 3]> = eye_values
        .chunks_exact(3)
        .map(|values| [values[0], values[1], values[2]])
        .collect();
    if eyes.len() != cull_detectors.len() {
        return Err(PyRuntimeError::new_err(format!(
            "{} eye directions for {} detectors",
            eyes.len(), cull_detectors.len())));
    }
    if target_types.len() != eyes.len() {
        return Err(PyRuntimeError::new_err(format!(
            "{} target types for {} detectors",
            target_types.len(), eyes.len())));
    }
    let (backend, handle) = {
        let borrowed = scene.borrow();
        (Arc::clone(&borrowed.backend), borrowed.handle.clone())
    };
    let borrowed_catalog = catalog.borrow();
    let suns: Vec<[f64; 3]> = borrowed_catalog.catalog.samples.iter()
        .map(|sample| sample.direction)
        .collect();
    let illuminances: Vec<f64> = borrowed_catalog.catalog.samples.iter()
        .map(|sample| sample.illuminance)
        .collect();
    let grid = borrowed_catalog.catalog.grid.clone();
    let time_count = borrowed_catalog.catalog.samples.len();
    drop(borrowed_catalog);

    let options = flare_pipeline::SolveOptions {
        solar_disk_degrees,
        time_step_minutes,
        max_distance,
        retain_candidates,
        chunk_detectors: chunk_detectors as usize,
        trace: flare_core::TraceOptions { max_bounces, min_throughput, batch_rays },
        // The PyO3 front end has no rough materials (1.0.0 GGX is C# only).
        enable_ggx: false,
        // 1.5.0 GPU fused cull is wired through the C ABI; the Python front end
        // keeps the 1.4.3 CPU track so parity scripts stay bit-identical.
        cull_backend: 1,
        vram_budget_mb: 0,
        summary_only: false,
        disk_integration: false,
        fine_facet_mode: 0,
        fine_facet_omega_ratio: 4.0,
        mixed_cull: false,
    };
    // The C battery (per-face severity map) is a C# front-end feature; the
    // PyO3 path leaves those arrays empty. The coplanar patch areas are shared
    // so both front ends store the same solar-disk fill ratio.
    let patch_areas = flare_pipeline::compute_coplanar_patch_areas(
        &cull_triangles, &triangle_groups);
    let input = flare_pipeline::SolveInput {
        detectors: &cull_detectors,
        groups: &cull_groups,
        sequences: &sequences,
        group_triangles: &group_triangles,
        group_bounds: &[],
        triangles: &cull_triangles,
        triangle_groups: &triangle_groups,
        suns: &suns,
        illuminances: &illuminances,
        grid: &grid,
        eyes: &eyes,
        target_types: &target_types,
        triangle_faces: &[],
        face_count: 0,
        patch_areas: &patch_areas,
        dni_w_m2: &[],
        receiver_normals: &[],
        rough: None,
        catalog: None,
    };
    let cancel_error: std::sync::Mutex<Option<PyErr>> = std::sync::Mutex::new(None);
    let cancel_closure = || {
        if let Some(callback) = &cancel {
            Python::with_gil(|py| {
                if let Err(error) = py.check_signals() {
                    *cancel_error.lock().unwrap() = Some(error);
                    return true;
                }
                match callback.bind(py).call0() {
                    Ok(value) => value.is_truthy().unwrap_or(false),
                    Err(error) => {
                        *cancel_error.lock().unwrap() = Some(error);
                        true
                    }
                }
            })
        } else {
            false
        }
    };
    let progress_closure = |done: usize, total: usize| {
        if let Some(callback) = &progress {
            let _ = Python::with_gil(|py| {
                callback.bind(py).call1((done as u64, total as u64)).map(|_| ())
            });
        }
    };
    let solved = py.detach(|| {
        flare_pipeline::solve_glare(
            &backend, &handle, &input, &options,
            &cancel_closure, &progress_closure,
        )
    });
    if let Some(error) = cancel_error.lock().unwrap().take() {
        return Err(error);
    }
    let output = solved.map_err(python_error)?;

    let dict = PyDict::new(py);
    dict.set_item("candidates", output.counters.candidates)?;
    dict.set_item("accepted", output.counters.accepted)?;
    dict.set_item("sequence_rejected", output.counters.sequence_rejected)?;
    dict.set_item("status_counts", output.counters.status_counts.to_vec())?;
    dict.set_item("chunks", output.counters.chunks)?;
    dict.set_item("detectors", output.counters.detectors)?;
    dict.set_item("detectors_skipped", output.counters.detectors_skipped)?;
    dict.set_item("times", time_count)?;
    dict.set_item("retained", output.retained)?;
    dict.set_item("retain_mode", retain_candidates)?;
    dict.set_item("cull_seconds", output.timings.cull_seconds)?;
    dict.set_item("build_seconds", output.timings.build_seconds)?;
    dict.set_item("upload_seconds", output.timings.upload_seconds)?;
    dict.set_item("acceleration_seconds", output.timings.acceleration_seconds)?;
    dict.set_item("tracing_seconds", output.timings.tracing_seconds)?;
    dict.set_item("readback_seconds", output.timings.readback_seconds)?;
    dict.set_item("assemble_seconds", output.timings.assemble_seconds)?;
    dict.set_item("total_seconds", output.timings.total_seconds)?;
    dict.set_item("max_angle_error", output.counters.max_angle_error)?;
    dict.set_item("candidate_memory_bytes", output.candidates.memory_bytes())?;
    dict.set_item("event_memory_bytes", output.store.memory_bytes())?;
    let candidates = PyCandidateStore {
        columns: output.candidates,
        retained: output.retained,
        detector_count: cull_detectors.len() as u32,
        time_count: time_count as u32,
        time_step_minutes,
    };
    Ok((candidates, PyEventStore { store: output.store }, dict.unbind()))
}

/// Accept a retained candidate table for one solar disk; no re-trace.
#[pyfunction(name = "build_event_store")]
fn build_event_store_flat(
    candidates: &Bound<'_, PyCandidateStore>,
    solar_disk_degrees: f64,
) -> PyResult<PyEventStore> {
    let borrowed = candidates.borrow();
    if !borrowed.retained {
        return Err(PyRuntimeError::new_err(
            "candidates were streamed for this run and are not retained; \
             change solar disk by re-running the solve"));
    }
    let events = flare_core::accept_candidates(
        &borrowed.columns, solar_disk_degrees).map_err(python_error)?;
    let store = flare_core::EventStore::new(
        events,
        borrowed.detector_count,
        borrowed.time_count,
        borrowed.time_step_minutes,
    ).map_err(python_error)?;
    drop(borrowed);
    Ok(PyEventStore { store })
}

/// Native plane registry + coarse sequence discovery (0.7 front-end parity).
#[pyfunction(name = "prepare_scene")]
#[pyo3(signature=(scene, vertices, triangles, detectors, samples_per_point, seed,
                  max_bounces=3, min_throughput=0.001, batch_rays=500000))]
fn prepare_scene_flat(
    py: Python<'_>,
    scene: &Bound<'_, PyScene>,
    vertices: &[u8],
    triangles: &[u8],
    detectors: &[u8],
    samples_per_point: u32,
    seed: u64,
    max_bounces: u32,
    min_throughput: f32,
    batch_rays: u32,
) -> PyResult<Py<PyDict>> {
    let vertex_values = decode::<f32>(vertices, "vertices")?;
    if vertex_values.len() % 3 != 0 {
        return Err(PyRuntimeError::new_err(
            "vertices must contain three floats per vertex"));
    }
    let triangle_values = decode::<u32>(triangles, "triangles")?;
    if triangle_values.len() % 3 != 0 {
        return Err(PyRuntimeError::new_err(
            "triangles must contain three indices per triangle"));
    }
    let detector_values = decode::<f64>(detectors, "detectors")?;
    if detector_values.len() % 7 != 0 {
        return Err(PyRuntimeError::new_err(
            "detectors must be (position xyz, axis xyz, id) per detector"));
    }
    let mut scene_data = flare_core::SceneData {
        vertices: vertex_values.chunks_exact(3)
            .map(|value| flare_core::Vec3::new(value[0], value[1], value[2]))
            .collect(),
        triangles: triangle_values.chunks_exact(3)
            .map(|value| [value[0], value[1], value[2]])
            .collect(),
        ..Default::default()
    };
    scene_data.tolerance = 1.0e-9;
    scene_data.epsilon = 1.0e-4;
    let detectors: Vec<([f64; 3], [f64; 3], u32)> = detector_values
        .chunks_exact(7)
        .map(|value| {
            (
                [value[0], value[1], value[2]],
                [value[3], value[4], value[5]],
                value[6] as u32,
            )
        })
        .collect();
    let (backend, handle) = {
        let borrowed = scene.borrow();
        (Arc::clone(&borrowed.backend), borrowed.handle.clone())
    };
    let trace = flare_core::TraceOptions { max_bounces, min_throughput, batch_rays };
    let prepared = py.detach(|| {
        flare_pipeline::prepare_scene(
            &backend, &handle, &scene_data, &detectors, samples_per_point, seed,
            trace, &|| false,
        )
    }).map_err(python_error)?;
    let output = PyDict::new(py);
    output.set_item("group_count", prepared.group_normals.len())?;
    let normals = PyList::empty(py);
    for normal in &prepared.group_normals {
        normals.append((normal[0], normal[1], normal[2]))?;
    }
    output.set_item("group_normals", normals)?;
    let points = PyList::empty(py);
    for point in &prepared.group_points {
        points.append((point[0], point[1], point[2]))?;
    }
    output.set_item("group_points", points)?;
    output.set_item("group_offsets", prepared.group_offsets)?;
    output.set_item("group_of_triangle", prepared.group_of_triangle)?;
    output.set_item("sequences", prepared.sequences)?;
    Ok(output.unbind())
}

/// Annual projection over a native event store. Detector arrays are indexed
/// like the detector list; segment rows carry the detector index in place of
/// the target id string, which Python maps back when it assembles outputs.
/// Annual projection over a native event store. Detector arrays are indexed
/// like the detector list; segment rows carry the detector index in place of
/// the target id string, which Python maps back when it assembles outputs.
#[pyfunction(name = "annual_analysis")]

#[pyo3(signature=(store, catalog, target_types, include_segments=false))]
fn annual_analysis_flat(
    py: Python<'_>,
    store: &Bound<'_, PyEventStore>,
    catalog: &Bound<'_, PySolarCatalog>,
    target_types: Vec<u8>,
    include_segments: bool,
) -> PyResult<Py<PyDict>> {
    let borrowed_store = store.borrow();
    let borrowed_catalog = catalog.borrow();
    let analysis = flare_core::annual_analysis(
        &borrowed_store.store,
        &borrowed_catalog.catalog,
        &target_types,
        include_segments,
    )
    .map_err(python_error)?;
    drop(borrowed_catalog);
    drop(borrowed_store);
    let output = PyDict::new(py);
    output.set_item("event_count", analysis.event_count)?;
    output.set_item(
        "total_minutes",
        analysis.detectors.iter().map(|entry| entry.total_minutes).collect::<Vec<_>>(),
    )?;
    output.set_item(
        "slight_minutes",
        analysis.detectors.iter().map(|entry| entry.slight_minutes).collect::<Vec<_>>(),
    )?;
    output.set_item(
        "strong_minutes",
        analysis.detectors.iter().map(|entry| entry.strong_minutes).collect::<Vec<_>>(),
    )?;
    output.set_item(
        "rule_qualified_minutes",
        analysis.detectors.iter().map(|entry| entry.rule_qualified_minutes)
            .collect::<Vec<_>>(),
    )?;
    output.set_item(
        "max_B",
        analysis.detectors.iter().map(|entry| entry.max_b).collect::<Vec<_>>(),
    )?;
    output.set_item(
        "target_types",
        analysis.targets.iter().map(|entry| entry.target_type).collect::<Vec<_>>(),
    )?;
    output.set_item(
        "over30_counts",
        analysis.targets.iter().map(|entry| entry.over30_count).collect::<Vec<_>>(),
    )?;
    output.set_item(
        "max_continuous_minutes",
        analysis.targets.iter().map(|entry| entry.max_continuous_minutes)
            .collect::<Vec<_>>(),
    )?;
    output.set_item(
        "driver_prohibited",
        analysis.targets.iter().map(|entry| entry.prohibited).collect::<Vec<_>>(),
    )?;
    let segment_targets = PyList::empty(py);
    let segment_types = PyList::empty(py);
    let segment_starts = PyList::empty(py);
    let segment_ends = PyList::empty(py);
    let segment_minutes = PyList::empty(py);
    for (detector, target) in analysis.targets.iter().enumerate() {
        for segment in &target.segments {
            segment_targets.append(detector)?;
            segment_types.append(target.target_type)?;
            segment_starts.append(segment.start_microseconds)?;
            segment_ends.append(segment.end_microseconds)?;
            segment_minutes.append(segment.minutes())?;
        }
    }
    output.set_item("segment_targets", segment_targets)?;
    output.set_item("segment_types", segment_types)?;
    output.set_item("segment_starts", segment_starts)?;
    output.set_item("segment_ends", segment_ends)?;
    output.set_item("segment_minutes", segment_minutes)?;
    Ok(output.unbind())
}

/// HOY projection over a native event store; row order and duplicates follow
/// the requested HOYs. `computed` reports whether the catalog covers the HOY.
#[pyfunction(name = "hoy_analysis")]
fn hoy_analysis_flat(
    py: Python<'_>,
    store: &Bound<'_, PyEventStore>,
    catalog: &Bound<'_, PySolarCatalog>,
    hoys: Vec<f64>,
) -> PyResult<Py<PyDict>> {
    let borrowed_store = store.borrow();
    let borrowed_catalog = catalog.borrow();
    let rows = flare_core::hoy_analysis(
        &borrowed_store.store,
        &borrowed_catalog.catalog,
        &hoys,
    )
    .map_err(python_error)?;
    drop(borrowed_catalog);
    drop(borrowed_store);
    let list = PyList::empty(py);
    for row in rows {
        let entry = PyDict::new(py);
        entry.set_item("hoy", row.hoy)?;
        entry.set_item("values", row.values)?;
        entry.set_item("severity_codes", row.severities)?;
        entry.set_item("thetas", row.thetas)?;
        entry.set_item("event_counts", row.event_counts)?;
        entry.set_item("computed", row.computed)?;
        list.append(entry)?;
    }
    let output = PyDict::new(py);
    output.set_item("rows", list)?;
    Ok(output.unbind())
}

/// Top detail events for one detector at the requested HOYs; the caller
/// re-traces only these rows to recover faces and preview paths.
#[pyfunction(name = "event_details")]
#[pyo3(signature=(store, catalog, detector, hoys, top_n=20))]
fn event_details_flat(
    py: Python<'_>,
    store: &Bound<'_, PyEventStore>,
    catalog: &Bound<'_, PySolarCatalog>,
    detector: u32,
    hoys: Vec<f64>,
    top_n: usize,
) -> PyResult<Py<PyList>> {
    let borrowed_store = store.borrow();
    let borrowed_catalog = catalog.borrow();
    let rows = flare_core::event_details(
        &borrowed_store.store,
        &borrowed_catalog.catalog,
        detector,
        &hoys,
        top_n,
    )
    .map_err(python_error)?;
    drop(borrowed_catalog);
    drop(borrowed_store);
    let list = PyList::empty(py);
    for row in rows {
        let entry = PyDict::new(py);
        entry.set_item("detector_index", row.detector_index)?;
        entry.set_item("sequence_index", row.sequence_index)?;
        entry.set_item("time_index", row.time_index)?;
        entry.set_item("severity", row.severity)?;
        entry.set_item("B", row.luminance)?;
        entry.set_item("theta", row.theta)?;
        list.append(entry)?;
    }
    Ok(list.unbind())
}

#[pymodule]
fn _flare_engine(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyEngine>()?;
    module.add_class::<PyScene>()?;
    module.add_class::<PyTraceResult>()?;
    module.add_class::<PyCullResult>()?;
    module.add_class::<PySolarCatalog>()?;
    module.add_class::<PyEventStore>()?;
    module.add_class::<PyCandidateStore>()?;
    module.add_function(wrap_pyfunction!(cull_targets_flat, module)?)?;
    module.add_function(wrap_pyfunction!(cull_targets_skygrid_flat, module)?)?;
    module.add_function(wrap_pyfunction!(solar_catalog_flat, module)?)?;
    module.add_function(wrap_pyfunction!(solve_glare_flat, module)?)?;
    module.add_function(wrap_pyfunction!(prepare_scene_flat, module)?)?;
    module.add_function(wrap_pyfunction!(build_event_store_flat, module)?)?;
    module.add_function(wrap_pyfunction!(annual_analysis_flat, module)?)?;
    module.add_function(wrap_pyfunction!(hoy_analysis_flat, module)?)?;
    module.add_function(wrap_pyfunction!(event_details_flat, module)?)?;
    module.add("FLARE_ABI", FLARE_ABI)?;
    Ok(())
}
