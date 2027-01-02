/*
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * carswap for PengVIn (native Linux x86-64 mod, PengVIn mod ABI v1.6)
 *
 * Port of src/loader/carswap.c (Real Car Logos 1.9, by robin00795).  It reads the *.carpatch
 * files produced by the Windows/Linux installer from <mod folder>/carswap/ (or
 * <mod folder>/ itself when no carswap/ subfolder exists) and gives the game
 * the patched bytes in memory.  No game file is opened for writing.
 *
 * Interception strategy in PengVIn:
 *   - host->world.watch_files() sees every archive open (path + length) and
 *     every read (offset, sizes, compression), for both the title's ReadFile /
 *     NtReadFile path and DirectStorage.  Uncompressed reads are patched in
 *     after_read with the same range/answers rules as the original NtReadFile
 *     hook.
 *   - host->world.register_vfs_override() splices raw file bytes before
 *     DirectStorage decodes them.  It cannot be gated per read start, so it is
 *     only registered for parts with start_count == 0 (where the original
 *     loader applies the bytes to every overlapping read anyway; the file
 *     format guarantees old_length == new_length and no overlap with other
 *     parts).  Those parts therefore work for uncompressed, zlib and BCPACK
 *     DirectStorage requests alike.
 *   - Parts with start_count > 0 ("grown" parts, which may overlap the
 *     following entries in the archive) are never registered as VFS overrides.
 *     Uncompressed reads get them in after_read; pure-zlib DirectStorage
 *     requests are served from the original file with the exact swap rules and
 *     inflated by carswap itself (PLAN_SKIP).  BCPACK requests overlapping a
 *     grown part cannot be rewritten at the raw layer through ABI 1.6 (see
 *     linux/README.md, "Missing hook"); they are left unpatched rather than
 *     corrupting neighbouring entries.
 *
 * The archive signature check (NEEDS_UNSIGNED) is switched off in the title
 * image once with host->memory_ext.patch_live(), as the Windows loader did.
 * The optional added-car diagnostic watcher (peugeot205_modele.carpatch) runs
 * from the tick callback instead of its own thread.  The disabled upstream
 * rim-colour feature (start_colour() is commented out in 1.9) is not ported.
 *
 * Build: gcc -shared -fPIC -O2 -std=c11 -Wall -Wextra -I include -o carswap.so carswap.c -lz
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>
#include <zlib.h>

#include "pengvin_mod.h"

#define MAX_PATCHES 256
#define MAX_PARTS 16384
#define MAX_STARTS 4096u
#define NEEDS_UNSIGNED 1u
#define MAX_BOUND_PATHS 8
#define PATH_CAP 4096
#define MAX_OVERRIDE_CHUNK (64u << 20) /* host MAX_VFS_DATA_BYTES */
#define MAX_SKIP_SOURCE (64u << 20)
#define MAX_MISSING_LOGS 8

typedef struct Patch Patch;
typedef struct Part Part;

struct Patch {
    char name[128];
    uint64_t archive_size;
    uint32_t flags;
    int first, count;
    _Atomic int state; /* 0 not checked yet, 1 in use, 2 refused for good */
    int retry_warned;  /* a transient refusal was already logged */
    char *paths[MAX_BOUND_PATHS]; /* normalized title paths with overrides */
    int path_count;
};

struct Part {
    Patch *patch;
    uint64_t offset, old_length, new_length;
    uint32_t start_count;
    const uint8_t *starts;    /* start_count u64 little-endian values */
    const uint8_t *old_bytes; /* old_length bytes */
    const uint8_t *new_bytes; /* new_length bytes */
    _Atomic unsigned hits;
};

typedef struct Claim {
    Part **parts;
    int part_count;
    struct { uint64_t from, last; int part; } *index; /* by place; last: furthest end so far */
    uint64_t archive_size;
    char path_norm[PATH_CAP];
    int fd; /* host archive, kept for zlib requests that swap from the original */
    struct Claim *next;
} Claim;

static const pengvin_host_api_t *g_host;
static uintptr_t g_ctx;

static Patch g_patches[MAX_PATCHES];
static Part g_parts[MAX_PARTS];
static int g_patch_count, g_count;
static uint64_t g_first = UINT64_MAX, g_last;

static pthread_rwlock_t g_lock = PTHREAD_RWLOCK_INITIALIZER;
static pthread_mutex_t g_claim_lock = PTHREAD_MUTEX_INITIALIZER;
static Claim *g_claims;

static _Atomic int g_unsigned_ok;
static _Atomic unsigned g_told; /* parts named in the log, up to 200 */
static _Atomic int g_shutting;
static _Atomic int g_sig_attempts;

static uint64_t g_watcher_handle;
static uint64_t *g_override_handles;
static size_t g_override_count, g_override_cap;

/* Read-path counters, logged once at shutdown. */
static _Atomic uint64_t g_stat_swap_calls;    /* reads where swap_into replaced bytes */
static _Atomic uint64_t g_stat_zlib_served;   /* grown-part zlib reads served here */
static _Atomic uint64_t g_stat_grown_skipped; /* grown-part reads left original (BCPACK/mixed/too big) */

static char g_mod_dir[PATH_CAP];
static char g_patch_dir[PATH_CAP];
static const Patch *g_sheets; /* peugeot205_fiches.carpatch, kept for parity */

/* ---- logging ---- */

static void say(pengvin_log_level_t level, const char *fmt, ...) {
    if (!g_host || !g_host->log) return;
    char buf[1024];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(buf, sizeof buf, fmt, ap);
    va_end(ap);
    if (n < 0) return;
    if ((size_t)n >= sizeof buf) n = (int)sizeof buf - 1;
    pengvin_utf8_t msg = { (const uint8_t *)buf, (size_t)n };
    g_host->log(g_ctx, (pengvin_log_level_t)level, msg);
}

#define LOG_INFO(...) say(PENGVIN_LOG_INFO, __VA_ARGS__)
#define LOG_WARN(...) say(PENGVIN_LOG_WARN, __VA_ARGS__)
#define LOG_ERROR(...) say(PENGVIN_LOG_ERROR, __VA_ARGS__)

/* ---- small helpers ---- */

static uint32_t rd32le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static uint64_t rd64le(const uint8_t *p) {
    return (uint64_t)rd32le(p) | ((uint64_t)rd32le(p + 4) << 32);
}

static pengvin_utf8_t utf8_view(const char *s, size_t len) {
    pengvin_utf8_t v = { (const uint8_t *)s, len };
    return v;
}

static pengvin_utf8_t utf8_cstr(const char *s) { return utf8_view(s, strlen(s)); }

