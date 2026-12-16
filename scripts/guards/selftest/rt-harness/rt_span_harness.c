#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include "span_mock.h"
#include "span_extracted.inc"
static int pass = 0, fail = 0;
static void t(const char* name, bool ok, uintptr_t got_lo, uintptr_t got_hi, uintptr_t want_lo, uintptr_t want_hi) {
    /* [1, 2) is the sentinel of "only the flag is judged" */
    if (ok && (want_hi == 2 || (got_lo == want_lo && got_hi == want_hi))) { pass++; printf("PASS %s\n", name); }
    else {
        fail++;
        printf("FAIL %s (got ok=%d [%llx,%llx), want ok=%d [%llx,%llx))\n", name, (int)ok,
               (unsigned long long)got_lo, (unsigned long long)got_hi, 1,
               (unsigned long long)want_lo, (unsigned long long)want_hi);
    }
}
static void set(struct E* e, int n) { memcpy(map, e, n * sizeof *e); nentries = n; }
#define P 0x1000000ULL
int main(void) {
    uintptr_t lo = 1, hi = 0; struct E m[128]; bool r;
    /* T1 one entry holds the probe; bounds wider */
    m[0] = (struct E){P, P + 0x3000, 1}; set(m, 1);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x1000, &lo, &hi); t("T1 single entry, unbounded", r, lo, hi, P, P + 0x3000);
    /* T2 guard page below (unreadable, its own entry) */
    m[0] = (struct E){P - 0x4000, P, 0}; m[1] = (struct E){P, P + 0x4000, 1}; set(m, 2);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x1000, &lo, &hi); t("T2 guard page below is not scanned", r, lo, hi, P, P + 0x4000);
    /* T3 the stack is split into three readable entries */
    m[0] = (struct E){P, P + 0x4000, 1}; m[1] = (struct E){P + 0x4000, P + 0x8000, 1}; m[2] = (struct E){P + 0x8000, P + 0xC000, 1}; set(m, 3);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x9000, &lo, &hi); t("T3 split stack is walked whole", r, lo, hi, P, P + 0xC000);
    /* T4 a hole between: not merged */
    m[0] = (struct E){P, P + 0x4000, 1}; m[1] = (struct E){P + 0x8000, P + 0xC000, 1}; set(m, 2);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x9000, &lo, &hi); t("T4 hole stops the walk", r, lo, hi, P + 0x8000, P + 0xC000);
    /* T5 merged neighbour beyond the pthread bounds: intersection */
    m[0] = (struct E){P - 0x10000, P + 0x10000, 1}; set(m, 1);
    r = _nova_darwin_stack_span(P, P + 0x4000, P + 0x1000, &lo, &hi); t("T5 pthread bounds cut a merged neighbour", r, lo, hi, P, P + 0x4000);
    /* T6 probe in a hole */
    m[0] = (struct E){P + 0x8000, P + 0xC000, 1}; set(m, 1);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x1000, &lo, &hi); t("T6 probe in a hole -> false", !r, lo, hi, 1, 2);
    /* T7 probe in an unreadable entry */
    m[0] = (struct E){P, P + 0x4000, 0}; set(m, 1);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x1000, &lo, &hi); t("T7 probe in a guard entry -> false", !r, lo, hi, 1, 2);
    /* T8 the entry end wraps */
    m[0] = (struct E){UINTPTR_MAX - 0x1000, 0, 1}; set(m, 1);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, UINTPTR_MAX - 0x800, &lo, &hi); t("T8 wrapped end -> false", !r, lo, hi, 1, 2);
    /* T9 nothing mapped at or above: a stale node */
    set(m, 0);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x1000, &lo, &hi); t("T9 stale node (unmapped) -> false", !r, lo, hi, 1, 2);
    /* T10 empty bounds */
    m[0] = (struct E){P, P + 0x4000, 1}; set(m, 1);
    r = _nova_darwin_stack_span(P + 0x10, P + 0x10, P + 0x1000, &lo, &hi); t("T10 empty bounds -> false", !r, lo, hi, 1, 2);
    /* T11 a chain longer than the walk cap: bounded, returns the part it walked */
    for (int k = 0; k < 100; k++) m[k] = (struct E){P + (uintptr_t)k * 0x4000, P + (uintptr_t)(k + 1) * 0x4000, 1};
    set(m, 100);
    r = _nova_darwin_stack_span(0, UINTPTR_MAX, P + 0x1000, &lo, &hi);
    t("T11 chain over the cap is bounded (returns)", r && lo == P && hi > P + 0x8000, lo, hi, 1, 2);
    /* T12 region_at answers the NEXT entry for a hole address (the walk's premise) */
    m[0] = (struct E){P + 0x8000, P + 0xC000, 1}; set(m, 1);
    { uintptr_t l, h; bool rd; r = _nova_darwin_region_at(P + 0x1000, &l, &h, &rd); t("T12 region_at of a hole: next entry, no containment claim", r && l == P + 0x8000 && rd, l, h, P + 0x8000, P + 0xC000); }
    printf("SPAN HARNESS: PASS %d FAIL %d\n", pass, fail);
    return fail ? 1 : 0;
}
