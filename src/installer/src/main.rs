//! logos-installer: rebuilds the logo patches from the player's own copy of the game.
//! The package (logos.pak) holds only differences: nothing in it can be used without the game's files.
//!
//!   logos-installer [--game <folder>] [--mods <folder>] [--yes]    install (asks for what is missing)
//!   logos-installer --undo [--mods <folder>]                       undo
//!   logos-installer --fabriquer <game> <logos.pak> <plan.json>...  author: makes the package
//!   logos-installer --exporter <game> <logos.pak> <folder>         author: only builds the patches
//! (--jeu, --oui and --retour, the names of before 2.2, still work.)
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
const CNF: &str = "cnf.exe";
const CACHE: &str = "CNF keeps pictures it has already shown: open its settings, System tab, and empty its caches,\nor old brands can stay on screen.";
mod product; // what differs between Real Car Logos and Welcome to Miami
use product::{NAME, NEEDS, NO_ROOM, PAK, SAVE, TEMP, THINGS};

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
/// Archive paths in the plans may use Windows separators; '/' works on every platform.
fn game_path(game: &Path, rel: &str) -> PathBuf {
    game.join(rel.replace('\\', "/"))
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
    a.entries.iter().find(|e| e.name == name && e.ty == ty).with_context(|| format!("{}: {n} not found", a.label))
}
fn nested_of(p: &Value) -> Vec<String> {
    p["nested"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

type Part = (u64, Vec<u8>, Vec<u8>, Vec<u64>); // where, original bytes, new bytes, reads it answers (none: all)

/// Where the reads of each part begin: the entry, then each of its chunks (nothing for the table of contents).
/// A part written over its original answers every read; next to a part that grew over it, only its own.
/// The loader also gives a part to any read that begins inside the bytes it replaces: when a piece of a
/// neighbour that grew begins there, the part keeps only the bytes before it as replaced ones, so that
/// the neighbour's piece is not covered.
/// Gives back the reads of each part, in the new order of the parts.
fn keep_apart(parts: &mut Vec<Part>, own: Vec<Vec<u64>>) -> Result<Vec<Vec<u64>>> {
    let spans: Vec<(u64, u64, u64)> = parts.iter().map(|p| (p.0, p.1.len() as u64, p.2.len() as u64)).collect();
    for i in 1..parts.len() {
        let (o, old, _) = spans[i];
        if parts[i].3.is_empty() && spans.iter().enumerate().any(|(j, q)| j != i && q.0 < o + old && o < q.0 + q.2) {
            parts[i].3 = own[i].clone();
        }
        let inside = own.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, s)| s).filter(|s| **s > o && **s < o + old).min();
        if let Some(s) = inside {
            parts[i].3 = own[i].clone();
            parts[i].1.truncate((s - o).max(16) as usize);
        }
    }
    let mut all: Vec<(Part, Vec<u64>)> = std::mem::take(parts).into_iter().zip(own).collect();
    all[1..].sort_by_key(|p| p.0 .0);
    let own: Vec<Vec<u64>>;
    (*parts, own) = all.into_iter().unzip();
    check_reads(parts, &own, &(0..parts.len()).collect::<Vec<_>>())?;
    Ok(own)
}

/// Every read of every part (`own`; the part `home[i]` holds the reads `own[i]`), as the loader answers it: by its
/// part and by no other.
fn check_reads(parts: &[Part], own: &[Vec<u64>], home: &[usize]) -> Result<()> {
    let mut all: Vec<(u64, usize)> = own.iter().zip(home).flat_map(|(r, h)| r.iter().map(move |s| (*s, *h))).collect();
    all.sort_unstable();
    for (k, (at, i)) in all.iter().enumerate() {
        // up to the next read of the same part, or its end
        let end = all[k + 1..].iter().find(|x| x.1 == *i).map_or(parts[*i].0 + parts[*i].2.len() as u64, |x| x.0);
        let answers = |q: &Part| q.3.is_empty() || q.3.contains(at) || (q.1.len() > 16 && *at > q.0 && *at < q.0 + q.1.len() as u64);
        ensure!(answers(&parts[*i]), "a part does not answer one of its own reads");
        for (j, q) in parts.iter().enumerate() {
            ensure!(j == *i || q.0 >= end || q.0 + q.2.len() as u64 <= *at || !answers(q), "a part covers a read of its neighbour");
        }
    }
    Ok(())
}