static void normalize_path(char *dst, size_t cap, const char *src) {
    size_t i = 0;
    for (; src[i] && i + 1 < cap; i++) {
        unsigned char c = (unsigned char)src[i];
        if (c == '\\') c = '/';
        if (c >= 'A' && c <= 'Z') c = (unsigned char)(c - 'A' + 'a');
        dst[i] = (char)c;
    }
    dst[i] = 0;
}

static int ends_with_ci(const char *s, const char *suffix) {
    size_t a = strlen(s), b = strlen(suffix);
    return a >= b && strcasecmp(s + a - b, suffix) == 0;
}

/* ---- patch file reading ---- */

/* Layout (little endian): "CARPATCH", u32 version 2, u32 flags, u32 parts,
 * u32 0, u64 archive size; per part: u64 offset, u64 old length, u64 new
 * length, u32 starts, u32 0, starts (u64 each), old bytes, new bytes. */

static uint64_t monotonic_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000ull + (uint64_t)ts.tv_nsec / 1000000ull;
}

/* The patch files stay mapped read-only for the life of the process: pages
 * fault in on demand and can be evicted, instead of every patch being copied
 * into the heap (~2.7 GB for the 39 files of 1.9). */
static const uint8_t *map_whole_file(const char *path, uint64_t *out_size) {
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return NULL;
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size < 32) {
        close(fd);
        return NULL;
    }
    uint64_t sz = (uint64_t)st.st_size;
    void *p = mmap(NULL, (size_t)sz, PROT_READ, MAP_PRIVATE, fd, 0);
    close(fd);
    if (p == MAP_FAILED) return NULL;
    *out_size = sz;
    return p;
}

static void unmap_whole_file(const uint8_t *d, uint64_t size) {
    if (d) munmap((void *)d, (size_t)size);
}

static void load_patch(const char *path, const char *name) {
    const uint8_t *d = NULL;
    uint64_t size = 0;
    d = map_whole_file(path, &size);
    if (!d) {
        LOG_WARN("%s: cannot be opened", name);
        return;
    }
    int ok = 0;
    uint32_t flags = 0, count = 0;
    uint64_t archive = 0, at = 32;
    if (d && size >= 32) {
        uint32_t version = rd32le(d + 8);
        flags = rd32le(d + 12);
        count = rd32le(d + 16);
        archive = rd64le(d + 24);
        ok = memcmp(d, "CARPATCH", 8) == 0 && version == 2 && !(flags & ~NEEDS_UNSIGNED) &&
             count > 0 && count <= (uint32_t)(MAX_PARTS - g_count) && g_patch_count < MAX_PATCHES;
    }
    Patch *p = &g_patches[ok ? g_patch_count : 0];
    for (uint32_t i = 0; ok && i < count; i++) {
        Part *r = &g_parts[g_count + (int)i];
        if (size - at < 32) {
            ok = 0;
            break;
        }
        r->offset = rd64le(d + at);
        r->old_length = rd64le(d + at + 8);
        r->new_length = rd64le(d + at + 16);
        r->start_count = rd32le(d + at + 24);
        at += 32;
        uint64_t left = size - at;
        uint64_t longest = r->new_length > r->old_length ? r->new_length : r->old_length;
        if (!r->old_length || !r->new_length || r->offset > archive || longest > archive - r->offset ||
            (!r->start_count && r->old_length != r->new_length) || r->start_count > MAX_STARTS ||
            longest > left) {
            ok = 0;
            break;
        }
        unsigned __int128 need = (unsigned __int128)r->old_length + (unsigned __int128)r->new_length +
                                 (unsigned __int128)8u * r->start_count;
        if (need > left) {
            ok = 0;
            break;
        }
        r->patch = p;
        r->hits = 0;
        r->starts = d + at;
        r->old_bytes = r->starts + 8ull * r->start_count;
        r->new_bytes = r->old_bytes + r->old_length;
        at += 8ull * r->start_count + r->old_length + r->new_length;
        for (int k = 0; k < g_count; k++) { /* two cars in one place: first stays */
            Part *o = &g_parts[k];
            if (o->patch->archive_size == archive && r->offset < o->offset + o->old_length &&
                o->offset < r->offset + r->old_length) {
                LOG_WARN("%s: replaces the same data as %s, ignored", name, o->patch->name);
                unmap_whole_file(d, size);
                return;
            }
        }
    }
    if (!ok || at != size) {
        LOG_WARN("%s: not a valid .carpatch file, ignored", name);
        unmap_whole_file(d, size);
        return;
    }
    /* The mapping is deliberately kept for the process lifetime (Part points into it). */
    snprintf(p->name, sizeof p->name, "%s", name);
    p->archive_size = archive;
    p->flags = flags;
    p->first = g_count;
    p->count = (int)count;
    p->path_count = 0;
    p->retry_warned = 0;
    atomic_store(&p->state, 0);
    for (int i = g_count; i < g_count + (int)count; i++) {
        Part *r = &g_parts[i];
        if (r->offset < g_first) g_first = r->offset;
        if (r->offset + r->new_length > g_last) g_last = r->offset + r->new_length;
    }
    g_count += (int)count;
    g_patch_count++;
    LOG_INFO("%s: active, %u parts", name, count);
}

static int patch_name_cmp(const void *a, const void *b) {
    return strcmp(*(const char *const *)a, *(const char *const *)b);
}

static void load_patches_from(const char *dir); /* defined below */
static int dir_has_file(const char *dir, const char *name) {
    char full[PATH_CAP];
    int wrote = snprintf(full, sizeof full, "%s/%s", dir, name);
    struct stat st;
    return wrote > 0 && (size_t)wrote < sizeof full && stat(full, &st) == 0 && S_ISREG(st.st_mode);
}

/* One text table holds the names of the cars and of the places, and one patch
 * only can replace it. The car mod brings noms_<language>, the city mod
 * lieux_<language> (places only) and lieux_<language>_voitures (both): which
 * one is used depends on what is in the folder. Returns 1 when `name` gives way
 * to another (Windows loader 2.4 `gives_way`). */
static int gives_way(const char *dir, const char *name) {
    int cars = strncasecmp(name, "noms_", 5) == 0;
    if (!cars && strncasecmp(name, "lieux_", 6) != 0) return 0;
    const char *lang = name + (cars ? 5 : 6);
    char langbuf[40];
    snprintf(langbuf, sizeof langbuf, "%s", lang);
    char *end = strchr(langbuf, '.');
    if (!end) return 0;
    *end = 0;
    int both = 0;
    size_t l = strlen(langbuf);
    if (!cars && l > 9 && strcasecmp(langbuf + l - 9, "_voitures") == 0) {
        langbuf[l - 9] = 0;
        both = 1;
    }
    char cars_name[64], both_name[64];
    snprintf(cars_name, sizeof cars_name, "noms_%s.carpatch", langbuf);
    snprintf(both_name, sizeof both_name, "lieux_%s_voitures.carpatch", langbuf);
    int has_cars = dir_has_file(dir, cars_name);
    int has_both = dir_has_file(dir, both_name);
    return cars ? has_both : both ? !has_cars : has_cars;
}

