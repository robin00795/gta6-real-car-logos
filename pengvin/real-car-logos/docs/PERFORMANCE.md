# User-run real-data and performance validation

These are instructions for the **user to run**. Implementation-side checks use only synthetic fixtures. Final performance is **UNMEASURED**: no FPS, cache benefit or size reduction is known until real artifacts are compared.

The normal production mod needs an unmodified PengVIn host. The host patch in this kit is solely for laboratory benchmarking. Every result produced with it is `diagnostic: true` and **non-shareable**, even when PengVIn calls its own raw JSON export “shareable”.

## 1. Safety and candidates

Use only isolated source worktrees, an isolated mod directory and isolated output/data directories. Never point a build at the active mod's `.pengvin/data/real-car-logos` directory. Keep the game installation read-only and play offline. Do not drop system-wide caches or use root to manufacture a “cold” result.

Compare these candidates on the same game build, host binary, route, shader-cache state, graphics settings and storage:

| Sidecar label (suggested) | Mod | Format and lookup | `REAL_CAR_LOGOS_CACHE_MIB` |
|---|---|---|---|
| `clean` | no Real Car Logos mod | none | 0 |
| `pr19-v2-linear-c0` | native PR #19 at `d99ea2b2f8eb51f61b05a6825a4d38c021d93715` | V2, linear | 0 |
| `optimized-v3-indexed-c0` | selected optimized revision | V3, indexed | 0 |
| `optimized-v3-indexed-c32` | same optimized revision | V3, indexed | 32 |
| `optimized-v3-indexed-c64` | same optimized revision | V3, indexed | 64 |
| `optimized-v3-indexed-c128` | same optimized revision | V3, indexed | 128 |

The 32/64/128 MiB runs are separate choices, not one pooled result. Compare each with cache-off. Every V3 variant in one comparator invocation must have the same `mod_revision`; put a different optimized build in a separate series. Prefer a smaller cache, or cache-off, when its measured CPU/frame-pacing benefit does not justify its measured RAM cost.

## 2. Real-data correctness (user only)

Set all three variables explicitly. The data directory must already exist, must be outside both the game and any active deployment, and should start empty for installation timing. The output directory must be new or empty. Always dry-run first:

```sh
export REAL_CAR_LOGOS_GAME=/absolute/path/to/readonly/game
export REAL_CAR_LOGOS_PAK=/absolute/path/to/logos.pak
export REAL_CAR_LOGOS_DATA=/absolute/path/to/isolated-rcl-data
mkdir -p "$REAL_CAR_LOGOS_DATA"
KIT=/absolute/path/to/optimized/pengvin/real-car-logos
ARTIFACTS=/absolute/path/to/isolated-artifacts
"$KIT/tools/run_real_validation.sh" --output "$ARTIFACTS/validation-v3" --dry-run
"$KIT/tools/run_real_validation.sh" --output "$ARTIFACTS/validation-v3-real" --run-real-tests
```

Only `--run-real-tests` invokes the ignored real-data tests. It retains pack/list summaries, both stdout files and both `/usr/bin/time -v` files. It verifies 39 plans, 1,057 changed entries, 559 pictures, positive compressed-chunk reads, 39 generated plans and exact emitted patch bytes. It requires evidence for all 13 languages from pack metadata or recognizable plan paths. Missing or insufficient language evidence fails closed before Cargo starts: `language_evidence` and the error identify the deficiency, and no complete-pass message is printed. The ignored tests themselves remain mandatory after that metadata gate.

For the PR #19 baseline, use its isolated checkout and retain equivalent raw artifacts:

```sh
cd /absolute/path/to/pr19/pengvin/real-car-logos
export CARGO_TARGET_DIR="$ARTIFACTS/pr19-target"
/usr/bin/time -v -o "$ARTIFACTS/pr19-build.time.txt" \
  cargo test --locked --release -- --ignored build --nocapture \
  >"$ARTIFACTS/pr19-build.stdout.txt" 2>&1
/usr/bin/time -v -o "$ARTIFACTS/pr19-every.time.txt" \
  cargo test --locked --release -- --ignored every --nocapture \
  >"$ARTIFACTS/pr19-every.stdout.txt" 2>&1
```

