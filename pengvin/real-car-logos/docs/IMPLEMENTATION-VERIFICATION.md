# Final non-real-game verification and handoff

## Scope and status

- Branch: `real-car-logos-optimized`.
- PR #19 baseline: `d99ea2b2f8eb51f61b05a6825a4d38c021d93715`.
- Task 9 base: `c9e48ab57ea542357ce16fd73798684123c22867`.
- Work tree used for every write: `/tmp/opencode/gta6-real-car-logos-audit/.worktrees/real-car-logos-optimized`.
- Non-real compilation, tests, synthetic tooling and the read-only lab-patch dry-check are **PASS** as listed below. The repository-wide formatting command has a narrowly documented pre-existing-style exception below; branch-added Rust code passes its scoped rustfmt check.
- Final real-data correctness and performance are **UNMEASURED**. No FPS, startup, patch-size, CPU, RAM or other improvement is claimed.
- No real game/archive/PAK was used, no ignored real-data Rust test was unignored, no game was launched, no release build or real patch generation was attempted, and no mod was deployed. The PengVIn host patch was checked only with `git apply --check`, never applied.

The exact final source commit and archive hashes are in the external handoff directory's `HANDOFF.md` and `SHA256SUMS`; the source documents do not embed a self-referential commit hash.

## Toolchain

The direct, already-installed Rust 1.100.1 tools were used without installing components:

```text
cargo 1.100.1 (3acc79c0c 2026-11-05)
rustc 1.100.1 (20ddd0171 2026-11-25)
rustfmt 1.11.0-stable (20ddd01716 2026-11-25)
```

Commands below use:

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu
PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH
```

`RUSTUP_TOOLCHAIN` is necessary because `cargo-fmt` and `cargo-clippy` otherwise ask the `stable` shim for missing components. An initial `PATH=... cargo fmt --all -- --check` therefore failed with `error: 'cargo-fmt' is not installed for the toolchain 'stable-x86_64-unknown-linux-gnu'` (exit 1); no installation was attempted. Selecting the actual toolchain fixed that component-selection problem.

## Task 9 correction pass

One genuine new-code Clippy issue was found at `src/carpatch.rs:305`: Rust 1.100.1 Clippy denied `chunks_exact(8)` and recommended `as_chunks`. The parser now iterates `d.get(at..payload)?.as_chunks::<8>().0` and converts each exact array with `u64::from_le_bytes(*s)`. The range is an exact multiple of eight by construction, so this preserves the previous iteration and fail-closed parsing. No lint suppression was added.

The initial Clippy command exited 101 with `clippy::chunks-exact-to-as-chunks`; the same command then exited 0 after the fix and again after formatting. All native default/profile tests were rerun afterward.

Rustfmt was applied only to hunks belonging to branch-added code, not to whole files or children. The scoped formatting pass touched:

- `crates/patch-builder/src/installer.rs` — six formatting hunks;
- `crates/patch-builder/src/lib.rs` — eleven formatting hunks;
- `src/cache.rs` — one formatting hunk;
- `src/reads.rs` — one formatting hunk;
- `src/trace.rs` — three formatting hunks;
- `src/installer/src/main.rs` — four formatting hunks.

These are whitespace/line-layout changes only. `git diff --check` exited 0. The complete correction diff was inspected before testing.

## Exact verification commands and results

All Cargo commands run from the isolated repository root. Log files named below are included in `non-real-verification-logs.tar.gz` in the external handoff.

### Native formatting and lint

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo fmt --manifest-path pengvin/real-car-logos/Cargo.toml --all -- --check
```

Result: **exit 1** (`task-9-fmt-after-new-code.log`). The remaining differences are historical formatting in unchanged vendor/base files or unchanged lines in existing files; changing them would be an out-of-scope blanket reformat. In particular, the log includes `third_party/pengvin-mod`, `src/vicerpf-core`, the unchanged `crates/patch-builder/build.rs`, and pre-existing lines in files touched by the branch. The new-code formatting issues shown by the first run were corrected as listed above.

Scoped read-only verification of just the Rust hunks added relative to PR #19:

```sh
python3 .superpowers/sdd/2026-12-23-real-car-logos-optimization/task-9-check-new-code-format.py
```

Output and result: `new-code rustfmt check: all branch-added Rust blocks are formatted`; **exit 0** (`task-9-new-code-fmt-final.log`). This scoped check is evidence about the new code, not a claim that the full historical tree is rustfmt-clean.

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo clippy --manifest-path pengvin/real-car-logos/Cargo.toml --workspace --locked --all-targets -- -D warnings
```

Final output ends `Finished dev profile [unoptimized + debuginfo]`; no warning or error remains. **Exit 0** (`task-9-clippy-final.log`). The earlier failure and its output are retained in `task-9-clippy.log`.

### Native non-real-game suites

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo test --manifest-path pengvin/real-car-logos/Cargo.toml --workspace --locked
```

