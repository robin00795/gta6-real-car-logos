/* carswap: a mod for Larp that gives the game other bytes for chosen parts of its archives.
 *
 * Larp (Vodka) and Bogdy (VIctory) load every .dll of their mods folder at startup, before the game. This one reads the *.carpatch
 * files in the "carswap" folder beside it and watches NtReadFile, through which every archive is read
 * (Larp's DirectStorage by larp.exe's own import, ReadFile by kernelbase's). When a read covers a
 * patched part, the bytes are swapped in memory after the read. No game file is opened for writing.
 * Without an active .carpatch nothing is hooked at all.
 *
 * A part may be longer than what it replaces (its archive's table, patched too, gives the new sizes).
 * In the file, its end lies over other entries' data, so it is only given to reads that start exactly
 * where one of its pieces starts, which is how the game reads them, or inside what it replaces.
 *
 * The game refuses an archive whose table was changed, because its signature no longer matches. A
 * patch that changes a table says so, and only then that check is switched off, in memory, as vicerpf's
 * mod loader does. For offline play only.
 *
 * A patch is used whole or not at all: the archive must have the exact size the patch was made for,
 * every part must hold the original bytes (checked once, at the first read that meets the patch), and
 * the signature check must be off if it has to be. So a patch for another version of the game does nothing.
 *
 * Fork notes (perf + stability):
 *  - .carpatch files are memory-mapped read-only instead of copied into private committed memory, so a
 *    ~2.8 GB patch set no longer sits in RAM for the whole session.
 *  - parts are indexed per archive size and sorted by offset: a read is O(log n + parts it meets), not
 *    a scan of all parts.
 *  - archive checks (reading back the original bytes) run on a background thread, not inside the game's
 *    read call. Patches that change lengths / add entries (table patches) still block the first read that
 *    needs them until their check is done, because they must never be seen half-applied; plain in-place
 *    picture patches are simply skipped until ready (they only affect what a badge looks like).
 *  - a read that comes back STATUS_PENDING is waited for and swapped when it completes, rather than left
 *    with its original bytes; the caller still receives STATUS_PENDING as before.
 *  - no logging / flushing from the read path.
 *
 * Build: gcc -O2 -Wall -Wextra -shared -static -o carswap.dll carswap.c -luser32
 *        (or src/loader/build.cmd with Visual Studio)
 */
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>
#include <winternl.h>
#define PSAPI_VERSION 2 /* kernel32's own K32 functions */
#include <psapi.h>

#define MAX_PATCHES 128
#ifndef MAX_PARTS
#define MAX_PARTS 8192
#endif
#define NEEDS_UNSIGNED 1u
#define MAX_ARCHIVES 64
#define S_PENDING_STATUS 0x103L

typedef struct {
    wchar_t name[64];
    uint64_t archive_size;
    uint32_t flags;
    int first, count;
    int structural;            /* changes lengths / adds entries: must be checked before any byte is served */
    volatile LONG state;       /* 0 not checked yet, 1 being checked, 2 in use, 3 refused */
    HANDLE done;               /* manual-reset event, set when the check of this patch has ended */
} Patch;

typedef struct {
    Patch *patch;
    uint64_t offset, old_length, new_length;
    uint32_t start_count; /* 0: replaced in place, for any read */
    const uint8_t *starts, *old_bytes, *new_bytes;
    volatile LONG hits;
} Part;

typedef struct {
    uint64_t size;
    int count;
    Part **parts;              /* sorted by offset, never overlapping */
    wchar_t path[1024];        /* archive path, learned from the game's own handle */
    volatile LONG path_state;  /* 0 unknown, 1 resolving, 2 known, 3 failed */
    volatile LONG queued;      /* handed to the validation thread */
} Archive;

typedef NTSTATUS(NTAPI *ReadFn)(HANDLE, HANDLE, PIO_APC_ROUTINE, PVOID, PIO_STATUS_BLOCK, PVOID, ULONG,
                                PLARGE_INTEGER, PULONG);

static Patch g_patches[MAX_PATCHES];
static Part g_parts[MAX_PARTS];
static int g_patch_count, g_count;
static uint64_t g_first = UINT64_MAX, g_last;
static ReadFn g_read;
static FILE *g_log;
static CRITICAL_SECTION g_lock;
static volatile LONG g_unsigned_ok, g_pending;
static volatile LONG g_sheet_read; /* a part of the cars' sheets was given since the last look through memory */
static const Patch *g_sheets;      /* peugeot205_fiches.carpatch */
static wchar_t g_colour_file[MAX_PATH + 300];

static Archive g_archives[MAX_ARCHIVES];
static int g_archive_count;
static CRITICAL_SECTION g_queue_lock;
static Archive *g_queue[MAX_ARCHIVES];
static int g_qhead, g_qtail;
static HANDLE g_queue_event;
static volatile LONG g_pending_done, g_pending_timeout;

static void say(const char *fmt, ...) {
    if (!g_log) return;
    EnterCriticalSection(&g_lock);
    va_list ap;
    va_start(ap, fmt);
    vfprintf(g_log, fmt, ap);
    va_end(ap);
    fputc('\n', g_log);
    fflush(g_log);
    LeaveCriticalSection(&g_lock);
}

/* ---- the index ---- */

static int cmp_part(const void *x, const void *y) {
    const Part *a = *(Part *const *)x, *b = *(Part *const *)y;
    return a->offset < b->offset ? -1 : a->offset > b->offset ? 1 : 0;
}

