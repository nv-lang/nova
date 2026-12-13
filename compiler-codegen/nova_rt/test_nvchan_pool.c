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

static void receive_catalogue(void) {
    nova_gc_init();
    const uint64_t id = 42;
    uint64_t generation = 0;
    uint64_t next_generation = 0;
    int64_t frame[2] = {0, 0};
    int64_t payload = 89;
    nova_int decision = -1;
    NovaSelectReceiveArbiter arbiter = {&decision, NULL, -1};
    const NovaSelectReceiveArm arms[] = {
        {0, sizeof(frame[0]), "test.int", NOVA_SELECT_ARM_NEW},
        {sizeof(frame[0]), sizeof(frame[1]), "test.int", NOVA_SELECT_ARM_NEW},
    };

    ASSERT(nova_select_receive_open(id, frame, sizeof(frame[0]), arms, 2, &generation, arbiter)
           == NOVA_SELECT_RECEIVE_BAD_ARM, "reject a destination outside the frame");
    ASSERT(nova_select_receive_open(id, frame, sizeof(frame), arms, 2, &generation, arbiter)
           == NOVA_SELECT_RECEIVE_OK, "open a typed frame");
    ASSERT(nova_select_receive_open(id, frame, sizeof(frame), arms, 2, &next_generation, arbiter)
           == NOVA_SELECT_RECEIVE_BUSY, "reject a duplicate live registration id");
    ASSERT(nova_select_receive_write(id, generation, 0, "test.int", &payload, sizeof(payload))
           == NOVA_SELECT_RECEIVE_NOT_LINKED, "reject writes before link");
    ASSERT(nova_select_receive_link(id, generation, 0, "test.float", sizeof(payload))
           == NOVA_SELECT_RECEIVE_BAD_TYPE, "reject a mismatched arm before it can register");
    ASSERT(nova_select_receive_link(id, generation, 0, "test.int", sizeof(payload))
           == NOVA_SELECT_RECEIVE_OK, "link a receive arm");
    ASSERT(nova_select_receive_link(id, generation, 1, "test.int", sizeof(payload))
           == NOVA_SELECT_RECEIVE_OK, "link a second receive arm");
    ASSERT(nova_select_receive_close(id, generation)
           == NOVA_SELECT_RECEIVE_BUSY, "reject frame release while arms are live");
    ASSERT(nova_select_receive_write(id, generation, 0, "test.float", &payload, sizeof(payload))
           == NOVA_SELECT_RECEIVE_BAD_TYPE, "reject a distinct type of the same size");
    ASSERT(frame[0] == 0, "rejected write leaves the destination unchanged");
    ASSERT(nova_select_receive_write(id, generation, 0, "test.int", &payload, sizeof(payload))
           == NOVA_SELECT_RECEIVE_NOT_RESERVED, "reject a writer with no reservation");
    ASSERT(nova_select_receive_claim(id, generation, 1)
           == NOVA_SELECT_RECEIVE_OK && decision == 2, "reserve an arm before a retry");
    ASSERT(nova_select_receive_retry(id, generation, 0)
           == NOVA_SELECT_RECEIVE_NOT_RESERVED && decision == 2, "reject another arm's retry");
    ASSERT(nova_select_receive_retry(id, generation, 1)
           == NOVA_SELECT_RECEIVE_OK && decision == -1, "retry releases only its own reservation");
    ASSERT(nova_select_receive_claim(id, generation, 0)
           == NOVA_SELECT_RECEIVE_OK && decision == 0, "claim on the shared decision word");
    ASSERT(nova_select_receive_claim(id, generation, 1)
           == NOVA_SELECT_RECEIVE_BUSY, "reject a competing reservation");
    ASSERT(nova_select_receive_write(id, generation, 0, "test.int", &payload, sizeof(payload))
           == NOVA_SELECT_RECEIVE_OK && frame[0] == payload && decision == 1,
           "publish the typed payload before the shared decision");
    ASSERT(nova_select_receive_write(id, generation, 1, "test.int", &payload, sizeof(payload))
           == NOVA_SELECT_RECEIVE_ALREADY_PUBLISHED && frame[1] == 0,
           "reject a second writer even on a different arm");
    ASSERT(nova_select_receive_unlink(id, generation, 0)
           == NOVA_SELECT_RECEIVE_OK, "unlink the winner");
    ASSERT(nova_select_receive_write(id, generation, 0, "test.int", &payload, sizeof(payload))
           == NOVA_SELECT_RECEIVE_NOT_LINKED, "reject channel access after unlink");
    ASSERT(nova_select_receive_link(id, generation, 0, "test.int", sizeof(payload))
           == NOVA_SELECT_RECEIVE_RETIRED, "reject relinking an arm in the same generation");
    ASSERT(nova_select_receive_unlink(id, generation, 1)
           == NOVA_SELECT_RECEIVE_OK, "unlink the loser");
    ASSERT(nova_select_receive_close(id, generation)
           == NOVA_SELECT_RECEIVE_OK, "close the fully unlinked registration");
    ASSERT(nova_select_receive_open(id, frame, sizeof(frame), arms, 2, &next_generation, arbiter)
           == NOVA_SELECT_RECEIVE_OK && generation != next_generation, "reuse the id with a new generation");
    ASSERT(nova_select_receive_link(id, generation, 0, "test.int", sizeof(payload))
           == NOVA_SELECT_RECEIVE_STALE, "reject an old generation after id reuse");
    ASSERT(nova_select_receive_close(id, next_generation)
           == NOVA_SELECT_RECEIVE_OK, "close the replacement frame");
}