static void load_patches_from(const char *dir) {
    DIR *d = opendir(dir);
    if (!d) {
        LOG_WARN("patch folder %s cannot be opened", dir);
        return;
    }
    char **names = NULL;
    size_t n = 0, cap = 0;
    struct dirent *e;
    while ((e = readdir(d)) != NULL) {
        if (e->d_name[0] == '.' || !ends_with_ci(e->d_name, ".carpatch")) continue;
        char full[PATH_CAP];
        int wrote = snprintf(full, sizeof full, "%s/%s", dir, e->d_name);
        if (wrote < 0 || (size_t)wrote >= sizeof full) continue;
        struct stat st;
        if (stat(full, &st) != 0 || !S_ISREG(st.st_mode)) continue;
        if (n == cap) {
            size_t ncap = cap ? cap * 2 : 16;
            char **nn = realloc(names, ncap * sizeof *names);
            if (!nn) goto oom;
            names = nn;
            cap = ncap;
        }
        char *copy = strdup(e->d_name);
        if (!copy) goto oom;
        names[n++] = copy;
    }
    closedir(d);
    if (!n) {
        free(names);
        return;
    }
    qsort(names, n, sizeof *names, patch_name_cmp);
    for (size_t i = 0; i < n; i++) {
        if (gives_way(dir, names[i])) {
            LOG_INFO("%s: not needed, another one holds these names", names[i]);
        } else {
            char full[PATH_CAP];
            int wrote = snprintf(full, sizeof full, "%s/%s", dir, names[i]);
            if (wrote >= 0 && (size_t)wrote < sizeof full) load_patch(full, names[i]);
        }
        free(names[i]);
    }
    free(names);
    return;
oom:
    closedir(d);
    for (size_t i = 0; i < n; i++) free(names[i]);
    free(names);
    LOG_WARN("out of memory listing patch folder %s", dir);
}

/* ---- signature check ---- */

/* mov al,[rdx+8]; test al,1; sete dl; jmp (vicerpf's pattern) */
static const char k_check_pat[] = "8A 42 08 A8 01 0F 94 C2 E9";
/* same place once another mod switched it off: xor dl,dl; nop */
static const char k_check_off_pat[] = "8A 42 08 A8 01 30 D2 90 E9";

static void signature_check_off(int quiet) {
    if (atomic_load(&g_unsigned_ok)) return;
    if (!g_host || !g_host->title_base || g_host->title_image_size < 0x1000 ||
        !g_host->memory.read || !g_host->natives_ext.find_pattern_all ||
        !g_host->memory_ext.patch_live) {
        if (!quiet) LOG_WARN("signature check: title image unavailable");
        return;
    }
    int attempt = atomic_fetch_add(&g_sig_attempts, 1);
    if (attempt >= 3) return;

    uintptr_t base = g_host->title_base;
    size_t img = (size_t)g_host->title_image_size;
    uintptr_t found = 0, found_off = 0;
    size_t matches = 0, matches_off = 0;

    uint8_t dos[64];
    int parsed = 0;
    if (g_host->memory.read(base, dos, sizeof dos) && dos[0] == 'M' && dos[1] == 'Z') {
        uint32_t lfanew = rd32le(dos + 0x3c);
        if (lfanew > 0x40 && (size_t)lfanew + 26 <= img) {
            uint8_t nt[24];
            if (g_host->memory.read(base + lfanew, nt, sizeof nt) &&
                nt[0] == 'P' && nt[1] == 'E' && nt[2] == 0 && nt[3] == 0) {
                uint16_t magic = 0;
                if (g_host->memory.read(base + lfanew + 24, (uint8_t *)&magic, sizeof magic)) {
                    uint32_t nsec = (uint32_t)nt[6] | ((uint32_t)nt[7] << 8);
                    uint32_t optsz = (uint32_t)nt[20] | ((uint32_t)nt[21] << 8);
                    uint64_t sects = (uint64_t)lfanew + 24 + optsz;
                    if (magic == 0x020B && nsec > 0 && nsec < 256 && sects + (uint64_t)nsec * 40 <= img) {
                        parsed = 1;
                        for (uint32_t i = 0; i < nsec; i++) {
                            uint8_t sh[40];
                            if (!g_host->memory.read(base + sects + i * 40, sh, sizeof sh)) continue;
                            uint32_t vsize = rd32le(sh + 8);
                            uint32_t va = rd32le(sh + 12);
                            uint32_t chars = rd32le(sh + 36);
                            if (!(chars & 0x20000000u) || vsize < 9 || (uint64_t)va + vsize > img) continue;
                            uintptr_t start = base + va;
                            /* the whole section: the host only reports matches that fit inside it */
                            size_t len = (size_t)vsize;
                            uintptr_t hits[8];
                            size_t n = g_host->natives_ext.find_pattern_all(
                                g_host->natives_ext.ctx, start, len, utf8_cstr(k_check_pat), hits, 8);
                            if (n) {
                                if (matches == 0) found = hits[0];
                                matches += n;
                            }
                            n = g_host->natives_ext.find_pattern_all(
                                g_host->natives_ext.ctx, start, len, utf8_cstr(k_check_off_pat), hits, 8);
                            if (n) {
                                if (matches_off == 0) found_off = hits[0];
                                matches_off += n;
                            }
                        }
                    }
                }
            }
        }
    }
    if (!parsed) {
        if (!quiet) LOG_WARN("signature check: cannot read the title's PE sections");
        return;
    }
    if (matches == 0 && matches_off == 1) {
        atomic_store(&g_unsigned_ok, 1);
        LOG_INFO("signature check already off (game +0x%llX), by another mod",
                 (unsigned long long)(found_off - base));
        return;
    }
    if (matches != 1) {
        if (!quiet || matches) LOG_WARN("signature check: found %zu times in the game, left alone", matches);
        return;
    }
    static const uint8_t expected[3] = { 0x0F, 0x94, 0xC2 };
    static const uint8_t no[3] = { 0x30, 0xD2, 0x90 }; /* xor dl,dl; nop */
    if (!g_host->memory_ext.patch_live(g_host->memory_ext.ctx, found + 5, expected, no, sizeof no)) {
        LOG_WARN("signature check: patch_live failed");
        return;
    }
    atomic_store(&g_unsigned_ok, 1);
    LOG_INFO("signature check off in memory (game +0x%llX)", (unsigned long long)(found - base));
}

