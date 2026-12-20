use std::sync::atomic::AtomicBool;

use flare_core::{
    Backend, Detector, Instance, Material, MeshRange, SceneData, TargetRay, TraceOptions,
    Vec3,
};
use ash::vk;
use flare_vulkan::{VulkanBackend, compatible_devices};

fn mirror_scene() -> SceneData {
    SceneData {
        vertices: vec![
            Vec3::new(-1000.0, 1.0, -1000.0),
            Vec3::new(1000.0, 1.0, -1000.0),
            Vec3::new(1000.0, 1.0, 1000.0),
            Vec3::new(-1000.0, 1.0, 1000.0),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        triangle_materials: vec![0, 0],
        triangle_faces: vec![0, 0],
        source_faces: vec![[0, 0], [0, 0]],
        mesh_ranges: vec![MeshRange { first_triangle: 0, triangle_count: 2 }],
        face_offsets: vec![0],
        instances: vec![Instance::identity(0)],
        materials: vec![Material::constant(0.5).unwrap()],
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

#[test]
fn analytic_mirror_matches_cpu_contract_when_explicitly_enabled() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    let backend = VulkanBackend::new()
        .expect("GPU validation was requested but no compatible device is available");
    let scene = backend.commit_scene(mirror_scene()).unwrap();
    let detectors = vec![Detector::new(
        Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), 0).unwrap()];
    let sampler = flare_core::HemisphereSampler::new(&detectors, 16, 3).unwrap();
    let output = backend.trace_committed(
        &scene,
        &detectors,
        16,
        3,
        TraceOptions { max_bounces: 2, min_throughput: 0.0, batch_rays: 7 },
        &AtomicBool::new(false),
        &|_| {},
    ).unwrap();
    assert_eq!(output.backend, "vulkan");
    assert_eq!(output.batches, 3);
    assert_eq!(output.records.len(), 16);
    let mut hits = 0;
    for record in output.records {
        let sample = sampler.sample_from_ray_id(record.ray_id).unwrap();
        if record.hit_faces == vec![0] {
            hits += 1;
            assert_eq!(record.status, flare_core::ESCAPED);
            assert!((record.throughput - 0.5).abs() < 1.0e-6);
            let initial = sample.direction;
            let expected = Vec3::new(initial.x, -initial.y, initial.z);
            assert!((record.escape_direction.x - expected.x).abs() < 1.0e-4);
            assert!((record.escape_direction.y - expected.y).abs() < 1.0e-4);
            assert!((record.escape_direction.z - expected.z).abs() < 1.0e-4);
        } else {
            assert!(record.hit_faces.is_empty());
            assert_eq!(record.status, flare_core::ESCAPED);
            assert_eq!(record.throughput, 1.0);
        }
    }
    assert!(hits > 0);
}

#[test]
fn schlick_reflectance_matches_the_cpu_kernel_when_explicitly_enabled() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    let backend = VulkanBackend::new()
        .expect("GPU validation was requested but no compatible device is available");
    for f0 in [0.12_f32, 0.16, 0.25] {
        let mut scene_data = mirror_scene();
        scene_data.materials = vec![Material::schlick(f0).unwrap()];
        let scene = backend.commit_scene(scene_data).unwrap();
        let detectors = vec![Detector::new(
            Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), 0).unwrap()];
        let sampler = flare_core::HemisphereSampler::new(&detectors, 64, 3).unwrap();
        let output = backend.trace_committed(
            &scene,
            &detectors,
            64,
            3,
            TraceOptions { max_bounces: 1, min_throughput: 0.0, batch_rays: 11 },
            &AtomicBool::new(false),
            &|_| {},
        ).unwrap();
        let material = Material::schlick(f0).unwrap();
        let mut hits = 0_u32;
        let mut misses = 0_u32;
        for record in output.records {
            if record.hit_faces.is_empty() {
                // Near-horizontal samples can travel past the 2 km pane.
                misses += 1;
                continue;
            }
            hits += 1;
            let sample = sampler.sample_from_ray_id(record.ray_id).unwrap();
            let cpu = material.reflect_from_cosine(sample.direction.y).unwrap();
            assert!(
                (record.throughput - cpu).abs() < 1.0e-6,
                "F0 {f0} ray {}: GPU {} vs CPU {}",
                record.ray_id, record.throughput, cpu);
        }
        println!("F0 {f0}: {hits} hits, {misses} misses");
        assert!(hits >= 60, "expected most hemisphere rays to hit, got {hits}");
    }
}