static int build_index(void) {
    for (int i = 0; i < g_patch_count; i++) {
        uint64_t sz = g_patches[i].archive_size;
        Archive *a = NULL;
        for (int k = 0; k < g_archive_count; k++)
            if (g_archives[k].size == sz) { a = &g_archives[k]; break; }
        if (!a) {
            if (g_archive_count >= MAX_ARCHIVES) return 0;
            a = &g_archives[g_archive_count++];
            memset(a, 0, sizeof *a);
            a->size = sz;
        }
        a->count += g_patches[i].count;
    }
    for (int k = 0; k < g_archive_count; k++) {
        Archive *a = &g_archives[k];
        a->parts = malloc(sizeof(Part *) * (size_t)a->count);
        if (!a->parts) return 0;
        int n = 0;
        for (int i = 0; i < g_patch_count; i++)
            if (g_patches[i].archive_size == a->size)
                for (int j = g_patches[i].first; j < g_patches[i].first + g_patches[i].count; j++)
                    a->parts[n++] = &g_parts[j];
        qsort(a->parts, (size_t)a->count, sizeof(Part *), cmp_part);
    }
    return 1;
}

static Archive *archive_for_size(uint64_t size) {
    for (int k = 0; k < g_archive_count; k++)
        if (g_archives[k].size == size) return &g_archives[k];
    return NULL;
}

static void learn_path(Archive *a, HANDLE file) {
    if (InterlockedCompareExchange(&a->path_state, 1, 0) != 0) {
        while (InterlockedCompareExchange(&a->path_state, 0, 0) == 1) SwitchToThread();
        return;
    }
    wchar_t tmp[1024];
    DWORD n = GetFinalPathNameByHandleW(file, tmp, 1024, FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    if (n > 0 && n < 1024) {
        EnterCriticalSection(&g_lock);
        wcscpy(a->path, tmp);
        LeaveCriticalSection(&g_lock);
        InterlockedExchange(&a->path_state, 2);
    } else {
        InterlockedExchange(&a->path_state, 3);
    }
}

static void queue_archive(Archive *a) {
    if (InterlockedExchange(&a->queued, 1)) return;
    EnterCriticalSection(&g_queue_lock);
    if (g_qtail < MAX_ARCHIVES) g_queue[g_qtail++] = a;
    LeaveCriticalSection(&g_queue_lock);
    SetEvent(g_queue_event);
}

/* ---- checks (background thread, never in the game's read call) ---- */

/* Reads the original bytes of every part of p from a synchronous handle on the archive and compares them. */
static int check_original(HANDLE own, const Patch *p) {
    uint8_t *buf = malloc(1u << 20);
    if (!buf) return 0;
    int same = 1;
    for (int i = p->first; same && i < p->first + p->count; i++) {
        const Part *r = &g_parts[i];
        uint64_t done = 0;
        while (done < r->old_length) {
            uint64_t left = r->old_length - done;
            ULONG want = left < (1u << 20) ? (ULONG)left : (1u << 20);
            IO_STATUS_BLOCK io = {0};
            LARGE_INTEGER at;
            at.QuadPart = (LONGLONG)(r->offset + done);
            NTSTATUS s = g_read(own, NULL, NULL, NULL, &io, buf, want, &at, NULL);
            if (s != 0 || !io.Information) { same = 0; break; }
            if (memcmp(buf, r->old_bytes + done, (size_t)io.Information) != 0) { same = 0; break; }
            done += io.Information;
        }
    }
    free(buf);
    return same;
}

static HANDLE open_archive(const wchar_t *path) {
    return CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                       FILE_ATTRIBUTE_NORMAL, NULL);
}

static void finish_patch(Patch *p, int ok, const char *why) {
    if (!ok) say("%ls: %s, the original stays", p->name, why);
    else say("%ls: archive checked, in use", p->name);
    InterlockedExchange(&p->state, ok ? 2 : 3);
    if (p->done) SetEvent(p->done);
}

static void validate_archive(Archive *a) {
    while (InterlockedCompareExchange(&a->path_state, 0, 0) == 1) SwitchToThread();
    if (InterlockedCompareExchange(&a->path_state, 0, 0) != 2) {
        for (int i = 0; i < g_patch_count; i++) {
            Patch *p = &g_patches[i];
            if (p->archive_size == a->size && InterlockedCompareExchange(&p->state, 1, 0) == 0)
                finish_patch(p, 0, "the archive cannot be opened");
        }
        return;
    }
    HANDLE own = open_archive(a->path);
    for (int i = 0; i < g_patch_count; i++) {
        Patch *p = &g_patches[i];
        if (p->archive_size != a->size) continue;
        if (InterlockedCompareExchange(&p->state, 1, 0) != 0) continue;
        const char *why = NULL;
        if (own == INVALID_HANDLE_VALUE) why = "the archive cannot be opened";
        else if (!check_original(own, p)) why = "not the expected bytes (other game version?)";
        else if (p->flags & NEEDS_UNSIGNED) {
            /* the game image must have been found for the signature check to be off; it is by the time archives are read */
            ULONGLONG start = GetTickCount64();
            while (!g_unsigned_ok && GetTickCount64() - start < 30000) Sleep(20);
            if (!g_unsigned_ok) why = "the signature check is still on";
        }
        finish_patch(p, !why, why ? why : "");
    }
    if (own != INVALID_HANDLE_VALUE) CloseHandle(own);
}

static DWORD WINAPI validate_worker(LPVOID unused) {
    (void)unused;
    for (;;) {
        WaitForSingleObject(g_queue_event, INFINITE);
        for (;;) {
            Archive *a = NULL;
            EnterCriticalSection(&g_queue_lock);
            if (g_qhead == g_qtail) {
                g_qhead = g_qtail = 0;
                ResetEvent(g_queue_event);
            } else {
                a = g_queue[g_qhead++];
            }
            LeaveCriticalSection(&g_queue_lock);
            if (!a) break;
            validate_archive(a);
        }
    }
    return 0;
}

/* ---- the swap ---- */