/* ---- world binding: paths, overrides, validation ---- */

static int patch_has_path(const Patch *p, const char *norm) {
    for (int i = 0; i < p->path_count; i++)
        if (strcmp(p->paths[i], norm) == 0) return 1;
    return 0;
}

static int add_override_handle(uint64_t h) {
    if (!h) return 0;
    if (g_override_count == g_override_cap) {
        size_t cap = g_override_cap ? g_override_cap * 2 : 64;
        uint64_t *nn = realloc(g_override_handles, cap * sizeof *nn);
        if (!nn) return 0;
        g_override_handles = nn;
        g_override_cap = cap;
    }
    g_override_handles[g_override_count++] = h;
    return 1;
}

/* Registers raw-layer VFS overrides for the parts that have no start gating.
 * The title path is entered as the suffix; the host normalizes separators and
 * case.  Must be called with the write lock held.  On failure every handle
 * registered here is unregistered again and 0 is returned. */
static int register_overrides_for_path(Patch *p, const char *title_path, size_t title_len) {
    size_t first_handle = g_override_count;
    for (int i = p->first; i < p->first + p->count; i++) {
        Part *r = &g_parts[i];
        if (r->start_count != 0) continue;
        uint64_t done = 0;
        while (done < r->new_length) {
            size_t chunk = (size_t)((r->new_length - done) > MAX_OVERRIDE_CHUNK ? MAX_OVERRIDE_CHUNK
                                                                              : (r->new_length - done));
            uint64_t h = g_host->world.register_vfs_override(
                g_host->world.ctx, utf8_view(title_path, title_len), r->offset + done,
                r->new_bytes + done, chunk);
            if (!h || !add_override_handle(h)) {
                if (h && g_host->world.unregister_vfs_override)
                    g_host->world.unregister_vfs_override(g_host->world.ctx, h);
                if (g_host->world.unregister_vfs_override)
                    for (size_t k = first_handle; k < g_override_count; k++)
                        g_host->world.unregister_vfs_override(g_host->world.ctx, g_override_handles[k]);
                g_override_count = first_handle;
                LOG_WARN("%s: could not register the VFS overrides; in-place parts stay on uncompressed reads only",
                         p->name);
                return 0;
            }
            done += chunk;
        }
    }
    return 1;
}

static int bind_patch_path(Patch *p, const char *title_path, size_t title_len, const char *norm) {
    if (patch_has_path(p, norm)) return 1;
    if (p->path_count >= MAX_BOUND_PATHS) {
        LOG_WARN("%s: more than %d archive paths, %s not tracked", p->name, MAX_BOUND_PATHS, norm);
        return 0;
    }
    char *copy = strdup(norm);
    if (!copy) {
        LOG_WARN("%s: out of memory, %s not tracked", p->name, norm);
        return 0;
    }
    if (!register_overrides_for_path(p, title_path, title_len)) {
        free(copy);
        return 0;
    }
    p->paths[p->path_count++] = copy;
    return 1;
}

static int resolve_host_path(const char *title_path, size_t title_len, char *out, size_t cap) {
    if (!g_host) return 0;
    if (g_host->session.to_host_path) {
        size_t n = g_host->session.to_host_path(g_host->session.ctx, utf8_view(title_path, title_len),
                                                (uint8_t *)out, cap);
        if (n > 0 && n < cap) {
            out[n] = 0;
            return 1;
        }
    }
    if (title_len > 0 && title_path[0] == '/') {
        if (title_len + 1 >= cap) return 0;
        memcpy(out, title_path, title_len);
        out[title_len] = 0;
        return 1;
    }
    if (g_host->title_dir.len > 0 && g_host->title_dir.data && title_len > 0) {
        char dir[PATH_CAP];
        size_t dn = g_host->title_dir.len < sizeof dir - 1 ? g_host->title_dir.len : sizeof dir - 1;
        memcpy(dir, g_host->title_dir.data, dn);
        dir[dn] = 0;
        /* G:\sub\file.rpf or \\?\G:\sub\file.rpf -> sub/file.rpf under the title folder. */
        size_t off = 0;
        if (title_len >= 4 && memcmp(title_path, "\\\\?\\", 4) == 0) off = 4;
        if (title_len >= off + 2 && title_path[off + 1] == ':') off += 2;
        while (off < title_len && (title_path[off] == '/' || title_path[off] == '\\')) off++;
        if (off >= title_len || title_len - off >= PATH_CAP) return 0;
        char rel[PATH_CAP];
        size_t rn = title_len - off;
        for (size_t i = 0; i < rn; i++) {
            char c = title_path[off + i];
            rel[i] = (c == '\\') ? '/' : c;
        }
        rel[rn] = 0;
        while (dn > 1 && dir[dn - 1] == '/') dir[--dn] = 0;
        int n = snprintf(out, cap, "%s/%s", dir, rel);
        return n > 0 && (size_t)n < cap;
    }
    return 0;
}

static int open_and_check_archive(const char *host_path, uint64_t archive_size) {
    int fd = open(host_path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return -1;
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) || (uint64_t)st.st_size != archive_size) {
        close(fd);
        return -1;
    }
    return fd;
}

static int pread_exact(int fd, void *buf, size_t len, uint64_t off) {
    size_t done = 0;
    while (done < len) {
        ssize_t n = pread(fd, (uint8_t *)buf + done, len - done, (off_t)(off + done));
        if (n < 0) {
            if (errno == EINTR) continue;
            return 0;
        }
        if (n == 0) return 0;
        done += (size_t)n;
    }
    return 1;
}

static int patch_usable(Patch *p, int fd, uint8_t *buf, size_t buf_len) {
    if (atomic_load(&p->state)) return atomic_load(&p->state) == 1;
    const char *why = NULL;
    int permanent = 0;
    if ((p->flags & NEEDS_UNSIGNED) && !atomic_load(&g_unsigned_ok)) why = "the signature check is still on";
    if (!why && fd < 0) why = "the archive cannot be checked";
    for (int i = p->first; !why && i < p->first + p->count; i++) {
        Part *r = &g_parts[i];
        if (r->old_length > buf_len) {
            why = "the archive cannot be checked";
            break;
        }
        if (!pread_exact(fd, buf, (size_t)r->old_length, r->offset)) {
            why = "the archive cannot be read";
            break;
        }
        if (memcmp(buf, r->old_bytes, (size_t)r->old_length) != 0) {
            why = "not the expected bytes (other game version?)";
            permanent = 1;
            break;
        }
    }
    if (!why) {
        LOG_INFO("%s: archive checked, in use", p->name);
        atomic_store(&p->state, 1);
        return 1;
    }
    if (permanent) {
        LOG_WARN("%s: %s, the original stays", p->name, why);
        atomic_store(&p->state, 2);
        return 0;
    }
    /* Host path not resolved yet, disk error or signature check not off yet: not a
       verdict on the archive. Leave state at 0 so a later open can try again. */
    if (!p->retry_warned) {
        p->retry_warned = 1;
        LOG_WARN("%s: %s, will retry on a later open", p->name, why);
    }
    return 0;
}

