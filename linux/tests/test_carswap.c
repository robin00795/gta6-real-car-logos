/*
 * Unit tests for linux/carswap.c (PengVIn native mod).  Uses a fake host and
 * synthetic archives/patches; needs no game files.  Built and run by
 * scripts/pengvin/test.sh:
 *   gcc -std=c11 -I linux/include linux/carswap.c linux/tests/test_carswap.c -lz -lpthread
 */
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <zlib.h>

#include "pengvin_mod.h"

bool pengvin_mod_entry(const pengvin_host_api_t *host, pengvin_mod_callbacks_t *callbacks);

/* ---- tiny test framework ---- */
static int g_checks, g_failures;
#define CHECK(cond)                                                                   \
    do {                                                                              \
        g_checks++;                                                                   \
        if (!(cond)) {                                                                \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);           \
            g_failures++;                                                             \
        }                                                                             \
    } while (0)

/* ---- fake host ---- */
#define LOG_LINES 512
static char g_logs[LOG_LINES][256];
static int g_log_n;

static int log_has(const char *needle) {
    for (int i = 0; i < g_log_n; i++)
        if (strstr(g_logs[i], needle)) return 1;
    return 0;
}

static void flog(uintptr_t ctx, pengvin_log_level_t level, pengvin_utf8_t msg) {
    (void)ctx;
    if (g_log_n >= LOG_LINES) return;
    snprintf(g_logs[g_log_n], sizeof g_logs[0], "[%u] %.*s", (unsigned)level, (int)msg.len,
             (const char *)msg.data);
    g_log_n++;
}

static pengvin_file_watcher_t g_w;

static uint64_t fwatch(uintptr_t ctx, const pengvin_file_watcher_t *w, uintptr_t user) {
    (void)ctx;
    (void)user;
    g_w = *w;
    return 4242;
}

static int g_unwatch_calls;
static bool funwatch(uintptr_t ctx, uint64_t handle) {
    (void)ctx;
    (void)handle;
    g_unwatch_calls++;
    return true;
}

struct Ov {
    char path[256];
    uint64_t off, handle;
    uint8_t data[256];
    size_t len;
    int live;
};
static struct Ov g_ov[64];
static int g_ov_n;
static int g_unregistered;

static uint64_t freg(uintptr_t ctx, pengvin_utf8_t suffix, uint64_t off, const uint8_t *data, size_t len) {
    (void)ctx;
    CHECK(g_ov_n < 64);
    CHECK(len <= sizeof g_ov[0].data);
    if (g_ov_n >= 64 || len > sizeof g_ov[0].data) return 0;
    struct Ov *o = &g_ov[g_ov_n];
    memset(o, 0, sizeof *o);
    snprintf(o->path, sizeof o->path, "%.*s", (int)suffix.len, (const char *)suffix.data);
    o->off = off;
    o->len = len;
    memcpy(o->data, data, len);
    o->handle = (uint64_t)(g_ov_n + 1);
    o->live = 1;
    g_ov_n++;
    return o->handle;
}

static bool funreg(uintptr_t ctx, uint64_t h) {
    (void)ctx;
    g_unregistered++;
    for (int i = 0; i < g_ov_n; i++)
        if (g_ov[i].handle == h) g_ov[i].live = 0;
    return true;
}

/* title -> host path table (only alt.rpf resolves via the host API). */
static char g_alt_host[512];
static size_t ftohost(uintptr_t ctx, pengvin_utf8_t title, uint8_t *out, size_t cap) {
    (void)ctx;
    if (title.len == 10 && memcmp(title.data, "G:\\alt.rpf", 10) == 0) {
        size_t n = strlen(g_alt_host);
        if (n + 1 > cap) return 0;
        memcpy(out, g_alt_host, n);
        return n;
    }
    return 0; /* G:\sub\main.rpf falls back to title_dir + relative path */
}

/* fake title image (PE32+ with one executable section) */
#define IMG_SIZE 0x2000u
#define IMG_VA 0x1000u
#define IMG_VSIZE 0x200u
#define TITLE_BASE 0x140000000ull
static uint8_t g_img[IMG_SIZE];
static const uint8_t k_pat[9] = {0x8A, 0x42, 0x08, 0xA8, 0x01, 0x0F, 0x94, 0xC2, 0xE9};
static int g_patch_live_calls;