static int starts_at(const Part *r, uint64_t at) {
    /* a read that goes on inside an entry which was replaced where it stood (an added one has 16 old bytes) */
    if (r->old_length > 16 && at > r->offset && at < r->offset + r->old_length) return 1;
    for (uint32_t i = 0; i < r->start_count; i++) {
        uint64_t s;
        memcpy(&s, r->starts + 8 * i, 8);
        if (s == at) return 1;
    }
    return 0;
}

static int ready_or_wait(Patch *p) {
    LONG st = InterlockedCompareExchange(&p->state, 0, 0);
    if (st == 2) return 1;
    if (st == 3) return 0;
    if (!p->structural) return 0; /* check still running: keep the game's own bytes (a badge only, nothing structural) */
    /* table / length-changing patch: never serve a read from it before its check has passed */
    if (p->done) WaitForSingleObject(p->done, 15000);
    return InterlockedCompareExchange(&p->state, 0, 0) == 2;
}

static void swap(Archive *a, uint8_t *buffer, uint64_t at, uint64_t got) {
    /* parts of an archive are sorted by offset and never overlap: find the last one starting at or before at */
    int lo = 0, hi = a->count;
    while (lo < hi) {
        int mid = lo + (hi - lo) / 2;
        if (a->parts[mid]->offset <= at) lo = mid + 1;
        else hi = mid;
    }
    int i = lo > 0 ? lo - 1 : 0;
    uint64_t end = at + got;
    for (; i < a->count; i++) {
        Part *r = a->parts[i];
        if (r->offset >= end) break;
        uint64_t from = at > r->offset ? at : r->offset;
        uint64_t to = end < r->offset + r->new_length ? end : r->offset + r->new_length;
        if (from >= to) continue;
        if (r->start_count && !starts_at(r, at)) continue;
        if (!ready_or_wait(r->patch)) continue;
        memcpy(buffer + (from - at), r->new_bytes + (from - r->offset), to - from);
        if (r->patch == g_sheets) InterlockedExchange(&g_sheet_read, 1);
        InterlockedIncrement(&r->hits);
    }
}

static NTSTATUS NTAPI read_hook(HANDLE file, HANDLE event, PIO_APC_ROUTINE apc, PVOID ctx, PIO_STATUS_BLOCK io,
                                PVOID buffer, ULONG length, PLARGE_INTEGER offset, PULONG key) {
    /* copied before the call: the caller may reuse it. Without one, the file's own position is used */
    int64_t at = offset ? offset->QuadPart : -1;
    NTSTATUS status = g_read(file, event, apc, ctx, io, buffer, length, offset, key);
    int pending = 0;
    if (status == (NTSTATUS)S_PENDING_STATUS && io && at >= 0 && (uint64_t)at < g_last && (uint64_t)at + length > g_first) {
        /* Still under way: its bytes cannot be swapped yet. Wait here until it has finished, then swap, so a
         * patched region is never handed back with its original bytes. The caller still gets STATUS_PENDING
         * and follows its own completion path as before. */
        ULONGLONG start = GetTickCount64();
        int spins = 0, timed_out = 0;
        while (InterlockedCompareExchange((volatile LONG *)&io->Status, 0, 0) == S_PENDING_STATUS) {
            if (spins++ < 2000) SwitchToThread();
            else Sleep(1);
            if (GetTickCount64() - start > 5000) { timed_out = 1; break; }
        }
        if (timed_out) {
            if (InterlockedIncrement(&g_pending_timeout) <= 4)
                say("a read still under way after 5 s was left alone (%lu bytes at %lld)", length, (long long)at);
            return status;
        }
        if (InterlockedCompareExchange((volatile LONG *)&io->Status, 0, 0) != 0) return status; /* it failed */
        if (InterlockedIncrement(&g_pending_done) <= 4)
            say("a read that ended later was swapped (%lu bytes at %lld)", length, (long long)at);
        pending = 1;
    }
    if (!pending && status != 0) return status;
    if (!io || !buffer || !io->Information) return status;
    uint64_t got = io->Information;
    DWORD error = GetLastError();
    if (at < 0) {
        LARGE_INTEGER zero, now;
        zero.QuadPart = 0;
        at = SetFilePointerEx(file, zero, &now, FILE_CURRENT) ? now.QuadPart - (int64_t)got : -1;
    }
    if (at >= 0 && (uint64_t)at < g_last && (uint64_t)at + got > g_first) {
        LARGE_INTEGER size;
        if (GetFileSizeEx(file, &size)) {
            Archive *a = archive_for_size((uint64_t)size.QuadPart);
            if (a) {
                if (InterlockedCompareExchange(&a->path_state, 0, 0) == 0) learn_path(a, file);
                queue_archive(a);
                swap(a, buffer, (uint64_t)at, got);
            }
        }
    }
    SetLastError(error);
    return status;
}

/* ---- the patch files ---- */

/* Room for a mapping, far from everything else. Launchers need free pages within 2 GB of the game for their
 * hooks: without them Suspect gives up its fast graphics heap (5 frames a second). Windows puts nothing here
 * by itself. The .carpatch files are mapped read-only from disk, not copied: pages the game never needs are
 * never read, and the system can drop the clean pages whenever RAM is wanted. */
static uint64_t g_map_next = 0x400000000000ull; /* 64 TB */

static uint8_t *map_patch(const wchar_t *path, uint64_t *size_out) {
    HANDLE f = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                           FILE_ATTRIBUTE_NORMAL, NULL);
    if (f == INVALID_HANDLE_VALUE) return NULL;
    LARGE_INTEGER sz;
    sz.QuadPart = 0;
    uint8_t *view = NULL;
    if (GetFileSizeEx(f, &sz) && sz.QuadPart >= 32 && sz.QuadPart < (1ll << 31)) {
        HANDLE m = CreateFileMappingW(f, NULL, PAGE_READONLY, 0, 0, NULL);
        if (m) {
            uint64_t span = ((uint64_t)sz.QuadPart + 0xFFFFull) & ~0xFFFFull;
            for (int i = 0; i < 64 && !view; i++) {
                uint64_t base = g_map_next;
                g_map_next += span + 0x10000ull;
                view = (uint8_t *)MapViewOfFileEx(m, FILE_MAP_READ, 0, 0, 0, (void *)(uintptr_t)base);
            }
            if (!view) view = (uint8_t *)MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
            CloseHandle(m);
        }
    }
    CloseHandle(f);
    if (!view) return NULL;
    *size_out = (uint64_t)sz.QuadPart;
    return view;
}