/* ---- file watcher callbacks ---- */

static int is_start(const Part *r, uint64_t at) {
    for (uint32_t i = 0; i < r->start_count; i++) {
        uint64_t s = rd64le(r->starts + 8u * i);
        if (s == at) return 1;
    }
    return 0;
}

/* Parts of a claim indexed by place (Windows loader 2.4 `g_index`): the
 * read path only looks at parts that can meet the requested range. */
#define MEET 256
static int by_index_place(const void *a, const void *b) {
    uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
    return x < y ? -1 : x > y;
}
static int by_index_number(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}
static void build_claim_index(Claim *c) {
    for (int i = 0; i < c->part_count; i++) {
        c->index[i].from = c->parts[i]->offset;
        c->index[i].part = i;
    }
    qsort(c->index, (size_t)c->part_count, sizeof *c->index, by_index_place);
    for (int i = 0; i < c->part_count; i++) {
        const Part *r = c->parts[c->index[i].part];
        uint64_t end = r->offset + (r->new_length > r->old_length ? r->new_length : r->old_length);
        c->index[i].last = i && c->index[i - 1].last > end ? c->index[i - 1].last : end;
    }
}

/* Parts that meet [at, end), in load order (last wins). -1: more than MEET. */
static int meeting(const Claim *c, uint64_t at, uint64_t end, int *found) {
    int low = 0, high = c->part_count, n = 0;
    while (low < high) {
        int mid = (low + high) / 2;
        if (c->index[mid].from < end) low = mid + 1;
        else high = mid;
    }
    for (int i = low - 1; i >= 0 && c->index[i].last > at; i--) {
        const Part *r = c->parts[c->index[i].part];
        if (at >= r->offset + r->new_length && at >= r->offset + r->old_length) continue;
        if (n == MEET) return -1;
        found[n++] = c->index[i].part;
    }
    if (n > 1) qsort(found, (size_t)n, sizeof *found, by_index_number);
    return n;
}

/* Iterates the parts of `c` that may meet [at, end); all of them if too many. */
#define EACH_MEETING(c, idx, at, end)                                                                             \
    int _found[MEET], _n = meeting((c), (at), (end), _found), _m = _n < 0 ? (c)->part_count : _n;                  \
    for (int _k = 0, idx; _k < _m && (idx = (_n < 0 ? _k : _found[_k]), 1); _k++)

/* Whether a part answers a read that begins at `at` (Windows loader 2.2 `answers`). */
static int answers(const Claim *c, const Part *r, uint64_t at) {
    if (!r->start_count || is_start(r, at)) return 1;
    /* a read inside an entry replaced where it stood (an added one has 16 old bytes)... */
    if (r->old_length <= 16 || at <= r->offset || at >= r->offset + r->old_length) return 0;
    /* ...unless a piece of a neighbour that grew begins right there. */
    EACH_MEETING(c, i, at, at + 1) {
        const Part *o = c->parts[i];
        if (o != r && o->start_count && at >= o->offset && at < o->offset + o->new_length &&
            o->patch->archive_size == r->patch->archive_size && atomic_load(&o->patch->state) != 2 &&
            is_start(o, at)) return 0;
    }
    return 1;
}

static void swap_into(const Claim *c, uint64_t at, uint8_t *buf, uint64_t got) {
    if (!got) return;
    if (at >= g_last) return;
    if (got > UINT64_MAX - at) got = UINT64_MAX - at;
    if (at + got <= g_first) return;
    int copied = 0;
    EACH_MEETING(c, k, at, at + got) {
        Part *r = c->parts[k];
        uint64_t end = r->offset + r->new_length;
        uint64_t from = at > r->offset ? at : r->offset;
        uint64_t to = at + got < end ? at + got : end;
        if (from >= to || !answers(c, r, at)) continue;
        memcpy(buf + (from - at), r->new_bytes + (from - r->offset), (size_t)(to - from));
        copied = 1;
        unsigned h = atomic_fetch_add(&r->hits, 1) + 1;
        if (h == 1 && atomic_fetch_add(&g_told, 1) < 200) {
            LOG_INFO("%s: part %d given (%llu bytes at +%llu)", r->patch->name,
                     (int)(r - &g_parts[r->patch->first]), (unsigned long long)(to - from),
                     (unsigned long long)(from - r->offset));
        }
    }
    if (copied) atomic_fetch_add(&g_stat_swap_calls, 1);
}

