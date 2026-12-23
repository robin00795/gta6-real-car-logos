//! logos-installeur: rebuilds the logo patches from the player's own copy of the game.
//! The package (logos.pak) holds only differences: nothing in it can be used without the game's files.
//!
//!   logos-installeur [--jeu <folder>] [--mods <folder>] [--oui]     install (asks for what is missing)
//!   logos-installeur --retour [--mods <folder>] [--oui]             undo
//!   logos-installeur --fabriquer <game> <logos.pak> <plan.json>...  author: makes the package
//!   logos-installeur --exporter <game> <logos.pak> <folder>         author: only builds the patches
//!
//! The game's files are only read.
use anyhow::{bail, ensure, Context, Result};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use vicerpf_core::exe::Exe;
use vicerpf_core::rpf::{Archive, Entry, FileSource, Source};
use vicerpf_core::write::{naming, plan_in_place, Change, InPlace};

const MAGIC: &[u8; 8] = b"LOGOPAK1";
const DLL: &str = "carswap.dll";
const SAVE: &str = "logos-sauvegarde";
const TEMP: &str = "logos-en-cours";

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}
fn sha_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(h.finalize().iter().map(|x| format!("{x:02x}")).collect())
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().with_context(|| format!("\"{k}\" missing"))
}

// ---- differences: copies from the original (op 1: where, length) and new bytes (op 0: length) ----

const W: usize = 16;
const STEP: usize = 4;

fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 128 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}
fn get(b: &[u8], at: &mut usize) -> Result<u64> {
    let (mut v, mut s) = (0u64, 0);
    loop {
        let x = *b.get(*at).context("differences cut short")?;
        *at += 1;
        ensure!(s < 64, "bad number");
        v |= ((x & 127) as u64) << s;
        if x < 128 {
            return Ok(v);
        }
        s += 7;
    }
}

fn diff(old: &[u8], new: &[u8]) -> Vec<u8> {
    let key = |b: &[u8]| u128::from_le_bytes(b[..W].try_into().unwrap());
    let mut index: HashMap<u128, Vec<u32>> = HashMap::new();
    let mut i = 0;
    while i + W <= old.len() {
        let v = index.entry(key(&old[i..])).or_default();
        if v.len() < 16 {
            v.push(i as u32);
        }
        i += STEP;
    }
    let run = |o: usize, n: usize| old[o..].iter().zip(&new[n..]).take_while(|(a, b)| a == b).count();
    let mut ops = Vec::new();
    let mut lits = Vec::new();
    let (mut n, mut from, mut follow) = (0usize, 0usize, 0usize); // follow: where the original goes on
    while n < new.len() {
        let mut best = (0usize, 0usize);
        let next = follow + (n - from);
        if next < old.len() {
            best = (run(next, n), next);
        }
        if best.0 < 256 && n + W <= new.len() {
            if let Some(v) = index.get(&key(&new[n..])) {
                for &o in v {
                    let l = run(o as usize, n);
                    if l > best.0 + 8 {
                        best = (l, o as usize);
                    }
                }
            }
        }
        if best.0 < W {
            n += 1;
            continue;
        }
        let (mut l, mut o) = best;
        while n > from && o > 0 && old[o - 1] == new[n - 1] {
            n -= 1;
            o -= 1;
            l += 1;
        }
        put(&mut ops, (n - from) as u64);
        lits.extend_from_slice(&new[from..n]);
        // relative to where the original would go on: small numbers
        let d = o as i64 - (follow + n - from) as i64;
        put(&mut ops, ((d << 1) ^ (d >> 63)) as u64);
        put(&mut ops, l as u64);
        n += l;
        from = n;
        follow = o + l;
    }
    put(&mut ops, (new.len() - from) as u64);
    lits.extend_from_slice(&new[from..]);
    let mut out = Vec::new();
    put(&mut out, new.len() as u64);
    put(&mut out, ops.len() as u64);
    out.extend_from_slice(&ops);
    out.extend_from_slice(&lits);
    out
}

