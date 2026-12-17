/* Plan 33.1 Ф.4 (D24): contract runtime helper.
 *
 * Реализация runtime fallback'а для contracts:
 * - codegen эмитит проверки requires/ensures/invariant.
 * - Если проверка не прошла — вызывается nova_contract_violation.
 * - Routing идентичен nova_assert: fiber → fail-frame, test → test-frame,
 *   main → stderr + abort.
 *
 * Plan 140 Ф.1 (D24 amend): «enforce-with-elision». Недоказанные контракты
 * проверяются в ОБОИХ режимах (debug И release) — fail-fast abort на
 * нарушение, а не silent UB. Z3-proven контракты codegen НЕ эмитит вообще
 * (zero-cost элидирование на codegen, не препроцессором). Прежняя модель
 * «в release стираются (NDEBUG/assert)» — retracted. nova_contract_violation
 * release-safe: snprintf + fprintf(stderr) + abort() не зависят от NDEBUG,
 * static inline переживает LTO. Build-opt-out (`--contracts=off`) и per-fn
 * `#unchecked` — Plan 140 Ф.2.
 */
#ifndef NOVA_CONTRACTS_H
#define NOVA_CONTRACTS_H

#include "effects.h"
#include "fibers.h"
#include <stdio.h>
#include <stdlib.h>

typedef enum {
    NOVA_CONTRACT_PRE,   /* requires failed */
    NOVA_CONTRACT_POST,  /* ensures failed */
    NOVA_CONTRACT_INV    /* invariant failed (Plan 33.2) */
} NovaContractKind;

/* Routing identical to nova_assert (D13).
 *
 * Plan 140.1 Ф.2 (D24 amend): short location-first diagnostic format.
 *   - without user message: "<file>:<line>: <kind> failed: <expr>"
 *   - with    user message: "<file>:<line>: <kind> failed: <msg> (<expr>)"
 * `<kind>` ∈ requires / ensures / invariant (the word "contract" and
 * "in `<fn>`" are dropped — `<kind>` already implies a contract and
 * `<file>:<line>` localizes; the leading location lets terminals/IDEs make
 * it click-to-line). `fn_name` is retained in the signature (callers pass
 * it) but no longer printed -- by THESE two doors. The CallerLoc doors at the
 * bottom of this file (D468) print it, in the tail that names the check
 * point. `user_msg == NULL` → no message (format A);
 * otherwise the user's message precedes the expression in parentheses
 * (format B). The user never embeds the location in the message — it is
 * always auto-prefixed here from the codegen-supplied `file`/`line`.
 *
 * Inline для zero-cost call в hot path'е (debug builds). */
static inline void nova_contract_fail(char* msg);
static inline void nova_contract_violation(
    NovaContractKind kind,
    const char* fn_name,
    const char* contract_src,
    const char* file,
    int line,
    const char* user_msg)
{
    (void)fn_name; /* retained for ABI/call-site stability; not printed */
    char buf[512];
    const char* kind_str =
        (kind == NOVA_CONTRACT_PRE)  ? "requires" :
        (kind == NOVA_CONTRACT_POST) ? "ensures"  :
                                       "invariant";
    if (user_msg) {
        snprintf(buf, sizeof(buf),
            "%s:%d: %s failed: %s (%s)",
            file, line, kind_str, user_msg, contract_src);
    } else {
        snprintf(buf, sizeof(buf),
            "%s:%d: %s failed: %s",
            file, line, kind_str, contract_src);
    }
    nova_contract_fail(buf);
}

/* Routing of one built violation message: heap copy → fiber → fail-frame →
 * test-frame → stderr+abort. One body for every contract door (the two
 * location-less doors above and the two CallerLoc doors below), so a change
 * to the routing cannot reach one door and miss its twin. `msg` is a
 * NUL-terminated stack buffer of the CALLER's frame and is read to the end
 * before this function returns. */
static inline void nova_contract_fail(char* msg)
{
    /* №679: `buf` — стековый; fail-frame увозит сообщение через longjmp с
     * ЭТОГО же кадра, а дальше — через слот родителя на ДРУГОЙ поток.
     * Копия в кучу делается ОДИН раз здесь — именно то, что doc-комментарий
     * функции утверждал и до этой правки. Цена — один nova_alloc на и без
     * того фатальном пути. */
    char* msg_heap;
    {
        size_t n = 0;
        while (msg[n]) n++;
        msg_heap = (char*)nova_alloc(n + 1);
        for (size_t i = 0; i <= n; i++) msg_heap[i] = msg[i];
    }
    /* Routing: fiber → fail-frame → test-frame → stderr+abort. */
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (nova_in_fiber() && _nova_land680) {
        _nova_land680->error_msg = nova_str_from_cstr(msg_heap);  /* №679 */
        /* Plan 140.3 (D24/D13 amend): a contract violation is a PANIC-class
         * failure (a bug), identical to assert and nv_panic. Tag error_kind so
         * ConsumeScope/supervised classify the caught error as Panic(msg), not
         * a recoverable Failure(msg). Without this it defaulted to
         * NOVA_THROW_USER and was indistinguishable from a normal throw. */
        _nova_land680->error_kind = NOVA_THROW_PANIC;
        longjmp(_nova_land680->jmp, 1);
    }
    if (_nova_test_frame) {
        _nova_test_frame->fail_msg = msg_heap;  /* №679: копия одна на все ветки */
        longjmp(_nova_test_frame->jmp, 1);
    }
    fprintf(stderr, "%s\n", msg);
    abort();
}

