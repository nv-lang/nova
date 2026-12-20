/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Deterministic C companion of registry 221.1 No. 2193 (D93): the wake of
 * nova_goready_publish_to makes its publication ONCE, before it reads the
 * fiber's word, and no turn of its election loop repeats it.
 *
 * The retry is forced, not raced for. NOVA_TEST_GOREADY_BEFORE_CAS is defined
 * only in this translation unit; it stores a new word between the waker's
 * read and its CAS, so the CAS is lost and the loop reads again. The counter
 * of hook attempts is the number of reads in the election loop: two of them
 * prove the lost CAS, and the publication must still count one.
 *
 * One thread, no sleep, no timer. The coroutine is created and never resumed.
 * Build with the runtime of the same tree; a lost mco_create is a failure.
 */
#include <stdint.h>

/* Everything of the hook: its data, then its definition. */
static int     hook_moves = 0;   /* whether a read is followed by a move */
static int32_t hook_word  = 0;   /* the word the hook stores */
static int     hook_calls = 0;   /* reads in the election loop */
#define NOVA_TEST_GOREADY_BEFORE_CAS(co, base) \
    do { \
        hook_calls++; \
        if (hook_moves && hook_calls == 1) { \
            __atomic_store_n(&(base)->_nova_park_state, hook_word, __ATOMIC_RELEASE); \
        } \
    } while (0)

#include "nova_rt/nova_rt.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures;
static int checks;
#define CHECK(cond, text) do { \
    checks++; \
    if (!(cond)) { \
        failures++; \
        fprintf(stderr, "FAIL: %s\n", text); \
    } \
} while (0)

/* What the test sees of the publication: how many were made, and the fiber's
 * word at the first one -- still un-woken, or the publication came after
 * the election. */
typedef struct {
    mco_coro* co;
    int       calls;
    int32_t   word_at_first_call;
} Publication;

static void count_publication(void* ctx) {
    Publication* p = (Publication*)ctx;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(p->co);
    if (p->calls == 0) {
        p->word_at_first_call = __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE);
    }
    p->calls++;
}

static int32_t word_of(mco_coro* co) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    return __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE);
}

/* Never resumed; mco_create wants an entry. */
static void never_run(mco_coro* co) { (void)co; }

/* A coroutine that is never resumed. Its base is a plain zeroed struct:
 * publish_to reads its word and nothing else of it on the paths taken here
 * (no DESC: that branch ends in a dispatch, which needs the runtime). */
static mco_coro* new_sleeper(NovaSpawnCtxBase* base, int32_t word) {
    memset(base, 0, sizeof(*base));
    mco_desc desc = mco_desc_init(never_run, 0);
    desc.user_data = base;
    mco_coro* co = NULL;
    if (mco_create(&co, &desc) != MCO_SUCCESS || co == NULL) {
        fprintf(stderr, "FAIL: mco_create\n");
        exit(1);
    }
    __atomic_store_n(&base->_nova_park_state, word, __ATOMIC_RELEASE);
    return co;
}

/* One wake with the hook moving the word to `moved` (or off, moved < 0).
 * `p` is zeroed by the caller: a second wake of the same fiber adds to the
 * count of the first. */
static void wake(mco_coro* co, Publication* p, int32_t moved) {
    p->co = co;
    hook_moves = moved >= 0;
    hook_word = moved;
    hook_calls = 0;
    nova_goready_publish_to((NovaOwnerTicket){0}, co, count_publication, p);
    hook_moves = 0;
}

static void case_lost_cas_publishes_once(void) {
    NovaSpawnCtxBase base;
    mco_coro* co = new_sleeper(&base, NOVA_FIBER_STATE_PARKED);
    Publication pub;
    memset(&pub, 0, sizeof(pub));
    wake(co, &pub, NOVA_FIBER_STATE_RUNNING);
    CHECK(hook_calls == 2, "a lost CAS makes the waker read the word twice");
    CHECK(pub.calls == 1, "exactly one publication across the retry");
    /* The second read saw RUNNING and left the token on it. */
    CHECK(word_of(co) == (NOVA_FIBER_STATE_RUNNING | NOVA_FW_TOKEN),
          "the retry took the token on the moved word");
    CHECK(pub.word_at_first_call == NOVA_FIBER_STATE_PARKED,
          "the publication preceded the waker's own change of the word");
    mco_destroy(co);
}