static uint64_t on_open(uintptr_t user, const uint8_t *path, size_t path_len, uint64_t file_len) {
    (void)user;
    if (atomic_load(&g_shutting) || !path || path_len == 0 || path_len >= PATH_CAP || path_len > PATH_CAP - 1)
        return 0;
    char title[PATH_CAP];
    memcpy(title, path, path_len);
    title[path_len] = 0;

    int has_size = 0;
    for (int i = 0; i < g_patch_count; i++) {
        if (g_patches[i].archive_size == file_len && atomic_load(&g_patches[i].state) != 2) {
            has_size = 1;
            break;
        }
    }
    if (!has_size) return 0;

    char norm[PATH_CAP];
    normalize_path(norm, sizeof norm, title);
    char host_path[PATH_CAP];
    host_path[0] = 0;
    int host_known = 0; /* 0 unresolved, 1 resolved path, -1 failed */
    int fd = -1;

    pthread_rwlock_wrlock(&g_lock);
    if (atomic_load(&g_shutting)) {
        pthread_rwlock_unlock(&g_lock);
        return 0;
    }
    for (int i = 0; i < g_patch_count; i++) {
        Patch *p = &g_patches[i];
        if (p->archive_size != file_len) continue;
        int st = atomic_load(&p->state);
        if (st == 2) continue;
        if (st == 0) {
            if (!host_known) {
                host_known = resolve_host_path(title, path_len, host_path, sizeof host_path) ? 1 : -1;
            }
            if (host_known < 0) {
                if (!p->retry_warned) {
                    p->retry_warned = 1;
                    LOG_WARN("%s: the archive path cannot be resolved yet, will retry on a later open", p->name);
                }
                continue;
            }
            if (fd < 0) fd = open_and_check_archive(host_path, file_len);
            size_t max_old = 0;
            for (int k = p->first; k < p->first + p->count; k++)
                if (g_parts[k].old_length > max_old) max_old = (size_t)g_parts[k].old_length;
            uint8_t *vbuf = max_old ? malloc(max_old) : NULL;
            if (max_old && !vbuf) {
                LOG_ERROR("%s: out of memory checking the archive", p->name);
                atomic_store(&p->state, 2);
                continue;
            }
            int ok = patch_usable(p, fd, vbuf, max_old);
            free(vbuf);
            if (!ok) continue;
            bind_patch_path(p, title, path_len, norm);
        } else {
            if (!patch_has_path(p, norm)) bind_patch_path(p, title, path_len, norm);
        }
    }

    Claim *c = calloc(1, sizeof *c);
    if (!c) {
        if (fd >= 0) close(fd);
        pthread_rwlock_unlock(&g_lock);
        return 0;
    }
    int total = 0;
    for (int i = 0; i < g_patch_count; i++) {
        Patch *p = &g_patches[i];
        if (p->archive_size == file_len && atomic_load(&p->state) == 1 && patch_has_path(p, norm))
            total += p->count;
    }
    if (!total) {
        if (fd >= 0) close(fd);
        free(c);
        pthread_rwlock_unlock(&g_lock);
        return 0;
    }
    c->parts = malloc((size_t)total * sizeof *c->parts);
    if (!c->parts) {
        if (fd >= 0) close(fd);
        free(c);
        pthread_rwlock_unlock(&g_lock);
        return 0;
    }
    int at = 0;
    for (int i = 0; i < g_patch_count; i++) {
        Patch *p = &g_patches[i];
        if (p->archive_size == file_len && atomic_load(&p->state) == 1 && patch_has_path(p, norm)) {
            for (int k = p->first; k < p->first + p->count; k++) c->parts[at++] = &g_parts[k];
        }
    }
    c->part_count = at;
    c->archive_size = file_len;
    snprintf(c->path_norm, sizeof c->path_norm, "%s", norm);
    c->index = malloc((size_t)at * sizeof *c->index);
    if (!c->index) {
        if (fd >= 0) close(fd);
        free(c->parts);
        free(c);
        pthread_rwlock_unlock(&g_lock);
        return 0;
    }
    build_claim_index(c);
    if (fd < 0) {
        if (!host_known) host_known = resolve_host_path(title, path_len, host_path, sizeof host_path) ? 1 : -1;
        if (host_known > 0) fd = open_and_check_archive(host_path, file_len);
    }
    c->fd = fd;
    pthread_mutex_lock(&g_claim_lock);
    c->next = g_claims;
    g_claims = c;
    pthread_mutex_unlock(&g_claim_lock);
    pthread_rwlock_unlock(&g_lock);
    return (uint64_t)(uintptr_t)c;
}

static void on_close(uintptr_t user, uint64_t token) {
    (void)user;
    Claim *c = (Claim *)(uintptr_t)token;
    if (!c) return;
    pthread_mutex_lock(&g_claim_lock);
    Claim **pp = &g_claims;
    while (*pp && *pp != c) pp = &(*pp)->next;
    if (*pp == c) *pp = c->next;
    pthread_mutex_unlock(&g_claim_lock);
    if (c->fd >= 0) close(c->fd);
    free(c->index);
    free(c->parts);
    free(c);
}

/* Whether a read at `offset` of `size` bytes enters a grown part (start_count > 0)
 * under the same starts_at rule as the Windows loader's swap(). */
static int grown_request(const Claim *c, uint64_t offset, uint64_t size) {
    if (!size || offset >= g_last) return 0;
    uint64_t req_end = size > UINT64_MAX - offset ? UINT64_MAX : offset + size;
    if (req_end <= g_first) return 0;
    EACH_MEETING(c, k, offset, req_end) {
        Part *r = c->parts[k];
        if (r->start_count == 0) continue;
        if (!answers(c, r, offset)) continue;
        uint64_t end = r->offset + r->new_length;
        uint64_t from = offset > r->offset ? offset : r->offset;
        uint64_t to = req_end < end ? req_end : end;
        if (from < to) return 1;
    }
    return 0;
}

static pengvin_read_plan_t on_before_read(uintptr_t user, uint64_t token, const pengvin_read_info_t *info) {
    (void)user;
    pengvin_read_plan_t plan = { PENGVIN_PLAN_AS_USUAL, 0, 0 };
    Claim *c = (Claim *)(uintptr_t)token;
    if (!c || !info) return plan;
    if (info->compression == PENGVIN_COMPRESSION_NONE) return plan;
    if (!grown_request(c, info->offset, info->source_size)) return plan;
    if (info->compression == PENGVIN_COMPRESSION_ZLIB && info->source_size <= MAX_SKIP_SOURCE && c->fd >= 0) {
        plan.kind = PENGVIN_PLAN_SKIP;
        plan.len = 0;
        plan.cookie = 1;
        return plan;
    }
    /* Not a plain zlib request we can serve ourselves: BCPACK (or zlib+BCPACK), or a
     * source larger than MAX_SKIP_SOURCE / unreadable archive.  ABI 1.6 has no hook
     * between the raw file read and the decode, so the grown part stays original. */
    atomic_fetch_add(&g_stat_grown_skipped, 1);
    static _Atomic unsigned logged;
    if (atomic_fetch_add(&logged, 1) < MAX_MISSING_LOGS) {
        if (info->compression == PENGVIN_COMPRESSION_ZLIB || (info->compression & PENGVIN_COMPRESSION_ZLIB))
            LOG_WARN("zlib read at +%llu (%llu bytes): grown part left original (source too large or archive unreadable)",
                     (unsigned long long)info->offset, (unsigned long long)info->source_size);
        else
            LOG_WARN("compressed read at +%llu (%llu bytes, compression %u): BCPACK read meets a grown part, left original (no raw-source hook in ABI 1.6)",
                     (unsigned long long)info->offset, (unsigned long long)info->source_size, info->compression);
    }
    return plan;
}