/// Joins close parts into one (the loader takes 1024 in all), never across the start of another entry's data,
/// nor over a read (`own`) of a part that stays outside: the loader would give it the joined part.
fn join_close(a: &Archive, file: &FileSource, parts: Vec<Part>, own: &[Vec<u64>]) -> Result<Vec<Part>> {
    let mut starts: Vec<u64> = a.entries.iter().map(|e| a.base + e.offset).collect();
    starts.sort_unstable();
    let mut out: Vec<Part> = Vec::new();
    let mut home: Vec<usize> = Vec::new();
    let mut last = 0; // where the last part joined in out.last() began
    for (i, p) in parts.into_iter().enumerate() {
        if out.len() > 1 {
            let n = out.len() - 1;
            let q = out.last_mut().unwrap();
            let to = p.0 + p.1.len() as u64;
            let crossed = own.iter().enumerate().any(|(k, r)| k != i && home.get(k) != Some(&n) && r.iter().any(|s| *s > q.0 && *s < to));
            let end = q.0 + q.1.len() as u64;
            let stop = starts.get(starts.partition_point(|s| *s <= last)).copied().unwrap_or(u64::MAX).min(p.0);
            let new_end = q.0 + q.2.len() as u64;
            if !crossed && p.0 >= end && p.0 - end < 300_000 && new_end <= stop && q.1.len() > 16 && p.1.len() > 16 {
                q.1.extend(file.read_at(end, (p.0 - end) as usize)?);
                q.2.extend(file.read_at(new_end, (p.0 - new_end) as usize)?);
                if q.3.is_empty() {
                    q.3.push(q.0);
                }
                last = p.0;
                q.3.extend(if p.3.is_empty() { vec![p.0] } else { p.3 });
                q.1.extend(p.1);
                q.2.extend(p.2);
                home.push(n);
                continue;
            }
        }
        last = p.0;
        home.push(out.len());
        out.push(p);
    }
    check_reads(&out, own, &home)?;
    Ok(out)
}

