# Real Car Logos

Real brand badges on the cars and motorbikes, and real vehicle names, for the Xbox build **1.0.2.1** of the game. This is the native PengVIn version of the [Windows mod](https://github.com/robin00795/gta6-real-car-logos) and gives the same result. No game file is modified: the changes are applied in memory.

## Use

1. Choose the game's folder in PengVIn, if that is not done yet.
2. Install the mod from PengVIn's Mod Browser. The install makes the logos from your own copy of the game: it takes a few minutes, needs 3 GB free on the disk of the mods folder, and downloads 330 MB (`logos.pak`, from the [release zip](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.9)). It needs `curl` and `unzip`.
3. Switch the mod on in the **Mods** tab and start the game.

An update of the mod makes the logos again only if they changed. During that time, 3 GB more are needed. After an update of the game, reinstall the mod.

Successful patched zlib reads have their decoded bytes cached for the current run. The default budget is **128 MiB** of decoded payload across 32 shards. Set `REAL_CAR_LOGOS_CACHE_MIB` before starting the game to a whole number of MiB to change it, or to `0` to disable the cache. An invalid value writes a warning to the mod log and uses 128 MiB. Plain uncompressed reads are not cached.

To remove the mod, remove it in PengVIn, then delete `.pengvin/data/real-car-logos/` in the mods folder: the built logos (3 GB) are there.

## If nothing shows

If the install fails, PengVIn shows the reason:

- `the game's folder is not known`: choose it in PengVIn, then install again.
- `logos.pak could not be fetched`: the line says how to do it by hand.
- `not the supported game version`: the game is not the Xbox build 1.0.2.1, or one of its files was changed.
- `... MB free in ..., ... MB needed`: make room, then install again.

If the mod is installed, look at `.pengvin/logs/real-car-logos.log` in the mods folder. It says `39 patches ready` when all is well. When it says `the title stays original`, the reason follows: reinstall the mod.

## Limits

- The limits of the Windows version apply, except those about Windows launchers.
- The mod turns off the game's archive signature check in memory. Play offline only.
- The archives that hold cars, vehicle data and texts no longer use PengVIn's cache of decoded data. Loading may cost a little more processor time.
- Another mod that changes the same cars may conflict.

## Build

`cargo build --release --locked` in this folder, inside a checkout of the whole repository: the mod uses `src/installer` and `src/vicerpf-core`.

This also makes the logos, and writes them (3 GB) outside this folder: in `.pengvin/data/real-car-logos/patches` in PengVIn's mods folder. It does nothing when those there are still good. These variables change what it uses:

| Variable | Default |
|---|---|
| `REAL_CAR_LOGOS_GAME` | `game` in PengVIn's `config.toml` |
| `REAL_CAR_LOGOS_DATA` | `.pengvin/data/real-car-logos` in the mods folder |
| `REAL_CAR_LOGOS_PAK` | `logos.pak` next to `mod.toml`, else in the folder above, else downloaded |

The built `.so` alone is not enough for another player: each one must build the logos from their own game.

`cargo test --workspace` runs the tests, without the game; `src/real_data.rs` says how to run those that need it. Real-game correctness checks and benchmark scripts are for the user to run separately; the ordinary test suite never launches the game.

[The performance runbook](docs/PERFORMANCE.md) provides an explicit dry-run/real-test validation script, replay controls, cache-off and 32/64/128 MiB tuning runs, an alternating warmup-plus-three-repetition protocol, and a comparator for actual raw JSON reports. Its optional host patch is laboratory-only and is never needed by the production mod. All patched-host results are diagnostic and non-shareable; the kit itself launches no game.

`Cargo.lock` keeps `flate2` and `miniz_oxide` at the versions the Windows installer uses. The patches are checked by SHA-256, and another version may compress differently.

## Credits

Mod by robin00795. See [CREDITS.txt](https://github.com/robin00795/gta6-real-car-logos/blob/main/paquet/CREDITS.txt). `third_party/pengvin-mod` comes from PengVIn (GPL-3.0-or-later). Free fan-made mod, not affiliated with Rockstar Games, Take-Two or the brands shown. Names and logos belong to their owners.