static int64_t serve_zlib(Claim *c, const pengvin_read_info_t *info, uint8_t *out, size_t out_len) {
    size_t src_len = (size_t)info->source_size;
    if (src_len == 0 || src_len > MAX_SKIP_SOURCE || out_len == 0) return -1;
    static _Thread_local uint8_t *src;
    static _Thread_local size_t src_cap;
    if (src_len > src_cap) {
        uint8_t *grown = realloc(src, src_len);
        if (!grown) {
            LOG_WARN("dstorage zlib read at +%llu: out of memory (%zu bytes)",
                     (unsigned long long)info->offset, src_len);
            return -1;
        }
        src = grown;
        src_cap = src_len;
    }
    if (!pread_exact(c->fd, src, src_len, info->offset)) {
        LOG_WARN("dstorage zlib read at +%llu: cannot read the original archive",
                 (unsigned long long)info->offset);
        return -1;
    }
    swap_into(c, info->offset, src, (uint64_t)src_len);
    uLongf dest_len = (uLongf)out_len;
    int z = uncompress(out, &dest_len, src, (uLong)src_len);
    if (z != Z_OK || (size_t)dest_len != out_len) {
        static _Atomic unsigned warned;
        if (atomic_fetch_add(&warned, 1) < MAX_MISSING_LOGS)
            LOG_WARN("dstorage zlib read at +%llu (%llu bytes): inflate failed (z=%d, out=%llu of %zu)",
                     (unsigned long long)info->offset, (unsigned long long)info->source_size, z,
                     (unsigned long long)dest_len, out_len);
        return -1;
    }
    atomic_fetch_add(&g_stat_zlib_served, 1);
    return (int64_t)out_len;
}

static int64_t on_after_read(uintptr_t user, uint64_t token, const pengvin_read_info_t *info,
                             uint8_t *out, size_t out_len, size_t filled, uint64_t cookie) {
    (void)user;
    Claim *c = (Claim *)(uintptr_t)token;
    if (!c || !info || !out) return (int64_t)filled;
    if (cookie != 0 && info->compression == PENGVIN_COMPRESSION_ZLIB)
        return serve_zlib(c, info, out, out_len);
    if (info->compression != PENGVIN_COMPRESSION_NONE) return (int64_t)filled;
    if (filled > out_len) filled = out_len;
    swap_into(c, info->offset, out, (uint64_t)filled);
    return (int64_t)filled;
}

/* ---- optional added-car diagnostics (peugeot205_modele.carpatch) ---- */

typedef struct { const char *label; uint32_t store; uint64_t name; } Watched;

#define FRAGMENTS 0xA92E8A0u /* car models */
#define DRAWABLES 0xAAD3DA0u /* scenery models, far outlines */
#define BVHS 0x8420980u      /* ray tracing */
static const Watched k_watched[] = {
    {"205 base model", FRAGMENTS, 0xC096617F4AA27449ull},    {"205 mid model", FRAGMENTS, 0x52FCCBC9A8762570ull},
    {"205 near model", FRAGMENTS, 0x860992814598E183ull},    {"205 base rays", BVHS, 0xC096617F4AA27449ull},
    {"205 mid rays", BVHS, 0x52FCCBC9A8762570ull},           {"205 near rays", BVHS, 0x860992814598E183ull},
    {"Blista base model", FRAGMENTS, 0x2C2AED8CDC208C27ull}, {"Blista mid model", FRAGMENTS, 0x49B9B7EB89D12D2Full},
    {"Blista near model", FRAGMENTS, 0x77D8238388EE1BADull}, {"Blista base rays", BVHS, 0x2C2AED8CDC208C27ull},
    {"Blista mid rays", BVHS, 0x49B9B7EB89D12D2Full},        {"Blista near rays", BVHS, 0x77D8238388EE1BADull},
    {"Blista outline", DRAWABLES, 0xF0793492D7D1FA19ull},
};
#define WATCHED_COUNT ((int)(sizeof k_watched / sizeof *k_watched))
static const struct { const char *label; uint32_t at; uint64_t name; } k_records[] = {
    {"205 model record", 0x9A631E8u, 0xC096617F4AA27449ull}, {"Blista model record", 0x9A631E8u, 0x2C2AED8CDC208C27ull},
    {"205 hull record", 0x93F35D0u, 0xC096617F4AA27449ull},  {"Blista hull record", 0x93F35D0u, 0x2C2AED8CDC208C27ull},
};
#define RECORDS_COUNT ((int)(sizeof k_records / sizeof *k_records))

static int g_watch_car;
static uint64_t g_watch_car_start;
static uint64_t g_watch_car_last_ms;
static int g_watch_car_lines;
static char g_watch_car_seen[WATCHED_COUNT + RECORDS_COUNT][160];

static int peek(uint64_t at, void *to, size_t n) {
    if (at <= 0xFFFF || !g_host || !g_host->memory.read) return 0;
    return g_host->memory.read((uintptr_t)at, (uint8_t *)to, n);
}

static void describe_file(uint64_t game, const Watched *w, char *out, size_t size) {
    uint64_t s = game + w->store;
    uint64_t entries, buckets, slots, bits, data = 0, states;
    uint32_t count, at, id, step, state = 0;
    struct { uint64_t name; uint32_t index, next; } e;
    if (!peek(s + 0x80, &entries, 8) || !peek(s + 0x90, &buckets, 8) || !peek(s + 0x98, &count, 4) || !count ||
        !peek(buckets + 4 * (w->name % count), &at, 4)) {
        snprintf(out, size, "list not ready");
        return;
    }
    for (int i = 0; at != UINT32_MAX && i < 100000; i++, at = e.next) {
        if (!peek(entries + 16ull * at, &e, 16)) break;
        if (e.name != w->name) continue;
        uint32_t index = e.index & 0x3FFFFF;
        uint8_t bit = 0;
        if (peek(s + 0x38, &slots, 8) && peek(s + 0x40, &step, 4) && peek(s + 0x60, &bits, 8) &&
            peek(bits + (index >> 3), &bit, 1) && ((bit >> (index & 7)) & 1))
            peek(slots + (uint64_t)index * step, &data, 8);
        if (peek(s + 8, &id, 4) && peek(game + 0xABCC598u, &states, 8))
            peek(states + 4ull * (id + index), &state, 4);
        snprintf(out, size, "known (no. %u), %s, state %08x", index, data ? "LOADED" : "not loaded", state);
        return;
    }
    snprintf(out, size, "NOT KNOWN");
}

static void describe_record(uint64_t game, int which, char *out, size_t size) {
    uint64_t manager, list, pool, key, data, lods, names, name[3] = { 0, 0, 0 };
    uint32_t count, off, n = 0;
    if (!peek(game + k_records[which].at, &manager, 8) || !peek(manager + 0x14, &count, 4) ||
        !peek(manager + 0x18, &list, 8) || !peek(game + 0xAB83EC0u, &pool, 8)) {
        snprintf(out, size, "list not ready");
        return;
    }
    for (uint32_t i = 0; i < count && i < 100000; i++) {
        if (!peek(list + 4ull * i, &off, 4) || !off || !peek(pool + off + 0x20, &key, 8) ||
            key != k_records[which].name)
            continue;
        uint8_t valid = 0;
        peek(pool + off + 0x19, &valid, 1);
        if (which < 2 && peek(pool + off + 0x10, &data, 8) && peek(data + 0x18, &lods, 8) &&
            peek(lods + 4, &n, 4) && peek(lods + 8, &names, 8))
            for (uint32_t k = 0; k < n && k < 3; k++) peek(names + 8ull * k, &name[k], 8);
        snprintf(out, size, "present (%u of %u), valid %u, %u models %016llx %016llx %016llx", i, count,
                 valid, n, (unsigned long long)name[0], (unsigned long long)name[1],
                 (unsigned long long)name[2]);
        return;
    }
    snprintf(out, size, "ABSENT (%u records)", count);
}