fn patch(old: &[u8], d: &[u8]) -> Result<Vec<u8>> {
    let mut at = 0;
    let size = get(d, &mut at)? as usize;
    let nops = get(d, &mut at)? as usize;
    ensure!(at + nops <= d.len() && size < 1 << 30, "differences cut short");
    let (ops, mut lits) = (&d[at..at + nops], &d[at + nops..]);
    let (mut p, mut follow, mut out) = (0usize, 0usize, Vec::with_capacity(size));
    loop {
        let n = get(ops, &mut p)? as usize;
        ensure!(n <= lits.len(), "differences cut short");
        out.extend_from_slice(&lits[..n]);
        lits = &lits[n..];
        if p >= ops.len() {
            break;
        }
        let z = get(ops, &mut p)?;
        let delta = (z >> 1) as i64 ^ -((z & 1) as i64);
        let o = usize::try_from((follow + n) as i64 + delta).context("bad place")?;
        let l = get(ops, &mut p)? as usize;
        out.extend_from_slice(old.get(o..o.checked_add(l).context("bad place")?).context("bad place")?);
        follow = o + l;
    }
    ensure!(out.len() == size && lits.is_empty(), "differences do not add up");
    Ok(out)
}

// ---- one .carpatch (same making as addon.exe) ----

struct Item {
    name: String,
    bytes: Vec<u8>,
    virt: Option<u64>,
}

