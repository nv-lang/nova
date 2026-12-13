/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Candidate-only structural reset control (the baseline has no new field).
 * Unlike the reuse smoke this leaves a nonempty borrowed chain deliberately.
 */
#include "nova_rt/nova_rt.h"
#include <stdio.h>
/* A generated Nova main normally provides these runtime bench globals. */
NOVA_BENCH_STATE_DEFINE
static NovaIdleDumpState sentinel = {0, -1, 0, 0, 0, NULL};
static void borrowed_entry(mco_coro* co) {
    (void)co;
    _nova_idledump_arm(&sentinel);
}
int main(void) {
    mco_desc d = mco_desc_init(borrowed_entry, 64 * 1024);
    mco_coro* co = NULL;
    if (mco_create(&co, &d) != MCO_SUCCESS) return 2;
    if (co->nova_idle_dump_active != NULL) return 3;
    if (mco_resume(co) != MCO_SUCCESS) return 4;
    if (co->nova_idle_dump_active != &sentinel) return 5;
    if (mco_uninit(co) != MCO_SUCCESS) return 6;
    if (co->nova_idle_dump_active != NULL) return 7;
    co->nova_idle_dump_active = &sentinel; /* Dirty pooled header before init. */
    if (mco_init(co, &d) != MCO_SUCCESS) return 8;
    if (co->nova_idle_dump_active != NULL) return 9;
    if (mco_destroy(co) != MCO_SUCCESS) return 10;
    puts("idle diagnostic header reset");
    return 0;
}