**Exit 0** (`task-9-test-default.log`): **61 passed, 0 failed, 2 ignored** — patch-builder 13, pengvin-mod 7 and real-car-logos 41. All integration/doc-test targets exited 0. The two ignored tests remain the existing real-data tests and were not run.

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo test --manifest-path pengvin/real-car-logos/Cargo.toml --workspace --locked --features profile
```

**Exit 0** (`task-9-test-profile.log`): **70 passed, 0 failed, 2 ignored** — patch-builder 13, pengvin-mod 7, real-car-logos unit tests 48 and actual synthetic replay CLI integration tests 2. All integration/doc-test targets exited 0.

### Windows installer and synthetic V2 byte/hash regression

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo test --manifest-path src/installer/Cargo.toml --locked
```

**Exit 0**, no warnings (`task-9-windows-installer-final.log`). The standalone installer crate contains zero inline tests (`0 passed`), so its shared implementation is also exercised through the patch-builder wrapper:

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo test --manifest-path pengvin/real-car-logos/crates/patch-builder/Cargo.toml --locked installer::windows::tests
```

**Exit 0; 4 passed, 0 failed, 9 filtered out** (`task-9-windows-v2-v3-regressions.log`):

- `ordinary_parts_v2_store_original_then_replacement` — pass;
- `raw_picture_v2_bytes_are_unchanged` — pass;
- `ordinary_parts_v3_hash_originals_and_store_only_replacements` — pass;
- `raw_pictures_v3_hash_originals_and_store_only_replacements` — pass.

The V2 raw-picture test compares the entire independently constructed baseline byte stream, which also pins every SHA-256 of that stream; it is stronger than a hash-only comparison for this synthetic fixture. The V2 production `sha` guards remain present in `src/installer/src/main.rs`. No real `logos.pak` V2 regeneration was performed, so its full-content V2 hash/build acceptance remains a user step in `PERFORMANCE.md`.

### Python, shell and inert lab patch

From `pengvin/real-car-logos/tools`:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -v
```

**Exit 0; Ran 35 tests; OK** (`task-9-python-35.log`). These use synthetic reports, synthetic game/PAK files and fake Cargo only.

```sh
bash -n run_real_validation.sh
```

No output; **exit 0**.

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m py_compile compare_reports.py test_compare_reports.py test_run_real_validation.py
```

No output; **exit 0**. The generated `tools/__pycache__` was removed.

Read-only host dry-check, invoked from the isolated worktree:

```sh
git -C /home/Jirka/PengVIn apply --check --verbose \
  /tmp/opencode/gta6-real-car-logos-audit/.worktrees/real-car-logos-optimized/pengvin/real-car-logos/tools/prepare_lab_benchmark.patch
```

**Exit 0** (`task-9-lab-apply-check.log`): both host patches check; the CLI hunk succeeds at line 218 with offset -1. This was not an apply. `git -C /home/Jirka/PengVIn status --short` produced no output and exited 0 afterward. Host HEAD remained `8f14fedca3a34794903478e11b968ae15c0326f3`. The inert patch SHA-256 is `cc56fd677bf7be47ad2f15f9ec6e3b12645177e3f8905431585abea93304faee`.

### Explicit non-real development compilation

```sh
RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu PATH=/home/Jirka/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH \
  cargo build --manifest-path pengvin/real-car-logos/Cargo.toml --locked --lib