Require the same totals and all 13 language patches there before doing performance work. Use separate data directories for V2 and V3. Exact `list.json` patch `bytes` summed over all 39 entries are the installation `patch_bytes`; do not substitute the design estimate.

### Production release patch/library build (user only, not run during implementation)

Extract the optimized and PR19 source archives into separate sibling directories; never unpack one over the other. Keep their build targets, patch data and mod directories separate and isolated from the active installation. With the V3 paths above still set, this user command builds both the optimized V3 patch data and the production library:

```sh
mkdir -p "$ARTIFACTS"
cd "$KIT"
CARGO_TARGET_DIR="$ARTIFACTS/optimized-release-target" \
  /usr/bin/time -v -o "$ARTIFACTS/optimized-release-build.time.txt" \
  cargo build --locked --release --lib \
  >"$ARTIFACTS/optimized-release-build.stdout.txt" 2>&1
```

The user-built library is `$ARTIFACTS/optimized-release-target/release/libreal_car_logos.so`. Run the equivalent command in the PR19 checkout with its own `CARGO_TARGET_DIR` and V2 `REAL_CAR_LOGOS_DATA`. The release build script reads the selected game and writes patches only to that explicit isolated data directory. Implementation-side handoff includes at most a development `dev` library for inspection; it is not a deployed, release-optimized binary or a performance result.

## 3. Laboratory host (user applies, never the implementation)

The patch was constructed against verified host commit `9293224623de3e6800214d2cdaad20cc475cdb5d` (`9293224`). It changes only two exclusions: built-in benchmark removal of `title.mods`, and route-run mod/precompile exclusion. With the environment variable absent, or any value other than `1`, stock behavior is unchanged.

```sh
HOST_SRC=/absolute/path/to/pristine/PengVIn
LAB_HOST=/absolute/path/to/new-isolated-host-worktree
git -C "$HOST_SRC" worktree add --detach "$LAB_HOST" 9293224623de3e6800214d2cdaad20cc475cdb5d
cd "$LAB_HOST"
git diff --quiet  # stop if this fails: the lab base must be pristine
PATCH="$KIT/tools/prepare_lab_benchmark.patch"
sha256sum "$PATCH" >"$ARTIFACTS/host-patch.sha256"
git apply --check "$PATCH"
git apply "$PATCH"   # user-only step; never use an active host checkout
PATH=/home/Jirka/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo build --locked --release -p pengvin
LAB_PENGVIN="$LAB_HOST/target/release/pengvin"
```

Record the host revision and patch digest from these commands. Use separate copied lab config/profiles with **isolated** mod directories; all other settings must be identical. Never change the active game/mods installation to select a candidate. `pengvin benchmark --route` already behaves differently, so use the built-in route for every candidate to exercise exactly the two patched exclusions uniformly.

## 4. Warmup and alternating in-game repetitions

Build/prepare shaders before final candidates. Do one uncounted warmup per candidate and retain its raw JSON as `warmup_raw_json`. Then do at least three measured runs per candidate, interleaved rather than three consecutive runs of one variant. Warmup and every measurement must be separate benchmark processes with distinct canonical JSON files and distinct 32-digit `evidence.run_id` values across the whole compared series; copying or re-listing a run is not a repetition. For four candidates (`C`=clean, `B`=PR19, `O0`=V3 cache-off, `O128`=V3 with 128 MiB), this gives exactly three each:

```text
warmups: C B O0 O128
repetition 1: C B O0 O128
repetition 2: B C O128 O0
repetition 3: O0 O128 C B
```

For 32 or 64 MiB, replace `O128` and repeat warmups and all three alternating repetitions. Keep all compared reports wholly warm or wholly cold; record the state used by both shader and file caches in `cache_state`. Do fresh separate series for cold-file evidence, close prior mappings/processes without clearing system caches, and state the method and limitations. Never mix cold and warm repetitions in one comparator invocation.

A measured command is (replace `CACHE` and filenames; use the matching isolated lab profile):

