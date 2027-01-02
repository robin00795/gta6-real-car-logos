# Real Car Logos for GTA VI

## ➡️ [Download the mod](https://github.com/robin00795/gta6-real-car-logos/releases/latest)

Take `Vrais-Logos-Voitures-2.4.zip`. The green "Code" button only gives the source code, which does not install.

**Optional: the city too.** [Welcome to Miami](https://github.com/robin00795/gta6-welcome-to-miami/releases/latest) puts real brands on the shops, restaurants, gas stations, malls, billboards and road signs, and Vice City becomes Miami. It is a separate mod: install one or both, in any order. More on [its page](https://github.com/robin00795/gta6-welcome-to-miami).

Replaces the made-up car badges with those of the real brands, and shows the real vehicle names.
Works on GTA VI, Xbox build **1.0.2.1**, with a launcher that loads `.dll` mods. Offline only.
On Linux it also runs as a native PengVIn mod (mod ABI 1.6): see [`linux/README.md`](linux/README.md).

*[Version française plus bas](#version-française)*

![Jaguar XE SV Project 8 in the game](docs/images/jaguar-xe-sv-rear.jpg)

## What it does

- Real badges on the cars: Ford, Chevrolet, Porsche, Lamborghini, BMW, Mercedes, Cadillac, Rolls-Royce and more. Traffic cars wear them too.
- Real badges on 148 steering wheels, and real names or logos on wheels, brake calipers, seats and moulded texts.
- Motorbikes and quads too: Ducati, BMW, Honda, Yamaha, KTM, Suzuki, Harley-Davidson, Vespa and Can-Am, on every livery.
- 294 vehicles show their real name, in the 13 game languages. See the [vehicle list](docs/VEHICLES.md).
- No game file is modified: the changes are applied in memory.

## Screenshots

| | |
|---|---|
| ![Ducati Panigale V2](docs/images/ducati-panigale-v2.jpg) | ![Harley-Davidson Night Rod](docs/images/harley-davidson-night-rod.jpg) |
| ![Harley-Davidson tank badge](docs/images/harley-davidson-tank.jpg) | ![Chrysler 300C](docs/images/chrysler-300c-rear.jpg) |
| ![Mercedes-AMG](docs/images/mercedes-amg-rear.jpg) | ![Range Rover Sport](docs/images/range-rover-sport-rear.jpg) |
| ![Chrysler 300C steering wheel](docs/images/chrysler-300c-steering-wheel.jpg) | |

## What's new in 2.4

- **Works with CNF,** through [cnf-loader](https://github.com/scarlettdoppler/cnf-loader/releases) ([how to](#with-cnf)).
- **Lighter loader:** patches are read from the disk instead of filling the memory, and the setting a player linked to large fps drops on Tequila is gone. The fps gain is not measured in the game yet.
- **Colours and makers that did not show in 2.3** now do: DHL vans, the Yamaha Sanchez and about 380 other settings.
- **21 more real names** (mostly aircraft, buses and machines), 17 corrected. The Rumpo is a GMC Savana, the Reclaimer wears Ranger badges.
- **Steering wheels of 26 cars redone**, without stray bits of pictures around the logo.
- **Boats, planes, trucks and trailers:** many more real liveries.

The zip was checked outside the game; on CNF I play with these same logos. If you added the optional fuel flaps file of the Refuel Mod made for Real Car Logos 2.3, run its `Uninstall-flaps-for-logos.bat` before updating. It only fits 2.3; for 2.4 there is a new file, `Refuel-Mod-Flaps-for-Real-Car-Logos-2.4.zip`, on the page of the [Refuel Mod](https://github.com/robin00795/gta6-refuel-mod). Full list in the [changelog](CHANGELOG.md).

## What's new in 2.3

- **94 more real names:** trucks, buses, aircraft, boats, bicycles and trailers. 12 names corrected.
- **Trucks, buses, machines, boats, bicycles and trailers** carry real badges: Kenworth, International, Pierce, Gillig, CAT, JLG, Riva, Sea-Doo, Schwinn and more.
- **Phone garage and vehicle menus** show the real maker logos.
- **No more brown patches** behind badges, cleaner steering wheels, right maker on seats, wheels and sills.
- **Loader fixed** for Hustler.

Full list in the [changelog](CHANGELOG.md).

## What's new in 2.2

- **More launchers:** new loader made for LMB 0.9, Hustler and Tequila (tested outside the game only so far).
- **Installer in English**, which asks "Continue anyway?" instead of refusing when your game files differ.
- **Steering wheels repaired** on 116 models, with the right logo at the right size.
- **More real names:** Volkswagen, Rolls-Royce, Hummer, AMC, Fleetwood, Oshkosh, John Deere and Peterbilt show on entry.
- **Badges, dashboards, engine bays, sills, stickers and liveries** redone after players' reports. The badge of the LaCrosse no longer flies away.

Full list in the [changelog](CHANGELOG.md).

## What's new in 2.1

Real liveries on trucks, vans, buses and work vehicles: UPS, Amazon, DHL, FedEx, U-Haul, 7-Eleven, Coca-Cola, Sprite, Gatorade, Budweiser, Stella Artois, Lowe's, Target, Wendy's, Del Taco, Goya, Tropicana, Ben & Jerry's, NAPA, Valvoline, Gulf, Sunoco, Greyhound, Telemundo and more.

Also fixes parts that vanished on some cars (fuel flap, trim, interior), see the [changelog](CHANGELOG.md).

## What's new in 2.0

Badges redone with a tester's help: Ram, Ford Raptor, F-250 and monster truck, Toyota Hilux and Sienna, Dodge Durango, Impala SS, BMW M2 and M6, Mercedes-AMG E 63 S, and more (see the [changelog](CHANGELOG.md)). Before and after:

Pictures by the tester. They show the tester's proposal; in 2.0 a few parts stay as in 1.9 (the changelog names them).

![Whole cars redone (1)](docs/comparaison-2.0/1-whole-cars.jpg)
![Whole cars redone (2)](docs/comparaison-2.0/2-whole-cars.jpg)
![Single badges (1)](docs/comparaison-2.0/3-single-badges.jpg)
![Single badges (2)](docs/comparaison-2.0/4-single-badges.jpg)
![1964 Corvette](docs/comparaison-2.0/5-corvette-64.jpg)

## You need

- the game, Xbox version 1.0.2.1. With another version or changed game files, the installer tells you what differs and asks if you want to continue;
- a launcher that loads the `.dll` files of its `mods` folder: VIctory Suspect, VIctory, Vodka, Larp, Bandaid, LMB, BEER, Hustler or Tequila (another launcher of this kind may work too). LMB 0.9, Hustler and Tequila were only tested outside the game;
- or CNF with [cnf-loader](https://github.com/scarlettdoppler/cnf-loader/releases), see [With CNF](#with-cnf);
- about 3 GB free on the drive of the `mods` folder.

## Install

1. Download the zip from the [Releases page](https://github.com/robin00795/gta6-real-car-logos/releases/latest) (not the green "Code" button, which only gives the sources).
2. Close the game and its launcher.
3. Unzip the folder somewhere, but not in the `mods` folder.
4. Run `Install.bat`. Give the game folder (the one with `game_scarlett_master.exe`), then the `mods` folder.

The installer builds the patches from your own copy of the game. It takes a few minutes.

To update from an older version, do the same: the installer replaces it.

To remove the mod, run `Uninstall.bat`.

### With CNF

CNF does not load mods by itself. Install [cnf-loader](https://github.com/scarlettdoppler/cnf-loader/releases) first (a free mod loader by scarlettdoppler, not included here), then run `Install.bat` and give **the CNF folder** instead of a `mods` folder: the installer finds `bin\mods`, and tells you if cnf-loader is missing.

CNF also keeps pictures it has already shown. After installing, updating or removing the mod, open CNF's settings, **System** tab, and empty its caches. Or close the game and empty the `texture_cache` and `zlib_cache` folders in `%LOCALAPPDATA%\cnf`. Otherwise old brands stay on screen, often until you come close.

### Linux (PengVIn)

PengVIn does not load `.dll` mods. It has its own version of this mod in [`linux`](linux/README.md): a native Linux mod (`carswap.so`, PengVIn ABI 1.6) with the same badges and names, which applies `.carpatch` files built from your own game in memory.

```sh
scripts/pengvin/build.sh
scripts/pengvin/make-patches.sh <game-folder> <logos.pak> /tmp/carswap-patches
scripts/pengvin/package.sh /tmp/carswap-patches
```

Copy `dist/carswap/` into PengVIn's mods folder and enable it in the Mods tab. Needs PengVIn 0.3.1 or newer. Known limit: read-gated parts read through BCPACK-compressed archive blocks stay original for now, because PengVIn ABI 1.6 has no raw-source hook before decoding (details in [`linux/README.md`](linux/README.md)).

## Known limits

- Some damaged panels go back to the old badge after a crash.
- A few badges stay the game's own, for want of a clean logo file (see the changelog).
- Some launchers (VIctory Suspect, LMB, BEER) keep a cache of the game files, in a folder named `dstorage` (for VIctory Suspect, inside the folder named in `cache-folder.txt` next to the launcher). After installing or updating, close the game and empty that `dstorage` folder, or old badges can show from afar and parts of some cars can vanish.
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
294 véhicules affichent aussi leur vrai nom, dans les 13 langues du jeu. Aucun fichier du jeu n'est modifié.

Nouveautés de la 2.4 : compatible avec CNF, chargeur bien plus léger en mémoire, et sans le réglage qu'un joueur relie à de grosses chutes de fps sur Tequila (gain pas encore mesuré en jeu), couleurs et marques qui n'apparaissaient pas en 2.3 (fourgons DHL, Sanchez Yamaha), 21 vrais noms de plus et 17 corrigés, Rumpo en GMC Savana, badges Ranger sur le Reclaimer, volants de 26 voitures refaits, beaucoup de livrées de bateaux, avions et camions. Contrôlé hors du jeu seulement pour l'instant. Si tu as ajouté le fichier de trappes à essence du Refuel Mod prévu pour la 2.3, lance d'abord son `Uninstall-flaps-for-logos.bat` : il ne va qu'avec la 2.3.

Nouveautés de la 2.3 : 94 vrais noms de plus (camions, bus, avions, hélicoptères, bateaux, vélos, remorques), 12 noms corrigés, vrais badges sur les camions, engins, bateaux et vélos, vrais logos de marque dans le garage du téléphone, fonds bruns derrière les badges supprimés, volants, sièges et jantes repris, chargeur corrigé pour Hustler.

Nouveautés de la 2.2 : chargeur prévu pour LMB 0.9, Hustler et Tequila (essayé hors du jeu seulement), installeur en anglais qui demande s'il faut continuer quand les fichiers du jeu diffèrent, volants réparés, vrais noms Volkswagen, Rolls-Royce et autres, beaucoup de badges, intérieurs et livrées refaits.

Nouveautés de la 2.1 : vraies livrées sur les camions, fourgons, bus et engins (UPS, Amazon, DHL, FedEx, U-Haul, Coca-Cola…). Les pièces qui disparaissaient sur certaines voitures (trappe à essence, garnitures, intérieur) sont corrigées.

Nouveautés de la 2.0 : badges refaits avec l'aide d'un testeur, voir les [planches avant/après](docs/comparaison-2.0/).

**En option, la ville aussi :** [Welcome to Miami](https://github.com/robin00795/gta6-welcome-to-miami/releases/latest) met de vraies marques sur les magasins, restaurants, stations-service, centres commerciaux, affiches et panneaux routiers, et Vice City devient Miami. C'est un mod séparé : installe l'un, l'autre ou les deux, dans n'importe quel ordre.

1. Télécharge le zip dans la [page Releases](https://github.com/robin00795/gta6-real-car-logos/releases/latest) (pas le bouton vert « Code »).
2. Ferme le jeu et son lanceur.
3. Dézippe le dossier ailleurs que dans `mods`.
4. Lance `Install.bat`, puis donne le dossier du jeu et le dossier `mods`.

**Avec CNF :** CNF ne charge pas de mods tout seul. Installe d'abord [cnf-loader](https://github.com/scarlettdoppler/cnf-loader/releases) (chargeur de mods gratuit de scarlettdoppler, pas fourni ici), puis donne à `Install.bat` **le dossier de CNF** : il trouve `bin\mods` et prévient si cnf-loader manque. Ensuite, vide les caches de CNF (réglages, onglet **System**, ou jeu fermé les dossiers `texture_cache` et `zlib_cache` de `%LOCALAPPDATA%\cnf`), sinon d'anciennes marques restent à l'écran.

Pour enlever le mod : `Uninstall.bat`. Les détails sont dans [README.txt](paquet/README.txt).