static bool freadmem(uintptr_t addr, uint8_t *out, size_t len) {
    if (addr < TITLE_BASE) return false;
    uint64_t off = addr - TITLE_BASE;
    if (off + len > IMG_SIZE) return false;
    memcpy(out, g_img + off, len);
    return true;
}

static bool fwritemem(uintptr_t addr, uint8_t *data, size_t len) {
    if (addr < TITLE_BASE) return false;
    uint64_t off = addr - TITLE_BASE;
    if (off + len > IMG_SIZE) return false;
    memcpy(g_img + off, data, len);
    return true;
}

static bool fpatch(uintptr_t ctx, uintptr_t addr, const uint8_t *expected, const uint8_t *new_bytes,
                   size_t len) {
    (void)ctx;
    uint8_t cur[16];
    if (len > sizeof cur || !freadmem(addr, cur, len)) return false;
    if (memcmp(cur, expected, len) != 0) return false;
    g_patch_live_calls++;
    return fwritemem(addr, (uint8_t *)new_bytes, len);
}

/* find_pattern_all mock, same contract as the host: a match must lie fully in
 * [start, start + len). */
static size_t ffind(uintptr_t ctx, uintptr_t start, size_t len, pengvin_utf8_t pattern, uintptr_t *out,
                    size_t cap) {
    (void)ctx;
    uint8_t pat[64];
    size_t pat_len = 0;
    const char *s = (const char *)pattern.data;
    size_t n = pattern.len;
    for (size_t i = 0; i < n;) {
        while (i < n && (s[i] == ' ' || s[i] == '\t')) i++;
        if (i >= n) break;
        if (i + 1 >= n || pat_len >= sizeof pat) return 0;
        char hex[3] = {s[i], s[i + 1], 0};
        pat[pat_len++] = (uint8_t)strtoul(hex, NULL, 16);
        i += 2;
    }
    if (pat_len == 0 || start < TITLE_BASE) return 0;
    uint64_t off = start - TITLE_BASE;
    if (off + len > IMG_SIZE || len < pat_len) return 0;
    size_t found = 0;
    for (size_t at = 0; at + pat_len <= len && found < cap; at++) {
        if (memcmp(g_img + off + at, pat, pat_len) == 0) {
            out[found++] = start + at;
            at += pat_len - 1;
        }
    }
    return found;
}

/* ---- synthetic patch files ---- */
static void put32(FILE *f, uint32_t v) { fwrite(&v, 1, 4, f); }
static void put64(FILE *f, uint64_t v) { fwrite(&v, 1, 8, f); }

static FILE *patch_begin(const char *path, uint32_t flags, uint32_t parts, uint64_t archive_size) {
    FILE *f = fopen(path, "wb");
    CHECK(f != NULL);
    fwrite("CARPATCH", 1, 8, f);
    put32(f, 2);
    put32(f, flags);
    put32(f, parts);
    put32(f, 0);
    put64(f, archive_size);
    return f;
}

static void write_part(FILE *f, uint64_t off, const uint8_t *old_b, uint64_t old_len, const uint8_t *new_b,
                       uint64_t new_len, uint32_t start_count, const uint64_t *starts) {
    put64(f, off);
    put64(f, old_len);
    put64(f, new_len);
    put32(f, start_count);
    put32(f, 0);
    for (uint32_t i = 0; i < start_count; i++) put64(f, starts[i]);
    fwrite(old_b, 1, (size_t)old_len, f);
    fwrite(new_b, 1, (size_t)new_len, f);
}

static void build_pe_image(void) {
    memset(g_img, 0, sizeof g_img);
    g_img[0] = 'M';
    g_img[1] = 'Z';
    uint32_t lfanew = 0x80;
    memcpy(&g_img[0x3c], &lfanew, 4);
    g_img[lfanew] = 'P';
    g_img[lfanew + 1] = 'E';
    g_img[lfanew + 6] = 1; /* NumberOfSections */
    uint16_t optsz = 0xF0;
    memcpy(&g_img[lfanew + 20], &optsz, 2);
    uint16_t magic = 0x020B; /* PE32+ */
    memcpy(&g_img[lfanew + 24], &magic, 2);
    uint32_t sh = lfanew + 24 + optsz;
    uint32_t vsize = IMG_VSIZE, va = IMG_VA, chars = 0x60000020u;
    memcpy(&g_img[sh + 8], &vsize, 4);
    memcpy(&g_img[sh + 12], &va, 4);
    memcpy(&g_img[sh + 36], &chars, 4);
    /* the 9-byte pattern starts in the LAST 9 bytes of the section: the host scan
     * must receive the whole section length to see it. */
    memcpy(&g_img[IMG_VA + IMG_VSIZE - sizeof k_pat], k_pat, sizeof k_pat);
}

