#!/usr/bin/env bash
# Build the PengVIn carswap mod together with its unit tests and run them.
# Needs only gcc/clang and zlib; no game files are used.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cc=${CC:-gcc}
out=$(mktemp -d "${TMPDIR:-/tmp}/carswap-test.XXXXXX")
trap 'rm -rf "$out"' EXIT

"$cc" -O1 -g -std=c11 -Wall -Wextra -Werror -I "$repo_root/linux/include" \
    -o "$out/test_carswap" \
    "$repo_root/linux/carswap.c" "$repo_root/linux/tests/test_carswap.c" -lz -lpthread
"$out/test_carswap"
