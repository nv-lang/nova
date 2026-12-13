/* SPDX-License-Identifier: MIT OR Apache-2.0
 * A D93 operation registering after its timed block's deadline fired must
 * receive the same stop callback as one already registered at fire time.
 * This uses the real pre-cancel record, D93 registration and V6 outcome.
 */
#include "nova_rt/nova_rt.h"
#include "nova_rt/io_wait.h"
#include <stdio.h>
#include <string.h>

/* A generated Nova main normally provides these runtime bench globals. */
NOVA_BENCH_STATE_DEFINE

typedef struct {
    NovaFiberQueue* owner;
    NovaIoOutcome outcome;
    int calls;
} LateWait;

static NovaStopMode late_stop(void* handle) {
    LateWait* w = (LateWait*)handle;
    w->calls++;
    /* The callback must run outside pre_cancel_lock. This re-enters it. */
    (void)nova_sched_wait_mark(w->owner, 0);
    nova_io_publish_cancel(&w->outcome);
    return NOVA_STOP_SYNC;
}

static int one(const char* label, int block, int fired, int token,
               int pop_before_register, int ready_first, int expect_stop,
               int expect_ready) {
    NovaFiberQueue owner, timed;
    nova_scope_init(&owner);
    /* One reserved owner slot; no fiber is parked in this registration test. */
    __atomic_store_n(&owner.count, 1, __ATOMIC_RELEASE);
    NovaEarlyDl dl;
    memset(&dl, 0, sizeof(dl));
    nova_aint_init(&dl.fired, 0);
    if (fired) {
        int32_t expect = 0;
        /* The timer's exact 0->1 publication, without scheduling a clock. */
        if (!__atomic_compare_exchange_n(&dl.fired, &expect, 1, 0,
                                         __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
            return 2;
    }
    if (block) nova_sched_dl_block_push(&owner, 0, &dl, &dl.saved_block);
    if (pop_before_register) nova_sched_dl_block_pop(&owner, 0, dl.saved_block);
    if (token) {
        nova_scope_init(&timed);
        timed.owner_scope = &owner;
        timed.owner_slot = 0;
        nova_scope_arm_pre_cancel(&timed);
    }
    LateWait w;
    memset(&w, 0, sizeof(w));
    w.owner = &owner;
    nova_io_outcome_init(&w.outcome);
    int ready_published_first = ready_first ? nova_io_publish_ready(&w.outcome) : 0;
    nova_sched_register_pending(&owner, 0, &w, late_stop);
    int got_ready = nova_io_ready_won(&w.outcome);
    int got_cancel = nova_io_cancelled(&w.outcome);
    int got_settled = nova_io_settled(&w.outcome);
    int expect_settled = expect_stop || ready_first;
    int ok = (ready_published_first == ready_first &&
              w.calls == expect_stop && got_ready == expect_ready &&
              got_cancel == expect_stop && got_settled == expect_settled);
    if (expect_stop) {
        /* Completion AFTER CANCEL must lose; completion BEFORE CANCEL
         * remains the winner. Both cases then receive a repeat cancel. */
        if (!ready_first) {
            int late_ready_won = nova_io_publish_ready(&w.outcome);
            ok &= !late_ready_won && nova_io_ready(&w.outcome) &&
                  nova_io_cancelled(&w.outcome) &&
                  nova_io_settled(&w.outcome) &&
                  !nova_io_ready_won(&w.outcome);
        } else {
            ok &= nova_io_ready(&w.outcome) && nova_io_ready_won(&w.outcome);
        }
        nova_io_publish_cancel(&w.outcome);
        ok &= nova_io_ready(&w.outcome) &&
              nova_io_cancelled(&w.outcome) &&
              nova_io_settled(&w.outcome) &&
              nova_io_ready_won(&w.outcome) == expect_ready;
    }
    nova_sched_unregister_pending(&owner, 0);
    if (token) nova_scope_release_pre_cancel(&timed);
    if (block && !pop_before_register)
        nova_sched_dl_block_pop(&owner, 0, dl.saved_block);
    nova_sched_drop_state(&owner);
    if (!ok) {
        fprintf(stderr, "FAIL %s: stop=%d/%d ready=%d/%d cancel=%d/%d settled=%d/%d\n",
                label, w.calls, expect_stop, got_ready, expect_ready,
                got_cancel, expect_stop, got_settled, expect_settled);
        return 1;
    }
    printf("PASS %s stop=%d ready=%d\n", label, w.calls, got_ready);
    return 0;
}

static int nested(void) {
    NovaFiberQueue owner;
    nova_scope_init(&owner);
    __atomic_store_n(&owner.count, 1, __ATOMIC_RELEASE);
    NovaEarlyDl outer, inner;
    memset(&outer, 0, sizeof(outer));
    memset(&inner, 0, sizeof(inner));
    nova_aint_init(&outer.fired, 0);
    nova_aint_init(&inner.fired, 0);
    nova_sched_dl_block_push(&owner, 0, &outer, &outer.saved_block);
    nova_sched_dl_block_push(&owner, 0, &inner, &inner.saved_block);
    /* The outer timer fires while the inner timer is still armed but has
     * not fired. A new wait takes its mark AFTER the outer edge, so only
     * the ancestor's live fired latch can interrupt it. */
    int32_t expect = 0;
    if (!__atomic_compare_exchange_n(&outer.fired, &expect, 1, 0,
                                     __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
        return 2;
    nova_sched_arm_deadline_interrupt(&owner, 0);
    int fresh_mark = nova_sched_wait_mark(&owner, 0);
    if (!nova_sched_wait_interrupted(&owner, 0, fresh_mark)) {
        fprintf(stderr, "FAIL nested: outer fired hidden by inner block\n");
        return 1;
    }
    LateWait w;
    memset(&w, 0, sizeof(w));
    w.owner = &owner;
    nova_io_outcome_init(&w.outcome);
    nova_sched_register_pending(&owner, 0, &w, late_stop);
    int ok = w.calls == 1 && nova_io_cancelled(&w.outcome) &&
             nova_io_settled(&w.outcome) && !nova_io_ready_won(&w.outcome);
    nova_sched_unregister_pending(&owner, 0);
    nova_sched_dl_block_pop(&owner, 0, inner.saved_block);
    /* Popping the inner block restores the already-fired outer block. */
    ok &= nova_sched_wait_interrupted(&owner, 0, fresh_mark);
    nova_sched_dl_block_pop(&owner, 0, outer.saved_block);
    /* The old dl edge is now included in the fresh mark. After pop there
     * is no active timed block to interrupt a later operation. */
    ok &= !nova_sched_wait_interrupted(&owner, 0, fresh_mark);
    LateWait after;
    memset(&after, 0, sizeof(after));
    after.owner = &owner;
    nova_io_outcome_init(&after.outcome);
    nova_sched_register_pending(&owner, 0, &after, late_stop);
    ok &= after.calls == 0 && !nova_io_cancelled(&after.outcome) &&
          !nova_io_settled(&after.outcome);
    nova_sched_unregister_pending(&owner, 0);
    nova_sched_drop_state(&owner);
    if (!ok) {
        fprintf(stderr, "FAIL nested: arm/pop/late registration invariant\n");
        return 1;
    }
    puts("PASS nested outer deadline survives inner arm and both pops");
    return 0;
}

int main(void) {
    int failures = 0;
    failures += one("no-block", 0, 0, 0, 0, 0, 0, 0);
    failures += one("armed-not-fired", 1, 0, 0, 0, 0, 0, 0);
    failures += one("deadline-only", 1, 1, 0, 0, 0, 1, 0);
    failures += one("token-only", 0, 0, 1, 0, 0, 1, 0);
    failures += one("token-and-deadline", 1, 1, 1, 0, 0, 1, 0);
    failures += one("post-pop", 1, 1, 0, 1, 0, 0, 0);
    failures += one("ready-before-deadline-register", 1, 1, 0, 0, 1, 1, 1);
    failures += nested();
    return failures ? 1 : 0;
}
