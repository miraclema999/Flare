use std::{env, path::PathBuf, process::Command};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let shader_dir = manifest.join("shaders");
    let output_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set"));
    let compiler = env::var_os("FLARE_GLSLANG").map(PathBuf::from).unwrap_or_else(|| {
        manifest.join("../../../.downloads/glslang-main-20261123/extracted/bin/glslang.exe")
    });
    let compile = |name: &str, output_name: &str, define: Option<&str>| {
        let shader = shader_dir.join(format!("{name}.comp"));
        let output = output_dir.join(format!("{output_name}.spv"));
        let mut command = Command::new(&compiler);
        command
            .current_dir(&manifest)
            .arg("-V")
            .arg("--target-env").arg("vulkan1.3")
            .arg("-S").arg("comp")
            .arg(format!("-I{}", shader_dir.display()));
        if let Some(define) = define {
            command.arg(format!("-D{define}"));
        }
        let status = command
            .arg("-o").arg(&output)
            .arg(&shader)
            .status()
            .unwrap_or_else(|error| panic!("cannot run glslang at {}: {error}", compiler.display()));
        assert!(status.success(), "glslang failed to compile {}", shader.display());
        println!("cargo:rerun-if-changed={}", shader.display());
    };
    for name in ["specular_paths", "target_paths", "target_paths_compact",
                  "rough_vis_det_tri", "rough_sun_shadow",
                  // 1.5.0 GPU fused cull: Stage 1 worklist, indirect prep and
                  // the fused cull + ray-query trace.
                  "gpu_cull_worklist", "gpu_cull_c2_worklist",
                  "gpu_prep_indirect", "gpu_fused_cull_trace"] {
        compile(name, name, None);
    }
    compile("gpu_cull_worklist", "gpu_cull_mixed", Some("FLARE_MIXED"));
    compile("gpu_cull_worklist", "gpu_cull_plan", Some("FLARE_PLAN"));
    println!("cargo:rerun-if-changed={}", shader_dir.join("c2_interval.glsl").display());
    compile("rough_ggx_reduce", "rough_ggx_reduce", None);
    // 1.0.1 OPT-2: same source with the subgroup-ballot emission path.
    compile("rough_ggx_reduce", "rough_ggx_reduce_ballot",
            Some("ROUGH_SUBGROUP_BALLOT"));
    println!("cargo:rerun-if-changed={}", shader_dir.join("common.glsl").display());
    println!("cargo:rerun-if-changed={}", shader_dir.join("rough_common.glsl").display());
    println!("cargo:rerun-if-env-changed=FLARE_GLSLANG");
}
