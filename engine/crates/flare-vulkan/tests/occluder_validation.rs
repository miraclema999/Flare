//! Occluder validation: a constant|0 triangle must stop a path on both the
//! detector->mirror and the mirror->sun segment, regardless of winding.
//!
//! Gated on FLARE_VULKAN_TEST=1 like the other GPU tests.

use std::sync::atomic::AtomicBool;

use flare_core::{Backend, Detector, Instance, Material, MeshRange, SceneData, TargetRay,
                 TraceOptions, Vec3};
use flare_vulkan::VulkanBackend;

fn quad(vertices: &mut Vec<Vec3>, triangles: &mut Vec<[u32; 3]>, corners: [Vec3; 4]) {
    let base = vertices.len() as u32;
    vertices.extend_from_slice(&corners);
    triangles.push([base, base + 1, base + 2]);
    triangles.push([base, base + 2, base + 3]);
}

fn finish(
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    materials: Vec<Material>,
    faces_per_mesh: &[u32],
) -> SceneData {
    let mut triangle_materials = Vec::new();
    let mut triangle_faces = Vec::new();
    let mut source_faces = Vec::new();
    let mut mesh_ranges = Vec::new();
    let mut face_offsets = Vec::new();
    let mut offset = 0u32;
    let mut face_offset = 0u32;
    for (mesh, &face_count) in faces_per_mesh.iter().enumerate() {
        let triangle_count = face_count * 2;
        mesh_ranges.push(MeshRange {
            first_triangle: offset,
            triangle_count,
        });
        face_offsets.push(face_offset);
        for _ in 0..triangle_count {
            triangle_materials.push(mesh as u32);
            triangle_faces.push(face_offset);
            source_faces.push([mesh as u32, face_offset]);
        }
        offset += triangle_count;
        face_offset += face_count;
    }
    SceneData {
        vertices,
        triangles,
        triangle_materials,
        triangle_faces,
        source_faces,
        mesh_ranges,
        face_offsets,
        instances: (0..materials.len() as u32).map(Instance::identity).collect(),
        materials,
        tolerance: 1.0e-6,
        epsilon: 2.0e-6,
    }
}

/// Mirror quad at x = 1 (normal -X), spanning +-1000 in y/z.
fn mirror_x1() -> ([Vec3; 4], [Vec3; 4]) {
    (
        [
            Vec3::new(1.0, -1000.0, -1000.0),
            Vec3::new(1.0, 1000.0, -1000.0),
            Vec3::new(1.0, 1000.0, 1000.0),
            Vec3::new(1.0, -1000.0, 1000.0),
        ],
        [
            Vec3::new(1.0, 1000.0, 1000.0),
            Vec3::new(1.0, 1000.0, -1000.0),
            Vec3::new(1.0, -1000.0, -1000.0),
            Vec3::new(1.0, -1000.0, 1000.0),
        ],
    )
}

fn occluder_x(half: f32, reverse: bool) -> [Vec3; 4] {
    let corners = [
        Vec3::new(half, -1000.0, -1000.0),
        Vec3::new(half, 1000.0, -1000.0),
        Vec3::new(half, 1000.0, 1000.0),
        Vec3::new(half, -1000.0, 1000.0),
    ];
    if reverse {
        [corners[3], corners[2], corners[1], corners[0]]
    } else {
        corners
    }
}

fn trace(scene: SceneData, direction: Vec3) -> flare_core::PathRecord {
    let backend = VulkanBackend::new().expect("FLARE_VULKAN_TEST=1 needs a GPU");
    let handle = backend.commit_scene(scene).unwrap();
    let targets = vec![TargetRay {
        origin: Vec3::ZERO,
        direction,
        ray_id: 0,
        detector_index: 0,
    }];
    let output = backend
        .trace_targets(
            &handle,
            &targets,
            &[0, 0],
            &[],
            &[],
            false,
            TraceOptions {
                max_bounces: 4,
                min_throughput: 1.0e-3,
                batch_rays: 8,
            },
            &AtomicBool::new(false),
            &|_| {},
            false,
        )
        .unwrap();
    assert_eq!(output.records.len(), 1);
    output.records.into_iter().next().unwrap()
}

#[test]
fn occluder_blocks_the_detector_segment_in_both_windings() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    for reverse in [false, true] {
        let (mirror, _) = mirror_x1();
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        quad(&mut vertices, &mut triangles, mirror);
        quad(
            &mut vertices,
            &mut triangles,
            occluder_x(0.5, reverse),
        );
        let scene = finish(
            vertices,
            triangles,
            vec![Material::constant(0.8).unwrap(), Material::constant(0.0).unwrap()],
            &[1, 1],
        );
        let record = trace(scene, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(
            record.status,
            flare_core::BELOW_THRESHOLD,
            "reverse={reverse} record={record:?}"
        );
        assert_eq!(record.hit_faces.len(), 1, "record={record:?}");
        assert_eq!(record.hit_faces[0], 1, "occluder face expected");
        assert!(record.throughput.abs() < 1.0e-9);
    }
}

#[test]
fn occluder_blocks_the_sun_segment_in_both_windings() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    // Mirror at x = 1, 45 degrees: (1,0,0) reflects to (0,1,0).
    let corners = [
        Vec3::new(1.0, 0.0, -1000.0),
        Vec3::new(1.0 + 707.10678, 707.10678, -1000.0),
        Vec3::new(1.0 + 707.10678, 707.10678, 1000.0),
        Vec3::new(1.0, 0.0, 1000.0),
    ];
    for reverse in [false, true] {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        quad(&mut vertices, &mut triangles, corners);
        let mut blocker = [
            Vec3::new(-1000.0, 1.5, -1000.0),
            Vec3::new(1000.0, 1.5, -1000.0),
            Vec3::new(1000.0, 1.5, 1000.0),
            Vec3::new(-1000.0, 1.5, 1000.0),
        ];
        if reverse {
            blocker.reverse();
        }
        quad(&mut vertices, &mut triangles, blocker);
        let scene = finish(
            vertices,
            triangles,
            vec![Material::constant(0.8).unwrap(), Material::constant(0.0).unwrap()],
            &[1, 1],
        );
        let record = trace(scene, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(
            record.status,
            flare_core::BELOW_THRESHOLD,
            "reverse={reverse} record={record:?}"
        );
        assert_eq!(record.hit_faces.len(), 2, "record={record:?}");
        assert_eq!(record.hit_faces[0], 0, "mirror first");
        assert_eq!(record.hit_faces[1], 1, "occluder second");
        assert!(record.throughput.abs() < 1.0e-9);
    }
}

#[test]
fn without_occluder_the_mirror_path_escapes() {
    if std::env::var_os("FLARE_VULKAN_TEST").is_none() {
        return;
    }
    let (mirror, _) = mirror_x1();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    quad(&mut vertices, &mut triangles, mirror);
    let scene = finish(
        vertices,
        triangles,
        vec![Material::constant(0.8).unwrap()],
        &[1],
    );
    let record = trace(scene, Vec3::new(1.0, 0.0, 0.0));
    assert_eq!(record.status, flare_core::ESCAPED, "record={record:?}");
    assert_eq!(record.hit_faces.len(), 1);
    assert!((record.throughput - 0.8).abs() < 1.0e-6);
    assert!((record.escape_direction.x + 1.0).abs() < 1.0e-4);
}
