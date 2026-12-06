/* nova_rt/test_nvchan_pool.c — the OFF-FIBER path of the nvchan `select`
 * waiter pool (Plan 244 Ф.2).
 *
 * nova_fn_nvchan_pool_take/_give (channels.h) branch on mco_running():
 * with no coroutine — the main thread before/without the scheduler —
 * take must yield NULL and count a miss, and give must drop the waiter
 * without touching a context. No Nova fixture can reach this branch:
 * since 221.1 #108 the main body itself runs as a fiber, so every
 * `select` in a Nova program has a fiber context. This C test is the
 * carrier.
 *
 * Compile + run (Linux, from compiler-codegen/):
 *   cc -DNOVA_USE_LIBUV=1 -DNOVA_GC_BOEHM -DGC_THREADS \
 *      -I . -I nova_rt/libuv/include \
 *      nova_rt/test_nvchan_pool.c \
 *      <rt-archive>/libnova_rt.a <libuv-archive>/libuv.a \
 *      -lgc -lpthread -lm -ldl -o test_nvchan_pool && ./test_nvchan_pool
 * (the archives are the runner's caches under <repo>/target; any build
 * of the runtime objects works — the test needs no initialized runtime,
 * no loop and no GC allocation on the paths it exercises)
 *
 * Exit code 0 = all pass, 1 = a failure. */

#include "nova_rt/nova_rt.h"
#include <stdio.h>

/* The runtime objects reference the bench globals that a Nova program's
 * generated main wrapper normally defines (bench.h). This test has no
 * generated wrapper, so it provides the one allowed definition itself. */
NOVA_BENCH_STATE_DEFINE

static int _total = 0;
static int _failed = 0;

#define ASSERT(cond, msg) do { \
    _total++; \
    if (!(cond)) { \
        printf("  FAIL [line %d] %s\n", __LINE__, msg); \
        _failed++; \
    } else { \
        printf("  pass: %s\n", msg); \
    } \
} while (0)

int main(void) {
    /* Off-fiber by construction: main(), no scheduler, no coroutine. */
    if (mco_running() != NULL) {
        printf("  FAIL: the test itself must run off-fiber\n");
        return 1;
    }

    nova_int misses0 = nova_fn_nvchan_pool_stat_misses();
    nova_int takes0  = nova_fn_nvchan_pool_stat_takes();

    /* take with no fiber context: NULL, and the miss is counted. */
    void* p = nova_fn_nvchan_pool_take(42);
    ASSERT(p == NULL, "take off-fiber yields NULL");
    ASSERT(nova_fn_nvchan_pool_stat_misses() == misses0 + 1,
           "take off-fiber counts a miss");
    ASSERT(nova_fn_nvchan_pool_stat_takes() == takes0,
           "take off-fiber does not count a take");

    /* give with no fiber context: the waiter is dropped, no crash, the
     * counters do not move (give is not counted). */
    int dummy_waiter = 0;
    nova_fn_nvchan_pool_give(42, &dummy_waiter);
    ASSERT(nova_fn_nvchan_pool_stat_misses() == misses0 + 1,
           "give off-fiber leaves the miss count alone");
    ASSERT(nova_fn_nvchan_pool_stat_takes() == takes0,
           "give off-fiber leaves the take count alone");

    /* give of NULL is a no-op on any thread. */
    nova_fn_nvchan_pool_give(42, NULL);
    ASSERT(nova_fn_nvchan_pool_stat_misses() == misses0 + 1,
           "give(NULL) is a no-op");

    printf("%s: %d checks, %d failed\n",
           _failed ? "FAIL" : "PASS", _total, _failed);
    return _failed ? 1 : 0;
}
