// SPDX-License-Identifier: MIT OR Apache-2.0
// clang -iquote compiler-codegen/nova_rt spec_tests/conformance/standalone/r2322_io_outcome.c -o probe
// Observe the real verdict after EACH mutation, including the instant
// between the old CANCELLED and READY_FIRST stores. No timing assumptions.
#ifdef NDEBUG
#error This test requires assertions
#endif
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
typedef int32_t nova_atomic_int;
typedef int nova_bool;
static void nova_aint_init(int32_t* p, int32_t v) { *p = v; }
static int samples, expected, wrong;
static void observe(void);
static int32_t publish(volatile int32_t* p, int32_t bits) {
    int32_t before = __atomic_fetch_or(p, bits, __ATOMIC_SEQ_CST);
    observe();
    return before;
}
static int replace(volatile int32_t* p, int32_t* old, int32_t value) {
    int ok = __atomic_compare_exchange_n(p, old, value, 0,
                                         __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
    if (ok) observe();
    return ok;
}
#define __atomic_fetch_or(p, bits, order) publish(p, bits)
#define __atomic_compare_exchange_n(p, old, value, ...) replace(p, old, value)
#include "io_wait.h"

static NovaIoOutcome outcome;
static void observe(void) {
    ++samples;
    if (nova_io_ready_won(&outcome) != expected) ++wrong;
}

int main(void) {
    nova_io_outcome_init(&outcome);
    expected = 1;
    assert(nova_io_publish_ready(&outcome));
    nova_io_publish_cancel(&outcome);
    nova_io_publish_cancel(&outcome);
    assert(nova_io_cancelled(&outcome) && nova_io_ready_won(&outcome));
    nova_io_outcome_init(&outcome);
    expected = 0;
    nova_io_publish_cancel(&outcome);
    assert(!nova_io_publish_ready(&outcome));
    nova_io_publish_cancel(&outcome);
    assert(nova_io_cancelled(&outcome) && !nova_io_ready_won(&outcome));
    assert(samples >= 4);
    printf("observations=%d wrong=%d\n", samples, wrong);
    return wrong != 0;
}