fn descend(exe: &Exe, top: Archive, nested: &[String]) -> Result<Archive> {
    let mut a = top;
    for n in nested {
        let e = find(exe, &a, n)?.clone();
        a = a.nested(exe, &e, n)?;
    }
    Ok(a)
}
/// name and type of an entry; a type without extension (text tables) is the one of the only entry of that name
fn named(exe: &Exe, a: &Archive, n: &str) -> (u64, Option<u8>, Option<u32>) {
    let (name, mut ty, h32) = naming(exe, n);
    if ty.is_none() {
        let mut m = a.entries.iter().filter(|e| e.name == name);
        if let (Some(e), None) = (m.next(), m.next()) {
            ty = e.ty;
        }
    }
    (name, ty, h32)
}
fn find<'a>(exe: &Exe, a: &'a Archive, n: &str) -> Result<&'a Entry> {
    let (name, ty, _) = named(exe, a, n);
    a.entries.iter().find(|e| e.name == name && e.ty == ty).with_context(|| format!("{}: {n} introuvable / not found", a.label))
}
fn nested_of(p: &Value) -> Vec<String> {
    p["nested"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

type Part = (u64, Vec<u8>, Vec<u8>, Vec<u64>); // where, original bytes, new bytes, reads it answers (none: all)

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // V3 is constructed by the native wrapper.
enum PatchFormat {
    V2,
    V3,
}

/// A part written over its original answers every read; next to a part that grew over it, only its own.
fn keep_apart(parts: &mut [Part]) {
    let spans: Vec<(u64, u64, u64)> = parts.iter().map(|p| (p.0, p.1.len() as u64, p.2.len() as u64)).collect();
    for i in 1..parts.len() {
        let (o, old, _) = spans[i];
        if parts[i].3.is_empty() && spans.iter().enumerate().any(|(j, q)| j != i && q.0 < o + old && o < q.0 + q.2) {
            parts[i].3.push(o);
        }
    }
    parts[1..].sort_by_key(|p| p.0);
}

/// Joins close parts into one (the loader takes 1024 in all), never across the start of another entry's data.
fn join_close(a: &Archive, file: &FileSource, parts: Vec<Part>) -> Result<Vec<Part>> {
    let mut starts: Vec<u64> = a.entries.iter().map(|e| a.base + e.offset).collect();
    starts.sort_unstable();
    let mut out: Vec<Part> = Vec::new();
    let mut last = 0; // where the last part joined in out.last() began
    for p in parts {
        if out.len() > 1 {
            let q = out.last_mut().unwrap();
            let end = q.0 + q.1.len() as u64;
            let stop = starts.get(starts.partition_point(|s| *s <= last)).copied().unwrap_or(u64::MAX).min(p.0);
            let new_end = q.0 + q.2.len() as u64;
            if p.0 >= end && p.0 - end < 300_000 && new_end <= stop && q.1.len() > 16 && p.1.len() > 16 {
                q.1.extend(file.read_at(end, (p.0 - end) as usize)?);
                q.2.extend(file.read_at(new_end, (p.0 - new_end) as usize)?);
                if q.3.is_empty() {
                    q.3.push(q.0);
                }
                last = p.0;
                q.3.extend(if p.3.is_empty() { vec![p.0] } else { p.3 });
                q.1.extend(p.1);
                q.2.extend(p.2);
                continue;
            }
        }
        last = p.0;
        out.push(p);
    }
    Ok(out)
}

fn carpatch_header(size: u64, flags: u32, parts: u32, format: PatchFormat) -> Vec<u8> {
    let mut f = b"CARPATCH".to_vec();
    let version = match format {
        PatchFormat::V2 => 2,
        PatchFormat::V3 => 3,
    };
    for v in [version, flags, parts, 0] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(&size.to_le_bytes());
    f
}

fn append_carpatch_part(
    f: &mut Vec<u8>,
    at: u64,
    old: &[u8],
    new: &[u8],
    starts: &[u64],
    format: PatchFormat,
) {
    for v in [at, old.len() as u64, new.len() as u64] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(&(starts.len() as u32).to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    for s in starts {
        f.extend_from_slice(&s.to_le_bytes());
    }
    match format {
        PatchFormat::V2 => f.extend_from_slice(old),
        PatchFormat::V3 => f.extend_from_slice(&Sha256::digest(old)),
    }
    f.extend_from_slice(new);
}

fn carpatch(exe: &Exe, archive: &Path, a: &Archive, items: Vec<Item>, join: bool) -> Result<Vec<u8>> {
    carpatch_with_format(exe, archive, a, items, join, PatchFormat::V2)
}

fn carpatch_with_format(
    exe: &Exe,
    archive: &Path,
    a: &Archive,
    items: Vec<Item>,
    join: bool,
    format: PatchFormat,
) -> Result<Vec<u8>> {
    let size = std::fs::metadata(archive)?.len();
    let changes = items
        .into_iter()
        .map(|i| {
            let (n, ty, h32) = named(exe, a, &i.name);
            InPlace { change: Change { name: n, hash32: h32, ty, bytes: i.bytes, raw: false }, like: None, virt: i.virt }
        })
        .collect();
    let (toc, placed) = plan_in_place(exe, a, changes)?;
    let file = FileSource(archive.to_path_buf());
    let mut parts: Vec<Part> = vec![(a.base, file.read_at(a.base, toc.len())?, toc, vec![])];
    for p in placed {
        let at = a.base + p.offset;
        match p.old_stored {
            Some(o) if p.stored.len() as u64 <= o => {
                let mut new = p.stored;
                new.resize(o as usize, 0);
                parts.push((at, file.read_at(at, o as usize)?, new, vec![]));
            }
            old => {
                let o = old.unwrap_or(16) as usize;
                parts.push((at, file.read_at(at, o)?, p.stored, p.starts.iter().map(|s| at + s).collect()));
            }
        }
        let l = parts.last().unwrap();
        ensure!(l.0 + l.2.len() as u64 <= a.base + a.len && l.3.len() <= 4096, "a part does not fit its archive");
    }
    keep_apart(&mut parts);
    if join {
        parts = join_close(a, &file, parts)?;
    }
    for w in parts[1..].windows(2) {
        ensure!(w[0].0 + w[0].1.len() as u64 <= w[1].0, "two parts cover the same place");
    }
    ensure!(parts.iter().all(|p| p.3.len() <= 4096), "too many reads for one part");
    let mut f = carpatch_header(size, 1, parts.len() as u32, format);
    for (at, old, new, starts) in &parts {
        append_carpatch_part(&mut f, *at, old, new, starts, format);
    }
    Ok(f)
}

// ---- pictures: replaced where they stand, same length ----

/// The places (where, length) and, one after the other, the new bytes mixed with the game's own (xor).
fn raw_carpatch(archive: &Path, places: &[(u64, usize)], mixed: &[u8]) -> Result<Vec<u8>> {
    raw_carpatch_with_format(archive, places, mixed, PatchFormat::V2)
}

fn raw_carpatch_with_format(
    archive: &Path,
    places: &[(u64, usize)],
    mixed: &[u8],
    format: PatchFormat,
) -> Result<Vec<u8>> {
    let size = std::fs::metadata(archive)?.len();
    let file = FileSource(archive.to_path_buf());
    let mut f = carpatch_header(size, 0, places.len() as u32, format);
    let (mut used, mut end) = (0usize, 0u64);
    for &(at, len) in places {
        ensure!(len > 0 && at >= end && at.checked_add(len as u64).is_some_and(|e| e <= size), "bad place");
        end = at + len as u64;
        let old = file.read_at(at, len)?;
        let m = used.checked_add(len).and_then(|e| mixed.get(used..e)).context("pictures cut short")?;
        used += len;
        let new: Vec<u8> = old.iter().zip(m).map(|(a, b)| a ^ b).collect();
        append_carpatch_part(&mut f, at, &old, &new, &[], format);
    }
    ensure!(used == mixed.len(), "pictures too long");
    Ok(f)
}

/// Reads such a patch back: its places and mixed bytes.
fn raw_parts(b: &[u8]) -> Result<(Vec<(u64, usize)>, Vec<u8>)> {
    ensure!(b.len() > 32 && &b[..8] == b"CARPATCH" && b[12..16] == [0; 4], "not a patch of pictures");
    let n = u32::from_le_bytes(b[16..20].try_into()?);
    let (mut at, mut places, mut mixed) = (32, Vec::new(), Vec::new());
    for _ in 0..n {
        let h = b.get(at..at + 32).context("patch cut short")?;
        let v = |i: usize| u64::from_le_bytes(h[i * 8..i * 8 + 8].try_into().unwrap());
        ensure!(v(1) == v(2) && v(3) == 0, "not replaced where it stands");
        let len = v(1) as usize;
        let d = b.get(at + 32..at + 32 + 2 * len).context("patch cut short")?;
        mixed.extend(d[..len].iter().zip(&d[len..]).map(|(a, b)| a ^ b));
        places.push((v(0), len));
        at += 32 + 2 * len;
    }
    ensure!(at == b.len(), "patch too long");
    Ok((places, mixed))
}

// ---- author ----

fn make(game: &Path, out: &Path, plans: &[String]) -> Result<()> {
    let exe = Exe::load(&game.join("game_scarlett_master.exe"))?;
    let (mut blob, mut list) = (Vec::new(), Vec::new());
    for pp in plans {
        let pp = Path::new(pp);
        let dir = pp.parent().unwrap_or(Path::new("."));
        let plan: Value = serde_json::from_slice(&std::fs::read(pp)?)?;
        let archive = game.join(text(&plan, "archive")?);
        if let Some(r) = plan["raw"].as_str() {
            let c = std::fs::read(dir.join(r))?;
            let (places, mixed) = raw_parts(&c)?;
            ensure!(raw_carpatch(&archive, &places, &mixed)? == c, "{r}: the differences do not give the patch back");
            let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
            z.write_all(&mixed)?;
            let z = z.finish()?;
            println!("{}: {} places, {} -> {} bytes", text(&plan, "out")?, places.len(), c.len(), z.len());
            list.push(json!({"archive": plan["archive"], "size": std::fs::metadata(&archive)?.len(), "out": plan["out"], "bytes": c.len(), "sha": sha(&c),
                "places": places, "entries": [{"at": blob.len(), "len": z.len()}]}));
            blob.extend_from_slice(&z);
            continue;
        }
        let a = descend(&exe, Archive::open(&exe, &archive)?, &nested_of(&plan))?;
        let (mut entries, mut items, at0) = (Vec::new(), Vec::new(), blob.len());
        for e in plan["entries"].as_array().context("no entries")? {
            let name = text(e, "name")?;
            ensure!(e["like"].is_null(), "{name}: added entries are not supported");
            let new = std::fs::read(dir.join(text(e, "file")?))?;
            let old = a.read(&exe, find(&exe, &a, name)?)?;
            let d = diff(&old, &new);
            ensure!(patch(&old, &d)? == new, "{name}: the differences do not give the file back");
            let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
            z.write_all(&d)?;
            let z = z.finish()?;
            entries.push(json!({"name": name, "virt": e["virt"], "at": blob.len(), "len": z.len(), "old": sha(&old), "new": sha(&new)}));
            blob.extend_from_slice(&z);
            items.push(Item { name: name.into(), bytes: new, virt: e["virt"].as_u64() });
        }
        let c = carpatch(&exe, &archive, &a, items, plan["join"] == true)?;
        println!("{}: {} entries, {} -> {} bytes", text(&plan, "out")?, entries.len(), c.len(), blob.len() - at0);
        list.push(json!({"archive": plan["archive"], "nested": plan["nested"], "size": std::fs::metadata(&archive)?.len(),
            "out": plan["out"], "join": plan["join"], "bytes": c.len(), "sha": sha(&c), "entries": entries}));
    }
    let head = serde_json::to_vec(&json!({ "patches": list }))?;
    let mut f = MAGIC.to_vec();
    f.extend_from_slice(&(head.len() as u64).to_le_bytes());
    f.extend_from_slice(&head);
    f.extend_from_slice(&blob);
    std::fs::write(out, f)?;
    println!("{}: {} bytes", out.display(), std::fs::metadata(out)?.len());
    Ok(())
}

// ---- player ----

struct Pack {
    head: Value,
    data: Vec<u8>,
    blob: usize,
}
fn open_pack(p: &Path) -> Result<Pack> {
    let data = std::fs::read(p).with_context(|| format!("{} : introuvable, dezippe tout le dossier / unzip the whole folder", p.display()))?;
    ensure!(data.len() > 16 && &data[..8] == MAGIC, "logos.pak : fichier abime / damaged file");
    let n = u64::from_le_bytes(data[8..16].try_into()?) as usize;
    let head = serde_json::from_slice(data.get(16..16usize.saturating_add(n)).context("logos.pak : fichier abime / damaged file")?)?;
    Ok(Pack { head, data, blob: 16 + n })
}
fn patches(p: &Pack) -> Result<&Vec<Value>> {
    p.head["patches"].as_array().context("logos.pak : fichier abime / damaged file")
}

const VERSION: &str = "ce n'est pas la version du jeu prevue (Xbox 1.0.2.1) / not the supported game version";

const NO_ROOM: &str = "ecriture impossible (il faut 3 Go libres) / cannot write (3 GB free needed)";

fn packed<'a>(pack: &'a Pack, e: &Value) -> Result<&'a [u8]> {
    let at = pack.blob + e["at"].as_u64().context("at")? as usize;
    pack.data.get(at..at + e["len"].as_u64().context("len")? as usize).context("logos.pak : fichier abime / damaged file")
}

fn check_game(game: &Path, pack: &Pack) -> Result<()> {
    ensure!(game.join("game_scarlett_master.exe").is_file(), "{} : pas le dossier du jeu (game_scarlett_master.exe absent) / not the game folder", game.display());
    for p in patches(pack)? {
        let f = game.join(text(p, "archive")?);
        let n = std::fs::metadata(&f).with_context(|| format!("{} introuvable / not found", f.display()))?.len();
        ensure!(Some(n) == p["size"].as_u64(), "{} : {VERSION}", f.display());
    }
    Ok(())
}

fn build_all(game: &Path, pack: &Pack, to: &Path) -> Result<()> {
    build_all_with_format(game, pack, to, PatchFormat::V2)
}

fn build_all_with_format(game: &Path, pack: &Pack, to: &Path, format: PatchFormat) -> Result<()> {
    build_all_with_format_checked(game, pack, to, format, |_, _, _| Ok(()))
}

fn build_all_with_format_checked<F>(
    game: &Path,
    pack: &Pack,
    to: &Path,
    format: PatchFormat,
    mut before_v3_write: F,
) -> Result<()>
where
    F: FnMut(u64, u64, &str) -> Result<()>,
{
    let exe = Exe::load(&game.join("game_scarlett_master.exe"))?;
    let mut emitted = 0u64;
    let list = patches(pack)?;
    let mut write_patch = |out: &str, c: &[u8]| -> Result<()> {
        if format == PatchFormat::V3 {
            before_v3_write(emitted, c.len() as u64, out)?;
        }
        std::fs::write(to.join(out), c).with_context(|| format!("{out} : {NO_ROOM}"))?;
        emitted = emitted
            .checked_add(c.len() as u64)
            .context("patches are too large")?;
        Ok(())
    };
    for (k, p) in list.iter().enumerate() {
        let out = text(p, "out")?;
        ensure!(Path::new(out).components().count() == 1 && out.ends_with(".carpatch"), "logos.pak : nom refuse / bad name");
        println!("  [{}/{}] {out}", k + 1, list.len());
        let archive = game.join(text(p, "archive")?);
        if !p["places"].is_null() {
            let places: Vec<(u64, usize)> = serde_json::from_value(p["places"].clone())?;
            let mut d = Vec::new();
            ZlibDecoder::new(packed(pack, &p["entries"][0])?).read_to_end(&mut d)?;
            if format == PatchFormat::V3 {
                let expected_v2 = raw_carpatch_with_format(&archive, &places, &d, PatchFormat::V2)?;
                ensure!(sha(&expected_v2) == text(p, "sha")?, "{out} : {VERSION}");
            }
            let c = raw_carpatch_with_format(&archive, &places, &d, format)?;
            if format == PatchFormat::V2 {
                ensure!(sha(&c) == text(p, "sha")?, "{out} : {VERSION}");
            }
            write_patch(out, &c)?;
            continue;
        }
        let a = descend(&exe, Archive::open(&exe, &archive)?, &nested_of(p))?;
        let mut items = Vec::new();
        for e in p["entries"].as_array().context("no entries")? {
            let name = text(e, "name")?;
            let old = a.read(&exe, find(&exe, &a, name)?)?;
            ensure!(sha(&old) == text(e, "old")?, "{name} : {VERSION}");
            let mut d = Vec::new();
            ZlibDecoder::new(packed(pack, e)?).read_to_end(&mut d)?;
            let new = patch(&old, &d)?;
            ensure!(sha(&new) == text(e, "new")?, "{name} : resultat inattendu / unexpected result");
            items.push(Item { name: name.into(), bytes: new, virt: e["virt"].as_u64() });
        }
        let c = carpatch_with_format(&exe, &archive, &a, items, p["join"] == true, format)?;
        if format == PatchFormat::V2 {
            ensure!(
                sha(&c) == text(p, "sha")?,
                "{out} : resultat inattendu / unexpected result"
            );
        }
        write_patch(out, &c)?;
    }
    Ok(())
}

fn ask(q: &str) -> Result<String> {
    print!("{q}\n> ");
    std::io::stdout().flush()?;
    let mut s = String::new();
    ensure!(std::io::stdin().read_line(&mut s)? > 0, "pas de reponse / no answer");
    Ok(s.trim().trim_matches('"').trim().to_string())
}
fn yes(q: &str) -> Result<bool> {
    Ok(matches!(ask(q)?.to_lowercase().as_str(), "o" | "oui" | "y" | "yes"))
}

fn mods_folder(given: Option<String>) -> Result<PathBuf> {
    let m = match given {
        Some(m) => PathBuf::from(m),
        None => {
            let found: Vec<PathBuf> = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("VIctorySuspect").join("mods")).into_iter().filter(|p| p.is_dir()).collect();
            match found.first() {
                Some(p) if yes(&format!("\nDossier mods trouve : {}\nL'utiliser ? / Use this mods folder? (o/n, y/n)", p.display()))? => p.clone(),
                _ => PathBuf::from(ask("\nColle le chemin de ton dossier mods / Paste the path of your mods folder:")?),
            }
        }
    };
    ensure!(m.is_dir(), "{} : ce dossier n'existe pas / no such folder", m.display());
    Ok(m)
}

