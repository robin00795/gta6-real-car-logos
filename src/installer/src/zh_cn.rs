//! Simplified Chinese (zh-CN) vehicle & manufacturer name localization for
//! `data/lang/chinesesimp_final.rpf` (`global` and `idb_vehicle`).
//!
//! Operates directly on the player's original RAGE9 text database resources:
//! relocates the last string-pool descriptor (`tag == 0x10`) into a freshly
//! appended 64 KiB-aligned virtual block, appends deduplicated UTF-8 strings,
//! updates only the targeted 16-byte record pointers, and round-trip verifies
//! every entry (both translated and untouched).

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::HashMap;

const ZH_CN_DATA: &str = include_str!("../data/zh_cn_names.json");
const POOL_TAG: u32 = 0x10;
const PTR_SEG_MASK: u64 = 0x5000_0000;
const PTR_OFF_MASK: u64 = 0x0FFF_FFFF;

#[derive(Clone, Debug)]
struct Descriptor {
    size: u32,
    ptr: u64,
}

#[derive(Debug)]
struct Layout {
    p3: usize,
    descs: Vec<Descriptor>,
    rec_off: usize,
    rec_cnt: usize,
    /// Indices into `descs` whose tag is `POOL_TAG` (0x10).
    pool_desc_indices: Vec<usize>,
}

fn rd32(b: &[u8], off: usize) -> Result<u32> {
    let s = b.get(off..off + 4).context("text db truncated (u32)")?;
    Ok(u32::from_le_bytes(s.try_into().unwrap()))
}

fn rd64(b: &[u8], off: usize) -> Result<u64> {
    let s = b.get(off..off + 8).context("text db truncated (u64)")?;
    Ok(u64::from_le_bytes(s.try_into().unwrap()))
}

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

fn parse_layout(b: &[u8]) -> Result<Layout> {
    ensure!(b.len() >= 0x60, "text db too small");
    let p1 = (rd64(b, 0x08)? & PTR_OFF_MASK) as usize;
    let p3 = (rd64(b, 0x38)? & PTR_OFF_MASK) as usize;
    ensure!(p3 < p1 && p1 <= b.len() && (p1 - p3) % 16 == 0, "invalid descriptor table bounds");

    let count = (p1 - p3) / 16;
    ensure!(count >= 4, "too few descriptors in text db");

    let mut descs = Vec::with_capacity(count);
    let mut pool_desc_indices = Vec::new();
    for i in 0..count {
        let off = p3 + i * 16;
        let tag = rd32(b, off)?;
        let size = rd32(b, off + 4)?;
        let ptr = rd64(b, off + 8)?;
        if tag == POOL_TAG {
            pool_desc_indices.push(i);
        }
        descs.push(Descriptor { size, ptr });
    }
    ensure!(!pool_desc_indices.is_empty(), "no string pool descriptor (tag 0x10) found");

    let rec_off = (descs[0].ptr & PTR_OFF_MASK) as usize;
    let rec_bytes = descs[0].size as usize;
    ensure!(rec_bytes % 16 == 0 && rec_off + rec_bytes <= b.len(), "invalid record table bounds");

    Ok(Layout {
        p3,
        descs,
        rec_off,
        rec_cnt: rec_bytes / 16,
        pool_desc_indices,
    })
}

fn read_entry(b: &[u8], layout: &Layout, idx: usize) -> Result<String> {
    ensure!(idx < layout.rec_cnt, "entry index {idx} out of bounds ({})", layout.rec_cnt);
    let q1 = rd64(b, layout.rec_off + idx * 16 + 8)?;
    let slot = (q1 & 0xFFFFF) as usize;
    ensure!(slot >= 4, "unexpected pool slot {slot} at entry {idx}");
    let pool_idx = slot - 4;
    let desc_idx = *layout
        .pool_desc_indices
        .get(pool_idx)
        .with_context(|| format!("pool index {pool_idx} out of bounds at entry {idx}"))?;
    let pool_off = (layout.descs[desc_idx].ptr & PTR_OFF_MASK) as usize;
    let rel_off = (q1 >> 20) as usize;
    let start = pool_off + rel_off;
    ensure!(start < b.len(), "string offset 0x{start:x} past end of text db");
    let end = b[start..]
        .iter()
        .position(|&x| x == 0)
        .map(|n| start + n)
        .context("unterminated string in text db")?;
    Ok(String::from_utf8(b[start..end].to_vec()).context("invalid UTF-8 string in text db")?)
}