fn carpatch(exe: &Exe, archive: &Path, a: &Archive, items: Vec<Item>, join: bool) -> Result<Vec<u8>> {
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
    let mut own: Vec<Vec<u64>> = vec![vec![]];
    for p in placed {
        let at = a.base + p.offset;
        own.push(p.starts.iter().map(|s| at + s).collect());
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
    let own = keep_apart(&mut parts, own)?;
    if join {
        parts = join_close(a, &file, parts, &own)?;
    }
    for w in parts[1..].windows(2) {
        ensure!(w[0].0 + w[0].1.len() as u64 <= w[1].0, "two parts cover the same place");
    }
    ensure!(parts.iter().all(|p| p.3.len() <= 4096), "too many reads for one part");
    let mut f = Vec::new();
    f.extend_from_slice(b"CARPATCH");
    for v in [2u32, 1, parts.len() as u32, 0] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(&size.to_le_bytes());
    for (at, old, new, starts) in &parts {
        for v in [*at, old.len() as u64, new.len() as u64] {
            f.extend_from_slice(&v.to_le_bytes());
        }
        f.extend_from_slice(&(starts.len() as u32).to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        for s in starts {
            f.extend_from_slice(&s.to_le_bytes());
        }
        f.extend_from_slice(old);
        f.extend_from_slice(new);
    }
    Ok(f)
}

// ---- pictures: replaced where they stand, same length ----

/// The places (where, length) and, one after the other, the new bytes mixed with the game's own (xor).
fn raw_carpatch(archive: &Path, flag: u32, places: &[(u64, usize)], mixed: &[u8]) -> Result<Vec<u8>> {
    let size = std::fs::metadata(archive)?.len();
    let file = FileSource(archive.to_path_buf());
    let mut f = b"CARPATCH".to_vec();
    for v in [2u32, flag, places.len() as u32, 0] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(&size.to_le_bytes());
    let (mut used, mut end) = (0usize, 0u64);
    for &(at, len) in places {
        ensure!(len > 0 && at >= end && at.checked_add(len as u64).is_some_and(|e| e <= size), "bad place");
        end = at + len as u64;
        let old = file.read_at(at, len)?;
        let m = used.checked_add(len).and_then(|e| mixed.get(used..e)).context("pictures cut short")?;
        used += len;
        for v in [at, len as u64, len as u64, 0] {
            f.extend_from_slice(&v.to_le_bytes());
        }
        f.extend_from_slice(&old);
        f.extend(old.iter().zip(m).map(|(a, b)| a ^ b));
    }
    ensure!(used == mixed.len(), "pictures too long");
    Ok(f)
}

/// A short mark of what the game holds at each place.
fn place_marks(archive: &Path, places: &[(u64, usize)]) -> Result<Vec<String>> {
    let file = FileSource(archive.to_path_buf());
    places.iter().map(|&(at, len)| Ok(sha(&file.read_at(at, len)?)[..16].to_string())).collect()
}

/// Reads such a patch back: its places and mixed bytes.
fn raw_parts(b: &[u8]) -> Result<(u32, Vec<(u64, usize)>, Vec<u8>)> {
    ensure!(b.len() > 32 && &b[..8] == b"CARPATCH" && b[8..12] == [2, 0, 0, 0], "not a patch of pictures");
    let flag = u32::from_le_bytes(b[12..16].try_into()?);
    ensure!(flag <= 1, "not a patch of pictures");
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
    Ok((flag, places, mixed))
}

// ---- author ----

fn make(game: &Path, out: &Path, plans: &[String]) -> Result<()> {
    let exe = Exe::load(&game.join("game_scarlett_master.exe"))?;
    let (mut blob, mut list) = (Vec::new(), Vec::new());
    for pp in plans {
        let pp = Path::new(pp);
        let dir = pp.parent().unwrap_or(Path::new("."));
        let plan: Value = serde_json::from_slice(&std::fs::read(pp)?)?;
        let archive = game_path(game, text(&plan, "archive")?);
        if let Some(r) = plan["raw"].as_str() {
            let c = std::fs::read(dir.join(r))?;
            let (flag, places, mixed) = raw_parts(&c)?;
            ensure!(raw_carpatch(&archive, flag, &places, &mixed)? == c, "{r}: the differences do not give the patch back");
            let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
            z.write_all(&mixed)?;
            let z = z.finish()?;
            println!("{}: {} places, {} -> {} bytes", text(&plan, "out")?, places.len(), c.len(), z.len());
            list.push(json!({"archive": plan["archive"], "size": std::fs::metadata(&archive)?.len(), "out": plan["out"], "bytes": c.len(), "sha": sha(&c),
                "flag": flag, "places": places, "olds": place_marks(&archive, &places)?, "entries": [{"at": blob.len(), "len": z.len()}]}));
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
    let data = std::fs::read(p).with_context(|| format!("{}: not found, unzip the whole folder", p.display()))?;
    ensure!(data.len() > 16 && &data[..8] == MAGIC, "the .pak file: damaged file, download the zip again");
    let n = u64::from_le_bytes(data[8..16].try_into()?) as usize;
    let head = serde_json::from_slice(data.get(16..16usize.saturating_add(n)).context("the .pak file: damaged file, download the zip again")?)?;
    Ok(Pack { head, data, blob: 16 + n })
}
fn patches(p: &Pack) -> Result<&Vec<Value>> {
    p.head["patches"].as_array().context("the .pak file: damaged file, download the zip again")
}


fn packed<'a>(pack: &'a Pack, e: &Value) -> Result<&'a [u8]> {
    let at = pack.blob + e["at"].as_u64().context("at")? as usize;
    pack.data.get(at..at + e["len"].as_u64().context("len")? as usize).context("the .pak file: damaged file, download the zip again")
}

/// The game's folder; the archives whose size is not the expected one (or that are missing).
fn check_game(game: &Path, pack: &Pack) -> Result<Vec<String>> {
    ensure!(game.join("game_scarlett_master.exe").is_file(), "{}: not the game folder (no game_scarlett_master.exe in it)", game.display());
    let mut odd: Vec<String> = Vec::new();
    for p in patches(pack)? {
        let n = text(p, "archive")?;
        let what = match std::fs::metadata(game_path(game, n)) {
            Ok(m) if Some(m.len()) == p["size"].as_u64() => continue,
            Ok(m) => format!("{n}: {} bytes, {} expected", m.len(), p["size"]),
            Err(_) => format!("{n}: not found"),
        };
        if !odd.contains(&what) {
            odd.push(what);
        }
    }
    Ok(odd)
}

/// Builds one patch. Not the expected game files: an error, or with `loose` what still matches (None: nothing does).
/// The offsets, sizes and original bytes always come from the player's own archive, so what is built fits it.
fn build_one(exe: &Exe, game: &Path, pack: &Pack, p: &Value, loose: bool, left: &mut Vec<String>) -> Result<Option<Vec<u8>>> {
    let out = text(p, "out")?;
    let archive = game_path(game, text(p, "archive")?);
    if !p["places"].is_null() {
        let mut places: Vec<(u64, usize)> = serde_json::from_value(p["places"].clone())?;
        let mut d = Vec::new();
        ZlibDecoder::new(packed(pack, &p["entries"][0])?).read_to_end(&mut d)?;
        if loose {
            let size = std::fs::metadata(&archive)?.len();
            let marks: Vec<String> = serde_json::from_value(p["olds"].clone())?;
            ensure!(marks.len() == places.len(), "the .pak file: damaged file, download the zip again");
            let (mut kept, mut mixed, mut used) = (Vec::new(), Vec::new(), 0);
            for (&(at, len), mark) in places.iter().zip(&marks) {
                let m = d.get(used..used + len).context("pictures cut short")?;
                used += len;
                if at + len as u64 <= size && place_marks(&archive, &[(at, len)])?[0] == *mark {
                    kept.push((at, len));
                    mixed.extend_from_slice(m);
                }
            }
            if kept.len() < places.len() {
                left.push(format!("{out}: {} of {} pictures", places.len() - kept.len(), places.len()));
            }
            if kept.is_empty() {
                return Ok(None);
            }
            (places, d) = (kept, mixed);
        }
        let flag = p["flag"].as_u64().unwrap_or(0) as u32;
        ensure!(flag <= 1, "the .pak file: damaged file, download the zip again");
        let c = raw_carpatch(&archive, flag, &places, &d)?;
        ensure!(loose || sha(&c) == text(p, "sha")?, "not the expected game files");
        return Ok(Some(c));
    }
    let a = descend(exe, Archive::open(exe, &archive)?, &nested_of(p))?;
    let (mut items, mut other) = (Vec::new(), 0);
    let entries = p["entries"].as_array().context("no entries")?;
    for e in entries {
        let name = text(e, "name")?;
        let old = find(exe, &a, name).and_then(|x| a.read(exe, x));
        let known = matches!(&old, Ok(b) if sha(b) == text(e, "old")?);
        if !known {
            ensure!(loose, "{name}: {}", old.err().map_or("not the expected game file".to_string(), |x| format!("{x:#}")));
            other += 1;
            continue;
        }
        let mut d = Vec::new();
        ZlibDecoder::new(packed(pack, e)?).read_to_end(&mut d)?;
        let new = patch(&old?, &d)?;
        ensure!(sha(&new) == text(e, "new")?, "{name}: unexpected result");
        items.push(Item { name: name.into(), bytes: new, virt: e["virt"].as_u64() });
    }
    if other > 0 {
        left.push(format!("{out}: {other} of {} files", entries.len()));
    }
    if items.is_empty() {
        return Ok(None);
    }
    let c = carpatch(exe, &archive, &a, items, p["join"] == true)?;
    ensure!(loose || sha(&c) == text(p, "sha")?, "unexpected result");
    Ok(Some(c))
}

/// Builds every patch in `to`; the names of those made. `go_on` is asked once, at the first game file that is not the
/// expected one: no stops everything, yes leaves out what does not match.
fn build_all(game: &Path, pack: &Pack, to: &Path, mut loose: bool, go_on: &dyn Fn(&str) -> Result<bool>) -> Result<(Vec<String>, Vec<String>)> {
    let exe = Exe::load(&game.join("game_scarlett_master.exe"))?;
    let list = patches(pack)?;
    let (mut made, mut left) = (Vec::new(), Vec::new());
    for (k, p) in list.iter().enumerate() {
        let out = text(p, "out")?;
        ensure!(Path::new(out).components().count() == 1 && out.ends_with(".carpatch"), "the .pak file: bad name");
        println!("  [{}/{}] {out}", k + 1, list.len());
        // read again before giving up: an unstable computer fails at random
        let mut r = build_one(&exe, game, pack, p, false, &mut left);
        for _ in 0..2 {
            if r.is_ok() {
                break;
            }
            r = build_one(&exe, game, pack, p, false, &mut left);
        }
        if let Err(e) = r {
            if !loose {
                ensure!(go_on(&format!("{out}: {e:#}"))?, "cancelled, nothing was changed");
                loose = true;
            }
            r = build_one(&exe, game, pack, p, true, &mut left);
        }
        match r {
            Ok(Some(c)) => {
                std::fs::write(to.join(out), &c).with_context(|| format!("{out}: {NO_ROOM}"))?;
                made.push(out.to_string());
            }
            Ok(None) => {}
            Err(e) => left.push(format!("{out}: all of it ({e:#})")),
        }
    }
    ensure!(!made.is_empty(), "none of the game's files match: this mod is made for the Xbox version 1.0.2.1");
    Ok((made, left))
}

fn ask(q: &str) -> Result<String> {
    print!("{q}\n> ");
    std::io::stdout().flush()?;
    let mut s = String::new();
    ensure!(std::io::stdin().read_line(&mut s)? > 0, "no answer");
    Ok(s.trim().trim_matches('"').trim().to_string())
}
fn yes(q: &str) -> Result<bool> {
    Ok(matches!(ask(q)?.to_lowercase().as_str(), "y" | "yes" | "o" | "oui"))
}

fn mods_folder(given: Option<String>) -> Result<PathBuf> {
    let m = match given {
        Some(m) => PathBuf::from(m),
        None => {
            let found: Vec<PathBuf> = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("VIctorySuspect").join("mods")).into_iter().filter(|p| p.is_dir()).collect();
            match found.first() {
                Some(p) if yes(&format!("\nMods folder found: {}\nUse it? (y/n)", p.display()))? => p.clone(),
                _ => PathBuf::from(ask("\nPaste the path of your mods folder:")?),
            }
        }
    };
    // CNF: its folder, its bin folder or cnf.exe itself may be given; mods are in bin\mods, which may not be there yet
    let at = if m.is_file() { m.parent().map(Path::to_path_buf).unwrap_or_default() } else { m.clone() };
    for bin in [at.join("bin"), at.clone()] {
        if bin.join(CNF).is_file() {
            let mods = bin.join("mods");
            std::fs::create_dir_all(&mods).with_context(|| format!("{}: cannot be made", mods.display()))?;
            return Ok(mods);
        }
    }
    ensure!(m.is_dir(), "{}: no such folder", m.display());
    // the launcher's own folder was given
    let inside = m.join("mods");
    if !m.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods")) && inside.is_dir() {
        return Ok(inside);
    }
    Ok(m)
}