int main(void) {
    char root[] = "/tmp/carswap-test-XXXXXX";
    if (!mkdtemp(root)) {
        perror("mkdtemp");
        return 1;
    }
    char game[512], sub[512], main_host[512], moddir[512], patchdir[512], tmp[640];
    snprintf(game, sizeof game, "%s/game", root);
    snprintf(sub, sizeof sub, "%s/game/sub", root);
    snprintf(main_host, sizeof main_host, "%s/game/sub/main.rpf", root);
    snprintf(g_alt_host, sizeof g_alt_host, "%s/game/alt.rpf", root);
    snprintf(moddir, sizeof moddir, "%s/mod", root);
    snprintf(patchdir, sizeof patchdir, "%s/mod/carswap", root);
    mkdir(root, 0755);
    mkdir(game, 0755);
    mkdir(sub, 0755);
    mkdir(moddir, 0755);
    mkdir(patchdir, 0755);

    /* main archive: 1024 bytes; alt archive is created later to test the retry. */
    uint8_t disk[1024];
    for (int i = 0; i < 1024; i++) disk[i] = (uint8_t)(i * 7 + 3);
    int fd = open(main_host, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    CHECK(fd >= 0);
    CHECK(write(fd, disk, sizeof disk) == (ssize_t)sizeof disk);
    close(fd);

    uint8_t inplace_new[8];
    for (int i = 0; i < 8; i++) inplace_new[i] = (uint8_t)(0xA0 + i);
    uint8_t plain[40];
    memset(plain, 'C', sizeof plain);
    uint8_t znew[128];
    uLongf znew_len = sizeof znew;
    CHECK(compress2(znew, &znew_len, plain, sizeof plain, 9) == Z_OK);
    CHECK(znew_len > 8 && 200 + znew_len <= sizeof disk);
    uint8_t interior_new[32];
    for (int i = 0; i < 32; i++) interior_new[i] = (uint8_t)(0x50 + i);
    uint8_t neighbour_new[40];
    for (int i = 0; i < 40; i++) neighbour_new[i] = (uint8_t)(0x60 + i);
    uint64_t starts_one[1] = {200};
    uint64_t starts_int[1] = {400};
    uint64_t starts_nb[1] = {410};

    snprintf(tmp, sizeof tmp, "%s/a_test.carpatch", patchdir);
    FILE *f = patch_begin(tmp, 1 /* NEEDS_UNSIGNED */, 4, 1024);
    write_part(f, 100, disk + 100, 8, inplace_new, 8, 0, NULL);
    write_part(f, 200, disk + 200, 8, znew, znew_len, 1, starts_one);
    write_part(f, 400, disk + 400, 24, interior_new, 32, 1, starts_int);
    /* A grown neighbour (old bytes before the previous part, new bytes reaching into it)
       with a read start inside that part's old range: answers() must keep it out of there. */
    write_part(f, 380, disk + 380, 6, neighbour_new, 40, 1, starts_nb);
    fclose(f);

    /* overlapping part for the same archive: must be ignored after a_test */
    snprintf(tmp, sizeof tmp, "%s/b_conflict.carpatch", patchdir);
    f = patch_begin(tmp, 0, 1, 1024);
    write_part(f, 104, disk + 104, 4, inplace_new, 4, 0, NULL);
    fclose(f);

    snprintf(tmp, sizeof tmp, "%s/c_bad_magic.carpatch", patchdir);
    f = fopen(tmp, "wb");
    fwrite("NOTAPATC", 1, 8, f);
    fwrite("0123456789abcdef0123456789abcdef", 1, 32, f);
    fclose(f);

    snprintf(tmp, sizeof tmp, "%s/d_mismatch.carpatch", patchdir);
    uint8_t alt_old[16], alt_new[16];
    memset(alt_old, 0, sizeof alt_old);
    for (int i = 0; i < 16; i++) alt_new[i] = (uint8_t)(0x44 + i);
    f = patch_begin(tmp, 0, 1, 2048);
    write_part(f, 64, alt_old, 16, alt_new, 16, 0, NULL);
    fclose(f);

    snprintf(tmp, sizeof tmp, "%s/e_bad_flags.carpatch", patchdir);
    f = patch_begin(tmp, 2, 1, 1024);
    write_part(f, 300, disk + 300, 4, inplace_new, 4, 0, NULL);
    fclose(f);

    snprintf(tmp, sizeof tmp, "%s/f_truncated.carpatch", patchdir);
    f = fopen(tmp, "wb");
    fwrite("CARPATCH", 1, 8, f);
    put32(f, 2);
    put32(f, 0);
    put32(f, 1);
    put32(f, 0);
    put64(f, 1024);
    put64(f, 100);
    put64(f, 8);
    fclose(f);

    /* names shared with Welcome to Miami (loader 2.4 gives_way): noms_aa gives
       way to lieux_aa_voitures; lieux_bb (places only) gives way to noms_bb.
       The dummy contents are refused as invalid, which only proves they were
       looked at or skipped as intended. */
    const char *way_files[] = { "noms_aa.carpatch", "lieux_aa_voitures.carpatch",
                                "noms_bb.carpatch", "lieux_bb.carpatch" };
    for (size_t i = 0; i < sizeof way_files / sizeof *way_files; i++) {
        snprintf(tmp, sizeof tmp, "%s/%s", patchdir, way_files[i]);
        f = fopen(tmp, "wb");
        fwrite("CARPATCH", 1, 8, f);
        put32(f, 2); put32(f, 0); put32(f, 1); put32(f, 0); put64(f, 1024);
        put64(f, 100); put64(f, 4); put64(f, 4); put32(f, 0); put32(f, 0);
        fwrite(disk + 100, 1, 4, f); fwrite(inplace_new, 1, 4, f);
        fclose(f);
    }

    build_pe_image();

    pengvin_host_api_t host;
    memset(&host, 0, sizeof host);
    host.abi_version = PENGVIN_MOD_ABI_VERSION;
    host.size = (uint32_t)sizeof host;
    host.title_base = (uintptr_t)TITLE_BASE;
    host.title_image_size = IMG_SIZE;
    host.ctx = 0;
    host.log = flog;
    const char *id = "carswap";
    host.mod_id.data = (const uint8_t *)id;
    host.mod_id.len = strlen(id);
    host.mod_dir.data = (const uint8_t *)moddir;
    host.mod_dir.len = strlen(moddir);
    host.title_dir.data = (const uint8_t *)game;
    host.title_dir.len = strlen(game);
    host.world.ctx = 0;
    host.world.watch_files = fwatch;
    host.world.unwatch_files = funwatch;
    host.world.register_vfs_override = freg;
    host.world.unregister_vfs_override = funreg;
    host.session.ctx = 0;
    host.session.to_host_path = ftohost;
    host.memory.read = freadmem;
    host.memory_ext.ctx = 0;
    host.memory_ext.patch_live = fpatch;
    host.natives_ext.ctx = 0;
    host.natives_ext.find_pattern_all = ffind;

    /* --- entry contract --- */
    pengvin_host_api_t bad = host;
    bad.abi_version = 2;
    pengvin_mod_callbacks_t cb;
    memset(&cb, 0, sizeof cb);
    cb.size = (uint32_t)sizeof cb;
    CHECK(!pengvin_mod_entry(&bad, &cb));
    bad = host;
    bad.size = (uint32_t)(sizeof host - 8);
    CHECK(!pengvin_mod_entry(&bad, &cb));

    /* --- init: load patches, signature check (last-9-bytes pattern), watcher --- */
    CHECK(pengvin_mod_entry(&host, &cb));
    CHECK(g_patch_live_calls == 1);
    CHECK(memcmp(&g_img[IMG_VA + IMG_VSIZE - sizeof k_pat + 5], "\x30\xD2\x90", 3) == 0);
    CHECK(log_has("signature check off in memory"));
    CHECK(log_has("a_test.carpatch: active, 4 parts"));
    CHECK(log_has("d_mismatch.carpatch: active, 1 parts"));
    CHECK(log_has("noms_aa.carpatch: not needed, another one holds these names"));
    CHECK(log_has("lieux_bb.carpatch: not needed, another one holds these names"));
    CHECK(!log_has("lieux_aa_voitures.carpatch: not needed"));
    CHECK(!log_has("noms_bb.carpatch: not needed"));
    CHECK(log_has("b_conflict.carpatch: replaces the same data as a_test.carpatch, ignored"));
    CHECK(log_has("c_bad_magic.carpatch: not a valid .carpatch file, ignored"));
    CHECK(log_has("e_bad_flags.carpatch: not a valid .carpatch file, ignored"));
    CHECK(log_has("f_truncated.carpatch: not a valid .carpatch file, ignored"));
    CHECK(g_w.on_open && g_w.on_close && g_w.before_read && g_w.after_read);
    CHECK(g_w.size == PENGVIN_FILE_WATCHER_SIZE_V1_6);
    CHECK(cb.tick && cb.shutdown);

    /* --- open of G:\sub\main.rpf via the title_dir fallback (subdirectory kept) --- */
    const char *main_title = "G:\\sub\\main.rpf";
    uint64_t tok = g_w.on_open(0, (const uint8_t *)main_title, strlen(main_title), 1024);
    CHECK(tok != 0);
    CHECK(log_has("a_test.carpatch: archive checked, in use"));
    CHECK(g_ov_n == 1);
    if (g_ov_n >= 1) {
        CHECK(strcmp(g_ov[0].path, main_title) == 0);
        CHECK(g_ov[0].off == 100 && g_ov[0].len == 8);
        CHECK(memcmp(g_ov[0].data, inplace_new, 8) == 0);
    }
    /* second open of the same archive: same path, no duplicate overrides */
    uint64_t tok_again = g_w.on_open(0, (const uint8_t *)main_title, strlen(main_title), 1024);
    CHECK(tok_again != 0 && g_ov_n == 1);

    /* --- alt archive: absent first (transient, retried later), then present --- */
    const char *alt_title = "G:\\alt.rpf";
    uint64_t alt_none = g_w.on_open(0, (const uint8_t *)alt_title, strlen(alt_title), 2048);
    CHECK(alt_none == 0);
    CHECK(log_has("d_mismatch.carpatch: the archive cannot be checked, will retry on a later open"));
    uint8_t alt_disk[2048];
    memset(alt_disk, 0x11, sizeof alt_disk);
    memcpy(alt_disk + 64, alt_old, 16);
    fd = open(g_alt_host, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    CHECK(fd >= 0);
    CHECK(write(fd, alt_disk, sizeof alt_disk) == (ssize_t)sizeof alt_disk);
    close(fd);
    uint64_t alt_tok = g_w.on_open(0, (const uint8_t *)alt_title, strlen(alt_title), 2048);
    CHECK(alt_tok != 0);
    CHECK(log_has("d_mismatch.carpatch: archive checked, in use"));
    CHECK(g_ov_n == 2);
    if (g_ov_n >= 2) {
        CHECK(strcmp(g_ov[1].path, alt_title) == 0);
        CHECK(g_ov[1].off == 64 && g_ov[1].len == 16);
        CHECK(memcmp(g_ov[1].data, alt_new, 16) == 0);
    }

    /* --- uncompressed reads --- */
    pengvin_read_info_t info;
    memset(&info, 0, sizeof info);
    info.size = sizeof info;
    info.compression = PENGVIN_COMPRESSION_NONE;
    uint8_t buf[96];
    memcpy(buf, disk + 90, 64);
    info.offset = 90;
    info.source_size = 64;
    info.destination_size = 64;
    pengvin_read_plan_t plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_AS_USUAL);
    CHECK(g_w.after_read(0, tok, &info, buf, 64, 64, plan.cookie) == 64);
    CHECK(memcmp(buf + 10, inplace_new, 8) == 0);
    CHECK(memcmp(buf, disk + 90, 10) == 0 && memcmp(buf + 18, disk + 108, 46) == 0);

    /* grown part: read at its start gets new bytes */
    uint8_t gbuf[16];
    memcpy(gbuf, disk + 200, 8);
    info.offset = 200;
    info.source_size = 8;
    info.destination_size = 8;
    plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_AS_USUAL);
    CHECK(g_w.after_read(0, tok, &info, gbuf, 8, 8, plan.cookie) == 8);
    CHECK(memcmp(gbuf, znew, 8) == 0);

    /* inside the grown part but not at a start (old_length 8 <= 16): original */
    memcpy(gbuf, disk + 201, 8);
    info.offset = 201;
    plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_AS_USUAL);
    CHECK(g_w.after_read(0, tok, &info, gbuf, 8, 8, plan.cookie) == 8);
    CHECK(memcmp(gbuf, disk + 201, 8) == 0);

    /* interior read inside a grown part with old_length > 16 is patched, unless a
       neighbour's read start lies right there (then the neighbour answers) */
    memcpy(gbuf, disk + 410, 8);
    info.offset = 410;
    plan = g_w.before_read(0, tok, &info);
    CHECK(g_w.after_read(0, tok, &info, gbuf, 8, 8, plan.cookie) == 8);
    CHECK(memcmp(gbuf, neighbour_new + 30, 8) == 0);
    /* another interior offset with no neighbour start there stays with the inner part */
    memcpy(gbuf, disk + 405, 8);
    info.offset = 405;
    plan = g_w.before_read(0, tok, &info);
    CHECK(g_w.after_read(0, tok, &info, gbuf, 8, 8, plan.cookie) == 8);
    CHECK(memcmp(gbuf, interior_new + 5, 8) == 0);

    /* read at the grown part offset 400 (start): patched from new_bytes */
    memcpy(gbuf, disk + 400, 8);
    info.offset = 400;
    CHECK(g_w.after_read(0, tok, &info, gbuf, 8, 8, 0) == 8);
    CHECK(memcmp(gbuf, interior_new, 8) == 0);

    /* --- zlib reads --- */
    uint8_t out[64];
    memset(out, 0xEE, sizeof out);
    info.compression = PENGVIN_COMPRESSION_ZLIB;
    info.offset = 200;
    info.source_size = znew_len;
    info.destination_size = sizeof plain;
    plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_SKIP);
    CHECK(plan.cookie == 1);
    CHECK(g_w.after_read(0, tok, &info, out, sizeof plain, 0, plan.cookie) == (int64_t)sizeof plain);
    CHECK(memcmp(out, plain, sizeof plain) == 0);

    /* zlib inside the grown part, not at a start: not taken over */
    info.offset = 201;
    info.source_size = znew_len - 1;
    plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_AS_USUAL);
    memset(out, 0x5A, sizeof out);
    CHECK(g_w.after_read(0, tok, &info, out, sizeof plain, sizeof plain, plan.cookie) ==
          (int64_t)sizeof plain);
    CHECK(out[0] == 0x5A);

    /* BCPACK read meeting a grown part: ABI 1.6 cannot serve it, bytes unchanged */
    info.compression = PENGVIN_COMPRESSION_BCPACK;
    info.offset = 200;
    info.source_size = 8;
    info.destination_size = 8;
    memset(gbuf, 0x3C, 8);
    plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_AS_USUAL);
    CHECK(g_w.after_read(0, tok, &info, gbuf, 8, 8, plan.cookie) == 8);
    CHECK(gbuf[0] == 0x3C);
    CHECK(log_has("BCPACK read meets a grown part"));

    /* in-place part read via zlib: left to the host's VFS override (already
     * registered), so the watcher neither skips nor edits the decoded bytes */
    info.compression = PENGVIN_COMPRESSION_ZLIB;
    info.offset = 100;
    info.source_size = 8;
    info.destination_size = 8;
    plan = g_w.before_read(0, tok, &info);
    CHECK(plan.kind == PENGVIN_PLAN_AS_USUAL);

    /* --- close and shutdown --- */
    g_w.on_close(0, tok);
    g_w.on_close(0, tok_again);
    g_w.on_close(0, alt_tok);
    cb.shutdown(0);
    CHECK(g_unregistered == 2);
    CHECK(log_has("stopped (swapped reads:"));
    CHECK(log_has("zlib grown parts served: 1"));
    CHECK(log_has("grown-part reads left original: 1"));

    char cmd[600];
    snprintf(cmd, sizeof cmd, "rm -rf '%s'", root);
    if (system(cmd) != 0) fprintf(stderr, "warning: could not remove %s\n", root);

    printf("%d checks, %d failure(s)\n", g_checks, g_failures);
    return g_failures ? 1 : 0;
}
