#!/usr/bin/env bash
# Build the PengVIn native Linux mod (carswap.so) from linux/carswap.c.
# Usage: scripts/pengvin/build.sh [out_dir]   (default: <repo>/dist)
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
out_dir=${1:-"$repo_root/dist"}
cc=${CC:-gcc}
inc="$repo_root/linux/include"

if ! command -v "$cc" >/dev/null 2>&1; then
    echo "error: C compiler '$cc' not found (set CC=...)" >&2
    exit 1
fi
if [[ ! -f "$inc/pengvin_mod.h" ]]; then
    echo "error: missing $inc/pengvin_mod.h" >&2
    exit 1
fi
if ! printf '#include <zlib.h>\n' | "$cc" -E -x c - >/dev/null 2>&1; then
    echo "error: zlib headers not found (Arch: sudo pacman -S zlib)" >&2
    exit 1
fi

mkdir -p "$out_dir"
"$cc" -shared -fPIC -O2 -std=c11 -Wall -Wextra \
    -I "$inc" \
    -o "$out_dir/carswap.so" "$repo_root/linux/carswap.c" \
    -lz -lpthread
cp "$repo_root/linux/mod.toml" "$out_dir/mod.toml"
echo "built $out_dir/carswap.so"
