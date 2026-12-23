# Shared paths. Sourced by the other scripts; keeps every cache next to the other data.
LP_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export LP_ROOT
# An installed app keeps its data in another folder.
LP_DATA="${LOCALPIPE_DATA:-$LP_ROOT}"
export LP_DATA
export LP_RUNTIME="$LP_DATA/runtime"
export LP_MODELS="$LP_DATA/models"
export LP_ENGINE="$LP_RUNTIME/ComfyUI"
export LP_ENGINE_VENV="$LP_RUNTIME/venv-engine"

export UV_CACHE_DIR="$LP_RUNTIME/cache/uv"
export UV_PYTHON_INSTALL_DIR="$LP_RUNTIME/python"
export HF_HOME="$LP_RUNTIME/cache/huggingface"
export HF_HUB_DISABLE_TELEMETRY=1
export TORCH_HOME="$LP_RUNTIME/cache/torch"
export MIOPEN_USER_DB_PATH="$LP_RUNTIME/cache/miopen/db"
export MIOPEN_CUSTOM_CACHE_DIR="$LP_RUNTIME/cache/miopen/kernels"
