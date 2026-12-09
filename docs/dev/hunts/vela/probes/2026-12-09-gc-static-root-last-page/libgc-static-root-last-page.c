/* Standalone libgc program (stock 8.2.6, Linux, soft-dirty bits): a static
 * root whose start is not page-aligned loses its last page.
 *
 * soft_set_grungy_pages (os_dep.c) steps vaddr by whole pages from the
 * UNALIGNED start and reads ceil((limit - start) / page) entries, while the
 * range touches one page more. A partial collection never reads the
 * soft-dirty bit of that last page, so a pointer stored there is seen by
 * the full collections only. An object allocated after the last full
 * collection (white) and published into that page dies at the first
 * partial collection that follows.
 *
 *   last-page  : 16 cells in the last page of an unaligned range;
 *                one object is published after each collection completes,
 *                so some of them are published right before a partial one.
 *   first-page : the control, the same range, the cells in the first page.
 *   none       : the control, the same cells, the range registered by nobody.
 *
 * Exit 0 when at least one object is lost, 1 when all survived. */
#include <gc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define NCELLS 16
#define KEEP   65536

static volatile long worlds = 0;     /* GC_EVENT_POST_START_WORLD count */
static void** keeper;                /* the churn stays alive: blocks get swept */

static void on_event(GC_EventType event) {
    if (event == GC_EVENT_POST_START_WORLD) worlds++;
}

#if defined(__GNUC__) || defined(__clang__)
__attribute__((noinline))
#endif
static void publish(void** cell) {
    int k;
    /* Dead neighbours in the same size class: a block whose objects are all
     * in use is not queued for sweeping, and the loss would not show. */
    for (k = 0; k < 300; k++) { void* d = GC_malloc(24); memset(d, 0, 24); }
    *cell = GC_malloc(24);
    memset(*cell, 0x5a, 24);
    for (k = 0; k < 300; k++) { void* d = GC_malloc(24); memset(d, 0, 24); }
}

#if defined(__GNUC__) || defined(__clang__)
__attribute__((noinline))
#endif
static void clobber(void) { volatile char sink[16384]; memset((void*)sink, 1, sizeof sink); }

static long next_slot;

static void churn(long collections) {
    long start = worlds;
    while (worlds - start < collections) {
        int k;
        for (k = 0; k < 512; k++) {
            void* junk = GC_malloc(24);      /* the published object's size class */
            memset(junk, 0, 24);
            keeper[next_slot++ & (KEEP - 1)] = junk;
        }
        clobber();
    }
}

int main(int argc, char** argv) {
    const char* mode = argc > 1 ? argv[1] : "last-page";
    long span = 3 * 4096 + 0x2f0;    /* ceil(span / page) = 4 pages */
    long off  = 0xf00;               /* off + span > 4 pages: the fifth page is touched */
    char* base = (char*)malloc(span + 8192);
    char* lo = (char*)(((unsigned long)base + 4095) & ~(unsigned long)4095) + off;
    void** cells = (void**)(lo + span - NCELLS * (long)sizeof(void*) - 32); /* last page */
    int i, lost = 0;

    GC_init();
    keeper = (void**)GC_malloc_uncollectable(KEEP * sizeof(void*));
    GC_set_on_collection_event(on_event);
    GC_set_full_freq(1);            /* partial, full, partial, full, ... */
    GC_enable_incremental();

    if (strcmp(mode, "first-page") == 0) cells = (void**)(lo + 32);
    if (strcmp(mode, "none") != 0) GC_add_roots(lo, lo + span - 1);

    churn(40);                      /* the heap settles: partial collections come */
    for (i = 0; i < NCELLS; i++) {
        churn(1);                   /* a collection completes ... */
        publish(&cells[i]);         /* ... its object goes out right after it */
    }
    churn(6);                       /* and partial collections follow */
    for (i = 0; i < NCELLS; i++) {
        if (((char*)cells[i])[0] != 0x5a) lost++;
    }
    printf("%s: lost %d of %d\n", mode, lost, NCELLS);
    return lost ? 0 : 1;
}