/* Layout (little endian): "CARPATCH", u32 version 2, u32 flags, u32 parts, u32 0, u64 archive size; per
 * part: u64 offset, u64 old length, u64 new length, u32 starts, u32 0, the starts (u64 each), the
 * original bytes, the new bytes. The parts point into the mapped file. */
static void load_patch(const wchar_t *path, const wchar_t *name) {
    uint64_t size = 0;
    uint8_t *d = map_patch(path, &size);
    if (!d) {
        say("%ls: cannot be opened", name);
        return;
    }
    uint32_t version = 0, flags = 0, count = 0;
    uint64_t at = 32, archive = 0;
    int ok = size >= 32;
    if (ok) {
        memcpy(&version, d + 8, 4);
        memcpy(&flags, d + 12, 4);
        memcpy(&count, d + 16, 4);
        memcpy(&archive, d + 24, 8);
        ok = memcmp(d, "CARPATCH", 8) == 0 && version == 2 && !(flags & ~NEEDS_UNSIGNED) && count > 0 &&
             count <= (uint32_t)(MAX_PARTS - g_count) && g_patch_count < MAX_PATCHES;
    }
    Patch *p = &g_patches[ok ? g_patch_count : 0];
    int structural = (flags & NEEDS_UNSIGNED) != 0;
    for (uint32_t i = 0; ok && i < count; i++) {
        Part *r = &g_parts[g_count + i];
        if (size - at < 32) { ok = 0; break; }
        memcpy(&r->offset, d + at, 8);
        memcpy(&r->old_length, d + at + 8, 8);
        memcpy(&r->new_length, d + at + 16, 8);
        memcpy(&r->start_count, d + at + 24, 4);
        at += 32;
        uint64_t left = size - at, longest = r->new_length > r->old_length ? r->new_length : r->old_length;
        if (!r->old_length || !r->new_length || r->offset > archive || longest > archive - r->offset ||
            (!r->start_count && r->old_length != r->new_length) || r->start_count > 4096 ||
            longest > left || r->old_length + r->new_length + 8ull * r->start_count > left) { ok = 0; break; }
        if (r->old_length != r->new_length || r->start_count) structural = 1;
        r->patch = p;
        r->hits = 0;
        r->starts = d + at;
        r->old_bytes = r->starts + 8ull * r->start_count;
        r->new_bytes = r->old_bytes + r->old_length;
        at += 8ull * r->start_count + r->old_length + r->new_length;
        for (int k = 0; k < g_count; k++) { /* two cars in one place: the first one stays */
            Part *o = &g_parts[k];
            if (o->patch->archive_size == archive && r->offset < o->offset + o->old_length && o->offset < r->offset + r->old_length) {
                say("%ls: replaces the same data as %ls, ignored", name, o->patch->name);
                UnmapViewOfFile(d);
                return;
            }
        }
    }
    if (!ok || at != size) {
        say("%ls: not a valid .carpatch file, ignored", name);
        UnmapViewOfFile(d);
        return;
    }
    _snwprintf(p->name, 63, L"%ls", name);
    p->archive_size = archive;
    p->flags = flags;
    p->first = g_count;
    p->count = (int)count;
    p->structural = structural;
    p->state = 0;
    p->done = CreateEventW(NULL, TRUE, FALSE, NULL);
    for (int i = g_count; i < g_count + (int)count; i++) {
        Part *r = &g_parts[i];
        if (r->offset < g_first) g_first = r->offset;
        if (r->offset + r->new_length > g_last) g_last = r->offset + r->new_length;
    }
    g_count += (int)count;
    g_patch_count++;
    say("%ls: active, %u parts%s", name, count, structural ? " (table)" : "");
}

/* ---- the signature check ---- */

/* mov al,[rdx+8]; test al,1; sete dl; jmp: "check this archive's signature?" (vicerpf, vicerpf_mods.cpp) */
static const uint8_t k_check[] = {0x8A, 0x42, 0x08, 0xA8, 0x01, 0x0F, 0x94, 0xC2, 0xE9};
/* the same place once another mod has switched it off: WardrobeStudioArchives writes the same xor dl,dl; nop */
static const uint8_t k_check_off[] = {0x8A, 0x42, 0x08, 0xA8, 0x01, 0x30, 0xD2, 0x90, 0xE9};

static int can_read(const MEMORY_BASIC_INFORMATION *m) {
    return m->State == MEM_COMMIT && !(m->Protect & PAGE_GUARD) &&
           m->Protect & (PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY);
}

static int all_readable(const uint8_t *p, const uint8_t *end) {
    MEMORY_BASIC_INFORMATION m;
    for (; p < end; p = (const uint8_t *)m.BaseAddress + m.RegionSize)
        if (!VirtualQuery(p, &m, sizeof m) || !can_read(&m)) return 0;
    return 1;
}