struct MappingEntry {
    idx: usize,
    orig: String,
    zh: String,
}

fn load_table_mappings(table_name: &str) -> Result<Vec<MappingEntry>> {
    let root: Value = serde_json::from_str(ZH_CN_DATA).context("invalid embedded zh_cn_names.json")?;
    let arr = root[table_name]
        .as_array()
        .with_context(|| format!("table \"{table_name}\" missing in zh_cn_names.json"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let idx = item["idx"].as_u64().context("missing idx")? as usize;
        let orig = item["orig"].as_str().context("missing orig")?.to_string();
        let zh = item["zh"].as_str().context("missing zh")?.to_string();
        out.push(MappingEntry { idx, orig, zh });
    }
    Ok(out)
}

/// Applies the embedded Simplified Chinese translation table to the original
/// `global` or `idb_vehicle` resource bytes from `chinesesimp_final.rpf`.
pub fn apply_zh_cn(orig: &[u8], table_name: &str) -> Result<Vec<u8>> {
    let entries = load_table_mappings(table_name)?;
    apply_entries(orig, &entries)
}

fn apply_entries(orig: &[u8], entries: &[MappingEntry]) -> Result<Vec<u8>> {
    let layout = parse_layout(orig)?;

    // 1. Verify every target entry matches the expected original game string.
    let mut replacements: HashMap<usize, &str> = HashMap::with_capacity(entries.len());
    for e in entries {
        let actual = read_entry(orig, &layout, e.idx)?;
        ensure!(
            actual == e.orig,
            "entry {} mismatch: expected original \"{}\", found \"{}\"",
            e.idx,
            e.orig,
            actual
        );
        if replacements.insert(e.idx, e.zh.as_str()).is_some() {
            bail!("duplicate mapping for entry {}", e.idx);
        }
    }

    // 2. Relocate the last string pool into a clean 64 KiB-aligned tail block
    //    matching the upstream virtual-size layout (0x20000 for idb_vehicle,
    //    0x3c0000 for global).
    let last_pool_idx = layout.pool_desc_indices.len() - 1;
    let last_desc_idx = layout.pool_desc_indices[last_pool_idx];
    let last_desc = &layout.descs[last_desc_idx];
    let orig_pool_off = (last_desc.ptr & PTR_OFF_MASK) as usize;
    let orig_pool_sz = last_desc.size as usize;
    ensure!(orig_pool_off + orig_pool_sz <= orig.len(), "last string pool out of bounds");

    let pool_base = align_up(orig.len(), 0x10000) + 0x10000;
    let mut new_pool = Vec::with_capacity(orig_pool_sz + 0x4000);
    new_pool.extend_from_slice(&orig[orig_pool_off..orig_pool_off + orig_pool_sz]);

    // Deduplicate newly appended strings inside the relocated tail pool.
    let mut dedup: HashMap<&str, usize> = HashMap::new();
    let mut new_q1_values: Vec<(usize, u64)> = Vec::with_capacity(entries.len());
    let slot_bits = (4 + last_pool_idx) as u64;

    for e in entries {
        let rel_off = if let Some(&existing) = dedup.get(e.zh.as_str()) {
            existing
        } else {
            let off = new_pool.len();
            new_pool.extend_from_slice(e.zh.as_bytes());
            new_pool.push(0);
            dedup.insert(e.zh.as_str(), off);
            off
        };
        ensure!(rel_off < (1usize << 40), "string offset overflow");
        let q1 = ((rel_off as u64) << 20) | slot_bits;
        new_q1_values.push((e.idx, q1));
    }

    let pool_cap = align_up(new_pool.len(), 0x10000);
    let total_len = pool_base + pool_cap;
    let mut out = vec![0u8; total_len];
    out[..orig.len()].copy_from_slice(orig);

    // Clear the legacy 4 KiB page-count word at +0x4e when present (same as upstream global).
    out[0x4e] = 0;
    out[0x4f] = 0;

    // Write relocated string pool.
    out[pool_base..pool_base + new_pool.len()].copy_from_slice(&new_pool);

    // Update last pool descriptor (size + virtual pointer).
    let desc_off = layout.p3 + last_desc_idx * 16;
    out[desc_off + 4..desc_off + 8].copy_from_slice(&(new_pool.len() as u32).to_le_bytes());
    let new_ptr = PTR_SEG_MASK | (pool_base as u64);
    out[desc_off + 8..desc_off + 16].copy_from_slice(&new_ptr.to_le_bytes());

    // Patch record pointers in desc[0].
    for (idx, q1) in new_q1_values {
        let off = layout.rec_off + idx * 16 + 8;
        out[off..off + 8].copy_from_slice(&q1.to_le_bytes());
    }

    // 3. Round-trip verification: confirm every single entry decodes cleanly.
    let new_layout = parse_layout(&out)?;
    ensure!(new_layout.rec_cnt == layout.rec_cnt, "record count changed unexpectedly");
    for idx in 0..layout.rec_cnt {
        let got = read_entry(&out, &new_layout, idx)?;
        if let Some(&expected) = replacements.get(&idx) {
            ensure!(got == expected, "round-trip mismatch at translated entry {idx}");
        } else {
            let orig_val = read_entry(orig, &layout, idx)?;
            ensure!(got == orig_val, "round-trip mismatch at untouched entry {idx}");
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_db(strings: &[&str]) -> Vec<u8> {
        let mut pool = Vec::new();
        let mut offsets = Vec::new();
        for s in strings {
            offsets.push(pool.len());
            pool.extend_from_slice(s.as_bytes());
            pool.push(0);
        }
        let pool_off = 0x60usize;
        let rec_off = align_up(pool_off + pool.len(), 16);
        let rec_bytes = strings.len() * 16;
        let p3 = align_up(rec_off + rec_bytes, 16);
        let p1 = p3 + 4 * 16;
        let total = p1 + 0x20;
        let mut buf = vec![0u8; total];
        buf[0x08..0x10].copy_from_slice(&(PTR_SEG_MASK | p1 as u64).to_le_bytes());
        buf[0x38..0x40].copy_from_slice(&(PTR_SEG_MASK | p3 as u64).to_le_bytes());
        buf[pool_off..pool_off + pool.len()].copy_from_slice(&pool);
        for (i, off) in offsets.iter().enumerate() {
            let q1 = ((*off as u64) << 20) | 4u64;
            buf[rec_off + i * 16 + 8..rec_off + i * 16 + 16].copy_from_slice(&q1.to_le_bytes());
        }
        // desc[0]: record table
        buf[p3..p3 + 4].copy_from_slice(&0xa847_8889u32.to_le_bytes());
        buf[p3 + 4..p3 + 8].copy_from_slice(&(rec_bytes as u32).to_le_bytes());
        buf[p3 + 8..p3 + 16].copy_from_slice(&(PTR_SEG_MASK | rec_off as u64).to_le_bytes());
        // desc[1..2]: placeholders
        buf[p3 + 16..p3 + 20].copy_from_slice(&0x9933_1089u32.to_le_bytes());
        buf[p3 + 32..p3 + 36].copy_from_slice(&0x0000_0101u32.to_le_bytes());
        // desc[3]: string pool (tag 0x10)
        buf[p3 + 48..p3 + 52].copy_from_slice(&POOL_TAG.to_le_bytes());
        buf[p3 + 52..p3 + 56].copy_from_slice(&(pool.len() as u32).to_le_bytes());
        buf[p3 + 56..p3 + 64].copy_from_slice(&(PTR_SEG_MASK | pool_off as u64).to_le_bytes());
        buf
    }

    #[test]
    fn round_trips_and_deduplicates() {
        let orig = synthetic_db(&["威皮利雅塔", "未修改词条", "威皮公路霸者", "公路霸者"]);
        let entries = vec![
            MappingEntry { idx: 0, orig: "威皮利雅塔".into(), zh: "福特烈马".into() },
            MappingEntry { idx: 2, orig: "威皮公路霸者".into(), zh: "福特野马 GT".into() },
            MappingEntry { idx: 3, orig: "公路霸者".into(), zh: "福特野马 GT".into() },
        ];
        let patched = apply_entries(&orig, &entries).unwrap();
        assert_eq!(patched.len(), 0x30000);
        let layout = parse_layout(&patched).unwrap();
        assert_eq!(read_entry(&patched, &layout, 0).unwrap(), "福特烈马");
        assert_eq!(read_entry(&patched, &layout, 1).unwrap(), "未修改词条");
        assert_eq!(read_entry(&patched, &layout, 2).unwrap(), "福特野马 GT");
        assert_eq!(read_entry(&patched, &layout, 3).unwrap(), "福特野马 GT");
        // Verify deduplication: entry 2 and 3 share the same q1 pointer.
        let q1_2 = rd64(&patched, layout.rec_off + 2 * 16 + 8).unwrap();
        let q1_3 = rd64(&patched, layout.rec_off + 3 * 16 + 8).unwrap();
        assert_eq!(q1_2, q1_3);
    }

    #[test]
    fn embedded_json_loads_cleanly() {
        let idb = load_table_mappings("idb_vehicle").unwrap();
        let glb = load_table_mappings("global").unwrap();
        assert_eq!(idb.len(), 191);
        assert_eq!(glb.len(), 509);

        let idb_map: HashMap<usize, (&str, &str)> = idb.iter().map(|e| (e.idx, (e.orig.as_str(), e.zh.as_str()))).collect();
        let glb_map: HashMap<usize, (&str, &str)> = glb.iter().map(|e| (e.idx, (e.orig.as_str(), e.zh.as_str()))).collect();

        // v2.2 renamed vehicles (shifter / feroci / intruder)
        assert_eq!(idb_map.get(&31), Some(&("速达", "全顺")));
        assert_eq!(idb_map.get(&84), Some(&("'98超速", "'98 Aristo")));
        assert_eq!(idb_map.get(&175), Some(&("入侵者", "Q45")));
        assert_eq!(glb_map.get(&4804), Some(&("威皮速达", "福特全顺")));
        assert_eq!(glb_map.get(&16248), Some(&("'98卡林超速", "'98 丰田 Aristo")));
        assert_eq!(glb_map.get(&21748), Some(&("卡林入侵者", "英菲尼迪 Q45")));

        // v2.2 new vehicles & makers
        assert_eq!(glb_map.get(&12340), Some(&("莫坎不法之徒", "庞巴迪不法之徒")));
        assert_eq!(glb_map.get(&34602), Some(&("'78鱼鹰安旅者", "'78 弗利特伍德 Pace Arrow 房车")));
        assert_eq!(glb_map.get(&10765), Some(&("'99杰克西皮农耕机", "'99 约翰迪尔 7810")));
        assert_eq!(glb_map.get(&25716), Some(&("HVY拓荒者", "奥什科什 HEMTT")));
        assert_eq!(glb_map.get(&33325), Some(&("乔氏MB2-10", "彼得比尔特 537")));
        assert_eq!(glb_map.get(&19387), Some(&("'81乔氏魅影改装版", "'81 彼得比尔特 359")));
        assert_eq!(glb_map.get(&2686), Some(&("海岬", "AMC")));
        assert_eq!(glb_map.get(&21468), Some(&("埃努斯", "劳斯莱斯")));
        assert_eq!(glb_map.get(&28239), Some(&("浪子", "悍马")));
    }
}