static void watch_car_tick(void) {
    if (!g_watch_car || g_watch_car_lines >= 1500 || !g_host) return;
    uint64_t now = monotonic_ms();
    if (now - g_watch_car_last_ms < 1000) return;
    g_watch_car_last_ms = now;
    uint64_t game = (uint64_t)g_host->title_base;
    for (int i = 0; i < WATCHED_COUNT + RECORDS_COUNT && g_watch_car_lines < 1500; i++) {
        char cur[160] = "";
        if (i < RECORDS_COUNT) describe_record(game, i, cur, sizeof cur);
        else describe_file(game, &k_watched[i - RECORDS_COUNT], cur, sizeof cur);
        if (strcmp(cur, g_watch_car_seen[i]) == 0) continue;
        snprintf(g_watch_car_seen[i], sizeof g_watch_car_seen[i], "%s", cur);
        LOG_INFO("[%llu s] %s: %s", (unsigned long long)((now - g_watch_car_start) / 1000),
                 i < RECORDS_COUNT ? k_records[i].label : k_watched[i - RECORDS_COUNT].label, cur);
        g_watch_car_lines++;
    }
}

/* ---- mod callbacks ---- */

static void on_tick(uintptr_t user, uint32_t frame, double dt, bool player_ready) {
    (void)user;
    (void)frame;
    (void)dt;
    (void)player_ready;
    watch_car_tick();
}

static void on_shutdown(uintptr_t user) {
    (void)user;
    atomic_store(&g_shutting, 1);
    /* Claims still alive here are deliberately not freed: the host only promises
     * that watcher state stays valid for the process (a callback may still run
     * after unwatch).  on_close frees claims during normal session teardown. */
    if (g_watcher_handle && g_host && g_host->world.unwatch_files) {
        g_host->world.unwatch_files(g_host->world.ctx, g_watcher_handle);
        g_watcher_handle = 0;
    }
    if (g_host && g_host->world.unregister_vfs_override) {
        for (size_t i = 0; i < g_override_count; i++)
            g_host->world.unregister_vfs_override(g_host->world.ctx, g_override_handles[i]);
    }
    free(g_override_handles);
    g_override_handles = NULL;
    g_override_count = g_override_cap = 0;
    if (g_host)
        LOG_INFO("stopped (swapped reads: %llu, zlib grown parts served: %llu, grown-part reads left original: %llu)",
                 (unsigned long long)atomic_load(&g_stat_swap_calls),
                 (unsigned long long)atomic_load(&g_stat_zlib_served),
                 (unsigned long long)atomic_load(&g_stat_grown_skipped));
}

bool pengvin_mod_entry(const pengvin_host_api_t *host, pengvin_mod_callbacks_t *callbacks) {
    if (!host || !callbacks) return false;
    if (host->abi_version != PENGVIN_MOD_ABI_VERSION) return false;
    if (host->size < sizeof(pengvin_host_api_t)) return false;
    if (callbacks->size < sizeof(pengvin_mod_callbacks_t)) return false;
    g_host = host;
    g_ctx = host->ctx;
    atomic_store(&g_shutting, 0);
    callbacks->tick = on_tick;
    callbacks->shutdown = on_shutdown;

    g_mod_dir[0] = 0;
    if (host->mod_dir.len > 0 && host->mod_dir.len < sizeof g_mod_dir) {
        memcpy(g_mod_dir, host->mod_dir.data, host->mod_dir.len);
        g_mod_dir[host->mod_dir.len] = 0;
    }

    const char *env_dir = getenv("CARSWAP_PATCH_DIR");
    if (env_dir && *env_dir) {
        snprintf(g_patch_dir, sizeof g_patch_dir, "%s", env_dir);
    } else if (g_mod_dir[0]) {
        char sub[PATH_CAP];
        int wrote = snprintf(sub, sizeof sub, "%s/carswap", g_mod_dir);
        struct stat st;
        if (wrote > 0 && (size_t)wrote < sizeof sub && stat(sub, &st) == 0 && S_ISDIR(st.st_mode))
            snprintf(g_patch_dir, sizeof g_patch_dir, "%s", sub);
        else
            snprintf(g_patch_dir, sizeof g_patch_dir, "%s", g_mod_dir);
    } else {
        LOG_ERROR("mod folder unknown; cannot find .carpatch files");
        return true;
    }

    load_patches_from(g_patch_dir);
    if (!g_count) {
        LOG_INFO("no active car: nothing is changed");
        return true;
    }

    for (int i = 0; i < g_patch_count; i++) {
        if (strcasecmp(g_patches[i].name, "peugeot205_fiches.carpatch") == 0) g_sheets = &g_patches[i];
        if (strcasecmp(g_patches[i].name, "peugeot205_modele.carpatch") == 0) {
            g_watch_car = 1;
            g_watch_car_start = monotonic_ms();
            g_watch_car_last_ms = 0;
        }
    }

    int any_unsigned = 0;
    for (int i = 0; i < g_patch_count; i++)
        if (g_patches[i].flags & NEEDS_UNSIGNED) any_unsigned = 1;
    if (any_unsigned) signature_check_off(0);

    if (!host->world.watch_files || !host->world.register_vfs_override) {
        LOG_ERROR("this PengVIn build has no file watcher / VFS override API");
        return false;
    }
    pengvin_file_watcher_t w;
    memset(&w, 0, sizeof w);
    w.size = PENGVIN_FILE_WATCHER_SIZE_V1_6;
    w.on_open = on_open;
    w.on_close = on_close;
    w.before_read = on_before_read;
    w.after_read = on_after_read;
    w.on_object = NULL;
    g_watcher_handle = host->world.watch_files(host->world.ctx, &w, 0);
    if (!g_watcher_handle) {
        LOG_ERROR("watch_files failed");
        return false;
    }

    LOG_INFO("ready (patches: %d, parts: %d, patch folder: %s)", g_patch_count, g_count, g_patch_dir);
    return true;
}
