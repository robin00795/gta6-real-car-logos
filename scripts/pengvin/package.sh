#!/usr/bin/env bash
# Assemble a ready-to-copy PengVIn mod package:
#   dist/carswap/{mod.toml, carswap.so, README.md, icon.png, carswap/*.carpatch}
#
# Usage:
#   scripts/pengvin/package.sh <patches_dir> [out_root]
#   scripts/pengvin/package.sh --no-patches [out_root]
#
# patches_dir is required for a playable package: the .carpatch files are built
# from the player's own game copy by scripts/pengvin/make-patches.sh and must
# not be shipped.  --no-patches builds a package skeleton without them.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
if [[ $# -lt 1 ]]; then
    echo "usage: $0 <patches_dir|--no-patches> [out_root]" >&2
    exit 2
fi
patches_dir=$1
out_root=${2:-"$repo_root/dist"}
pkg="$out_root/carswap"

if [[ "$patches_dir" != "--no-patches" && ! -d "$patches_dir" ]]; then
    echo "error: patches folder not found: $patches_dir" >&2
    exit 1
fi

# Start from a clean package folder so old patches or libraries cannot linger.
rm -rf "$pkg"
mkdir -p "$pkg"
"$repo_root/scripts/pengvin/build.sh" "$pkg"
cp "$repo_root/linux/PACKAGE_README.md" "$pkg/README.md"
if [[ -f "$repo_root/docs/icon.png" ]]; then
    cp "$repo_root/docs/icon.png" "$pkg/icon.png"
fi

if [[ "$patches_dir" != "--no-patches" ]]; then
    shopt -s nullglob
    files=("$patches_dir"/*.carpatch)
    if [[ ${#files[@]} -eq 0 ]]; then
        echo "error: no .carpatch files in $patches_dir (run scripts/pengvin/make-patches.sh first)" >&2
        exit 1
    fi
    mkdir -p "$pkg/carswap"
    cp "${files[@]}" "$pkg/carswap/"
    echo "patches: ${#files[@]} copied into $pkg/carswap/"
fi

if [[ ! -f "$pkg/carswap.so" || ! -f "$pkg/mod.toml" ]]; then
    echo "error: build did not produce $pkg/carswap.so and $pkg/mod.toml" >&2
    exit 1
fi
echo "package ready: $pkg"
echo "copy that folder into PengVIn's mods folder (title.mods), enable it in the Launcher Mods tab, then launch."