```

**Exit 0** (`task-9-build-dev-lib.log`), `dev` profile, unoptimized with debug information. `build.rs` calls `make_patches` only when `PROFILE=release`, so this command generated no game patch tree.

Outputs present at `pengvin/real-car-logos/target/debug/`:

- `libreal_car_logos.so`: ELF 64-bit x86-64 shared object, with debug info, not stripped; 12,741,760 bytes; SHA-256 `fcf07c2ae238297b185ce81f26dc4b570e2afb5618365f63dd5dbb0e650b7d5f`.
- `libreal_car_logos.rlib`: current ar archive; 8,795,056 bytes; SHA-256 `897dcee55f6c959003c82caea0f289d9fe4cddad99fc9a29f5dcc02c871e12cf`.

Only the development `.so` is copied into the handoff. It is **not deployed**, not a release-optimized binary and not performance evidence. The user builds the real release patch/library pair using the explicit command in `PERFORMANCE.md`.

## Complete branch-diff review

The complete PR #19-to-current diff, including the Task 9 corrections, was generated and reviewed file-by-file in these six read-only groups. Every one of the 23 pre-Task-9 changed paths was covered; the Task 9 documents and formatting-only changes were then reviewed separately.

1. `Cargo.lock`, `Cargo.toml`, `build.rs`, `src/cache.rs`, `src/lib.rs`, `src/list.rs`, `src/installer/src/main.rs`: only profile/V3 dependencies and interfaces, stable archive IDs, profile-gated metrics, and V2/V3 writer dispatch. Windows entry points still select V2 and retain V2 whole-patch SHA guards.
2. `crates/patch-builder/src/installer.rs`, `crates/patch-builder/src/lib.rs`: direct V3 serialization, actual size/digest lists, strict V3 freshness and preserve-previous-tree behavior; no content-plan removal and no real fixture data.
3. `src/carpatch.rs`: bounded/checked V2+V3 parsing, streamed original verification, indexed interval selection, owned sorted starts and differential tests. The Task 9 `as_chunks` correction retains exact bounds.
4. `src/decode_cache.rs`, `src/metrics.rs`: sharded payload accounting and LRU eviction, per-key isolation, decode outside locks, RAII waiter wakeup and profile-only counters. Empty decodes and oversized/zero-budget values retain no entry metadata; `in_flight` metadata is removed on every return/unwind.
5. `src/reads.rs`, `src/trace.rs`, `tests/replay_cli.rs`, `tools/replay_trace.rs`: true zero-budget bypass, stable archive/cache identity, V2-linear/V3-indexed output comparisons, fail-closed replay and explicit codec errors. Production trace/metrics/lookup fields and writes are compiled only with `profile`; a default test deliberately sets the trace variable and confirms no file is created.
6. `README.md`, `docs/PERFORMANCE.md`, `tools/compare_reports.py`, `tools/prepare_lab_benchmark.patch`, `tools/run_real_validation.sh`, `tools/test_compare_reports.py`, `tools/test_run_real_validation.py`: no production host leakage, strict path containment including `DATA=/`, raw-evidence validation, exact cache values 0/32/64/128 and diagnostic/non-shareable output. Synthetic test values are fixtures, not performance claims.

Reviewed invariants:

- All source/content resources and patch plans remain present in the branch diff; no binary pack, picture, language data or quality option was deleted.
- Runtime game access is read-only. Patch data writes exist only in the user-invoked release builder, which was not run. Test writes use temporary/synthetic locations; the diagnostic trace is profile-only.
- Cached live payload is bounded by the configured budget. Empty values cannot accumulate zero-byte entry metadata, and per-key flight records are transient. Callers retaining returned `Arc` values can of course retain memory after cache eviction; the budget concerns cache-owned payload, not total process RSS.
- The laboratory host change exists only as inert patch text under `tools/`; no host source file is in this branch diff and no lab behavior leaks into the production mod.
- V2 wrapper calls and hash checks remain; four synthetic writer tests passed. No real V2 output was generated here.
- Documentation uses measured-evidence language only. Final performance is **UNMEASURED** and GPU interpretation is parity/no-added-work, not an invented optimization.

No new functional finding remained after this review. Existing approved per-task reviews and the whole-branch review in this task cover the same changed paths.

## Handoff artifacts

The external handoff directory is:

```text
/tmp/opencode/gta6-real-car-logos-audit/.worktrees/real-car-logos-optimized/.superpowers/sdd/2026-12-23-real-car-logos-optimization/handoff
```

It contains:

- `optimized-source.tar.gz` — full source archive from final committed `HEAD`;
- `pr19-baseline-source.tar.gz` — full source archive from baseline `d99ea2b2f8eb51f61b05a6825a4d38c021d93715`;
- `optimized-user-kit.tar.gz` — the committed `pengvin/real-car-logos` source/tools/docs subtree;
- `libreal_car_logos-dev-unoptimized.so` — inspection-only development library documented above;
- `non-real-verification-logs.tar.gz` — actual command logs and the scoped formatting checker;
- `HANDOFF.md` — final commit IDs, extraction and exact user-validation commands;
- `SHA256SUMS` — hashes of the other handoff files.

Archives are produced with `git archive` and contain no Cargo target directory, generated patch tree, installed mod or real-game data. Extract optimized and PR19 sources into separate sibling directories, never over one another. The development `.so` is not to be installed. Follow `pengvin/real-car-logos/docs/PERFORMANCE.md` for user-only real patch/library builds, full-content checks and actual A/B measurements.

## Remaining user work and limitations

1. Perform the real V2 and V3 full-content validation and retain independent artifacts: 39 plans, 1,057 changed entries, 559 pictures and all 13 languages. Synthetic tests cannot establish those real totals.
2. Build the production release library and real patch data using `PERFORMANCE.md`; the development library in this handoff is intentionally not that artifact.
3. Review and apply the lab host patch only in a pristine isolated host worktree if laboratory benchmarking is wanted. It remains unapplied here; stock/production behavior needs no host change.
4. Run cache-off and separate 32/64/128 MiB series, preserve raw warmups/repetitions and compare actual evidence. Final performance stays **UNMEASURED** until this is done.
5. Replay is limited to uncompressed/zlib records and rejects unsupported codecs honestly. The diagnostic replay reader loads the trace into memory and is not a production-memory measurement.
6. Repository-wide `cargo fmt --all -- --check` remains nonzero for pre-existing formatting outside this task. Branch-added Rust is rustfmt-clean; there was no blanket reformat or suppression.