/* `quiet`: this image may well not be the game, so finding nothing is not worth a line */
static void signature_check_off(uint8_t *base, int quiet) {
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_SECTION_HEADER *s = IMAGE_FIRST_SECTION(nt);
    uint8_t *found = NULL, *found_off = NULL;
    int matches = 0, matches_off = 0;
    for (int i = 0; i < nt->FileHeader.NumberOfSections; i++) {
        if (!(s[i].Characteristics & IMAGE_SCN_MEM_EXECUTE) || s[i].Misc.VirtualSize < sizeof k_check) continue;
        uint8_t *p = base + s[i].VirtualAddress, *end = p + s[i].Misc.VirtualSize - sizeof k_check + 1;
        if (!all_readable(p, end + sizeof k_check - 1)) continue;
        while (p < end && (p = memchr(p, k_check[0], (size_t)(end - p)))) {
            if (memcmp(p, k_check, sizeof k_check) == 0) found = p, matches++;
            else if (memcmp(p, k_check_off, sizeof k_check_off) == 0) found_off = p, matches_off++;
            p++;
        }
    }
    if (matches == 0 && matches_off == 1) {
        InterlockedExchange(&g_unsigned_ok, 1);
        say("signature check already off (game +0x%llX), by another mod", (unsigned long long)(found_off - base));
        return;
    }
    if (matches != 1) {
        if (!quiet || matches) say("signature check: found %d times in the game, left alone", matches);
        return;
    }
    static const uint8_t no[3] = {0x30, 0xD2, 0x90}; /* xor dl,dl; nop: "no" */
    DWORD old;
    if (!VirtualProtect(found + 5, sizeof no, PAGE_EXECUTE_READWRITE, &old)) {
        say("signature check: VirtualProtect failed (%lu)", GetLastError());
        return;
    }
    memcpy(found + 5, no, sizeof no);
    VirtualProtect(found + 5, sizeof no, old, &old);
    FlushInstructionCache(GetCurrentProcess(), found + 5, sizeof no);
    InterlockedExchange(&g_unsigned_ok, 1);
    say("signature check off in memory (game +0x%llX)", (unsigned long long)(found - base));
}

/* ---- what became of the added car ----
 *
 * Only reads the game's memory, through ReadProcessMemory so that a wrong address gives an error and not a
 * crash, and writes a line to the log when something changed. The addresses are those of the one game
 * version the added car's patches are made for; it only runs when peugeot205_modele.carpatch is in use. */
typedef struct { const char *label; uint32_t store; uint64_t name; } Watched;

#define FRAGMENTS 0xA92E8A0u /* car models */
#define DRAWABLES 0xAAD3DA0u /* scenery models, and the far outlines of the cars */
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
#define WATCHED (int)(sizeof k_watched / sizeof *k_watched)
static const struct { const char *label; uint32_t at; uint64_t name; } k_records[] = {
    {"205 model record", 0x9A631E8u, 0xC096617F4AA27449ull}, {"Blista model record", 0x9A631E8u, 0x2C2AED8CDC208C27ull},
    {"205 hull record", 0x93F35D0u, 0xC096617F4AA27449ull},  {"Blista hull record", 0x93F35D0u, 0x2C2AED8CDC208C27ull},
};
#define RECORDS (int)(sizeof k_records / sizeof *k_records)

static int peek(uint64_t at, void *to, size_t n) {
    SIZE_T got = 0;
    return at > 0xFFFF && ReadProcessMemory(GetCurrentProcess(), (const void *)(uintptr_t)at, to, n, &got) && got == n;
}

/* Whether the game knows this file, and whether it is loaded. */
static void describe_file(uint64_t game, const Watched *w, char *out, size_t size) {
    uint64_t s = game + w->store, entries, buckets, slots, bits, data = 0, states;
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
            peek(bits + (index >> 3), &bit, 1) && (bit >> (index & 7) & 1))
            peek(slots + (uint64_t)index * step, &data, 8);
        if (peek(s + 8, &id, 4) && peek(game + 0xABCC598u, &states, 8)) peek(states + 4ull * (id + index), &state, 4);
        snprintf(out, size, "known (no. %u), %s, state %08x", index, data ? "LOADED" : "not loaded", state);
        return;
    }
    snprintf(out, size, "NOT KNOWN");
}

/* Whether the game has this car's record, and the models it names. */
static void describe_record(uint64_t game, int which, char *out, size_t size) {
    uint64_t manager, list, pool, key, data, lods, names, name[3] = {0};
    uint32_t count, off, n = 0;
    if (!peek(game + k_records[which].at, &manager, 8) || !peek(manager + 0x14, &count, 4) ||
        !peek(manager + 0x18, &list, 8) || !peek(game + 0xAB83EC0u, &pool, 8)) {
        snprintf(out, size, "list not ready");
        return;
    }
    for (uint32_t i = 0; i < count && i < 100000; i++) {
        if (!peek(list + 4ull * i, &off, 4) || !off || !peek(pool + off + 0x20, &key, 8) || key != k_records[which].name) continue;
        uint8_t valid = 0;
        peek(pool + off + 0x19, &valid, 1);
        if (which < 2 && peek(pool + off + 0x10, &data, 8) && peek(data + 0x18, &lods, 8) && peek(lods + 4, &n, 4) &&
            peek(lods + 8, &names, 8))
            for (uint32_t k = 0; k < n && k < 3; k++) peek(names + 8ull * k, &name[k], 8);
        snprintf(out, size, "present (%u of %u), valid %u, %u models %016llx %016llx %016llx", i, count, valid, n,
                 (unsigned long long)name[0], (unsigned long long)name[1], (unsigned long long)name[2]);
        return;
    }
    snprintf(out, size, "ABSENT (%u records)", count);
}

static DWORD WINAPI watch_car(LPVOID base) {
    static char last[WATCHED + RECORDS][160];
    uint64_t game = (uint64_t)(uintptr_t)base;
    ULONGLONG start = GetTickCount64();
    for (int lines = 0; lines < 1500;) {
        Sleep(1000);
        for (int i = 0; i < WATCHED + RECORDS; i++) {
            char now[160] = "";
            if (i < RECORDS) describe_record(game, i, now, sizeof now);
            else describe_file(game, &k_watched[i - RECORDS], now, sizeof now);
            if (!strcmp(now, last[i])) continue;
            strcpy(last[i], now);
            say("[%llu s] %s: %s", (unsigned long long)((GetTickCount64() - start) / 1000),
                i < RECORDS ? k_records[i].label : k_watched[i - RECORDS].label, now);
            lines++;
        }
    }
    return 0;
}