```sh
mkdir -p "$ARTIFACTS/LABEL"
PENGVIN_LAB_MOD_BENCHMARK=1 REAL_CAR_LOGOS_CACHE_MIB=CACHE \
  REAL_CAR_LOGOS_LOOKUP=indexed \
  /usr/bin/time -v -o "$ARTIFACTS/LABEL/run-N.time.txt" \
  "$LAB_PENGVIN" benchmark --config "$LAB_CONFIG" --profile "$LAB_PROFILE" \
  --export "$ARTIFACTS/LABEL/run-N.json" --json \
  >"$ARTIFACTS/LABEL/run-N.stdout.txt" 2>"$ARTIFACTS/LABEL/run-N.stderr.txt"
```

For clean runs use no RCL mod, `mod_revision: "none"`, `patch_format: "none"`, and `installation_runs: []`, but retain the same diagnostic host and environment opt-in. For PR19 use linear lookup and cache 0. For optimized cache-off use indexed lookup and cache 0. Do not use `--allow-fg`: compare real rendered frames with FG off.

The standard camera route may not stress patched streaming enough. If not, repeat the **whole** matrix with one authored driving/free-roam route, then compare only reports with the same route hash and settings. Do not pool standard-route and free-roam results.

Optional profile capture is separate from final production-build FPS runs. With a profile build, `REAL_CAR_LOGOS_TRACE_PATH` captures reads and `REAL_CAR_LOGOS_METRICS_PATH` writes aggregate read/cache counters at shutdown. Profile instrumentation can alter timing; retain it as diagnostic support, not as the final FPS claim.

## 5. Deterministic replay (user only)

Replay one captured unchanged trace against equally fresh OS processes in alternating order. Use explicit V2/V3 patch trees and these controls:

```sh
REPLAY=/absolute/path/to/mod/pengvin/real-car-logos
cd "$REPLAY"
cargo build --locked --release --features profile --bin replay_trace
BIN="$REPLAY/target/release/replay_trace"
/usr/bin/time -v -o "$ARTIFACTS/replay-v2-c0-N.time.txt" \
  "$BIN" --trace "$ARTIFACTS/reads.trace" --game-dir "$REAL_CAR_LOGOS_GAME" \
  --patch-tree /absolute/path/to/v2-data --lookup linear --cache-mib 0 \
  >"$ARTIFACTS/replay-v2-c0-N.json"
/usr/bin/time -v -o "$ARTIFACTS/replay-v3-c0-N.time.txt" \
  "$BIN" --trace "$ARTIFACTS/reads.trace" --game-dir "$REAL_CAR_LOGOS_GAME" \
  --patch-tree /absolute/path/to/v3-data --lookup indexed --cache-mib 0 \
  >"$ARTIFACTS/replay-v3-c0-N.json"
```

Repeat V3 with `--cache-mib 32`, `64`, or `128`. Replay reports actual wall/CPU/decode time, candidates, cache counts and faults. Native replay accepts uncompressed and zlib records and honestly rejects other codecs; do not silently remove such records to create a result. File-layer replay cannot establish an in-game FPS improvement.

Retain `/usr/bin/time -v` CPU, peak RSS, faults and filesystem counters. Where permissions expose it, sample the **running measured process** `/proc/PID/io` before/after (the same interface a tool reads as `/proc/self/io`) and `/proc/PID/smaps_rollup`. Retain raw I/O read/write bytes and RSS/file-backed/anonymous fields, noting that mapped file pages also consume page cache. Do not confuse decoded cache payload with total RSS.

## 6. Sidecar schema required by the comparator

Keep one directory per candidate and paths in its sidecar relative to that directory. `raw_reports` are the actual PengVIn JSON exports, not copied summary numbers. The comparator reads them and recomputes aggregate statistics.

Top-level fields:

