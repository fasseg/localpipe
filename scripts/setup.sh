#!/usr/bin/env bash
# Creates the inference engine inside the project folder. Installs nothing system-wide.
# Safe to re-run. Lines starting with "==> " are steps shown in the app.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

ENGINE_REPO="https://github.com/Comfy-Org/ComfyUI.git"
# v0.49.0 plus 9 commits: first commit with HIP-accelerated remesh and decimate (PR 17581).
ENGINE_COMMIT="7f9c8c8079ac4ce9967017b354d985f82530c736"
PYTHON_VERSION="3.13"
# With another version, check the list of cards in gpu-types.sh.
TORCH_VERSION="2.16.0+rocm10.2"
ROCM_SDK_VERSION="10.2.0"
TORCH_INDEX="https://download.pytorch.org/whl/rocm10.2"
# Blender as a Python module. The tools also use the libmeshoptimizer.so that comes with it.
BPY_VERSION="5.3.1"
COACD_VERSION="1.0.14"

for tool in uv git curl; do
    command -v "$tool" >/dev/null || { echo "Missing required tool: $tool" >&2; exit 1; }
done

# Before anything is downloaded or changed, because without a usable card all of it is in vain.
echo "==> Finding the graphics card"
GPU_TYPES="$(bash "$LP_ROOT/scripts/gpu-types.sh")"
echo "Found ${GPU_TYPES//$'\n'/, }"

# Written again only after everything below has succeeded.
MARKER="$LP_RUNTIME/engine-installed"
rm -f "$MARKER"

echo "==> Downloading the engine"
mkdir -p "$LP_RUNTIME" "$LP_MODELS" "$MIOPEN_USER_DB_PATH" "$MIOPEN_CUSTOM_CACHE_DIR"

if [[ ! -d "$LP_ENGINE/.git" ]]; then
    git clone --quiet --filter=blob:none --no-checkout "$ENGINE_REPO" "$LP_ENGINE"
fi
if [[ "$(git -C "$LP_ENGINE" rev-parse HEAD 2>/dev/null)" != "$ENGINE_COMMIT" || ! -f "$LP_ENGINE/main.py" ]]; then
    git -C "$LP_ENGINE" fetch --quiet origin "$ENGINE_COMMIT"
    git -C "$LP_ENGINE" -c advice.detachedHead=false checkout --quiet "$ENGINE_COMMIT"
fi
echo "Engine at $(git -C "$LP_ENGINE" rev-parse --short HEAD)"

echo "==> Preparing Python"
if [[ ! -x "$LP_ENGINE_VENV/bin/python" ]]; then
    uv venv --quiet --managed-python --python "$PYTHON_VERSION" "$LP_ENGINE_VENV"
fi

echo "==> Installing PyTorch for AMD (about 2.4 GB)"
# uv 0.14 rejects this wheel because of its "amdclang++" command name, so pip installs it (into the
# venv only). uv then treats it as already satisfied.
if ! uv pip show --quiet --python "$LP_ENGINE_VENV/bin/python" rocm-sdk-core 2>/dev/null; then
    uv pip install --quiet --python "$LP_ENGINE_VENV/bin/python" pip
    "$LP_ENGINE_VENV/bin/python" -m pip install --disable-pip-version-check --no-cache-dir --progress-bar off \
        --no-deps --only-binary :all: --index-url "$TORCH_INDEX" "rocm-sdk-core==$ROCM_SDK_VERSION"
fi

# PyTorch comes only from the ROCm index, everything else only from PyPI.
# By default torch pulls ROCm kernels for every AMD GPU (about 7 GB). The second override limits it
# to the cards in this computer.
GPU_OVERRIDES="$LP_RUNTIME/gpu-overrides.txt"
echo "rocm[device-${GPU_TYPES//$'\n'/,device-},libraries]==$ROCM_SDK_VERSION" > "$GPU_OVERRIDES"
OVERRIDES=(--override "$LP_ROOT/python/torch-overrides.txt" --override "$GPU_OVERRIDES")
uv pip install --python "$LP_ENGINE_VENV/bin/python" --index-url "$TORCH_INDEX" \
    "${OVERRIDES[@]}" "torch==$TORCH_VERSION" torchvision
echo "==> Installing engine packages"
uv pip install --python "$LP_ENGINE_VENV/bin/python" \
    "${OVERRIDES[@]}" -r "$LP_ENGINE/requirements.txt"

echo "==> Testing the graphics card"
"$LP_ENGINE_VENV/bin/python" - "$GPU_TYPES" <<'PY'
import sys
import torch
assert torch.version.hip, f"Wrong PyTorch build installed: {torch.__version__}"
assert torch.cuda.is_available(), "PyTorch cannot see the GPU"
p = torch.cuda.get_device_properties(0)
# The engine uses the first card. With several, that can be one without kernels.
assert p.gcnArchName.split(":")[0] in sys.argv[1].split(), (
    f"PyTorch uses {p.name} ({p.gcnArchName}) first, which it does not support. "
    "Start localpipe with HIP_VISIBLE_DEVICES=1 to use the next card")
x = torch.randn(2048, 2048, device="cuda")
assert torch.isfinite(x @ x).all().item(), "GPU matrix multiply returned invalid values"
print(f"torch {torch.__version__}, HIP {torch.version.hip}, {p.name}, {p.total_memory / 2**30:.1f} GiB")
PY
git -C "$LP_ENGINE" rev-parse HEAD > "$MARKER"

# The tools for 3D models have their own marker: they run on the processor and work without the engine.
TOOLS_VENV="$LP_RUNTIME/venv-tools"
TOOLS_MARKER="$LP_RUNTIME/tools-installed"
rm -f "$TOOLS_MARKER"

echo "==> Installing the tools for 3D models (about 1 GB)"
if [[ ! -x "$TOOLS_VENV/bin/python" ]]; then
    uv venv --quiet --managed-python --python "$PYTHON_VERSION" "$TOOLS_VENV"
fi
uv pip install --python "$TOOLS_VENV/bin/python" "bpy==$BPY_VERSION" "coacd==$COACD_VERSION"

echo "==> Testing the tools for 3D models"
"$TOOLS_VENV/bin/python" - "$LP_ROOT/python/tools" <<'PY'
import sys
sys.path.append(sys.argv[1])
import bpy
import collision, geometry
bpy.ops.mesh.primitive_uv_sphere_add(segments=64, ring_count=32)
ball = geometry.clean(geometry.from_objects([bpy.context.object]))
small = geometry.simplify(ball, 500)
assert 400 < small.count <= 500, f"Simplifying gave {small.count} triangles"
assert len(collision.pieces(ball, 2)) in (1, 2), "Splitting into convex shapes failed"
print(f"Blender {bpy.app.version_string}, {ball.count} triangles simplified to {small.count}")
PY
printf 'bpy %s\ncoacd %s\n' "$BPY_VERSION" "$COACD_VERSION" > "$TOOLS_MARKER"
echo "==> Setup complete"