/* ---- the colour of the 205's rims ----
 *
 * Ctrl+J: next colour, Ctrl+Shift+J: the one before. The game makes a 205 from one of two recipes, where the colour of
 * the rims is drawn with a table of a hundred numbers: the fifteen stock colours below, then white three times more. As
 * written it holds the four whites only, in an order no other table has. It is looked for in the game's memory (only when
 * a key was pressed, or when another colour was kept from last time) and filled with the number of the colour asked for.
 * A 205 already there keeps its colour: another has to appear. The order is the one of ownparts.py, which wrote the recipes. */
static const char *const k_colours[] = {"argent", "blanc", "anthracite", "noir", "or", "bronze", "jaune", "orange", "rouge orange", "rouge sombre", "rose", "violet", "bleu", "turquoise", "vert"};
#define COLOURS (int)(sizeof k_colours / sizeof *k_colours)
#define WHITE 1 /* the colour of the recipes as written */
#define TURN 15 /* the length of its disorder */
#define DRAW 100
static const uint8_t k_disorder[TURN] = {1, 16, 15, 17, 17, 1, 15, 16, 1, 1, 17, 15, 15, 16, 17};
#define PLACES 64
#define LOOK (1u << 20)
static uint64_t g_places[PLACES];
static int g_place_count;

static void draw_table(int colour, uint8_t *table) {
    for (int i = 0; i < DRAW; i++) table[i] = colour == WHITE ? k_disorder[i % TURN] : (uint8_t)colour;
}

static int in_our_files(uint64_t at) {
    for (int i = 0; i < g_count; i++) {
        uint64_t from = (uint64_t)(uintptr_t)g_parts[i].starts;
        uint64_t to = (uint64_t)(uintptr_t)g_parts[i].new_bytes + g_parts[i].new_length;
        if (at >= from && at < to) return 1;
    }
    return 0;
}

