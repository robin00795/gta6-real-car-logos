#!/usr/bin/env python3
"""Validate the upstream release's logos.pak against the PengVIn Linux mod.

Reads the LOGOPAK1 header (JSON) of logos.pak and checks that the pack fits the
limits and assumptions compiled into linux/carswap.c and the patch builder:
patch count, output names, archive names/sizes, sha fields, entry offsets.
Also compares the release tag with the version in linux/mod.toml.

Exit codes:
  0  logos.pak is valid and the mod manifest is current for --release-tag
  2  logos.pak is valid, but --release-tag is newer than linux/mod.toml
     (run scripts/pengvin/update.sh to rebase the port)
  1  logos.pak failed validation
"""
import argparse
import json
import re
import struct
import sys

MAGIC = b"LOGOPAK1"


def parse_version(text):
    nums = re.findall(r"\d+", text)
    if not nums:
        return ()
    return tuple(int(n) for n in nums)


def constants_from_source(path, defaults):
    try:
        src = open(path, encoding="utf-8").read()
    except OSError:
        return dict(defaults)
    out = {}
    for name, default in defaults.items():
        m = re.search(r"#define\s+%s\s+\(?(\d+)" % name, src)
        out[name] = int(m.group(1)) if m else default
    return out


def fail(summary, msg):
    print("ERROR: %s" % msg, file=sys.stderr)
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write("\n### logos.pak check: FAILED\n\n%s\n" % msg)
    return 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("logos_pak")
    ap.add_argument("--release-tag", default="")
    ap.add_argument("--mod-toml", default="linux/mod.toml")
    ap.add_argument("--mod-source", default="linux/carswap.c")
    ap.add_argument("--summary", default="")
    args = ap.parse_args()
    summary = args.summary

    try:
        with open(args.logos_pak, "rb") as f:
            head = f.read(16)
            if len(head) != 16 or head[:8] != MAGIC:
                return fail(summary, "not a LOGOPAK1 file (bad magic)")
            hlen = struct.unpack_from("<Q", head, 8)[0]
            if hlen == 0 or hlen > 64 * 1024 * 1024:
                return fail(summary, "implausible header length %d" % hlen)
            header = json.loads(f.read(hlen).decode("utf-8"))
    except Exception as exc:
        return fail(summary, "cannot read header: %s" % exc)

    import os
    total_size = os.path.getsize(args.logos_pak)
    blob = 16 + hlen
    limits = constants_from_source(args.mod_source, {
        "MAX_PATCHES": 128, "MAX_PARTS": 8192, "MAX_STARTS": 4096,
    })
    patches = header.get("patches")
    if not isinstance(patches, list) or not patches:
        return fail(summary, "header has no patches list")
    if len(patches) > limits["MAX_PATCHES"]:
        return fail(summary, "pack has %d patches, mod MAX_PATCHES is %d" % (
            len(patches), limits["MAX_PATCHES"]))

    for p in patches:
        out = p.get("out")
        if not isinstance(out, str) or "/" in out or "\\" in out or not out.endswith(".carpatch"):
            return fail(summary, "bad output name %r" % (out,))
        if not isinstance(p.get("archive"), str) or not p["archive"]:
            return fail(summary, "%s: missing archive" % out)
        if not isinstance(p.get("entries"), list) or not p["entries"]:
            return fail(summary, "%s: missing entries list" % out)
        if not re.fullmatch(r"[0-9a-f]{64}", str(p.get("sha", ""))):
            return fail(summary, "%s: bad sha field" % out)
    seen = set()
    for p in patches:
        if p["out"] in seen:
            return fail(summary, "duplicate patch output %s" % p["out"])
        seen.add(p["out"])

    archives = {}
    entries = 0
    for p in patches:
        archives[p["archive"]] = archives.get(p["archive"], 0) + 1
        for e in p["entries"]:
            entries += 1
            at, length = e.get("at"), e.get("len")
            if not isinstance(at, int) or not isinstance(length, int):
                return fail(summary, "%s: entry without at/len" % p["out"])
            if at < 0 or length <= 0 or blob + at + length > total_size:
                return fail(summary, "%s: entry range %d+%d outside logos.pak (%d)" % (
                    p["out"], at, length, total_size))
            for key in ("old", "new"):
                if key in e and not re.fullmatch(r"[0-9a-f]{64}", str(e[key])):
                    return fail(summary, "%s: bad entry %s hash" % (p["out"], key))

    tag = args.release_tag.strip()
    manifest_version = None
    try:
        m = re.search(r'^version\s*=\s*"([^"]+)"', open(args.mod_toml, encoding="utf-8").read(), re.M)
        if m:
            manifest_version = m.group(1)
    except OSError:
        pass

    newer = False
    if tag and manifest_version:
        newer = parse_version(tag) > parse_version(manifest_version)

    lines = [
        "logos.pak: valid",
        "size: %d bytes (header %d, blob %d)" % (total_size, hlen, total_size - blob),
        "patches: %d (mod limit %d); entries: %d; archives: %d" % (
            len(patches), limits["MAX_PATCHES"], entries, len(archives)),
        "release tag: %s; linux/mod.toml version: %s" % (tag or "?", manifest_version or "?"),
    ]
    if newer:
        lines.append("NEWER UPSTREAM RELEASE: %s > %s -> run scripts/pengvin/update.sh" % (
            tag, manifest_version))
    print("\n".join(lines))
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write("\n### logos.pak check: %s\n\n" % ("newer release available" if newer else "OK"))
            for line in lines:
                f.write("- %s\n" % line)
    return 2 if newer else 0


if __name__ == "__main__":
    sys.exit(main())
