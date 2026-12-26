# Real Car Logos — PengVIn (Linux) version

Real brand badges on cars and motorbikes, and real vehicle names (all 13 game
languages), for the Xbox build **1.0.2.1** of GTA VI. Native Linux (PengVIn)
port of the [Windows mod by robin00795](https://github.com/robin00795/gta6-real-car-logos).
No game file is modified: the changes are applied in memory.

## Install

The mod needs the `.carpatch` files built from **your own copy** of the game;
they are not shipped. If you downloaded a ready package (`mod.toml`,
`carswap.so`, `carswap/*.carpatch`, …), copy that folder into PengVIn's mods
folder (`title.mods`), enable **Real Car Logos (carswap)** in the Mods tab and
launch. Building the patches takes a few minutes and about 3 GB of disk.

To build the package yourself from the repository:

```sh
(cd src/installer && cargo build --release --locked)
scripts/pengvin/make-patches.sh <game-dir> <logos.pak> /tmp/carswap-patches
scripts/pengvin/package.sh /tmp/carswap-patches <out-dir>
# copy <out-dir>/carswap into PengVIn's mods folder
```

`logos.pak` comes from `Vrais-Logos-Voitures-1.9.zip` on the upstream
[Releases](https://github.com/robin00795/gta6-real-car-logos/releases) page.
See `linux/README.md` in the repository for details and troubleshooting.

## Remove

Disable/remove the mod in PengVIn's Mods tab, then delete its folder
`<mods-dir>/carswap/` (this deletes the generated patches too).

## Limits

- Needs **PengVIn 0.3.1 or newer** (mod ABI 1.6) and game build **1.0.2.1**
  (Xbox). Another game version or a changed archive makes the affected patch
  stay original; the log says why.
- Switches the archive signature check off in memory (same as the Windows mod).
  Play offline only.
- Some replacements are carried by BCPACK-compressed archive blocks, which mod
  ABI 1.6 cannot rewrite before decoding; those parts stay original for now.
- Message log: `<mods-dir>/.pengvin/logs/carswap.log`.

Credits: original mod and Windows loader by robin00795; Linux/PengVIn port by
Gegude. The port is GPL-3.0-or-later (see `linux/LICENSE` in the repository).
Free fan-made mod, not affiliated with Rockstar Games, Take-Two or the brands
shown; names and logos belong to their owners.