/* Adds every place holding the table as the recipe has it. Reads only, through ReadProcessMemory. */
static int find_tables(void) {
    uint8_t whole[DRAW];
    uint64_t turns[TURN];
    draw_table(WHITE, whole);
    for (int i = 0; i < TURN; i++) memcpy(&turns[i], whole + i, 8);
    uint64_t *buffer = VirtualAlloc(NULL, LOOK, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    MEMORY_BASIC_INFORMATION m, stack;
    int added = 0;
    if (!buffer || !VirtualQuery(&m, &stack, sizeof stack)) return 0;
    for (uint8_t *p = NULL; VirtualQuery(p, &m, sizeof m) == sizeof m; p = (uint8_t *)m.BaseAddress + m.RegionSize) {
        /* ordinary memory that can be written: no program, no graphics memory (write-combined, very slow to read) */
        if (m.State != MEM_COMMIT || m.Type == MEM_IMAGE || (m.Protect != PAGE_READWRITE && m.Protect != PAGE_EXECUTE_READWRITE) ||
            m.AllocationBase == buffer || m.AllocationBase == stack.AllocationBase) continue;
        for (uint64_t done = 0; done < m.RegionSize; done += LOOK) {
            SIZE_T want = m.RegionSize - done < LOOK ? m.RegionSize - done : LOOK, got = 0;
            if (!ReadProcessMemory(GetCurrentProcess(), (uint8_t *)m.BaseAddress + done, buffer, want, &got)) continue;
            for (SIZE_T i = 0; i < got / 8; i++) {
                if (!buffer[i] || buffer[i] & 0xE0E0E0E0E0E0E0E0ull) continue;
                for (int k = 0; k < TURN; k++) {
                    if (buffer[i] != turns[k]) continue;
                    uint64_t at = (uint64_t)(uintptr_t)m.BaseAddress + done + 8 * i - k;
                    uint8_t now[DRAW];
                    int known = in_our_files(at) || g_place_count == PLACES;
                    for (int j = 0; j < g_place_count; j++) known |= g_places[j] == at;
                    if (!known && peek(at, now, DRAW) && !memcmp(now, whole, DRAW)) g_places[g_place_count++] = at, added++;
                }
            }
        }
    }
    VirtualFree(buffer, 0, MEM_RELEASE);
    return added;
}

/* Fills the tables found for the colour `to`, each checked again (as the recipe has it, or as last filled); a place that
 * no longer holds one is forgotten. How many took it. */
static int paint_rims(int was, int to) {
    uint8_t whole[DRAW], last[DRAW], next[DRAW], now[DRAW];
    draw_table(WHITE, whole);
    draw_table(was, last);
    draw_table(to, next);
    int n = 0;
    for (int i = 0; i < g_place_count; i++) {
        SIZE_T put = 0;
        if (!peek(g_places[i], now, DRAW) || (memcmp(now, whole, DRAW) && memcmp(now, last, DRAW))) continue;
        if (WriteProcessMemory(GetCurrentProcess(), (void *)(uintptr_t)g_places[i], next, DRAW, &put) && put == DRAW) g_places[n++] = g_places[i];
    }
    g_place_count = n;
    return n;
}

static int kept_colour(void) {
    char word[32] = "";
    FILE *f = _wfopen(g_colour_file, L"r");
    if (!f) return WHITE;
    if (!fgets(word, sizeof word, f)) word[0] = 0;
    fclose(f);
    word[strcspn(word, "\r\n")] = 0;
    for (int i = 0; i < COLOURS; i++)
        if (!_stricmp(word, k_colours[i])) return i;
    return WHITE;
}

static void keep_colour(int colour) {
    FILE *f = _wfopen(g_colour_file, L"w");
    if (!f) return;
    fprintf(f, "%s\n", k_colours[colour]);
    fclose(f);
}

static int pressed(int key) { return (GetAsyncKeyState(key) & 0x8000) != 0; }

static int ours_in_front(void) {
    DWORD pid = 0;
    HWND w = GetForegroundWindow();
    return w && GetWindowThreadProcessId(w, &pid) && pid == GetCurrentProcessId();
}

static DWORD WINAPI watch_colour(LPVOID unused) {
    (void)unused;
    int colour = kept_colour(), was = WHITE, held = 0;
    ULONGLONG looked = 0;
    say("rims: %s, kept from last time", k_colours[colour]);
    for (;;) {
        Sleep(30);
        int down = pressed('J') && pressed(VK_CONTROL) && ours_in_front(), asked = down && !held;
        held = down;
        if (asked) {
            colour = (colour + (pressed(VK_SHIFT) ? COLOURS - 1 : 1)) % COLOURS;
            keep_colour(colour);
        }
        /* without a key, the sheets are only followed when they have to say something else than what was installed */
        if (!asked && (colour == WHITE || !g_sheet_read || GetTickCount64() - looked < 8000)) continue;
        int n = g_sheet_read ? 0 : paint_rims(was, colour);
        if (!n) {
            ULONGLONG start = GetTickCount64();
            InterlockedExchange(&g_sheet_read, 0);
            int added = find_tables();
            n = paint_rims(was, colour);
            looked = GetTickCount64();
            say("rims: looked through memory in %llu ms, %d new place(s)", (unsigned long long)(looked - start), added);
        }
        was = colour;
        say("rims: %s, put in %d place(s)", k_colours[colour], n);
        if (!asked) continue;
        if (n) Beep(colour == WHITE ? 800 : 1200, colour == WHITE ? 160 : 70); /* longer and lower: white again */
        else Beep(250, 400);                                                     /* not found */
    }
    return 0;
}

static void start_colour(void) {
    for (int i = 0; i < g_patch_count; i++)
        if (!_wcsicmp(g_patches[i].name, L"peugeot205_fiches.carpatch")) {
            g_sheets = &g_patches[i];
            HANDLE t = CreateThread(NULL, 0, watch_colour, NULL, 0, NULL);
            if (t) {
                SetThreadPriority(t, THREAD_PRIORITY_BELOW_NORMAL);
                CloseHandle(t);
            }
            return;
        }
}

static void start_watch(void *base) {
    /* start_colour(); the game does not take the wheel colour of a car made from its recipes: off, the rims are white in the sheets */
    for (int i = 0; i < g_patch_count; i++)
        if (!_wcsicmp(g_patches[i].name, L"peugeot205_modele.carpatch")) {
            HANDLE t = CreateThread(NULL, 0, watch_car, base, 0, NULL);
            if (t) CloseHandle(t);
            return;
        }
}

typedef struct {
    ULONG flags;
    const UNICODE_STRING *full_name, *base_name;
    PVOID base;
    ULONG size;
} DllLoaded;

static volatile LONG g_game_found;

/* Turns the check off if the image at `base` is the game, told by the check itself: launchers give it other names, or none. */
static void try_game(uint8_t *base, int quiet) {
    MEMORY_BASIC_INFORMATION m;
    if (g_game_found || !VirtualQuery(base, &m, sizeof m) || !can_read(&m) || m.BaseAddress != base) return;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)base;
    if (m.RegionSize < 0x1000 || dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0 ||
        dos->e_lfanew + sizeof(IMAGE_NT_HEADERS) > m.RegionSize) return;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE || nt->OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR_MAGIC ||
        nt->OptionalHeader.SizeOfImage < (64u << 20)) return;
    IMAGE_SECTION_HEADER *s = IMAGE_FIRST_SECTION(nt);
    if ((uint8_t *)(s + nt->FileHeader.NumberOfSections) > base + m.RegionSize) return;
    for (int i = 0; i < nt->FileHeader.NumberOfSections; i++)
        if ((uint64_t)s[i].VirtualAddress + s[i].Misc.VirtualSize > nt->OptionalHeader.SizeOfImage) return;
    /* Windows' own files and the graphics driver's are never the game. Not GetModuleFileName: it may wait for a library
     * being loaded, whose notice waits for our lock */
    wchar_t file[MAX_PATH] = L"", *dir = file;
    if (m.Type == MEM_IMAGE && GetMappedFileNameW(GetCurrentProcess(), base, file, MAX_PATH)) {
        for (int k = 0; dir && k < 3; k++) dir = wcschr(dir + (k > 0), L'\\'); /* \Device\HarddiskVolume3\Windows */
        if (dir && !_wcsnicmp(dir, L"\\Windows\\", 9)) return;
    }
    signature_check_off(base, quiet);
    if (!g_unsigned_ok || InterlockedExchange(&g_game_found, 1)) return;
    start_watch(base);
}

/* Looks for a game that is in memory already: Bandaid and LMB map it before they load the mods, and it may not be a
 * library Windows knows of. (Idea and first version: sent by a player.) */
static void find_game(void) {
    MEMORY_BASIC_INFORMATION m;
    for (uint8_t *p = NULL; !g_game_found && VirtualQuery(p, &m, sizeof m) == sizeof m; p = (uint8_t *)m.BaseAddress + m.RegionSize)
        if (m.State == MEM_COMMIT && m.AllocationBase == m.BaseAddress) try_game((uint8_t *)m.BaseAddress, 1);
}

