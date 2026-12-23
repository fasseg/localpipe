#!/usr/bin/env bash
# Usage: fetch-models.sh <model-id>...   Downloads catalogue models, resuming partial files.
# A file only gets its final name after its SHA-256 matches.
# Gated models need a Hugging Face key, which the app's Settings page saves to runtime/keys.json.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
[[ $# -gt 0 ]] || { echo "Usage: $0 <model-id>..." >&2; exit 2; }

list_files() {
    python3 -I - "$LP_ROOT/catalog.toml" "$@" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    models = {m["id"]: m for m in tomllib.load(f)["model"]}
for wanted in sys.argv[2:]:
    if wanted not in models:
        sys.exit(f"Unknown model id: {wanted}")
    m = models[wanted]
    for x in m["file"]:
        url = f"https://huggingface.co/{m['repo']}/resolve/{m['revision']}/{x['path']}"
        print(url, x["dest"], x["size"], x["sha256"], int(m.get("gated", False)), sep="\t")
PY
}

# Prints the header for a gated model. curl drops it when it is redirected to another host.
auth_header() {
    [[ "$1" == 1 ]] || return 0
    python3 -I -c 'import json, sys; print("Authorization: Bearer " + json.load(open(sys.argv[1]))["huggingface.co"])' \
        "$LP_RUNTIME/keys.json" 2>/dev/null || echo "This model needs a Hugging Face key in runtime/keys.json" >&2
}

fetch_one() {
    local url="$1" dest="$LP_MODELS/$2" size="$3" sha="$4" gated="$5" part
    part="$dest.part"
    if [[ -f "$dest" && "$(stat -c %s "$dest")" == "$size" ]]; then echo "present  $2"; return 0; fi
    mkdir -p "$(dirname "$dest")"
    if [[ ! -f "$part" || "$(stat -c %s "$part")" -lt "$size" ]]; then
        curl -fsSL --retry 5 --retry-delay 3 --retry-all-errors -C - -H @<(auth_header "$gated") -o "$part" "$url"
    fi
    if ! echo "$sha  $part" | sha256sum --status -c -; then
        rm -f "$part"; echo "CHECKSUM MISMATCH, partial file removed: $2" >&2; return 1
    fi
    mv "$part" "$dest"; echo "verified $2"
}
export -f auth_header fetch_one; export LP_MODELS LP_RUNTIME

files="$(list_files "$@")"
printf '%s\n' "$files" | tr '\t' '\n' | xargs -d '\n' -n 5 -P 3 bash -c 'set -euo pipefail; fetch_one "$@"' _