static void send_catalogue(void) {
    const uint64_t id = 43;
    uint64_t generation = 0;
    int64_t frame = 71;
    int64_t copy = 0;
    nova_int decision = -1;
    NovaSelectReceiveArbiter arbiter = {&decision, NULL, -1, NULL, NULL};
    const NovaSelectReceiveArm arm = {0, sizeof(frame), "test.int", NOVA_SELECT_ARM_NEW, true};
    ASSERT(nova_select_receive_open(id, &frame, sizeof(frame), &arm, 1, &generation, arbiter)
           == NOVA_SELECT_RECEIVE_OK, "open a typed send cell");
    ASSERT(nova_select_receive_link(id, generation, 0, "test.int", sizeof(frame))
           == NOVA_SELECT_RECEIVE_BAD_TYPE, "reject a receive registration for a send cell");
    ASSERT(nova_select_link(id, generation, 0, "test.int", sizeof(frame), true)
           == NOVA_SELECT_RECEIVE_OK, "link a typed send cell");
    ASSERT(nova_select_send_copy(id, generation, 0, &copy, sizeof(copy))
           == NOVA_SELECT_RECEIVE_NOT_RESERVED, "reject a send copy without reservation");
    ASSERT(nova_select_receive_claim(id, generation, 0) == NOVA_SELECT_RECEIVE_OK,
           "reserve the linked send");
    ASSERT(nova_select_send_copy(id, generation, 0, &copy, sizeof(copy))
           == NOVA_SELECT_RECEIVE_OK && copy == 71, "copy the selected send cell");
    ASSERT(nova_select_receive_retry(id, generation, 0)
           == NOVA_SELECT_RECEIVE_OK && frame == 71 && decision == -1, "rollback preserves send payload");
    ASSERT(nova_select_receive_claim(id, generation, 0) == NOVA_SELECT_RECEIVE_OK,
           "reserve the same send again");
    ASSERT(nova_select_send_copy(id, generation, 0, &copy, sizeof(copy))
           == NOVA_SELECT_RECEIVE_OK && copy == 71, "copy the same payload after retry");
    ASSERT(nova_select_receive_write_checked(id, generation, 0, NULL, NULL, 0, true, true)
           == NOVA_SELECT_RECEIVE_OK && decision == 1 && frame == 0, "publish and clear the send cell");
    ASSERT(nova_select_receive_write_checked(id, generation, 0, NULL, NULL, 0, true, true)
           == NOVA_SELECT_RECEIVE_ALREADY_PUBLISHED, "reject duplicate send publication");
    ASSERT(nova_select_receive_unlink(id, generation, 0) == NOVA_SELECT_RECEIVE_OK,
           "retire the completed send");
    ASSERT(nova_select_receive_close(id, generation) == NOVA_SELECT_RECEIVE_OK,
           "close the send registration");
}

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

    receive_catalogue();
    send_catalogue();

    printf("%s: %d checks, %d failed\n",
           _failed ? "FAIL" : "PASS", _total, _failed);
    return _failed ? 1 : 0;
}
