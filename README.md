# Real Car Logos for GTA VI

## ➡️ [Download the mod](https://github.com/robin00795/gta6-real-car-logos/releases/latest)

Take `Vrais-Logos-Voitures-2.0.zip`. The green "Code" button only gives the source code, which does not install.

Replaces the made-up car badges with those of the real brands, and shows the real vehicle names.
Works on GTA VI, Xbox build **1.0.2.1**, with a launcher that loads `.dll` mods. Offline only.
On Linux it also runs as a native PengVIn mod (mod ABI 1.6): see [`linux/README.md`](linux/README.md).

*[Version française plus bas](#version-française)*

![Jaguar XE SV Project 8 in the game](docs/images/jaguar-xe-sv-rear.jpg)

## What it does

- Real badges on the cars: Ford, Chevrolet, Porsche, Lamborghini, BMW, Mercedes, Cadillac, Rolls-Royce and more. Traffic cars wear them too.
- Real badges on 148 steering wheels, and real names or logos on wheels, brake calipers, seats and moulded texts.
- Motorbikes and quads too: Ducati, BMW, Honda, Yamaha, KTM, Suzuki, Harley-Davidson, Vespa and Can-Am, on every livery.
- 173 vehicles show their real name, in the 13 game languages. See the [vehicle list](docs/VEHICLES.md).
- No game file is modified: the changes are applied in memory.

## Screenshots

| | |
|---|---|
| ![Ducati Panigale V2](docs/images/ducati-panigale-v2.jpg) | ![Harley-Davidson Night Rod](docs/images/harley-davidson-night-rod.jpg) |
| ![Harley-Davidson tank badge](docs/images/harley-davidson-tank.jpg) | ![Chrysler 300C](docs/images/chrysler-300c-rear.jpg) |
| ![Mercedes-AMG](docs/images/mercedes-amg-rear.jpg) | ![Range Rover Sport](docs/images/range-rover-sport-rear.jpg) |
| ![Chrysler 300C steering wheel](docs/images/chrysler-300c-steering-wheel.jpg) | |

## What's new in 2.0

Badges redone with a tester's help: Ram, Ford Raptor, F-250 and monster truck, Toyota Hilux and Sienna, Dodge Durango, Impala SS, BMW M2 and M6, Mercedes-AMG E 63 S, and more (see the [changelog](CHANGELOG.md)). Before and after:

Pictures by the tester. They show the tester's proposal; in 2.0 a few parts stay as in 1.9 (the changelog names them).

![Whole cars redone (1)](docs/comparaison-2.0/1-whole-cars.jpg)
![Whole cars redone (2)](docs/comparaison-2.0/2-whole-cars.jpg)
![Single badges (1)](docs/comparaison-2.0/3-single-badges.jpg)
![Single badges (2)](docs/comparaison-2.0/4-single-badges.jpg)
![1964 Corvette](docs/comparaison-2.0/5-corvette-64.jpg)

## You need

- the game, Xbox version 1.0.2.1 exactly;
- a launcher that loads the `.dll` files of its `mods` folder: VIctory Suspect, VIctory, Vodka, Larp, Bandaid or LMB (another launcher of this kind may work too);
- about 3 GB free on the drive of the `mods` folder.

## Install

1. Download the zip from the [Releases page](https://github.com/robin00795/gta6-real-car-logos/releases/latest) (not the green "Code" button, which only gives the sources).
2. Close the game and its launcher.
3. Unzip the folder somewhere, but not in the `mods` folder.
4. Run `Installer.bat`. Give the game folder (the one with `game_scarlett_master.exe`), then the `mods` folder.

The installer builds the patches from your own copy of the game. It takes a few minutes.

To update from an older version, do the same: the installer replaces it.

To remove the mod, run `Desinstaller.bat`.

### Linux (PengVIn)

PengVIn does not load `.dll` mods. It has its own version of this mod in [`linux`](linux/README.md): a native Linux mod (`carswap.so`, PengVIn ABI 1.6) with the same badges and names, which applies `.carpatch` files built from your own game in memory.

```sh
scripts/pengvin/build.sh
scripts/pengvin/make-patches.sh <game-folder> <logos.pak> /tmp/carswap-patches
scripts/pengvin/package.sh /tmp/carswap-patches
```

Copy `dist/carswap/` into PengVIn's mods folder and enable it in the Mods tab. Needs PengVIn 0.3.1 or newer. Known limit: parts read through BCPACK-compressed archive blocks stay original for now, because PengVIn ABI 1.6 has no raw-source hook before decoding (details in [`linux/README.md`](linux/README.md)).

## Known limits

- Some damaged panels go back to the old badge after a crash.
- Most trucks and motorhomes are not done yet (done: the three Peterbilt trucks, the Mitsubishi Canter, the Fleetwood Southwind and Bounder, the Lenco BearCat).
- VIctory Suspect keeps a cache of the game files (the `dstorage` folder of its cache folder, named in `cache-folder.txt` next to the launcher). After installing or updating, close the game and empty that `dstorage` folder, or old badges can show from afar and parts of some cars can vanish.
- A few cars still have an old model name somewhere.
- Seen from far away, a car may keep the old, very simplified text.
- Dialogue, mission texts and descriptions keep the original names.
- Another carswap mod that changes the same cars may conflict. The installer warns you.
- The loader turns off the archive signature check in memory.
- Windows may show a warning, because the program is not signed.
- If nothing shows in the game, look at `mods\carswap\carswap.log`.

## What is in this repository

| Folder | Content |
|---|---|
| `src/loader` | `carswap.dll`, which gives the game the changed parts in memory |
| `src/installer` | the installer and uninstaller (Rust) |
| `src/vicerpf-core` | archive reading, modified from [vicerpf](https://github.com/0x000NULL/vicerpf) (MIT) |
| `linux` | native PengVIn (Linux) version: `carswap.so` source, manifest, ABI header, tests and docs |
| `scripts/pengvin` | Linux build, patch-generation, packaging and test scripts |
| `paquet` | the texts and scripts shipped in the zip |

Run `build.cmd` in `src/loader` or `src/installer` to build them; the Linux/PengVIn mod is built with `scripts/pengvin/build.sh` (see [`linux/README.md`](linux/README.md)). The badge data (`logos.pak`) is only in the release zip.

## Credits

See [CREDITS.txt](paquet/CREDITS.txt). Free fan-made mod, not affiliated with Rockstar Games, Take-Two or the brands shown.
Names and logos belong to their owners.

---

## Version française

Remplace les logos fictifs des voitures par ceux des vraies marques, y compris dans la circulation.
173 véhicules affichent aussi leur vrai nom, dans les 13 langues du jeu. Aucun fichier du jeu n'est modifié.

Nouveautés de la 2.0 : badges refaits avec l'aide d'un testeur, voir les [planches avant/après](docs/comparaison-2.0/).

1. Télécharge le zip dans la [page Releases](https://github.com/robin00795/gta6-real-car-logos/releases/latest) (pas le bouton vert « Code »).
2. Ferme le jeu et son lanceur.
3. Dézippe le dossier ailleurs que dans `mods`.
4. Lance `Installer.bat`, puis donne le dossier du jeu et le dossier `mods`.

Pour enlever le mod : `Desinstaller.bat`. Les détails sont dans [LISEZMOI.txt](paquet/LISEZMOI.txt).
