# Changelog

## 2.4
CNF:
- Works with CNF, through [cnf-loader](https://github.com/scarlettdoppler/cnf-loader/releases) (to install first, not included). Give the CNF folder to the installer: it finds `bin\mods` and tells you if cnf-loader is missing.
- CNF keeps pictures it has already shown: after installing, empty its caches (settings, System tab), or old brands stay on screen.
- I play on CNF with these logos and this way of loading them. The zip itself was only tested on a copy of the folders.

Frame rate and memory (new loader):
- Much lighter. The patches are now read from the disk when the game needs them, instead of being copied into memory at start: in a test outside the game with about 145 patches, the memory the loader takes for itself fell from 8.5 GB to 19 MB, and its start from 1.9 to 0.06 seconds.
- Car names and the place names of Welcome to Miami 1.4 show together: the two share one text table. Update both mods.
- It no longer turns on the game's detailed crash recording. A player measured large fps drops with it on Tequila. Thanks for the report and the figures. I have not measured the fps in the game myself: tell me if it is better for you.

Badges and colours that were set but did not show:
- The game keeps two copies of each vehicle's settings, and 2.3 changed only one. Both are changed now: about 180 sticker colours and 200 vehicle settings. This is what left a blue DHL van, and the Sanchez shown as a Mitsubishi instead of a Yamaha.
- Wheel caps with the wrong maker: fixed on the Riviera, the '65 Mustang, the '61 Comet, the Infiniti Q45, the Crown Victoria and the Kellison J4.

Names, in the 13 languages:
- 21 more real names, among them Boeing 747 and 767, Cessna 172, 188, 408 and Citation X, Learjet 45, Extra EA-300, Stearman, New Flyer Xcelsior and CAT 963D. 17 names corrected. Full tables in `docs/VEHICLES.md`.
- The Rumpo is now a GMC Savana (it was a Ford): name, grille, rear badges and steering wheel.
- The Reclaimer is a Ford Ranger: its badges no longer say F-150.

Steering wheels:
- 26 cars redone. Around some logos the steering wheel showed random pieces of pictures. Among them: Riviera, Reatta, Skylark, 300C, Mark VIII, Navigator, Tesla, Sprinter, Sienna, Durango, Grand Caravan, '95 Patrol, GMC Value Van.

Cars:
- Audi S3 (rings instead of the zigzags), 512 TR badge, Divo and Riviera scripts, Lincoln Mark VIII, Navigator, 300C, Impala '80 and '95, Cayenne headlights, X5 sills, '88 911 livery, Golf and Transit ovals, Dodge Ram Van, F-100, Vespa, Maverick X3, Baja Bug and sand rail.
- The hole left behind the badge of the Eclipse, and the base of the old logo on the '97 Eclipse, are closed.

Trucks, buses, planes:
- Kenworth badge, damaged Kodiak grilles, International ambulance, New Flyer buses, Greyhound coach, Club Car, Amtrak, John Deere and CAT machines.
- American Airlines, Avianca, Maersk and Extra on the planes.
- More liveries: DHL (rear of the vans, trailer, plane), Ryder, Crowley, Tropical Shipping, Baskin-Robbins, Roto-Rooter, Cemex, AmeriGas, Inca Kola, Buc-ee's. The Monster trailer shows its whole logo.

Boats, trailers, bicycles:
- About 85 boat pictures: Contender, Cigarette, Carolina Skiff, Crownline, Riviera, Sea-Doo, with Suzuki, Yamaha and Honda outboards, and the party pontoons.
- Big Tex in yellow, Kuhn, Marshall, AW Trailers and Bravo trailers, Citi Bike in blue, Skyway on every BMX sticker.

Still the game's own, for want of a clean logo file: the LP 700-4 badge, the mark of the Carry-On trailer and a few made-up sponsors on the Baja Bug and the boats.

All this was checked outside the game (renders, and every file read back the way the loader gives it), not confirmed in the game yet: tell me what you see.
- Linux / PengVIn: native Linux mod (`linux/`, PengVIn mod ABI 1.6, C port of `src/loader/carswap.c` 2.4) updated to the 2.4 loader: place index (`meeting`/`answers`), shared name table with Welcome to Miami 1.4 (`gives_way` between `noms_*` and `lieux_*`), first-hit part log capped at 200, and Linux installer rebuilt from 2.4.0 (`game_path` + non-Windows `not_running`). 2.4 `.carpatch` files regenerated and validated (49 patches, 2626 parts, 1.76 GB old bytes match, no overlaps).

## 2.3
Names, in the 13 languages:
- 94 more vehicles show a real name: trucks, buses, engines, military vehicles, helicopters, planes, boats, bicycles and trailers. Kenworth T800, International 4700, GMC Value Van, Gillig Phantom, CAT 793D, Pierce Arrow XT, F-16, M1 Abrams, Bell 206L, Airbus H160, Sea-Doo, Bertram, Azimut, Schwinn, Citi Bike and more.
- 12 names corrected: '77 F-250, Ranger, '86 K5 Blazer, '91 S-10, Crew Chief 715, '74 Ford Econoline, Maverick X3, '85 M3, Ram Quad Cab and others. The short name and the maker shown on entry now follow. Full tables in `docs/VEHICLES.md`.

Phone and menus:
- The maker logos next to each vehicle in the phone's garage app, and the large one on the vehicle's page, are the real ones: 64 makers. 47 vehicles still have no logo of their own there.
- If your game's interface file was already changed by another mod (a radio mod, for example), the installer asks whether to continue and leaves most of these logos out.

Badges:
- Brown or beige patches behind badges are gone (E 63, Civic Type R, '85 CRX, ambulance and many others): the plate used a plastic that ages. It is now matt black.
- Logo colours that were never defined, so shown black or colourless, are fixed on the Skyline (red R), the '74 Econoline, the Escalade, the Ford oval of the Transit and others.
- Steering wheels: leftovers of the old emblem removed on 147 steering wheel files. Chrysler wings with the blue field on the 300C.
- Grilles that were filled by a plain plate behind the logo are open again (Mustang GT, G 63, Silverado 1500, '80 Impala, Camaro SS, ambulance, Express).
- Redone after a tester's list: Audi S3 (it said S4), Vision 6 Cabriolet, '65 and new Mustang, '85 M3 (three stripes), Riviera, Shelby Cobra, '32 Ford, Huracan and Urus script, SF90, Bronco, Durango '98, Wrangler, '95 Patrol, Vespa, Dodge Ram Van, '88 911 (turbo), Cougar, X5, Isuzu Elf.

Seats, wheels, sills:
- Right maker on seats, wheel caps, calipers and sills of about 30 cars, among them Senna, Continental GT, Huracan, Lexus IS 300, Riviera, Caprice, Mustang '65, Infiniti Q45, F12berlinetta.

Trucks, buses and machines (new):
- Real badges: Kenworth (T800, Hauler), International (4700, 4700 Armored, S-1700, 9000, 4300 ambulance), Pierce fire engine, BAE Caiman, MCI and Greyhound coach, Gillig airport bus, Schopf, Clark, Hitachi excavator, American crane, CAT 793D, JLG, Case IH Farmall, GMC Value Van, Club Car, Invacare.
- Machines which had received a Mitsubishi badge by mistake now carry their own maker.

Trailers, boats, bicycles, trains (new):
- John Deere sprayer, Amazone spreader, Big Tex, Ifor Williams, Load Trail, Carry-On, Cheetah and other trailers, CAT generator, Amtrak, MIA Mover.
- Boats with their makers and engines: Riva, Cigarette, Bertram, Contender, Carolina Skiff, Highfield, Crownline, Sea-Doo, Sea Ray, Azimut; Mercury, Yamaha and Honda outboards.
- Bicycles: Crestline, Saracen, Pinarello, Skyway, Schwinn, Citi Bike.

Loader:
- Fixed for Hustler and for launchers which change the size written in the game's header: the mod could stay silent there.

Still the game's own, for want of a clean logo file: the Riviera and Divo scripts, the 512 TR and LP 700-4 badges, the "Deluxe" script, mud flaps of the Kenworth and International. Kellison and a few machine names are plain lettering, not a logo. From afar, many steering wheels keep the old emblem. CANIS and CRAWLER BRAWLER stay on two Scrambler liveries.

All this was checked outside the game (renders, and every file read back the way the loader gives it). It has not been confirmed in the game yet: tell me what you see.
- Linux / PengVIn: native Linux mod (`linux/`, PengVIn mod ABI 1.6, C port of `src/loader/carswap.c`) updated for 2.3: rebuilt the Linux installer (2.3 `keep_apart` / `join_close` read-preserving build logic) and regenerated the 2.3 `.carpatch` files; the `carswap.so` loader code is unchanged from 2.2 and revalidated against the 2.3 pack. See `linux/README.md` and `scripts/pengvin/`.

## 2.2
Launchers:
- New loader made for LMB 0.9, Hustler and Tequila, which read the game files in another way (crash at start on LMB 0.9, original badges and names on Tequila). Tested outside the game only on these three: please tell me how it goes. Thanks to the players who reported it and sent their findings.
- Room for 256 carswap patches instead of 128. Works together with Welcome to Miami, installed and removed in any order.

Installer, now in English:
- If your game files are not the expected ones, it no longer refuses. It shows what differs and asks "Continue anyway? (y/n)". Yes installs everything that still matches; the rest keeps the original look and is listed at the end.
- You can give it the launcher's folder: it finds the `mods` folder inside. It also notices a launcher it does not know, when the loader is in use.
- `Install.bat` and `Uninstall.bat` replace `Installer.bat` and `Desinstaller.bat`.

Badge that flew away:
- Buick LaCrosse (`willard`): the round badge on the boot no longer slides away from the car. It was attached to the steering wheel instead of the boot lid. Thanks to the player who sent a video.
- Same check run on all the car models of the mod: the steering wheel badges of the LaCrosse and of the `feroci`, the rear badges of the Diablo (`infernus2`) and the bonnet emblem of the '64 Corvette (`coquette2`) are fixed too.
- Buick LaCrosse, Diablo (`infernus2`) and `stanierg2`: a rear badge could vanish at some angles, because the game took it for a part of the steering wheel, boot lid or front bumper. Same check run on 958 car model files, only these three had it.

Steering wheels:
- The torn or stretched surface around the logo is repaired on 116 steering wheel models: Bronco, Crown Victoria, Suburban, Range Rover, Sprinter, X5, Audi RS 7, Jaguar, Firebird, Impala, Camry, Mustang and more.
- Right logo at the right size: ram's head on the Ram and the '07 Charger, Fratzog on the '70 Challenger, GT-R on the Skyline, Reatta badge, smaller star on the Navigator and bowtie on the '67 C10, Italdesign shield on the Zerouno. The outline of the old logo is gone on the E 63, E 63 S and Mustang.

Names, in the 13 languages:
- Makers shown on entry: Volkswagen, Rolls-Royce, Hummer, AMC, Fleetwood, Oshkosh, John Deere, Peterbilt. The Riviera is a Buick, the '50 Eight a Mercury.
- New real names: Infiniti Q45 (`intruder`, it was the Avalon), '98 Toyota Aristo (`feroci`), Ford Transit (`shifter`), Fleetwood Pace Arrow (`journey`), Oshkosh HEMTT (`wastelander`), John Deere 7810 (`tractor2`), Peterbilt 537 and 359, Can-Am Outlaw (`outlaw`).

Badges and lettering:
- Rear and side badges redone on cars and SUVs, among them: Mercedes GLS and Sprinter (star at the size of its plate), Eclipse, Accord, Civic Type R, F512 M, Zerouno (front shield), Durango, Grand Caravan, Mark VIII, Impala, RC F.
- Tailgates of the pickups, which still showed the game's name: TOYOTA and TUNDRA, SILVERADO and CHEVROLET ('84 and new Silverado), CHEVROLET on the S-10, Jeep on the Gladiator. TRANSIT and a full Ford oval on the doors of the Transit, C7500 on the Kodiak, gold bowtie on the rental bus, black emblem on the '84 Hilux, clean grille around the bowtie of the Suburban and the '95 Impala, and the bowtie of the Suburban LTZ no longer floats in front of its grille. The damaged boot of the Nova says Nova.
- Seats, sills, wheels and calipers with the right maker: Bentley, Ferrari, Bugatti, Jaguar and Corvette calipers, Lexus, Infiniti, Mercury and Buick wheel caps.
- Game names inside: CHEVROLET on the '86 K10 and '84 Silverado, Continental, Corvette, Javelin and Ferrari on the dashboards, Lamborghini, Pininfarina, Chevrolet and Ferrari in the engine bays. The pressed "Vapid" is gone from the sills and dashboards of the Ranchero, '65 Mustang, '70 Challenger, El Camino, F-100 and Cougar.
- Stickers and liveries: PORSCHE on the 911 and Cayman racing liveries, FIREBIRD, PONTIAC and TRANS AM, BRONCO, Can-Am, FLEETWOOD, SOUTHWIND and Bounder on the motorhomes, OSHKOSH, Peterbilt, John Deere.

Still the game's own: CANIS and CRAWLER BRAWLER painted on two Scrambler liveries, invented sponsors on the racing liveries, the golf cart.
All this was checked in renders outside the game, not in the game yet.
- Linux / PengVIn: native Linux mod (`linux/`, PengVIn mod ABI 1.6, C port of `src/loader/carswap.c`) updated for 2.2: applies the 2.2 `.carpatch` files in memory through PengVIn's file watcher and VFS overrides, with the new `answers()` neighbour-start rule and room for 256 patches / 16384 parts. Build, patch-generation and packaging scripts in `scripts/pengvin/`. Read-gated parts read through BCPACK-compressed blocks stay original until PengVIn exposes a raw-source hook.

## 2.1
New: liveries of trucks, vans, buses and work vehicles.
- About 600 more vehicle stickers and liveries now carry real brands, in traffic too: UPS, Amazon, DHL, FedEx, U-Haul, 7-Eleven, Coca-Cola, Sprite, Gatorade, Budweiser, Stella Artois, Lowe's, Target, Wendy's, Del Taco, Goya, Tropicana, Ben & Jerry's, NAPA, Valvoline, Gulf, Sunoco, Greyhound, Telemundo and more. The SCOOP van is now UPS.
- These liveries were missing from the versions published before: thanks to the player who reported the SCOOP van.
- Place names on vehicles follow: VICE CITY becomes MIAMI, LEONIDA becomes FLORIDA.
- DHL vans take the DHL yellow paint.
- Not changed: the badge and the name of the van itself. The Boxville and most other trucks keep their game name.

Fixes for 2.0:
- Parts of some cars no longer vanish (fuel flap, trim, interior or bumper pieces, depending on the car). When two neighbouring models of the same archive were both changed, the end of the first one was read from the second one. Cars concerned: Corolla AE86 (`futo`, also two of its damaged boot lids), Model S (`raiden`), Camry (`feroci`), RAV4 (`allander`), Sienna (`vivanite`), Mitsubishi Canter (`mule`), Southwind (`moocher`), Bounder (`trotter`), the rental bus (`rentalbus`), the beds of the Ram (`bison`, `bison1800`) and of the monster truck (`marshall`), three bonnets of the '70 Challenger (`gauntlet5`), and the Mitsubishi `iota`.
- The installer now checks every read of every changed model before it writes the patches, so this cannot come back unnoticed.
- Visibility data recomputed on 948 car model files: a badge or the part next to it could flicker or disappear at some angles.
- Some parts were tied to the wrong piece of the car on the Buick LaCrosse (`willard`), the Sienna (`vivanite`), the Sprinter (`spritz`) and the Bounder (`trotter`).
- The installer also asks to close the BEER launcher.

These fixes were checked on the files, by replaying what the loader gives the game.
After updating, empty the `dstorage` folder of your launcher's cache (game closed), or the old pieces can still be served.

## 2.0
This version was called 1.10 during testing. Before and after pictures by the tester: `docs/comparaison-2.0/`.
Most badges below were redone by a tester, thank you. Everything not named here is unchanged from 1.9.

Badges redone, whole car:
- Dodge Ram (`bison`, `bison1800`, `bison4`, `bison900`): silver ram's head shield in the grille (the 1800 has wider RAM letters there), "RAM 1500" on the doors of the '95 (`bison4`), RAM pressed cleanly into the seats and the dashboard plate of the `bison`. The steering wheels stay as in 1.9, and so do the raised RAM letters on the doors and tailgate of the `bison` (`.zdr`).
- Dodge: snake shield on the Viper (`banshee`), "Challenger R/T" script on the '70 Challenger (`gauntlet5`) and a new bonnet emblem; its steering wheel stays as in 1.9, and now also shows the Dodge shield from a distance. The two tuning bonnets of the Viper use the game's own model again.
- Toyota: oval emblem on the RAV4 (`allander`), Camry (`feroci`), Corolla (`futo`) and Sienna (`vivanite`); new RAV4, CAMRY, V6 and SIENNA badges; COROLLA in the grille of the AE86, where the old name showed behind TOYOTA.
- Cadillac Escalade (`cavalcade3`) and CTS-V (`vstr`): full colour crest, V badge on the doors of the Escalade, Cadillac script on the CTS-V.
- Corvette C7 (`coquette`): new flags front and rear, slim CORVETTE lettering, new sill plates.
- Buick (`willard`): shields in red, white and blue, LaCrosse badge on the boot instead of REGAL.
- Ford: F-100 badge and V8 (`slamvan`), SUPER DUTY on the bonnet, doors and dashboard of the monster truck (`marshall`), whose steering wheel stays as in 1.9.
- Lexus RC F (`vectre`): Lexus emblem without the round plate, front, rear and on the steering wheel; RC with the F badge on the boot. The F badges on the wings stay as in 1.9.
- Tesla Model S (`raiden`): larger T front and rear; the badge on the wings stays as in 1.9. Ducati Scrambler (`esskey`): DUCATI on the tank, seat as in 1.9.

New real badges, these vehicles still had the game's:
- Jeep CJ-8 Scrambler (`crawler`), Mitsubishi (`mule`, `iota`), Chevrolet rental bus (`rentalbus`), Lenco BearCat (`riot`), Fleetwood Southwind (`moocher`) and Bounder (`trotter`, steering wheel).
- The mobility scooter (`mobilityscooter`) reads the same picture as the `iota`, so it now says Mitsubishi too.

Single badges changed, the rest of the car is as in 1.9:
- F12berlinetta (`carbonizzare`): front badges and steering wheel.
- 911 (`comet7`): PORSCHE letters on the rear stand out slightly.
- '64 Corvette (`coquette2`): bonnet emblem with the V between the flags.
- M2 (`cypher`), M6 (`zion2`): M badge with the three stripes on the boot (on the M6 also pressed into the sill).
- Skyline GT-R (`elegy`): S emblem on the bonnet, red and white GT-R badge on the boot, no round Nissan badge in its middle.
- G35 (`fr36`): front emblem without the ring.
- Durango (`gresleyxt`): DODGE and DURANGO letters on the rear.
- '95 Impala SS (`impaler5`): leaping impala on the rear.
- '96 Diablo (`infernus2`): red Diablo badge on the rear.
- Avalon (`intruder`), '84 Hilux (`rebel`): oval Toyota emblem (front and rear, front).
- X5 (`reblagts`): "X5 M competition" instead of M50i and X5.
- Bronco (`riata`): FORD pressed into the tailgate, in body colour.
- F-250 (`sandkingxt`, `sandking_4dr`): SUPER DUTY on the front edge of the bonnet.
- E 63 S (`schafter3`): E 63 and AMG badges on the rear.
- Sprinter (`spritz`): rear star and lettering.
- IS 300 (`sultan`): Lexus emblem without the ring, front and rear.

Names, in the 13 languages (the short form of some names has no label in a few of them, mostly Italian and Russian, and was left alone there):
- New: '82 CJ-8 Scrambler, Canter (`mule`), BearCat, '83 Southwind, '95 Bounder. `feroci` is now the '98 Camry, as its badge says (it was the '96 Aristo), and `willard` is the LaCrosse (it was the Regal).
- Still open: the game puts the brand in front of some names, and the labels Fleetwood and Lenco do not exist in it. So the Southwind and the Bounder can still show Buick, and the BearCat Brute.

Also in this version, fixes made since 1.9:
- No more black plate on the front and back of the F-150 Raptor (`caracara4x4`), the F-250 (`sandkingxt`) and the Jeep pickups: FORD letters in the grille instead.
- Old game names that could still be read from far away are gone on about 20 vehicles: RAM on the Ram 1500 and 3500, FORD and SUPER DUTY on the monster truck, BRONCO, TOYOTA and TUNDRA, the Econoline, the Sienna, the Impala SS and more.
- Small defects of the medium-distance models: chrome showing through the Peterbilt ovals, the outline behind the Audi rings, grey triangles on the F12berlinetta, the last O of BRAVADO on the Grand Caravan, the AMG badge of the E 63 S, and others (74 models).
- Badge pictures seen from a distance were shifted by one tile on some cars, which showed as a stripe of the wrong picture.
- 718 Cayman (`growler`): the side stripe and the windscreen banner say PORSCHE, in the same hand as the original. New Chrysler 300C badge.
- The installer and the loader are the same as in 1.9.

## 1.9
- Stanier 55 (`stanier55`, Ford Fairlane): the "Fairlane" script on the trunk is centered over the lock again (it sat about 8 cm to the right), also on the 3 damaged trunks.
- Sandking XT (`sandkingxt`, Ford F-250): the tailgate F-250 letters are clean. The tailgate strip used one image cell per letter of the old SANDKING XT, which cut our F-250 into shifted slices (dot next to the F, doubled 2, line between 5 and 0).
- Also in this version, from 1.8:
  - Motorbike brand stickers redone (they were not in the liveries): DUCATI instead of PRINCIPE on the Panigale V2 (`alvinov1`), Ducati shield instead of the Nagasaki star on the Panigale 1199 (`carbonrs`), HONDA and the Honda wing instead of DINKA (`double`, `enduro`, `verus`), Harley-Davidson bar and shield instead of Western, the Night Rod daggers and Liberty City Cycles, Yamaha tuning forks, KTM, and the model names (CBR600RR, GSX-R1000, RAPTOR 700, ZUMA, YZ450F, BREAKOUT, STREETFIGHTER, OUTLANDER...). 32 stickers.
  - Motorbikes: the right brand when you get on (Suzuki on the GSX-R1000 instead of Nagasaki, Ducati, Yamaha, KTM, Honda, Harley-Davidson).
  - Panigale 1199 (`carbonrs`): the PANIGALE sticker is no longer cut.
  - The installer runs again without the Visual C++ runtime (the 1.7 installer needed it).
- VIctory Suspect: empty its `dstorage` cache folder after installing (see the README).

## 1.8
- Motorbike brand stickers redone (they were not in the liveries): DUCATI instead of PRINCIPE on the Panigale V2 (`alvinov1`), Ducati shield instead of the Nagasaki star on the Panigale 1199 (`carbonrs`), HONDA and the Honda wing instead of DINKA (`double`, `enduro`, `verus`), Harley-Davidson bar and shield instead of Western, the Night Rod daggers and Liberty City Cycles, Yamaha tuning forks, KTM, and the model names (CBR600RR, GSX-R1000, RAPTOR 700, ZUMA, YZ450F, BREAKOUT, STREETFIGHTER, OUTLANDER...). 32 stickers.
- Motorbikes: the right brand when you get on (Suzuki on the GSX-R1000 instead of Nagasaki, Ducati, Yamaha, KTM, Honda, Harley-Davidson).
- Panigale 1199 (`carbonrs`): the PANIGALE sticker is no longer cut.
- The installer runs again without the Visual C++ runtime (the 1.7 installer needed it).
- VIctory Suspect: empty its `dstorage` cache folder after installing (see the README).

## 1.7
- Motorbikes: real badges on motorbikes and quads, also on every livery, and real names on 18 of them (Ducati, BMW, Honda, Yamaha, KTM, Suzuki, Harley-Davidson, Vespa, Can-Am). "107 Milwaukee-Eight" badge on the Road King.
- Vans: Chevrolet Express (`burrito`) letters sit on the paint, without the dark plate; '74 Ford Econoline (`youga2`) with FORD letters, "Econoline 100" script and Ford steering wheel.
- Testers' feedback on about 40 cars: silver Skyline badge, bigger Mercedes stars (Schafter), Maybach 6 (`schutzen`), Taurus, Malibu, Impala SS, Buick Skylark and more; their names in the 13 languages.
- Steering wheels: no more smooth patch on the hub. The Suburban LTZ (`granger3600lx`) keeps its original wheel.
- VIctory Suspect keeps a cache of the game files: after installing, empty its `dstorage` cache folder (see the README).

## 1.6
- Wheels, brake calipers, seats, engine covers and moulded texts now carry the real brands. 538 game images redrawn.
- Dodge Ram (`bison`, `bison4`, `bison900` and their beds) and Charger (`buffalo`): ram's head shield.
- Peterbilt trucks (`phantom3`, `rubble`, `mb210`): red Peterbilt oval, also on damaged panels.
- Mustang GT (`dominator`): new outlined GT badge on the fenders, gas cap badge on the boot.
- Steering wheels: no more old badge under the new one on `coquette2`, `stanier55`, `dominatorclassic`, `dominatorbuggy` and `blista2`.
- '55 Fairlane: the FORD letters no longer touch the "Fairlane" script on the boot.
- F12berlinetta: smaller horse in the grille.
- Loader: patches no longer crowd the memory next to the game, which could drop Suspect to 5 frames a second. More room for patches.

## 1.5
- Badges on doors, bonnets and boots are now fixed to the panel. On the Durango SRT 392 (`gresleyxt`), the door badge flew off when the door opened. The same mistake is corrected on 149 vehicles.
- Badges no longer take the colour of the livery, which could hide them. 137 vehicles corrected.
- Durango SRT 392 (`gresleyxt`): new "392 HEMI" badge on the front doors.
- '55 Fairlane (`stanier55`): Ford crest and "Fairlane" script on the bonnet.
- Ferrari F12berlinetta (`carbonizzare`): the front and wing badges have the exact shape of the original ones.
- Bugatti Divo (`thrax`) and Lincoln Mark VIII (`arcturus`): the old badge no longer shows around the new one.

## 1.4
- Real badges on 148 steering wheels.
- Jugular (`jugular`): now a Jaguar XE SV Project 8, as its shape suggests. It was a BMW M5 Competition.
- Suburban (`granger`): the side and rear badges no longer say "Granger". Side, rear and engine badges redone on 37 models and parts.
- Drafter (`drafter`) is now an Audi S5 Coupe, and the Audi S4 (`tailgater2`) has its S4 badge.
- Badge and lettering sizes corrected on about 15 vehicles, so that the old badge no longer shows behind.
- Mitsubishi Eclipse (`penumbra`): the engine cover logos no longer poke through the bonnet.
- Loader: the game is recognised by its content and no longer by its file name, also when the launcher maps it before the mods. This adds Bandaid and LMB.
- 1.3 was never released.

## 1.2
- 34 more vehicles: Cadillac, Buick, Rolls-Royce, Bentley, Lincoln, Jeep, Hummer, Chrysler, AMC, Oldsmobile, Mercury, Lexus, Infiniti, Mitsubishi, Volkswagen, Pininfarina, Italdesign. 149 vehicles now show their real name.
- Mercedes-AMG G 63 (`dubsta`): the star now has real depth, and the spare wheel cover has the star too.
- Real badges on many tuning parts (bonnets, roofs, intakes) and on many damaged panels.
- Badges are now attached to the right part of the car. This targets the missing front badge of the Ford E-350 Van (`rumpo`) and affects about 50 other vehicles and parts.

## 1.1
- 115 vehicles show their real name, in the 13 game languages.

## 1.0
- Real badges on the cars, traffic included.
- Installer and uninstaller. No game file is modified.
