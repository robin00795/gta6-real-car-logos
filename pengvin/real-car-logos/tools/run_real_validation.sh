#!/usr/bin/env bash
# User-invoked real-data validation. No game process is launched by this script.
set -euo pipefail

usage() {
    cat >&2 <<'EOF'
Usage: run_real_validation.sh --output NEW_OR_EMPTY_DIR (--dry-run | --run-real-tests)
Requires REAL_CAR_LOGOS_GAME, REAL_CAR_LOGOS_PAK and REAL_CAR_LOGOS_DATA.
The data and output paths must be isolated from any active mod deployment.
EOF
}

fail() {
    printf 'run_real_validation: %s\n' "$*" >&2
    exit 2
}

module_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)

output_arg=
mode=
while (($#)); do
    case "$1" in
        --output)
            (($# >= 2)) || fail "--output needs a directory"
            [[ -z "$output_arg" ]] || fail "--output was given more than once"
            output_arg=$2
            shift 2
            ;;
        --dry-run|--run-real-tests)
            [[ -z "$mode" ]] || fail "choose exactly one run mode"
            mode=$1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            usage
            fail "unknown argument: $1"
            ;;
    esac
done
[[ -n "$output_arg" ]] || fail "--output is required"
[[ -n "$mode" ]] || fail "explicitly choose --dry-run or --run-real-tests"

for name in REAL_CAR_LOGOS_GAME REAL_CAR_LOGOS_PAK REAL_CAR_LOGOS_DATA; do
    [[ -n "${!name-}" ]] || fail "$name must be set explicitly (no default is used)"
done
for tool in python3 realpath; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is required"
done

game=$(realpath -e -- "$REAL_CAR_LOGOS_GAME") || fail "REAL_CAR_LOGOS_GAME does not exist"
pak=$(realpath -e -- "$REAL_CAR_LOGOS_PAK") || fail "REAL_CAR_LOGOS_PAK does not exist"
data=$(realpath -e -- "$REAL_CAR_LOGOS_DATA") || fail "REAL_CAR_LOGOS_DATA does not exist"
[[ -d "$game" ]] || fail "REAL_CAR_LOGOS_GAME is not a directory"
[[ -f "$pak" ]] || fail "REAL_CAR_LOGOS_PAK is not a file"
[[ -d "$data" ]] || fail "REAL_CAR_LOGOS_DATA is not a directory"
[[ -f "$game/game_scarlett_master.exe" ]] || fail "REAL_CAR_LOGOS_GAME has no game_scarlett_master.exe"
output=$(realpath -m -- "$output_arg") || fail "cannot resolve --output"

reject_active() {
    case "/$1/" in
        */mods/*|*/.pengvin/*) fail "$2 looks like an active deployment path; use an isolated lab directory" ;;
    esac
}
reject_active "$data" "REAL_CAR_LOGOS_DATA"
reject_active "$output" "--output"
game_prefix="${game%/}/"
data_prefix="${data%/}/"
output_prefix="${output%/}/"
case "$data_prefix" in
    "$game_prefix"*) fail "REAL_CAR_LOGOS_DATA cannot be inside the read-only game folder" ;;
esac
case "$game_prefix" in
    "$data_prefix"*) fail "REAL_CAR_LOGOS_DATA cannot contain the read-only game folder" ;;
esac
case "$output_prefix" in
    "$game_prefix"*) fail "--output cannot be inside the read-only game folder" ;;
esac
case "$data_prefix" in
    "$output_prefix"*) fail "REAL_CAR_LOGOS_DATA cannot contain --output" ;;
esac
case "$output_prefix" in
    "$data_prefix"*) fail "--output cannot contain REAL_CAR_LOGOS_DATA" ;;
esac

if [[ -L "$output_arg" ]]; then
    fail "--output must not be a symbolic link"
fi
if [[ -e "$output" ]]; then
    [[ -d "$output" ]] || fail "--output exists and is not a directory"
    [[ -z "$(find "$output" -mindepth 1 -maxdepth 1 -print -quit)" ]] || fail "--output must be new or empty; raw artifacts are never overwritten"
else
    mkdir -p -- "$output"
fi

pack_summary=$(python3 - "$pak" <<'PY'
import json
from pathlib import Path
import struct
import sys

path = Path(sys.argv[1])
size = path.stat().st_size
with path.open("rb") as source:
    prefix = source.read(16)
    if len(prefix) != 16 or prefix[:8] != b"LOGOPAK1":
        raise SystemExit("run_real_validation: logos.pak header is damaged")
    length = struct.unpack_from("<Q", prefix, 8)[0]
    if length > size - 16:
        raise SystemExit("run_real_validation: declared pack header length exceeds the actual file size (truncated header)")
    encoded_head = source.read(length)
    if len(encoded_head) != length:
        raise SystemExit("run_real_validation: truncated pack JSON header")
try:
    head = json.loads(encoded_head)
    plans = head["patches"]
    assert isinstance(plans, list)
except (ValueError, KeyError, AssertionError) as error:
    raise SystemExit(f"run_real_validation: cannot read logos.pak plan header: {error}")
entries = sum(len(plan.get("entries", [])) for plan in plans if plan.get("places") is None)
pictures = sum(len(plan.get("places") or []) for plan in plans)
languages = head.get("languages")
if isinstance(languages, list):
    language_count = len(set(languages))
    language_source = "pack metadata"
elif isinstance(languages, int) and not isinstance(languages, bool):
    language_count = languages
    language_source = "pack metadata"
else:
    # Some pack revisions do not expose a language list. Infer only from plan
    # paths; if there are no markers, report that this artifact cannot prove 13.
    patterns = {
        "english": ("english", "american"),
        "french": ("french",),
        "italian": ("italian",),
        "german": ("german",),
        "spanish": ("spanish",),
        "mexican_spanish": ("mexican",),
        "brazilian_portuguese": ("brazilian", "portuguese"),
        "polish": ("polish",),
        "russian": ("russian",),
        "japanese": ("japanese",),
        "korean": ("korean",),
        "simplified_chinese": ("chinesesimp", "simplified"),
        "traditional_chinese": ("chinesetrad", "traditional"),
    }
    plan_text = "\n".join(f"{p.get('archive', '')} {p.get('out', '')}".lower() for p in plans)
    found = {name for name, markers in patterns.items() if any(marker in plan_text for marker in markers)}
    # Spanish/Mexican and Chinese variants are distinct only with explicit markers.
    if "mexican_spanish" in found and "mexican" not in plan_text.replace("mexican_spanish", ""):
        found.discard("spanish")
    language_count = len(found) if found else None
    language_source = "plan paths" if found else "not exposed by pack header"
if len(plans) != 39:
    raise SystemExit(f"run_real_validation: expected 39 plans, found {len(plans)}")
if entries != 1057:
    raise SystemExit(f"run_real_validation: expected 1057 entries, found {entries}")
if pictures != 559:
    raise SystemExit(f"run_real_validation: expected 559 pictures, found {pictures}")
if language_count != 13:
    raise SystemExit(f"run_real_validation: expected 13 languages with pack or plan evidence, found {language_count} via {language_source}; additional language evidence is required")
print(json.dumps({
    "plans": len(plans),
    "entries": entries,
    "pictures": pictures,
    "languages": language_count,
    "language_evidence": language_source,
    "languages_verified": language_count == 13,
}, sort_keys=True))
PY
) || exit $?
printf '%s\n' "$pack_summary" >"$output/pack-summary.json"

cat >"$output/commands.txt" <<EOF
# No game executable is invoked. These tests read the game and build isolated patches.
cd $(printf '%q' "$module_root")
REAL_CAR_LOGOS_GAME=$(printf '%q' "$game") REAL_CAR_LOGOS_PAK=$(printf '%q' "$pak") REAL_CAR_LOGOS_DATA=$(printf '%q' "$data") CARGO_TARGET_DIR=$(printf '%q' "$output/cargo-target") cargo test --locked --release -- --ignored build --nocapture
REAL_CAR_LOGOS_GAME=$(printf '%q' "$game") REAL_CAR_LOGOS_PAK=$(printf '%q' "$pak") REAL_CAR_LOGOS_DATA=$(printf '%q' "$data") CARGO_TARGET_DIR=$(printf '%q' "$output/cargo-target") cargo test --locked --release -- --ignored every --nocapture
EOF

if [[ "$mode" == "--dry-run" ]]; then
    printf 'DRY RUN: no cargo, test, mod or game process was started.\n'
    printf 'Validated pack: %s\n' "$pack_summary"
    printf 'Artifacts and planned commands: %s\n' "$output"
    exit 0
fi

command -v cargo >/dev/null 2>&1 || fail "cargo is required for --run-real-tests"
[[ -x /usr/bin/time ]] || fail "/usr/bin/time is required for --run-real-tests"
export REAL_CAR_LOGOS_GAME="$game"
export REAL_CAR_LOGOS_PAK="$pak"
export REAL_CAR_LOGOS_DATA="$data"
export CARGO_TARGET_DIR="$output/cargo-target"
cd -- "$module_root"

run_ignored() {
    local name=$1
    local filter=$2
    printf 'Running user-requested ignored test: %s\n' "$filter"
    set +e
    /usr/bin/time -v -o "$output/$name.time.txt" \
        cargo test --locked --release -- --ignored "$filter" --nocapture \
        >"$output/$name.stdout.txt" 2>&1
    local status=$?
    set -e
    cat "$output/$name.stdout.txt"
    if ((status != 0)); then
        printf 'run_real_validation: %s failed (%s); raw artifacts retained in %s\n' "$name" "$status" "$output" >&2
        exit "$status"
    fi
}

run_ignored build build

python3 - "$data/patches/list.json" "$pack_summary" "$output/content-summary.json" <<'PY'
import json
from pathlib import Path
import sys

list_path, pack_text, destination = sys.argv[1:]
try:
    generated = json.loads(Path(list_path).read_text(encoding="utf-8"))["patches"]
except (OSError, ValueError, KeyError) as error:
    raise SystemExit(f"run_real_validation: cannot read generated patch list: {error}")
if len(generated) != 39:
    raise SystemExit(f"run_real_validation: expected 39 generated plans, found {len(generated)}")
try:
    patch_bytes = sum(int(patch["bytes"]) for patch in generated)
except (KeyError, TypeError, ValueError) as error:
    raise SystemExit(f"run_real_validation: generated patch byte counts are missing: {error}")
summary = json.loads(pack_text)
summary.update({"generated_plans": len(generated), "patch_bytes": patch_bytes})
Path(destination).write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY

run_ignored every every

python3 - "$output/every.stdout.txt" "$output/content-summary.json" <<'PY'
from pathlib import Path
import re
import sys

raw_path, summary_path = sys.argv[1:]
text = Path(raw_path).read_text(encoding="utf-8")
match = re.search(r"(?m)^(\d+) entries, (\d+) zlib reads, (\d+) pictures$", text)
if not match:
    raise SystemExit("run_real_validation: every-entry test did not print its completion counts; expected 1057 entries and 559 pictures")
entries, zlib_reads, pictures = map(int, match.groups())
if entries != 1057 or pictures != 559 or zlib_reads == 0:
    raise SystemExit(f"run_real_validation: expected 1057 entries, positive zlib reads and 559 pictures; found {entries}, {zlib_reads}, {pictures}")
summary = Path(summary_path).read_text(encoding="utf-8")
Path(summary_path).write_text(summary.replace('"languages_verified"', '"every_entry_test_verified": true,\n  "languages_verified"'), encoding="utf-8")
PY
printf 'Real-data validation passed. Raw outputs remain in %s\n' "$output"
