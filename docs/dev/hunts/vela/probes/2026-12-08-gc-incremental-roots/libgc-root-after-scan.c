/* A probe against the system libgc, without the Nova runtime: does a pointer
 * stored into a root right AFTER the root scan of a collection survive that
 * collection's sweep?
 *
 * Build and run (from any directory; needs libgc-dev, clang):
 *   clang -O1 -o root-after-scan libgc-root-after-scan.c -lgc
 *   ./root-after-scan on  static    # incremental mode, a GC_add_roots root
 *   ./root-after-scan on  mmap      # incremental mode, a range pushed by a
 *                                  # push_other_roots callback eagerly
 *   ./root-after-scan on  none      # control: nothing references the object
 * and the same three with `off` (the full collector).
 *
 * Exit 1 = the object was reclaimed while referenced ("reclaimed while
 * referenced" > 0). On this machine (libgc 8.2.6, kernel 7.0) static and mmap
 * lose nothing and the control loses everything: the standalone program does
 * NOT reproduce what the runtime loses, in either kind of root. Kept as the
 * record of two readings that were checked and did not hold (registry 221.1,
 * the entry on the SIGSEGV depending on the incremental mode).
 *
 * argv[1]: on = incremental, off = full GC
 * argv[2]: static | mmap | none, see above */
#include <gc.h>
#include <gc/gc_mark.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

static void* volatile* slotp;        /* one word: the root */
static volatile long scans = 0;      /* root scans seen by our callback */
static GC_push_other_roots_proc prev_cb;

static void count_scan(void) {
    scans++;
    if (prev_cb) prev_cb();
    if (slotp) GC_push_all_eager((void*)slotp, (char*)slotp + sizeof(void*));
}

/* Allocate and publish in a leaf: no copy of the pointer stays in the
 * caller's frame. */
__attribute__((noinline)) static uintptr_t publish(void) {
    unsigned char* o = (unsigned char*)GC_malloc(64);
    memset(o, 0x5A, 64);
    if (slotp) *slotp = o;                 /* published after the root scan */
    return (uintptr_t)o ^ 0xA5A5A5A5UL;    /* not a pointer word */
}

int main(int argc, char** argv) {
    int incremental = argc > 1 && strcmp(argv[1], "on") == 0;
    const char* kind = argc > 2 ? argv[2] : "static";
    GC_set_no_dls(1);
    GC_init();
    prev_cb = GC_get_push_other_roots();
    GC_set_push_other_roots(count_scan);
    if (strcmp(kind, "static") == 0) {
        static void* static_slot;
        slotp = &static_slot;
        GC_add_roots((char*)&static_slot, (char*)&static_slot + sizeof(void*));
    } else if (strcmp(kind, "mmap") == 0) {
        slotp = (void* volatile*)mmap(NULL, 4096, PROT_READ | PROT_WRITE,
                                      MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (slotp == MAP_FAILED) return 2;
    } else {
        slotp = NULL;                        /* control */
    }
    if (incremental) GC_enable_incremental();
    GC_expand_hp(4 * 1024 * 1024);

    long trials = 0, taken = 0, cycles0 = (long)GC_get_gc_no(), cycles;
    long scans0 = scans;
    for (long t = 0; t < 400; t++) {
        long s0 = scans;
        while (scans == s0) { void* g = GC_malloc(64); ((char*)g)[0] = 1; }
        uintptr_t keep = publish();          /* right after a root scan */
        GC_clear_stack(&keep);
        for (long k = 0; k < 20000; k++) { void* g = GC_malloc(64); ((char*)g)[0] = 2; }
        unsigned char* p = (unsigned char*)(keep ^ 0xA5A5A5A5UL);
        size_t sz = GC_size(p);
        int intact = 1;
        for (int i = 0; i < 64; i++) if (p[i] != 0x5A) { intact = 0; break; }
        trials++;
        if (GC_base(p) != (void*)p || sz != 80 || !intact) {
            taken++;
            if (taken <= 3)
                printf("TAKEN: trial %ld, base_ok=%d size=%zu intact=%d\n",
                       t, GC_base(p) == (void*)p, sz, intact);
        }
        if (slotp) *slotp = NULL;
    }
    cycles = (long)GC_get_gc_no() - cycles0;
    printf("%s/%s: root scans=%ld, collections=%ld, published=%ld, reclaimed while referenced=%ld\n",
           incremental ? "incremental" : "full", kind, scans - scans0, cycles,
           trials, taken);
    return taken ? 1 : 0;
}