/* Larp (Vodka) and Bogdy (VIctory) map the game after the mods, as a library */
static VOID CALLBACK on_dll(ULONG reason, const DllLoaded *d, PVOID ctx) {
    (void)ctx;
    if (reason != 1 || g_game_found || d->size < (64u << 20)) return;
    int named = d->base_name && d->base_name->Buffer && d->base_name->Length >= 24 &&
                (!_wcsnicmp(d->base_name->Buffer, L"larp-image-", 11) || !_wcsnicmp(d->base_name->Buffer, L"bogdy-image-", 12));
    try_game(d->base, !named);
}

/* ---- startup ---- */

/* Puts read_hook in `module`'s import table in place of ntdll's NtReadFile. */
static int watch_reads(HMODULE module) {
    uint8_t *base = (uint8_t *)module;
    if (!base) return 0;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    DWORD rva = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT].VirtualAddress;
    if (!rva) return 0;
    for (IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(base + rva); d->Name; d++) {
        if (_stricmp((char *)base + d->Name, "ntdll.dll") != 0 || !d->OriginalFirstThunk) continue;
        IMAGE_THUNK_DATA *names = (IMAGE_THUNK_DATA *)(base + d->OriginalFirstThunk);
        IMAGE_THUNK_DATA *slots = (IMAGE_THUNK_DATA *)(base + d->FirstThunk);
        for (; names->u1.AddressOfData; names++, slots++) {
            if (IMAGE_SNAP_BY_ORDINAL(names->u1.Ordinal)) continue;
            IMAGE_IMPORT_BY_NAME *by = (IMAGE_IMPORT_BY_NAME *)(base + names->u1.AddressOfData);
            if (strcmp((char *)by->Name, "NtReadFile") != 0) continue;
            DWORD old;
            void **slot = (void **)&slots->u1.Function;
            if (!VirtualProtect(slot, sizeof *slot, PAGE_READWRITE, &old)) return 0;
            InterlockedExchangePointer(slot, (void *)read_hook);
            VirtualProtect(slot, sizeof *slot, old, &old);
            return 1;
        }
    }
    return 0;
}

BOOL WINAPI DllMain(HINSTANCE self, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason != DLL_PROCESS_ATTACH) return TRUE;
    DisableThreadLibraryCalls(self);
    InitializeCriticalSection(&g_lock);
    InitializeCriticalSection(&g_queue_lock);
    wchar_t dir[MAX_PATH], path[MAX_PATH + 300];
    DWORD n = GetModuleFileNameW(self, dir, MAX_PATH);
    wchar_t *end = n && n < MAX_PATH ? wcsrchr(dir, L'\\') : NULL;
    if (!end) return TRUE;
    *end = 0;
    _snwprintf(path, MAX_PATH + 300, L"%ls\\carswap\\carswap.log", dir);
    g_log = _wfopen(path, L"w");
    _snwprintf(g_colour_file, MAX_PATH + 300, L"%ls\\carswap\\couleur_jantes.txt", dir);

    WIN32_FIND_DATAW fd;
    _snwprintf(path, MAX_PATH + 300, L"%ls\\carswap\\*.carpatch", dir);
    HANDLE find = FindFirstFileW(path, &fd);
    if (find != INVALID_HANDLE_VALUE) {
        do {
            _snwprintf(path, MAX_PATH + 300, L"%ls\\carswap\\%ls", dir, fd.cFileName);
            load_patch(path, fd.cFileName);
        } while (FindNextFileW(find, &fd));
        FindClose(find);
    }
    if (!g_count) {
        say("no active car: nothing is changed");
        return TRUE;
    }
    if (!build_index()) {
        say("too many archives: nothing is changed");
        return TRUE;
    }
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    uint32_t flags = 0;
    for (int i = 0; i < g_patch_count; i++) flags |= g_patches[i].flags;
    if (flags & NEEDS_UNSIGNED) {
        find_game();
        typedef LONG(NTAPI * Register)(ULONG, VOID(CALLBACK *)(ULONG, const DllLoaded *, PVOID), PVOID, PVOID *);
        Register reg = (Register)(void *)GetProcAddress(ntdll, "LdrRegisterDllNotification");
        PVOID cookie;
        if (!g_game_found && (!reg || reg(0, on_dll, NULL, &cookie) != 0)) say("the game's loading cannot be followed");
    }
    g_read = (ReadFn)(void *)GetProcAddress(ntdll, "NtReadFile");
    if (!g_read) return TRUE;
    g_queue_event = CreateEventW(NULL, TRUE, FALSE, NULL);
    HANDLE worker = g_queue_event ? CreateThread(NULL, 0, validate_worker, NULL, 0, NULL) : NULL;
    if (worker) {
        SetThreadPriority(worker, THREAD_PRIORITY_BELOW_NORMAL);
        CloseHandle(worker);
    }
    int streamed = watch_reads(GetModuleHandleW(NULL)), tables = watch_reads(GetModuleHandleW(L"kernelbase.dll"));
    if (!streamed) { /* a launcher that keeps its reading in a library of its own */
        HMODULE all[512];
        DWORD size = 0;
        wchar_t file[MAX_PATH], windows[MAX_PATH];
        UINT w = GetWindowsDirectoryW(windows, MAX_PATH);
        if (w && w < MAX_PATH && EnumProcessModules(GetCurrentProcess(), all, sizeof all, &size))
            for (DWORD i = 0; i < size / sizeof *all && i < 512; i++)
                if (all[i] != self && GetModuleFileNameW(all[i], file, MAX_PATH) && _wcsnicmp(file, windows, w) && watch_reads(all[i])) {
                    streamed++;
                    say("reads followed in %ls", file);
                }
    }
    /* should the graphics card stop, Larp then writes in logs\play.log the command it stopped at; nothing else changes */
    SetEnvironmentVariableW(L"LARP_D3D12_DRED", L"1");
    say("ready (streamed reads: %s, table reads: %s)", streamed ? "yes" : "NO", tables ? "yes" : "NO");
    return TRUE;
}