#[test]
fn batch_invariance_empty_scene_and_cancel_when_explicitly_enabled() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    let backend = VulkanBackend::new().unwrap();
    let scene = backend.commit_scene(mirror_scene()).unwrap();
    let detectors = vec![Detector::new(
        Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), 0).unwrap()];
    let trace = |batch_rays| backend.trace_committed(
        &scene,
        &detectors,
        16,
        3,
        TraceOptions { max_bounces: 2, min_throughput: 0.0, batch_rays },
        &AtomicBool::new(false),
        &|_| {},
    ).unwrap();
    let tiled = trace(5);
    let whole = trace(16);
    assert_eq!(tiled.records.len(), whole.records.len());
    for (left, right) in tiled.records.iter().zip(&whole.records) {
        assert_eq!(left.ray_id, right.ray_id);
        assert_eq!(left.status, right.status);
        assert_eq!(left.hit_faces, right.hit_faces);
        assert_eq!(left.throughput.to_bits(), right.throughput.to_bits());
        assert_eq!(left.escape_direction, right.escape_direction);
    }

    let mut empty = mirror_scene();
    empty.vertices.clear();
    empty.triangles.clear();
    empty.triangle_materials.clear();
    empty.triangle_faces.clear();
    empty.source_faces.clear();
    empty.mesh_ranges.clear();
    empty.face_offsets.clear();
    empty.instances.clear();
    empty.materials.clear();
    let empty = backend.commit_scene(empty).unwrap();
    let output = backend.trace_committed(
        &empty,
        &detectors,
        4,
        9,
        TraceOptions::default(),
        &AtomicBool::new(false),
        &|_| {},
    ).unwrap();
    assert_eq!(output.backend, "vulkan-empty-escape");
    assert!(output.records.iter().all(|record|
        record.status == flare_core::ESCAPED && record.hit_faces.is_empty()));

    let cancelled = AtomicBool::new(true);
    let result = backend.trace_committed(
        &scene,
        &detectors,
        16,
        3,
        TraceOptions::default(),
        &cancelled,
        &|_| {},
    );
    assert!(matches!(result, Err(flare_core::Error::Cancelled)));
}

#[test]
fn discrete_gpu_is_preferred_over_integrated_when_available() {
    // Distribution requirement: on a machine with both an integrated and a
    // discrete GPU, the engine must pick the discrete one. The list is
    // sorted in compatible_devices(); this asserts the ordering holds.
    let devices = compatible_devices().unwrap();
    for device in &devices {
        println!("compatible device: {} (type {:?})", device.name, device.device_type);
    }
    if devices.iter().any(|device| device.device_type == vk::PhysicalDeviceType::DISCRETE_GPU)
    {
        assert_eq!(devices[0].device_type, vk::PhysicalDeviceType::DISCRETE_GPU);
    }
}

#[test]
fn target_acceptance_is_the_same_in_every_batch_when_explicitly_enabled() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    let backend = VulkanBackend::new().unwrap();
    let scene = backend.commit_scene(mirror_scene()).unwrap();
    // Thirteen aimed rays: eleven mirror off the face, one carries an expected
    // sequence its hit cannot match, one leaves without a hit. The tables hold
    // one entry per target, so every batch after the first starts at a
    // non-zero offset into the flattened sequences.
    let mut targets = Vec::new();
    let mut expected_meta = Vec::new();
    let mut expected_flat = Vec::new();
    for index in 0..13_u32 {
        let mismatch = index == 11;
        let direction = if index == 12 {
            Vec3::new(0.0, -1.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        expected_meta.extend_from_slice(&[index, 1]);
        expected_flat.push(if mismatch { 7 } else { 0 });
        targets.push(TargetRay {
            origin: Vec3::ZERO,
            direction,
            ray_id: index,
            detector_index: 0,
        });
    }
    for batch_rays in [1_u32, 5, 13, 500_000] {
        let output = backend
            .trace_targets(
                &scene,
                &targets,
                &expected_meta,
                &expected_flat,
                &[0],
                true,
                TraceOptions { max_bounces: 2, min_throughput: 0.0, batch_rays },
                &AtomicBool::new(false),
                &|_| {},
                false,
            )
            .unwrap();
        assert_eq!(output.batches, 13_u32.div_ceil(batch_rays));
        assert_eq!(output.acceptance.accepted, 11, "batch_rays {}", batch_rays);
        assert_eq!(output.acceptance.sequence_rejected, 1, "batch_rays {}", batch_rays);
        let ids: Vec<u32> = output.records.iter().map(|record| record.ray_id).collect();
        assert_eq!(ids, (0..11).collect::<Vec<u32>>(), "batch_rays {}", batch_rays);
    }
}
