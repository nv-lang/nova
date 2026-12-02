#ifndef NOVA_RT_STRING_BUILDER_H
#define NOVA_RT_STRING_BUILDER_H

/* ---- Nova StringBuilder — Plan 109 (D179) ----
 *
 * StringBuilder is now a Nova-defined consume type:
 *   type StringBuilder consume { mut buf []u8 }
 *
 * The Nova_StringBuilder struct is emitted by the Nova codegen (not here).
 * This header retains string helpers used by the C bootstrap.
 *
 * Old C-based implementation (Nova_StringBuilder_static_new, _method_append_str,
 * etc.) removed — all StringBuilder methods now implemented in Nova
 * (std/runtime/string_builder.nv).
 */

#include "alloc.h"
#include "nova_rt.h"
#include <stdint.h>
#include <string.h>

#ifdef __cplusplus
extern "C" {
#endif

/* str.from(c char) — UTF-8 encode 1-4 bytes from codepoint. */
static inline nova_str Nova_str_static_from_char(nova_int cp) {
    nova_byte tmp[4];
    int n = _nova_utf8_encode(tmp, cp);
    if (n == 0) {
        return nova_str_of( (const uint8_t*)"",  0);
    }
    /* Plan 199 Ф.3 (D418): EXACTLY n bytes — no trailing NUL. n is 1..4 here. */
    char* buf = (char*)nova_alloc((size_t)n);
    memcpy(buf, tmp, (size_t)n);
    return nova_str_of( (const uint8_t*)buf,  (size_t)n);
}

/* Plan 91.13: str.from_codepoint(int) — alias for str.from(char).
 * Bypasses `int as char` D54 ban для known-valid codepoints
 * (JSON \uXXXX escapes, protocol decoders). Same UTF-8 encode impl. */
static inline nova_str Nova_str_static_from_codepoint(nova_int cp) {
    return Nova_str_static_from_char(cp);
}

/* nova_str_replace — pure C helper for str.replace bootstrap.
 * Used only when Nova-body dispatch is unavailable (fallback). */
static inline nova_str nova_str_replace(nova_str s, nova_str from, nova_str to) {
    if (from.len == 0 || s.len == 0) return s;
    size_t count = 0, i = 0;
    while (i + from.len <= s.len) {
        if (memcmp(s.ptr + i, from.ptr, from.len) == 0) { count++; i += from.len; }
        else i++;
    }
    if (count == 0) return s;
    size_t out_len = s.len - count * from.len + count * to.len;
    /* Plan 199 Ф.3 (D418): EXACTLY out_len bytes — no trailing NUL. Guard the
     * all-replaced-with-empty case (out_len == 0) so we never nova_alloc(0). */
    if (out_len == 0) return nova_str_of( (const uint8_t*)"",  0);
    char* out = (char*)nova_alloc(out_len);
    size_t w = 0, src = 0;
    while (src + from.len <= s.len) {
        if (memcmp(s.ptr + src, from.ptr, from.len) == 0) {
            memcpy(out + w, to.ptr, to.len); w += to.len; src += from.len;
        } else {
            out[w++] = s.ptr[src++];
        }
    }
    while (src < s.len) out[w++] = s.ptr[src++];
    return nova_str_of( (const uint8_t*)out,  out_len);
}

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_STRING_BUILDER_H */
