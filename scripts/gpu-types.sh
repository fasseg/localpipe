#!/usr/bin/env bash
# Prints the type of every AMD graphics card in this computer that the engine can use, for example
# gfx1101, one per line. Fails with one line for the user if there is none.
# Usage: gpu-types.sh [FOLDER]   (another folder than the kernel's list of cards is for the tests)
set -euo pipefail
shopt -s nullglob

# The types that our PyTorch build has kernels for: torch.cuda.get_arch_list(). ROCm itself has
# packages for more, such as gfx1031, but PyTorch cannot use those cards.
SUPPORTED=" gfx908 gfx90a gfx942 gfx950 gfx1030 gfx1100 gfx1101 gfx1102 gfx1103 gfx1150 gfx1151 gfx1200 gfx1201 gfx1250 "

found=()
usable=()
for properties in "${1:-/sys/class/kfd/kfd/topology/nodes}"/*/properties; do
    version="$(awk '$1 == "gfx_target_version" { print $2 }' "$properties" 2>/dev/null || true)"
    # The processor is in the list too, with version 0.
    [[ "$version" =~ ^[1-9][0-9]*$ ]] || continue
    # 110001 is 11.0.1, called gfx1101. The last two parts are hexadecimal: 90010 is gfx90a.
    printf -v type 'gfx%d%x%x' $((version / 10000)) $((version / 100 % 100)) $((version % 100))
    found+=("$type")
    if [[ "$SUPPORTED" == *" $type "* ]]; then
        usable+=("$type")
    fi
done

if ((${#found[@]} == 0)); then
    echo "No AMD graphics card found. The engine needs one, with the amdgpu driver of the kernel." >&2
    exit 1
fi
if ((${#usable[@]} == 0)); then
    echo "PyTorch does not support this graphics card (${found[*]}). The README lists the ones that work." >&2
    exit 1
fi
printf '%s\n' "${usable[@]}" | sort -u
