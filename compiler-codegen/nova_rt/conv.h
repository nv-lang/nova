/* C runtime conversion and formatting helpers.
 *
 * Plan 208 Ф.4R Ш4 (owner signal after Д3, docs/plans/208-unified-
 * formatter.md §10R): the Display/Debug primitive-formatting family that
 * used to live in this file (`nova_bool_to_str`/`nova_f64_to_str`/
 * `nova_f32_to_str`/`nova_char_to_str`, their `_to_debug_str` twins,
 * `nova_str_to_debug_str`/`nova_char_to_debug_str`, and the whole
 * `nova_fmt_int_body`/`nova_fmt_int_radix_body`/`nova_fmt_int_prefix`/
 * `nova_fmt_radix_prefix`/`nova_fmt_f64_body`/`nova_fmt_f64_prefix`/
 * `nova_fmt_str_precision` format-spec chain) has been RETIRED — every
 * caller (the interp fast path AND the rich format-spec lowering,
 * `compiler-codegen/src/codegen/emit_c.rs` `emit_interpolated_str`/
 * `emit_format_spec_value`) now renders through the `.nv` `*_display_spec`
 * family (`std/src/runtime/string_builder.nv`, Ф.4R Ш1) instead — the
 * single surviving carrier for primitive int/f64/f32/char/bool/str
 * Display+Debug rendering. Two fmt-family members remain here, each with a
 * REAL non-fmt caller (see their own comments below for the exact call
 * site): `nova_fmt_pad` (the composite/user-type rich-spec tail's external
 * width/align post-step — composites have no `*_display_spec` sibling of
 * their own yet) and its two helpers `nova_utf8_encode_replacing`/
 * `nova_utf8_count_starts`; `nova_ptr_to_debug_str` (pointer `${p:?}` hex-
 * address rendering — no `.nv` port exists, out of Ф.4R's primitive-family
 * scope). `nova_fmt_bytes_for_chars` was ONLY used by the now-removed
 * `nova_fmt_str_precision` and has no other caller — removed alongside it.
 */

#ifndef NOVA_CONV_H
#define NOVA_CONV_H

#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <stdlib.h>
#include <ctype.h>

/* Reference parser for the Nova float conversion tests. */
static inline nova_bool str_parse_f64(nova_str s, double* out) {
    *out = 0.0;
    if (s.len == 0) return 0;
    char stack_buf[64];
    char* buf = s.len < sizeof(stack_buf) ? stack_buf : (char*)nova_alloc(s.len + 1);
    memcpy(buf, s.ptr, s.len);
    buf[s.len] = '\0';
    char* end = NULL;
    double value = strtod(buf, &end);
    if (!end || (size_t)(end - buf) != s.len) return 0;
    *out = value;
    return 1;
}

/* === Plan 91.14 (D229) pointer Debug — the ONE Display/Debug-family
 * survivor besides `nova_fmt_pad` below (see file-header note) ===
 *
 * ptr → debug str: hex address (Plan 91.14 D229 §«Pointer integration»,
 * Ф.5). Output examples: "0x7f8a4b3c..." (16 hex chars on 64-bit) или
 * "0x0" for null pointer. Caller wraps в "<Type @ 0x...>" form via
 * caller-side concat для full pointer-debug shape.
 *
 * Note: addr disclosure is the security concern motivating
 * E_PTR_NO_DISPLAY_USE_DEBUG_STR for bare ${ptr}. Explicit ${ptr:?}
 * acknowledges the opt-in. Live call site: `emit_c.rs`
 * `emit_interpolated_str`'s pointer-AddrOf-Debug branch — no `.nv` port
 * exists (out of Ф.4R's primitive-family scope, Plan 208 Ф.4R Ш4). */
static inline nova_str nova_ptr_to_debug_str(const void* p) {
    if (p == 0) {
        return nova_str_of( "0x0 (null)", 10 );
    }
    char* buf = (char*)nova_alloc(20);
    int n = snprintf(buf, 20, "0x%p", p);
    /* %p может вывести с "0x" prefix уже — нормализуем. */
    if (n < 0) n = 0;
    /* On некоторых platforms snprintf(%p) уже выводит "0xADDR" prefix.
     * Если так — выкинем дублирующий "0x" prefix. */
    if (n >= 4 && buf[0] == '0' && buf[1] == 'x' && buf[2] == '0' && buf[3] == 'x') {
        memmove(buf, buf + 2, n - 2);
        n -= 2;
        buf[n] = '\0';
    }
    return nova_str_of( buf, (size_t)n );
}