fn not_running() -> Result<()> {
    if cfg!(feature = "essai") {
        return Ok(());
    }
    let o = std::process::Command::new("tasklist").args(["/fo", "csv", "/nh"]).output().context("tasklist")?;
    for l in String::from_utf8_lossy(&o.stdout).to_lowercase().lines() {
        let n = l.trim_start_matches('"');
        if ["vodka", "victory", "larp"].iter().any(|p| n.starts_with(p)) {
            bail!("ferme le jeu et son lanceur, puis recommence / close the game and its launcher, then retry ({})", n.split('"').next().unwrap_or(""));
        }
    }
    Ok(())
}

/// Puts back what `save` holds and takes away the files it lists as ours.
fn undo(mods: &Path) -> Result<bool> {
    let car = mods.join("carswap");
    let save = car.join(SAVE);
    let lp = save.join("liste.json");
    if !lp.is_file() {
        return Ok(false);
    }
    let list: Value = serde_json::from_slice(&std::fs::read(&lp)?)?;
    let files = list["files"].as_array().context("liste.json")?;
    let place = |n: &str| if n == DLL { mods.join(n) } else { car.join(n) };
    for f in files {
        let n = text(f, "name")?;
        ensure!(Path::new(n).components().count() == 1 && (n == DLL || n.ends_with(".carpatch")), "liste.json");
        if f["saved"].as_bool() == Some(true) {
            ensure!(save.join(n).is_file() || !place(n).is_file() || sha_file(&place(n))? != text(f, "sha")?, "{n} : sauvegarde absente / backup missing");
        }
    }
    for f in files {
        let (n, saved) = (text(f, "name")?, f["saved"].as_bool() == Some(true));
        let p = place(n);
        // a file that someone changed since is not ours any more
        if p.is_file() && sha_file(&p)? != text(f, "sha")? {
            if !saved || save.join(n).is_file() {
                println!("  {n} : modifie depuis, laisse tel quel / changed since, left alone");
            }
            continue;
        }
        if saved && save.join(n).is_file() {
            if p.is_file() {
                std::fs::remove_file(&p)?;
            }
            std::fs::rename(save.join(n), &p)?;
        } else if p.is_file() {
            std::fs::remove_file(&p)?;
        }
    }
    std::fs::remove_file(&lp)?;
    let _ = std::fs::remove_dir(&save); // only when empty
    let _ = std::fs::remove_dir(&car);
    Ok(true)
}