/// The bin folder of CNF, when `mods` is its mods folder.
fn cnf_bin(mods: &Path) -> Option<&Path> {
    mods.parent().filter(|b| b.join(CNF).is_file())
}

#[cfg(windows)]
fn not_running(mods: &Path) -> Result<()> {
    if cfg!(feature = "essai") {
        return Ok(());
    }
    let o = std::process::Command::new("tasklist").args(["/fo", "csv", "/nh"]).output().context("tasklist")?;
    for l in String::from_utf8_lossy(&o.stdout).to_lowercase().lines() {
        let n = l.trim_start_matches('"');
        if ["vodka", "victory", "larp", "lmb", "beer", "hustler", "tequila", "bandaid", "darner", "suspect", "cnf"].iter().any(|p| n.starts_with(p)) {
            bail!("close the game and its launcher, then try again ({} is running)", n.split('"').next().unwrap_or(""));
        }
    }
    // whatever the launcher is called: a library in use cannot be opened for writing
    if let Err(e) = std::fs::OpenOptions::new().write(true).open(mods.join(DLL)) {
        ensure!(e.raw_os_error() != Some(32), "close the game and its launcher, then try again ({DLL} is in use)");
    }
    Ok(())
}

/// On Linux the installer is used non-interactively (--exporter / --fabriquer);
/// `tasklist` does not exist there and there is no Windows launcher to guard.
#[cfg(not(windows))]
fn not_running(_mods: &Path) -> Result<()> {
    Ok(())
}