typedef struct { nova_int value; nova_bool ok; } nova_char_decode_result;

/* === int (codepoint) → char === */
/* Range check: 0..0x10FFFF, не в surrogate. */
static inline nova_char_decode_result nova_int_to_char(nova_int n) {
    nova_char_decode_result r = { 0, 0 };
    if (n < 0 || n > 0x10FFFF) return r;
    if (n >= 0xD800 && n <= 0xDFFF) return r;  /* surrogate */
    r.value = n;
    r.ok = 1;
    return r;
}

/* ============================================================================
 * Plan 152.7-B (D258) — format-spec mini-language runtime helpers.
 *
 * Plan 208 Ф.4R Ш4: only `nova_fmt_pad` (+ its two helpers below) survives
 * from this section — the ONLY remaining external width/align post-step,
 * used by `emit_c.rs` `emit_format_spec_value`'s composite/user-type rich-
 * spec tail (composites dispatch `@display(f)`/`@debug(f)` into a fresh
 * builder, then this function pads the result — no `*_display_spec`
 * sibling exists for arbitrary user types, unlike every primitive, which
 * now renders+pads through its own `.nv` `*_display_spec` entry point).
 * All formatting here is locale-INDEPENDENT (no setlocale; fixed ASCII
 * digit/letter tables, '.' decimal point regardless of host locale).
 * ============================================================================ */

/* align: 0 = left (pad right), 1 = right (pad left), 2 = center.
 * width is in CODEPOINTS. `prefix` (sign / `0x` etc.) is always emitted first,
 * unpadded by alignment-fill but counted toward width; `zero_pad` (when align
 * is the implied numeric right-align) inserts `'0'` between prefix and body.
 *
 * Returns a freshly GC-allocated nova_str. */
static inline nova_str nova_fmt_pad(
    nova_str prefix, nova_str body,
    int32_t fill_cp, int align, int64_t width, int zero_pad)
{
    size_t content_chars = nova_utf8_count_starts(prefix.ptr, prefix.len)
                         + nova_utf8_count_starts(body.ptr, body.len);
    int64_t pad_total = (width > (int64_t)content_chars)
                      ? (width - (int64_t)content_chars) : 0;

    /* Zero-padding: fill is '0', placed between prefix and body, never split. */
    if (zero_pad && pad_total > 0) {
        /* Plan 199 Ф.3 (D418): buffer is EXACTLY `need` bytes — no trailing NUL.
         * pad_total > 0 in this branch, so need > 0 — never nova_alloc(0). */
        size_t need = prefix.len + (size_t)pad_total + body.len;
        char* buf = (char*)nova_alloc(need);
        size_t j = 0;
        memcpy(buf + j, prefix.ptr, prefix.len); j += prefix.len;
        for (int64_t k = 0; k < pad_total; k++) buf[j++] = '0';
        memcpy(buf + j, body.ptr, body.len); j += body.len;
        return nova_str_of( (const uint8_t*)buf, j );
    }

    int64_t left_pad = 0, right_pad = 0;
    switch (align) {
        case 0: right_pad = pad_total; break;             /* left-justify */
        case 2: left_pad = pad_total / 2;                 /* center */
                right_pad = pad_total - left_pad; break;
        default: left_pad = pad_total; break;             /* right-justify */
    }

    char fbuf[4];
    size_t fbytes = nova_utf8_encode_replacing((nova_byte*)fbuf, fill_cp);
    size_t need = prefix.len + body.len
                + (size_t)(left_pad + right_pad) * fbytes;
    /* Plan 199 Ф.3 (D418): buffer is EXACTLY `need` bytes — no trailing NUL.
     * Guard the all-empty/no-pad case so we never nova_alloc(0). */
    if (need == 0) return nova_str_of( (const uint8_t*)"", 0 );
    char* buf = (char*)nova_alloc(need);
    size_t j = 0;
    for (int64_t k = 0; k < left_pad; k++) { memcpy(buf + j, fbuf, fbytes); j += fbytes; }
    memcpy(buf + j, prefix.ptr, prefix.len); j += prefix.len;
    memcpy(buf + j, body.ptr, body.len); j += body.len;
    for (int64_t k = 0; k < right_pad; k++) { memcpy(buf + j, fbuf, fbytes); j += fbytes; }
    return nova_str_of( (const uint8_t*)buf, j );
}

#endif /* NOVA_CONV_H */
