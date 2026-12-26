#!/usr/bin/env bash
# Generate the *.carpatch files for this copy of the game using the Rust
# installer's non-interactive exporter (works on Linux, no Windows DLL needed).
#
# Usage:
#   scripts/pengvin/make-patches.sh <game_dir> <logos.pak> <out_dir> [installer_bin]
#
# Build the installer first:
#   (cd src/installer && cargo build --release --locked)
# logos.pak comes from the upstream release zip (it is not committed to git).
set -euo pipefail

if [[ $# -lt 3 || $# -gt 4 ]]; then
    echo "usage: $0 <game_dir> <logos.pak> <out_dir> [installer_bin]" >&2
    exit 2
fi
repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
game=$1
pak=$2
out=$3
bin=${4:-"$repo_root/src/installer/target/release/logos-installeur"}

if [[ ! -f "$game/game_scarlett_master.exe" ]]; then
    echo "error: $game does not look like the GTA VI 1.0.2.1 folder (game_scarlett_master.exe missing)" >&2
    exit 1
fi
if [[ ! -f "$pak" ]]; then
    echo "error: logos.pak not found: $pak (extract the upstream release zip)" >&2
    exit 1
fi
if [[ ! -x "$bin" ]]; then
    echo "error: installer binary not found at $bin" >&2
    echo "build it once with: (cd \"$repo_root/src/installer\" && cargo build --release --locked)" >&2
    exit 1
fi

shopt -s nullglob
old=("$out"/*.carpatch)
if [[ ${#old[@]} -gt 0 ]]; then
    echo "note: $out already has ${#old[@]} .carpatch file(s); they will be overwritten or should be removed"
fi

mkdir -p "$out"
"$bin" --exporter "$game" "$pak" "$out"
count=$(find "$out" -maxdepth 1 -name '*.carpatch' | wc -l)
if [[ "$count" -eq 0 ]]; then
    echo "error: the installer generated no .carpatch files in $out" >&2
    exit 1
fi
echo "generated $count .carpatch file(s) in $out"