/// The patches in the folder that are not in `ours`.
fn other_patches(car: &Path, ours: &[&str]) -> Result<Vec<String>> {
    let mut others = Vec::new();
    if car.is_dir() {
        for e in std::fs::read_dir(car)? {
            let n = e?.file_name().to_string_lossy().into_owned();
            if n.to_lowercase().ends_with(".carpatch") && !ours.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
                others.push(n);
            }
        }
    }
    Ok(others)
}

/// When a library was built (its PE header), 0 if it cannot be read.
fn built(p: &Path) -> u32 {
    let b = std::fs::read(p).unwrap_or_default();
    let u = |at: usize| b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()));
    u((u(0x3c) as usize).saturating_add(8).min(b.len()))
}
/// Is it the loader these mods share, of any version?
fn our_loader(p: &Path) -> bool {
    let mark: Vec<u8> = "carswap.log".encode_utf16().flat_map(u16::to_le_bytes).collect();
    std::fs::read(p).is_ok_and(|b| b.windows(mark.len()).any(|w| w == mark))
}

/// Real Car Logos leaves and Welcome to Miami stays, or the other way round: the one that stays (its folder `to`) keeps
/// the newer loader, and takes over the library that was there before both, if it was someone else's.
fn hand_over(dll: &Path, save: &Path, to: &Path) -> Result<()> {
    let (old, kept) = (save.join(DLL), to.join(DLL));
    if old.is_file() && our_loader(&old) {
        if !dll.is_file() || built(&old) > built(dll) {
            std::fs::copy(&old, dll)?;
        }
        std::fs::remove_file(&old)?;
    } else if old.is_file() {
        if kept.is_file() {
            std::fs::remove_file(&kept)?;
        }
        std::fs::rename(&old, &kept)?;
    }
    let lp = to.join("liste.json");
    let mut list: Value = serde_json::from_slice(&std::fs::read(&lp)?)?;
    let files = list["files"].as_array_mut().context("liste.json")?;
    files.retain(|f| f["name"].as_str() != Some(DLL));
    if dll.is_file() {
        files.push(json!({"name": DLL, "sha": sha_file(dll)?, "saved": kept.is_file()}));
    }
    std::fs::write(&lp, serde_json::to_vec_pretty(&list)?)?;
    Ok(())
}