fn install(game: Option<String>, mods: Option<String>, sure: bool) -> Result<()> {
    let here = std::env::current_exe()?.parent().context("no folder")?.to_path_buf();
    let pack = open_pack(&here.join("logos.pak"))?;
    let dll = here.join(DLL);
    ensure!(dll.is_file(), "{DLL} absent : dezippe tout le dossier / unzip the whole folder");
    let game = PathBuf::from(match game {
        Some(g) => g,
        None => ask("Colle le chemin du dossier du jeu (celui de game_scarlett_master.exe) /\nPaste the path of the game folder (the one with game_scarlett_master.exe):")?,
    });
    check_game(&game, &pack)?;
    let mods = mods_folder(mods)?;
    not_running()?;
    let car = mods.join("carswap");
    let ours: Vec<&str> = patches(&pack)?.iter().map(|p| text(p, "out")).collect::<Result<_>>()?;
    let mut others = Vec::new();
    if car.is_dir() {
        for e in std::fs::read_dir(&car)? {
            let n = e?.file_name().to_string_lossy().into_owned();
            if n.to_lowercase().ends_with(".carpatch") && !ours.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
                others.push(n);
            }
        }
    }
    if !others.is_empty() {
        println!("\nATTENTION : d'autres patchs carswap sont deja la : {}\nS'ils touchent les memes voitures, une partie des logos ou de ces mods ne marchera pas.\nWARNING: other carswap patches are already there; those changing the same cars will conflict.", others.join(", "));
        ensure!(sure || yes("Continuer ? / Continue? (o/n, y/n)")?, "annule / cancelled");
    }
    println!("\nFabrication a partir de ton jeu, quelques minutes (3 Go libres necessaires) /\nBuilding from your game, a few minutes (3 GB free needed)...");
    let temp = car.join(TEMP);
    std::fs::create_dir_all(&temp)?;
    let r = build_all(&game, &pack, &temp).and_then(|_| {
        std::fs::copy(&dll, temp.join(DLL))?;
        not_running()?;
        undo(&mods)?; // a former install of this mod: back to what was there before it
        let save = car.join(SAVE);
        std::fs::create_dir_all(&save)?;
        let mut files = Vec::new();
        let names: Vec<&str> = ours.iter().copied().chain([DLL]).collect();
        let place = |n: &str| if n == DLL { mods.join(n) } else { car.join(n) };
        for n in &names {
            files.push(json!({"name": n, "sha": sha_file(&temp.join(n))?, "saved": place(n).is_file()}));
        }
        std::fs::write(save.join("liste.json"), serde_json::to_vec_pretty(&json!({ "files": files }))?)?;
        for n in &names {
            if place(n).is_file() {
                std::fs::rename(place(n), save.join(n))?;
            }
            std::fs::rename(temp.join(n), place(n))?;
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&temp);
    if r.is_err() {
        let _ = std::fs::remove_dir(&car); // only when empty
    }
    r?;
    println!("\nInstalle dans / Installed in {}\nPour enlever : Desinstaller.bat / To remove: Desinstaller.bat", mods.display());
    Ok(())
}

fn run(args: Vec<String>) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("--fabriquer") => {
            ensure!(args.len() > 3, "--fabriquer <game> <logos.pak> <plan.json>...");
            return make(Path::new(&args[1]), Path::new(&args[2]), &args[3..]);
        }
        Some("--exporter") => {
            ensure!(args.len() == 4, "--exporter <game> <logos.pak> <folder>");
            let pack = open_pack(Path::new(&args[2]))?;
            check_game(Path::new(&args[1]), &pack)?;
            return build_all(Path::new(&args[1]), &pack, Path::new(&args[3]));
        }
        _ => {}
    }
    let (mut game, mut mods, mut back, mut sure) = (None, None, false, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--jeu" => game = Some(it.next().context("--jeu <folder>")?),
            "--mods" => mods = Some(it.next().context("--mods <folder>")?),
            "--retour" => back = true,
            "--oui" => sure = true,
            _ => bail!("option inconnue / unknown option: {a}"),
        }
    }
    if back {
        let mods = mods_folder(mods)?;
        not_running()?;
        ensure!(undo(&mods)?, "ce mod n'est pas installe la / this mod is not installed there");
        println!("\nEnleve, tout est comme avant / Removed, everything is as before");
        return Ok(());
    }
    install(game, mods, sure)
}

fn main() {
    println!("Vrais logos pour les voitures / Real car logos - {}\n", env!("CARGO_PKG_VERSION").trim_end_matches(".0"));
    if let Err(e) = run(std::env::args().skip(1).collect()) {
        println!("\nERREUR / ERROR: {e:#}");
        std::process::exit(1);
    }
}
