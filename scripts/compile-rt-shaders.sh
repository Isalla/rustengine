#!/usr/bin/env sh
# Re-generate the checked-in SPIR-V blobs of the hardware-RT shaders.
#
# The engine's WGSL pipeline (wgpu/Naga) cannot express ray queries, so
# the RT kernels live as GLSL here and ship as precompiled .spv blobs
# next to their sources — the build never needs a shader compiler. Run
# this manually after editing a .glsl and commit the pair together.
#
# Requires: glslangValidator (Vulkan SDK or distro `glslang-tools`).
set -eu
cd "$(dirname "$0")/.."

for src in crates/re-native/shaders/*.glsl; do
    out="${src%.glsl}.spv"
    glslangValidator -V --target-env vulkan1.2 -S comp "$src" -o "$out"
    echo "compiled $src -> $out"
done