- `schema_version: 1`, `label`, `host_revision`, `host_patch_sha256`, `mod_revision`, `patch_format` (`v2`, `v3`, or `none`), `cache_mib` (0, 32, 64, or 128), `game_build`, `route_hash`.
- `diagnostic: true`, `shareable: false`, and `cache_state: "warm"` or `"cold"`.
- `hardware`: non-empty `cpu`, `gpu`, `driver`, `kernel_release`, and numeric `ram_bytes`. CPU/GPU/driver/kernel and display fields must exactly match each raw export's `evidence.provenance`.
- `settings`: `render_extent_px`, `output_extent_px`, `upscaler`, `frame_generation`, exactly matching raw provenance.
- `warmup_raw_json`: path to one uncounted warmup export; `raw_reports`: at least three objects `{"path":"run-N.json","cache_state":"warm"}` (or all `cold`). Warmup and all measurements across every compared candidate require unique canonical artifacts and unique 32-digit lowercase hexadecimal `evidence.run_id` values.
- `installation_runs`: for modded candidates, one or more objects with `raw_time`, `raw_io_json`, `wall_seconds`, `cpu_seconds`, `peak_rss_bytes`, `read_bytes`, `write_bytes`, `patch_bytes`, and `filesystem_free_bytes_after`. Every sidecar number present must exactly match the value derived from its raw artifact (decimal timing values allow only floating-point parsing tolerance).
  - Available `raw_time` is original `/usr/bin/time -v` text containing exactly one `User time (seconds)`, `System time (seconds)`, `Elapsed (wall clock) time`, and `Maximum resident set size (kbytes)` value. CPU is user + system seconds and peak RSS is KiB × 1024. If unavailable, this file is instead `{"schema_version":1,"available":false,"reason":"specific reason"}` and `wall_seconds`, `cpu_seconds`, and `peak_rss_bytes` must be omitted from that installation sidecar.
  - Available `raw_io_json` has `schema_version: 1`, `available: true`, `before` and `after` objects containing nonnegative `read_bytes`/`write_bytes` from `/proc/PID/io`, plus nonnegative `patch_bytes` and `filesystem_free_bytes_after`. Sidecar I/O values are after − before (negative deltas are rejected); patch/free-disk values come directly from this JSON. If unavailable, use `{"schema_version":1,"available":false,"reason":"specific reason"}` and omit `read_bytes`, `write_bytes`, `patch_bytes`, and `filesystem_free_bytes_after`. Unavailable measurements never use zero or `null` in the sidecar; their aggregate fields are `null` and excluded from deltas.

The raw export must include `statistics` and one `diagnosis.segments` entry whose `segment` is `measured`. Host revision, game build, route, hardware, cache state and settings are cross-checked against every raw export. Missing metadata, duplicate run IDs/artifacts, contradictory mod identity for one label, different V3 revisions in a tuning series, comparability mismatches, installation evidence mismatches, non-diagnostic/shareable results, warm/cold mixing, fewer than three repetitions, invalid cache controls and missing raw files are rejected.

## 7. Compare and interpret

Baseline must be the first path. Multiple candidates are allowed:

```sh
python3 "$KIT/tools/compare_reports.py" \
  "$ARTIFACTS/pr19-v2-linear-c0/report.json" \
  "$ARTIFACTS/optimized-v3-indexed-c0/report.json" \
  "$ARTIFACTS/optimized-v3-indexed-c32/report.json" \
  "$ARTIFACTS/optimized-v3-indexed-c64/report.json" \
  "$ARTIFACTS/optimized-v3-indexed-c128/report.json" \
  --output "$ARTIFACTS/comparison.json"
```

For every metric with samples, output contains `n`, arithmetic `mean`, `median`, `min`, `max`, and `spread = max - min`. FPS is the mean across each run's reported `mean_fps`, not a pooled or estimated FPS. It also includes 1%/0.1% lows, frame times, stutters, sampled RAM/VRAM, CPU/GPU timings where available, installation CPU/wall time, I/O, exact patch bytes and free disk. Deltas use the first report's actual measured mean; a zero baseline yields no percentage.

The loader adds no rendering work. Built-in `gpu_busy`, `gfx_busy`, composition timing and `observed_work` are **no-added-work/parity checks**, not evidence of GPU optimization. Investigate unexpected added draws or GPU work. FPS/low/stutter improvements need run-to-run spread and the tested bottlenecks stated; GPU-bound parity near zero is not a failure. If CPU/frame-pacing benefits are within noise, or added cache RSS is not justified, choose cache-off or a smaller budget. Functional equivalence and all-content checks remain mandatory regardless of speed.