/// The optional fuel flaps of the Refuel Mod lie over the patches of Real Car Logos: they go first.
fn flaps_first(mods: &Path) -> Result<()> {
    ensure!(SAVE != "logos-sauvegarde" || !mods.join("carswap").join("flaps-for-logos-backup").join("liste.json").is_file(),
        "the optional fuel flaps of the Refuel Mod are installed over Real Car Logos.\nRun their Uninstall-flaps-for-logos.bat first, then this again. Nothing was changed");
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
    let ours: Vec<&str> = files.iter().map(|f| text(f, "name")).collect::<Result<_>>()?;
    let others = other_patches(&car, &ours)?;
    // another mod came after this one and uses the same loader: it stays
    let shared = others.iter().any(|o| !list["others"].as_array().is_some_and(|k| k.iter().any(|k| k.as_str() == Some(o))));
    for f in files {
        let n = text(f, "name")?;
        ensure!(Path::new(n).components().count() == 1 && (n == DLL || n.ends_with(".carpatch")), "liste.json");
        if f["saved"].as_bool() == Some(true) {
            ensure!(save.join(n).is_file() || !place(n).is_file() || sha_file(&place(n))? != text(f, "sha")?, "{n}: backup missing");
        }
    }
    let sister = ["logos-sauvegarde", "ville-sauvegarde", "flaps-backup"].iter().filter(|s| **s != SAVE).map(|s| car.join(s)).find(|s| s.join("liste.json").is_file());
    if let Some(to) = &sister {
        hand_over(&place(DLL), &save, to)?;
    }
    for f in files {
        let (n, saved) = (text(f, "name")?, f["saved"].as_bool() == Some(true));
        let p = place(n);
        if n == DLL && sister.is_some() {
            continue;
        }
        if n == DLL && shared && p.is_file() {
            let _ = std::fs::remove_file(save.join(n));
            continue;
        }
        // a file that someone changed since is not ours any more
        if p.is_file() && sha_file(&p)? != text(f, "sha")? {
            if !saved || save.join(n).is_file() {
                println!("  {n}: changed since, left alone");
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
    // no patch left: nobody needs the shared loader any more
    let dll = place(DLL);
    if other_patches(&car, &[])?.is_empty() && dll.is_file() && our_loader(&dll) {
        std::fs::remove_file(&dll)?;
    }
    std::fs::remove_file(&lp)?;
    let _ = std::fs::remove_dir(&save); // only when empty
    let _ = std::fs::remove_dir(&car);
    Ok(true)
}

fn install(game: Option<String>, mods: Option<String>, sure: bool) -> Result<()> {
    let here = std::env::current_exe()?.parent().context("no folder")?.to_path_buf();
    let pack = open_pack(&here.join(PAK))?;
    let dll = here.join(DLL);
    ensure!(dll.is_file(), "{DLL} is missing: unzip the whole folder");
    let game = PathBuf::from(match game {
        Some(g) => g,
        None => ask("Paste the path of the game folder (the one with game_scarlett_master.exe):")?,
    });
    let odd = check_game(&game, &pack)?;
    let go_on = |what: &str| -> Result<bool> {
        println!("\nWARNING: your game files are not the ones this mod was made for (Xbox version 1.0.2.1).\n  {what}");
        println!("This happens with another game version, or files changed by another mod.");
        println!("You can continue: everything that still matches is installed, the rest keeps its original look.");
        println!("Your game files are never changed, and Uninstall.bat removes the mod.");
        Ok(sure || yes("Continue anyway? (y/n)")?)
    };
    if !odd.is_empty() {
        ensure!(go_on(&odd.join("\n  "))?, "cancelled, nothing was changed");
    }
    let mods = mods_folder(mods)?;
    not_running(&mods)?;
    flaps_first(&mods)?;
    ensure!(SAVE != "logos-sauvegarde" || !mods.join("carswap").join("flaps-backup").join("liste.json").is_file(),
        "the fuel flaps of the Refuel Mod for the game's original cars are installed, and they change the same cars.\nRun Uninstall-flaps.bat of the Refuel Mod first, then this again. Nothing was changed.\nTo have both, add its file Refuel-Mod-Flaps-for-Real-Car-Logos-2.4.zip after this mod");
    if let Some(bin) = cnf_bin(&mods) {
        println!("\nCNF found: {}", bin.display());
        if !bin.join("avrt.dll").is_file() {
            println!("\nWARNING: CNF does not load mods by itself, and cnf-loader is not there (no avrt.dll next to cnf.exe).");
            println!("Without it this mod does nothing. Get it here, before or after this install:\n  https://github.com/scarlettdoppler/cnf-loader/releases");
            ensure!(sure || yes("Continue? (y/n)")?, "cancelled, nothing was changed");
        }
    }
    let car = mods.join("carswap");
    let ours: Vec<&str> = patches(&pack)?.iter().map(|p| text(p, "out")).collect::<Result<_>>()?;
    let others = other_patches(&car, &ours)?;
    if !others.is_empty() {
        println!("\nWARNING: other carswap patches are already there: {}\nIf they change the same {THINGS}, some of them will not work.\n(Real Car Logos and Welcome to Miami are made to work together: continue.)", others.join(", "));
        ensure!(sure || yes("Continue? (y/n)")?, "cancelled, nothing was changed");
    }
    println!("\nBuilding from your game ({NEEDS})...");
    let temp = car.join(TEMP);
    std::fs::create_dir_all(&temp)?;
    let r = build_all(&game, &pack, &temp, !odd.is_empty(), &go_on).and_then(|(made, left)| {
        std::fs::copy(&dll, temp.join(DLL))?;
        not_running(&mods)?;
        undo(&mods)?; // a former install of this mod: back to what was there before it
        let save = car.join(SAVE);
        std::fs::create_dir_all(&save)?;
        let mut files = Vec::new();
        // the same loader already there (put by the other mod): left to its owner
        let dll_same = mods.join(DLL).is_file() && sha_file(&mods.join(DLL))? == sha_file(&temp.join(DLL))?;
        let names: Vec<&str> = made.iter().map(String::as_str).chain(if dll_same { None } else { Some(DLL) }).collect();
        let place = |n: &str| if n == DLL { mods.join(n) } else { car.join(n) };
        for n in &names {
            files.push(json!({"name": n, "sha": sha_file(&temp.join(n))?, "saved": place(n).is_file()}));
        }
        std::fs::write(save.join("liste.json"), serde_json::to_vec_pretty(&json!({ "files": files, "others": others, "dll": sha_file(&temp.join(DLL))? }))?)?;
        for n in &names {
            if place(n).is_file() {
                std::fs::rename(place(n), save.join(n))?;
            }
            std::fs::rename(temp.join(n), place(n))?;
        }
        Ok((made.len(), left))
    });
    let _ = std::fs::remove_dir_all(&temp);
    if r.is_err() {
        let _ = std::fs::remove_dir(&car); // only when empty
    }
    let (made, left) = r?;
    println!("\nInstalled in {} ({made} of {} patches)", mods.display(), ours.len());
    if !left.is_empty() {
        println!("\nLeft out, because your game files are different there (the original stays):");
        for l in &left {
            println!("  {l}");
        }
    }
    if cnf_bin(&mods).is_some() {
        println!("\n{CACHE}");
    }
    println!("\nTo remove the mod: Uninstall.bat");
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
            ensure!(check_game(Path::new(&args[1]), &pack)?.is_empty(), "not the expected game files");
            return build_all(Path::new(&args[1]), &pack, Path::new(&args[3]), false, &|what| bail!("{what}")).map(|_| ());
        }
        _ => {}
    }
    let (mut game, mut mods, mut back, mut sure) = (None, None, false, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--game" | "--jeu" => game = Some(it.next().context("--game <folder>")?),
            "--mods" => mods = Some(it.next().context("--mods <folder>")?),
            "--undo" | "--retour" => back = true,
            "--yes" | "--oui" => sure = true,
            _ => bail!("unknown option: {a}"),
        }
    }
    if back {
        let mods = mods_folder(mods)?;
        not_running(&mods)?;
        flaps_first(&mods)?;
        ensure!(undo(&mods)?, "this mod is not installed there");
        println!("\nRemoved, everything is as before");
        if cnf_bin(&mods).is_some() {
            println!("\n{CACHE}");
        }
        return Ok(());
    }
    install(game, mods, sure)
}

fn main() {
    println!("{NAME} {}\n", env!("CARGO_PKG_VERSION"));
    if let Err(e) = run(std::env::args().skip(1).collect()) {
        println!("\nERROR: {e:#}");
        std::process::exit(1);
    }
}