static void case_first_cas_wins(void) {
    NovaSpawnCtxBase base;
    mco_coro* co = new_sleeper(&base, NOVA_FIBER_STATE_PARKED);
    Publication pub;
    memset(&pub, 0, sizeof(pub));
    wake(co, &pub, -1);
    CHECK(hook_calls == 1, "a won CAS is one read");
    CHECK(pub.calls == 1, "one publication for one read");
    CHECK(word_of(co) == (NOVA_FIBER_STATE_PARKED | NOVA_FW_TOKEN),
          "PARKED takes the token");
    mco_destroy(co);
}

static void case_second_wake_changes_nothing(void) {
    NovaSpawnCtxBase base;
    mco_coro* co = new_sleeper(&base, NOVA_FIBER_STATE_PARKED);
    Publication pub;
    memset(&pub, 0, sizeof(pub));
    wake(co, &pub, NOVA_FIBER_STATE_IDLE);
    CHECK(pub.calls == 1, "the first wake is one publication");
    CHECK(word_of(co) == (NOVA_FIBER_STATE_IDLE | NOVA_FW_TOKEN),
          "the first wake leaves the token on the moved word");
    int calls_after_first = pub.calls;
    wake(co, &pub, -1);
    CHECK(pub.calls == calls_after_first + 1, "each wake makes its own one publication");
    CHECK(word_of(co) == (NOVA_FIBER_STATE_IDLE | NOVA_FW_TOKEN),
          "the second wake leaves the word as it was");
    mco_destroy(co);
}

static void case_dead_takes_nothing(void) {
    NovaSpawnCtxBase base;
    mco_coro* co = new_sleeper(&base, NOVA_FIBER_STATE_DEAD);
    Publication pub;
    memset(&pub, 0, sizeof(pub));
    wake(co, &pub, -1);
    CHECK(pub.calls == 1, "one publication for a dead fiber");
    CHECK(word_of(co) == NOVA_FIBER_STATE_DEAD, "no token on a dead fiber");
    CHECK(hook_calls == 1, "a dead word ends the election after one read");
    mco_destroy(co);
}

typedef struct {
    Publication pub;
    NovaOwnerTicket first, next;
} WaitChange;

/* Model the cancelled sleeper leaving on CLOSED while the driver is
 * between publication and election. The same root parks a second time. */
static void replace_wait(void *ctx) {
    WaitChange *change = ctx;
    count_publication(&change->pub);
    nova_owner_disarm(change->first);
    change->next = nova_owner_arm(change->first.generation);
    NovaSpawnCtxBase *base = mco_get_user_data(change->pub.co);
    __atomic_store_n(&base->_nova_park_state, NOVA_PARK_DESC, __ATOMIC_RELEASE);
}

static void case_replaced_wait(void) {
    uv_loop_t loop;
    if (uv_loop_init(&loop)) exit(1);
    nova_evloop_init();
    _nova_current_loop = &loop;
    NovaSpawnCtxBase base;
    mco_coro *co = new_sleeper(&base, NOVA_FIBER_STATE_RUNNING);
    nova_owner_enter(&base, false);
    WaitChange change = {0};
    change.pub.co = co;
    change.first = nova_owner_arm(nova_owner_generation(&base));
    nova_goready_publish_to(change.first, co, replace_wait, &change);
    CHECK(change.pub.calls == 1, "the old wait publishes once");
    CHECK(word_of(co) == NOVA_PARK_DESC, "a stale ticket cannot claim the next wait");
    nova_goready_publish_to(change.next, co, count_publication, &change.pub);
    CHECK(change.pub.calls == 2, "the new wait publishes once");
    CHECK(word_of(co) == NOVA_FIBER_STATE_IDLE, "the current ticket wins the dispatch");
    nova_owner_disarm(change.next);
    nova_owner_leave();
    mco_destroy(co);
    uv_run(&loop, UV_RUN_DEFAULT);
    if (uv_loop_close(&loop)) exit(1);
    _nova_current_loop = NULL;
    nova_evloop_close();
}

int main(void) {
    case_replaced_wait();
    case_lost_cas_publishes_once();
    case_first_cas_wins();
    case_second_wake_changes_nothing();
    case_dead_takes_nothing();
    if (failures) {
        printf("publish once probe: checks=%d failures=%d\n", checks, failures);
        return 1;
    }
    printf("PASS: publish once probe checks=%d failures=0\n", checks);
    return 0;
}
