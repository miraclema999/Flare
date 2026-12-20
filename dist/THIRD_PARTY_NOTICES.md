# Third-party notices

## lowbias32

The deterministic sampler uses the public-domain `lowbias32` integer hash by Chris Wellons. The implementation in `flare/sampling.py` is mirrored by the native backend so sample identities do not depend on dispatch order.

## Build-only tools

Khronos `glslang` and MSYS2 `binutils`/`zlib` are downloaded into isolated directories under `D:\Flare\.downloads` and used only during native builds. They are not copied into the Flare runtime distribution. The glslang ZIP was checked against the SHA-256 digest published by the GitHub release metadata.

## Foton

Foton (copyright 2026 The Foton contributors, MIT) is a technical reference for backend separation and Vulkan acceleration-structure/buffer patterns. `engine/crates/flare-vulkan/src/runtime.rs` is adapted from Foton's generic Vulkan runtime, and some host-side device/scene patterns follow the same architecture. Its copyright and the complete MIT license in `licenses/Foton-MIT.txt` must remain with the corresponding source and distributions. No Foton package or installed environment is used by the CPU component.