/* Plan 140.3 ([M-140.1-message-interpolation]): variant for a DYNAMIC message
 * built at the violation site (an interpolated `nova_str`, not necessarily
 * NUL-terminated → rendered with %.*s). Identical routing, format-B
 * ("<file>:<line>: <kind> failed: <msg> (<src>)") and error_kind=PANIC tagging
 * as nova_contract_violation. Only reached on a violation (codegen emits it
 * inside the `if (!(cond)) { ... }` block), so building the message is lazy. */
static inline void nova_contract_violation_dyn(
    NovaContractKind kind,
    const char* fn_name,
    const char* contract_src,
    const char* file,
    int line,
    nova_str user_msg)
{
    (void)fn_name;
    char buf[512];
    const char* kind_str =
        (kind == NOVA_CONTRACT_PRE)  ? "requires" :
        (kind == NOVA_CONTRACT_POST) ? "ensures"  :
                                       "invariant";
    snprintf(buf, sizeof(buf),
        "%s:%d: %s failed: %.*s (%s)",
        file, line, kind_str,
        (int)user_msg.len, (const char*)user_msg.ptr, contract_src);
    nova_contract_fail(buf);
}

/* Plan 280 E3 (D468), "the message carries both places" (Plan 296 finding 34):
 * the CallerLoc doors. Used when the violating function declares a `CallerLoc`
 * parameter, so the FIRST location is the CALLER's. The clause's own physical
 * check point is not dropped: it is the tail
 *   "<caller file>:<line>: <kind> failed: <msg> (<src>) [in <fn> at <file>:<line>]"
 * Until this tail existed the message named the caller and lost the check
 * point altogether. `fn_name` is printed here and only here -- in the
 * location-less doors it stays unprinted (Plan 140.1).
 *
 * The buffer is larger than the location-less doors', and the tail is
 * KEPT: the head is limited to leave room and `nova_append_tail` puts the
 * tail after it: a message long enough to reach the limit is cut short,
 * the tail stays (registry #2384 -- a 1100-character
 * message used to push the tail out of the buffer entirely). `caller_file`
 * is a `nova_str` (not NUL-terminated); it is rendered into a stack buffer
 * here, inside the snprintf call, so nothing outlives this frame. */
static inline void nova_contract_violation_s(
    NovaContractKind kind,
    const char* fn_name,
    const char* contract_src,
    nova_str caller_file,
    int caller_line,
    const char* site_file,
    int site_line,
    const char* user_msg)
{
    char fbuf[260];
    char buf[1024];
    char tail[640];
    size_t tail_len = nova_place_tail(tail, sizeof(tail), fn_name, site_file, site_line);
    const char* kind_str =
        (kind == NOVA_CONTRACT_PRE)  ? "requires" :
        (kind == NOVA_CONTRACT_POST) ? "ensures"  :
                                       "invariant";
    if (user_msg) {
        nova_head_utf8_align(buf, sizeof(buf) - tail_len, snprintf(buf, sizeof(buf) - tail_len,
            "%s:%d: %s failed: %s (%s)",
            nova_loc_cstr(caller_file, fbuf, sizeof(fbuf)), caller_line, kind_str,
            user_msg, contract_src));
        nova_append_tail(buf, sizeof(buf), tail, tail_len);
    } else {
        nova_head_utf8_align(buf, sizeof(buf) - tail_len, snprintf(buf, sizeof(buf) - tail_len,
            "%s:%d: %s failed: %s",
            nova_loc_cstr(caller_file, fbuf, sizeof(fbuf)), caller_line, kind_str,
            contract_src));
        nova_append_tail(buf, sizeof(buf), tail, tail_len);
    }
    nova_contract_fail(buf);
}

static inline void nova_contract_violation_dyn_s(
    NovaContractKind kind,
    const char* fn_name,
    const char* contract_src,
    nova_str caller_file,
    int caller_line,
    const char* site_file,
    int site_line,
    nova_str user_msg)
{
    char fbuf[260];
    char buf[1024];
    const char* kind_str =
        (kind == NOVA_CONTRACT_PRE)  ? "requires" :
        (kind == NOVA_CONTRACT_POST) ? "ensures"  :
                                       "invariant";
    char tail[640];
    size_t tail_len = nova_place_tail(tail, sizeof(tail), fn_name, site_file, site_line);
    nova_head_utf8_align(buf, sizeof(buf) - tail_len, snprintf(buf, sizeof(buf) - tail_len,
        "%s:%d: %s failed: %.*s (%s)",
        nova_loc_cstr(caller_file, fbuf, sizeof(fbuf)), caller_line, kind_str,
        (int)user_msg.len, (const char*)user_msg.ptr, contract_src));
    nova_append_tail(buf, sizeof(buf), tail, tail_len);
    nova_contract_fail(buf);
}

#endif /* NOVA_CONTRACTS_H */
