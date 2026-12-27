#ifndef NOVA_RT_H
#define NOVA_RT_H

#include "alloc.h"
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <math.h>     /* D74: f64.sqrt()/sin()/cos()/etc. → libm */
#include <float.h>    /* Plan 38: f64.MAX (DBL_MAX) / f64.EPSILON / etc. */
#include "cast.h"     /* План 07: float→int saturation helpers */

#ifdef _MSC_VER
#  define NOVA_THREAD_LOCAL __declspec(thread)
#else
#  define NOVA_THREAD_LOCAL __thread
#endif

/* ─── Effect-handler TLS slots: re-read the address on every access ───
 *
 * A `_nova_handler_<E>` slot is `__declspec(thread)` / `__thread`, i.e. it
 * belongs to the OS THREAD. A Nova fiber, however, can be suspended inside
 * an effect call and resumed on another worker thread (M:N scheduler). The
 * runtime restores the fiber's handler values into the destination thread's
 * slots, but any address of the OLD thread's slot that the optimizer cached
 * across the suspension point still points at the old TLS block. There the
 * slot is empty (or holds another fiber's handler), so the next dispatch
 * takes the `unhandled effect` panic path (registry 221.1 №1988).
 *
 * clang -O2 legally hoists `lea rcx,[tls_block+offset]` out of a loop: C
 * semantics say the thread cannot change under a call. Nova fibers break
 * that assumption. `volatile` does not help (the address is still loop
 * invariant — measured), so every access goes through a noinline accessor:
 * the call happens at the point of use, reads the current thread's TLS, and
 * cannot be hoisted or CSE'd by the optimizer. */
#if defined(__clang__) || defined(__GNUC__)
#  define NOVA_NOINLINE __attribute__((noinline))
#  define NOVA_SLOT_BARRIER() __asm__ __volatile__("" ::: "memory")
#elif defined(_MSC_VER)
#  include <intrin.h>
#  define NOVA_NOINLINE __declspec(noinline)
#  define NOVA_SLOT_BARRIER() _ReadWriteBarrier()
#else
#  define NOVA_NOINLINE
#  define NOVA_SLOT_BARRIER() ((void)0)
#endif

/* numeric.h снят [M-ptr-raw-access-contract-and-unaligned] item 3
 * (2026-07-08): f64/f32 to_bits/from_bits теперь ЧИСТЫЙ .nv
 * (std/runtime/numeric.nv, unsafe read_unaligned) — C-обёртки больше не
 * нужны, удалены вместе с этим include. */
/* conv.h подключается в array.h (после nova_alloc и определения nova_str). */

/* ---- Primitive types ---- */
typedef intptr_t  nova_int;   /* int  — signed address-sized (Go C-era intgo, Plan 133) */
typedef uintptr_t nova_uint;  /* uint — unsigned address-sized (Plan 133) */
/* Plan 70.3: distinct typedef для char — uint32_t (Plan 152.8 D128 AMEND).
 * Codepoints fit in 21 bits (U+0000..U+10FFFF); uint32_t is the natural
 * unsigned type matching Rust's `char` ABI. Distinct from nova_int so that
 * `Option[char]` and `Option[int]` mangle to different C names:
 * `NovaOpt_nova_char` vs `NovaOpt_nova_int` (no silent type collapse).
 * Zero ABI cost — typedef alias, не отдельный type. */
typedef uint32_t nova_char;
typedef double   nova_f64;
typedef float    nova_f32;
typedef bool     nova_bool;
/* Plan 134: nova_ptr typedef REMOVED — use *() (pointer-to-unit = void*).
 * `ptr` builtin type replaced with typed pointer syntax `*()` at Nova level;
 * C codegen emits `void*` directly. */

/* ---- Closure representation ---- */
/* Closures are stored as void* pointing to a struct { fn_ptr; void* env }. */
/* fn_ptr takes (void* env, args...) and returns the result type. */
/* NovaClosBase — generic closure layout, для arbitrary-sig calls (Plan 11 Ф.4). */
typedef struct { void* fn; void* env; } NovaClosBase;
typedef nova_int(*nova_fn_vi)(void*);
typedef struct { nova_fn_vi fn; void* env; } NovaClos_vi;
typedef nova_int(*nova_fn_ii)(void*, nova_int);
typedef struct { nova_fn_ii fn; void* env; } NovaClos_ii;
typedef nova_bool(*nova_fn_ib)(void*, nova_int);
typedef struct { nova_fn_ib fn; void* env; } NovaClos_ib;
typedef nova_int(*nova_fn_iii)(void*, nova_int, nova_int);
typedef struct { nova_fn_iii fn; void* env; } NovaClos_iii;
typedef nova_int(*nova_fn_vii)(void*, void*, nova_int);
typedef struct { nova_fn_vii fn; void* env; } NovaClos_vii;
#define NOVA_CLOS_CALL_vi(f)        (((NovaClos_vi*)(f))->fn(((NovaClos_vi*)(f))->env))
#define NOVA_CLOS_CALL_ii(f, a)     (((NovaClos_ii*)(f))->fn(((NovaClos_ii*)(f))->env, (a)))
#define NOVA_CLOS_CALL_ib(f, a)     (((NovaClos_ib*)(f))->fn(((NovaClos_ib*)(f))->env, (a)))
#define NOVA_CLOS_CALL_iii(f,a,b)   (((NovaClos_iii*)(f))->fn(((NovaClos_iii*)(f))->env, (a), (b)))
#define NOVA_CLOS_CALL_vii(f,a,b)   (((NovaClos_vii*)(f))->fn(((NovaClos_vii*)(f))->env, (a), (b)))
typedef uint8_t  nova_byte;

/* Функции рантайма, которые заголовки файберов и планировщика раньше объявляли
 * ВНУТРИ тел своих функций — по одной на место использования, потому что
 * `runtime.h` включается позже. В C это работало; в C++ такое объявление берёт
 * C++-связывание, а `runtime.h` объявляет тот же символ как C — и побеждает
 * первое. Здесь они стоят один раз, до включения обоих заголовков, и их
 * связывание названо явно. (Реестр 221.1 №1061.) */
#ifdef __cplusplus
extern "C" {
#endif
struct NovaFiberQueue;
void  nova_runtime_cancel_worker_fibers(struct NovaFiberQueue* scope);
void  nova_diag656_count_first_run(void);
struct NovaFiberQueue* nova_runtime_orphan_scope(void);
void  nova_runtime_dump_state(const char* reason);
void  nova_runtime_set_watchdog_scope(struct NovaFiberQueue* q);
bool  nova_runtime_has_stuck_fibers(void);
bool  nova_driver_is_started(void);
int   nova_runtime_current_worker_id(void);
int   nova_owner_join_target(void);
void  nova_runtime_worker_pump_scope(struct NovaFiberQueue* scope);
void  nova_spawn_pool_release(void* ctx, size_t size);
void  nova_runtime_poke_bootstrap_driver(void);
struct uv_loop_s;
bool  nova_runtime_main_wake_hold(struct uv_loop_s* loop);
void  nova_runtime_main_wake_unhold(void);
#ifdef __cplusplus
}
#endif

/* ---- String ----
 * Plan 139 Ф.0: `str` is now a Nova value-record `{ ptr *ro u8, len int }`.
 * This C typedef is the ABI image of that value-record. It is layout/ABI-
 * identical to the previous `{const char* ptr; size_t len;}` on x64
 * (`const char*` ≡ `const uint8_t*` — same 8-byte pointer; `size_t` ≡
 * `int64_t` — same 8-byte width), so all ~354 runtime-C sites that consume
 * the `nova_str` typedef keep working source-compatibly. sizeof == 16. */
typedef struct {
    const uint8_t* ptr;   /* *ro u8 — immutable UTF-8 byte buffer */
    int64_t        len;   /* length in BYTES (D26: str.len = bytes) */
} nova_str;

/* Registry 221.1 #1061: an INTRODUCING function instead of aggregate initialisation.
 * The comment above promises compatibility with the old `{const char*; size_t}` BY
 * LAYOUT, and C accepts that promise because it converts `char*` to `const uint8_t*`
 * and `size_t` to `int64_t` on its own. C++ judges the TYPE and has neither conversion,
 * so every aggregate literal of it in the runtime was an error there -- which is what made
 * the `cxx` flag of D471 a promise without execution on every platform.
 *
 * Casts at each site would fix today's ninety-three places and leave the mechanism that
 * produces the ninety-fourth. Here the conversion is written ONCE, in the parameter
 * types: the call `nova_str_of(buf, n)` narrows nothing by construction, and a new site
 * cannot forget what it never had to write. The compound literal is also C99-only and
 * not C++ at all, so this removes the second root as well. */
static inline nova_str nova_str_of(const void* p, int64_t n) {
    nova_str s;
    s.ptr = (const uint8_t*)p;
    s.len = n;
    return s;
}

/* Plan 90: forward-декларация nv_panic (определён `static inline` в
 * effects.h, который включается в nova_rt.h ПОСЛЕ array.h). Нужна для
 * bounds-check в nova_str_byte_at и bulk slice-операциях array.h. */
static void nv_panic(nova_str);

/* Plan 96 Ф.4 — forward-декларация nv_panic_slice_oob (определён
 * static inline в array.h, который включается в nova_rt.h ПОСЛЕ
 * этой точки). Нужна для bounds-check в nova_str_slice_panic. */
static void nv_panic_slice_oob(nova_int from, nova_int to, nova_int len);

/* Plan 90.1 — forward-декларации для новых panic-помощников.
 * Функции определены static inline в array.h ПОСЛЕ macro-instantiations,
 * но вызываются внутри NOVA_ARRAY_IMPL, которое развёртывается при include.
 * Forward-декларации здесь, до #include "array.h" — решают conflicting-types. */
static void nv_panic_insert_oob(nova_int i, nova_int len);
static void nv_panic_negative_reserve(nova_int extra);

static inline nova_str nova_str_from_cstr(const char* s) {
    /* Plan 139 Ф.0: ptr field is now `const uint8_t*` (str value-record ABI). */
    return nova_str_of( (const uint8_t*)s, (int64_t)strlen(s) );
}

/* Plan 199 Ф.3 (D418, retracts D26 §Nul-termination): `nova_fn_nova_str_terminated_ptr`
 * REMOVED. `str` is now a pure `ptr[len]` buffer with NO trailing-NUL guarantee, so
 * the one-past-end peek (`s.ptr[s.len]`) this primitive relied on is out-of-bounds and
 * has no meaning. C-FFI goes through the explicit copy-based `str.to_cstr()`
 * (std/ffi/cstr.nv, Plan 199 Ф.2/Ф.3), which allocates its own len+1 NUL-terminated
 * copy — it no longer calls this. Verified zero call sites in generated C / std. */

/* Plan 90: O(1) доступ к байту строки. bounds-checked → panic.
 * Неустранимый примитив для str-алгоритмов на Nova (lexer/find/trim). */
static inline nova_byte nova_str_byte_at(nova_str s, int64_t i) {
    if (i < 0 || (size_t)i >= s.len) {
        nv_panic(nova_str_of(  "str.byte_at: index out of bounds",
                              sizeof("str.byte_at: index out of bounds") - 1 ));
    }
    return (nova_byte)(unsigned char)s.ptr[i];
}

/* ---- String methods ---- */

static inline nova_bool nova_str_starts_with(nova_str s, nova_str prefix) {
    return s.len >= prefix.len && memcmp(s.ptr, prefix.ptr, prefix.len) == 0;
}

static inline nova_bool nova_str_ends_with(nova_str s, nova_str suffix) {
    return s.len >= suffix.len &&
           memcmp(s.ptr + s.len - suffix.len, suffix.ptr, suffix.len) == 0;
}

static inline nova_bool nova_str_contains(nova_str s, nova_str needle) {
    if (needle.len == 0) return true;
    if (needle.len > s.len) return false;
    for (size_t i = 0; i <= s.len - needle.len; i++) {
        if (memcmp(s.ptr + i, needle.ptr, needle.len) == 0) return true;
    }
    return false;
}

/* find/rfind defined in array.h after NovaOpt_nova_int is available. */

/* Plan 199 Ф.3: `nova_str_to_upper` / `nova_str_to_lower` REMOVED — DEAD C
 * primitives (zero call sites in generated C / std; case-folding is the Nova-body
 * `str @to_ascii_upper()`/`@to_ascii_lower()` in std/runtime/string/transform.nv,
 * which route through `str.alloc_copy`). Removed here rather than left as unused
 * `static inline` dead weight while the surrounding string allocators were being
 * de-NUL-reserved. */

static inline nova_str nova_str_trim(nova_str s) {
    size_t start = 0, end = s.len;
    while (start < end && (unsigned char)s.ptr[start] <= ' ') start++;
    while (end > start && (unsigned char)s.ptr[end-1] <= ' ') end--;
    return nova_str_of( s.ptr + start, end - start );
}

/* Encode codepoint as UTF-8 bytes into dst. Returns byte count (1-4) or 0 outside 0..0x10FFFF. */
static inline int _nova_utf8_encode(nova_byte* dst, nova_int cp) {
    if (cp < 0) return 0;
    if (cp < 0x80) {
        dst[0] = (nova_byte)cp;
        return 1;
    }
    if (cp < 0x800) {
        dst[0] = (nova_byte)(0xC0 | (cp >> 6));
        dst[1] = (nova_byte)(0x80 | (cp & 0x3F));
        return 2;
    }
    if (cp < 0x10000) {
        dst[0] = (nova_byte)(0xE0 | (cp >> 12));
        dst[1] = (nova_byte)(0x80 | ((cp >> 6) & 0x3F));
        dst[2] = (nova_byte)(0x80 | (cp & 0x3F));
        return 3;
    }
    if (cp < 0x110000) {
        dst[0] = (nova_byte)(0xF0 | (cp >> 18));
        dst[1] = (nova_byte)(0x80 | ((cp >> 12) & 0x3F));
        dst[2] = (nova_byte)(0x80 | ((cp >> 6) & 0x3F));
        dst[3] = (nova_byte)(0x80 | (cp & 0x3F));
        return 4;
    }
    return 0;
}

/* Print and formatting replace invalid scalars, including surrogates. */
static inline size_t nova_utf8_encode_replacing(nova_byte* dst, nova_int cp) {
    if (cp < 0 || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF)) cp = 0xFFFD;
    return (size_t)_nova_utf8_encode(dst, cp);
}

/* Width announced by a lead byte. C bootstrap walkers decide how to
 * handle a continuation byte at an unexpected position. */
static inline size_t nova_utf8_lead_width(uint8_t b) {
    if (b < 0x80) return 1;
    if ((b & 0xE0) == 0xC0) return 2;
    if ((b & 0xF0) == 0xE0) return 3;
    if ((b & 0xF8) == 0xF0) return 4;
    return 0;
}

/* Decode the head of an already valid UTF-8 string. A bad lead or an
 * incomplete sequence returns zero width; the ABI caller handles it. */
static inline size_t nova_utf8_decode_head(const uint8_t* bytes, size_t len, nova_int* cp) {
    if (len == 0) return 0;
    uint8_t lead = bytes[0];
    size_t width = nova_utf8_lead_width(lead);
    if (width == 0 || width > len) return 0;
    if (width == 1) {
        *cp = lead;
        return 1;
    }
    nova_int value = lead & (0x7F >> width);
    for (size_t i = 1; i < width; i++) {
        value = (value << 6) | (bytes[i] & 0x3F);
    }
    *cp = value;
    return width;
}

/* Plan 96 Ф.4 — codepoint-indexed slice с panic-семантикой для
 * bracket-form `s[a..b]`. Отличается от `s.slice(a, b)` метода тем,
 * что OOB вызывает nv_panic (consistent с arr[a..b]); метод
 * `s.slice` оставлен с clamp-семантикой (D27 §1632 backwards-compat;
 * align→panic откладывается в Plan 94, см. [P-str-slice-clamp-vs-panic]). */
static inline nova_str nova_str_slice_panic(nova_str s, nova_int from, nova_int to) {
    /* Count total codepoints для validation. */
    nova_int total_cp = 0;
    for (size_t i = 0; i < s.len; ) {
        size_t width = nova_utf8_lead_width(s.ptr[i]);
        i += width ? width : 1;
        total_cp++;
    }
    if (from < 0 || to < from || to > total_cp) {
        nv_panic_slice_oob(from, to, total_cp);
    }
    /* Walk UTF-8 to find byte offsets для codepoint-indices. */
    size_t byte_from = 0, byte_to = s.len;
    nova_int cp = 0;
    nova_bool found_from = (from == 0);
    for (size_t i = 0; i < s.len; ) {
        if (cp == from && !found_from) { byte_from = i; found_from = 1; }
        if (cp == to) { byte_to = i; break; }
        size_t width = nova_utf8_lead_width(s.ptr[i]);
        i += width ? width : 1;
        cp++;
    }
    if (cp < to) byte_to = s.len;
    if (byte_from > byte_to) byte_from = byte_to;
    return nova_str_of( s.ptr + byte_from, byte_to - byte_from );
}

/* Plan 96.1: `nova_str_slice` (clamp-семантика, D26) удалён.
 * Используйте `nova_str_slice_panic` (выше) — bracket-form `s[a..b]`
 * codepoint-indexed view с **panic** при OOB (consistent с `arr[a..b]`).
 * Convergence с Rust/Go/Swift/Python (bracket-only). D9 «один очевидный
 * путь». Closes [P-str-slice-clamp-vs-panic]. */

/* nova_str_concat: concatenate two strings, allocates via nova_alloc.
 * Plan 199 Ф.3 (D418): buffer is EXACTLY a.len+b.len bytes — no trailing NUL. */
static inline nova_str nova_str_concat(nova_str a, nova_str b) {
    size_t total = a.len + b.len;
    if (total == 0) return nova_str_of( (const uint8_t*)"", 0 );
    char* buf = (char*)nova_alloc(total);
    memcpy(buf, a.ptr, a.len);
    memcpy(buf + a.len, b.ptr, b.len);
    return nova_str_of( (const uint8_t*)buf, total );
}

/* Plan 91 Ф.2: repeat / replace / pad_left / pad_right реализованы
 * в string_builder.h (после определения Nova_StringBuilder). */

static inline nova_bool nova_str_eq(nova_str a, nova_str b) {
    return a.len == b.len && memcmp(a.ptr, b.ptr, a.len) == 0;
}

/* Lexicographic byte-wise comparison.
 *
 * Returns negative if a < b, 0 if equal, positive if a > b.
 * Bootstrap MVP: byte-wise (works correctly для ASCII; UTF-8 is partial
 * — byte order совпадает с codepoint order для valid UTF-8 кроме edge
 * cases). Полное Unicode-aware сравнение (locale collation) — production
 * milestone.
 *
 * Используется std.runtime.string `@lt`/`@gt`/`@le`/`@ge` и Binary
 * BinOp::Lt/Gt/Le/Ge operator overload codegen для nova_str. */
static inline nova_int nova_str_cmp(nova_str a, nova_str b) {
    size_t min_len = a.len < b.len ? a.len : b.len;
    int r = memcmp(a.ptr, b.ptr, min_len);
    if (r != 0) return (nova_int)r;
    if (a.len < b.len) return -1;
    if (a.len > b.len) return 1;
    return 0;
}
static inline nova_bool nova_str_lt(nova_str a, nova_str b) { return nova_str_cmp(a, b) <  0; }
static inline nova_bool nova_str_le(nova_str a, nova_str b) { return nova_str_cmp(a, b) <= 0; }
static inline nova_bool nova_str_gt(nova_str a, nova_str b) { return nova_str_cmp(a, b) >  0; }
static inline nova_bool nova_str_ge(nova_str a, nova_str b) { return nova_str_cmp(a, b) >= 0; }

/* Plan 52 Ф.22: DoS-resistant hash (SipHash-1-3 + per-process random seed).
 *
 * SipHash by Jean-Philippe Aumasson & Daniel J. Bernstein (public domain).
 * Используется как default hash в Rust HashMap, Python dict, Ruby Hash, Perl —
 * защищает от hash-flooding атак (attacker control'нл keys → O(n²) deg).
 *
 * Раньше Nova использовал FNV-1a без seed — vulnerable: с фиксированным
 * hash function attacker может precompute collision'ы для known target.
 * SipHash + per-process random seed делает collision-precompute невозможным
 * (seed unknown во время атаки).
 *
 * Variant: SipHash-1-3 (1 compression round, 3 finalization rounds) — Rust
 * default. Trade-off: ~2× быстрее SipHash-2-4 при сравнимой security для
 * default-hashmap usage. Для cryptographic уровня — SipHash-2-4 (через
 * #[secure_hash], future). */

/* Per-process random seed. Инициализируется lazy при первом
 * hash-вызове (или явно в nova_runtime_init для предсказуемости) —
 * через getrandom() / BCryptGenRandom (cryptographically secure).
 *
 * `nova_hash_seed_ensure_init` — idempotent thread-safe init. Вызывается
 * на entry в каждый hash-helper. На hot path после init — single
 * atomic load `_hash_seed_inited` (predicted-true).
 *
 * Стоимость per-hash check: один atomic load + branch (~1ns на x86_64,
 * predict-true). Negligible vs SipHash compute (~10ns/8bytes). */
extern uint64_t nova_hash_seed_k0;
extern uint64_t nova_hash_seed_k1;
extern void nova_hash_seed_ensure_init(void);

/* Plan 265 Ф.3 / №553 / D454: `real_random()` — the `#default_handler`
 * for the `Random` effect (`std/src/prelude/effects.nv`; same `real_*`
 * family as `real_time`/`real_os`/`real_fs`/`real_net`/`real_io`). UNLIKE
 * `nova_hash_seed_*` above (which seeds ONCE per process and iterates a
 * fast non-cryptographic PRF for a DoS-resistance bar), this queries the
 * OS CSPRNG (BCryptGenRandom / getrandom) on EVERY call — `real_random()`
 * promises cryptographic strength per value, not just per-process
 * unpredictability, so no local state is trusted. Entropy-source failure
 * panics via `nv_panic` (D454) — no silent weaker fallback, see runtime.c. */
extern uint64_t random_secure_u64(void);

#define NOVA_SIP_ROTL(x, b) (uint64_t)(((x) << (b)) | ((x) >> (64 - (b))))
#define NOVA_SIP_ROUND(v0, v1, v2, v3) do { \
    v0 += v1; v1 = NOVA_SIP_ROTL(v1, 13); v1 ^= v0; v0 = NOVA_SIP_ROTL(v0, 32); \
    v2 += v3; v3 = NOVA_SIP_ROTL(v3, 16); v3 ^= v2; \
    v0 += v3; v3 = NOVA_SIP_ROTL(v3, 21); v3 ^= v0; \
    v2 += v1; v1 = NOVA_SIP_ROTL(v1, 17); v1 ^= v2; v2 = NOVA_SIP_ROTL(v2, 32); \
} while (0)

/* SipHash-1-3 core: c=1 compression, d=3 finalization. */
static inline uint64_t nova_siphash13(const uint8_t* data, size_t len,
                                      uint64_t k0, uint64_t k1) {
    uint64_t v0 = 0x736f6d6570736575ULL ^ k0;
    uint64_t v1 = 0x646f72616e646f6dULL ^ k1;
    uint64_t v2 = 0x6c7967656e657261ULL ^ k0;
    uint64_t v3 = 0x7465646279746573ULL ^ k1;
    const uint8_t* end = data + (len - (len % 8));
    for (; data != end; data += 8) {
        uint64_t m;
        memcpy(&m, data, 8);
        v3 ^= m;
        NOVA_SIP_ROUND(v0, v1, v2, v3);
        v0 ^= m;
    }
    uint64_t b = ((uint64_t)len) << 56;
    switch (len & 7) {
        case 7: b |= ((uint64_t)data[6]) << 48; /* fallthrough */
        case 6: b |= ((uint64_t)data[5]) << 40; /* fallthrough */
        case 5: b |= ((uint64_t)data[4]) << 32; /* fallthrough */
        case 4: b |= ((uint64_t)data[3]) << 24; /* fallthrough */
        case 3: b |= ((uint64_t)data[2]) << 16; /* fallthrough */
        case 2: b |= ((uint64_t)data[1]) << 8;  /* fallthrough */
        case 1: b |= ((uint64_t)data[0]);
        case 0: break;
    }
    v3 ^= b;
    NOVA_SIP_ROUND(v0, v1, v2, v3);
    v0 ^= b;
    v2 ^= 0xff;
    NOVA_SIP_ROUND(v0, v1, v2, v3);
    NOVA_SIP_ROUND(v0, v1, v2, v3);
    NOVA_SIP_ROUND(v0, v1, v2, v3);
    return v0 ^ v1 ^ v2 ^ v3;
}

static inline nova_int nova_str_hash(nova_str s) {
    nova_hash_seed_ensure_init();
    return (nova_int)nova_siphash13((const uint8_t*)s.ptr, s.len,
                                    nova_hash_seed_k0, nova_hash_seed_k1);
}
static inline nova_int nova_int_hash(nova_int v) {
    nova_hash_seed_ensure_init();
    uint64_t bits = (uint64_t)v;
    return (nova_int)nova_siphash13((const uint8_t*)&bits, sizeof(bits),
                                    nova_hash_seed_k0, nova_hash_seed_k1);
}
static inline nova_int nova_bool_hash(nova_bool v) {
    /* Bool: 2 значения, DoS не релевантен (не может быть collision storm
     * на 2-value space). Простой identity. */
    return (nova_int)(uint64_t)(v != 0);
}
/* IEEE equality identifies the two signed zero encodings. */
static inline uint64_t nova_f64_hash_bits(nova_f64 v) {
    uint64_t bits;
    memcpy(&bits, &v, sizeof(bits));
    return (bits & UINT64_C(0x7fffffffffffffff)) == 0 ? 0 : bits;
}
static inline nova_int nova_f64_hash(nova_f64 v) {
    nova_hash_seed_ensure_init();
    uint64_t bits = nova_f64_hash_bits(v);
    return (nova_int)nova_siphash13((const uint8_t*)&bits, sizeof(bits),
                                    nova_hash_seed_k0, nova_hash_seed_k1);
}

/* nova_str_char_len: count UTF-8 code points (not bytes).
 * Leading bytes of multi-byte sequences start with 11xxxxxx; continuation
 * bytes start with 10xxxxxx and are skipped. ASCII bytes (0xxxxxxx) count 1. */
static inline size_t nova_utf8_count_starts(const uint8_t* bytes, size_t len) {
    size_t count = 0;
    for (size_t i = 0; i < len; i++) {
        if ((bytes[i] & 0xC0) != 0x80) count++;
    }
    return count;
}

static inline nova_int nova_str_char_len(nova_str s) {
    return (nova_int)nova_utf8_count_starts(s.ptr, s.len);
}

/* nova_str_char_at объявлен в array.h (после NovaOpt_nova_int instantiation). */

/* nova_int_to_str: convert integer to string */
static inline nova_str nova_int_to_str(nova_int v) {
    char* buf = (char*)nova_alloc(24);
    int n = snprintf(buf, 24, "%lld", (long long)v);
    return nova_str_of( buf, (size_t)(n < 0 ? 0 : n) );
}

/* [M-u64-uint-to-str-prints-signed] (ICE-пачка п.9): `uint`/`u64` are
 * `uintptr_t` — a value with the high bit set (e.g. `(-6 as u64)` ==
 * 18446744073709551610) has NO signed-int equivalent, so it must NEVER be
 * formatted through `nova_int_to_str`/`nova_print_int` (`%lld` on a
 * bit-reinterpreted negative — the exact bug: prints "-6" instead of
 * "18446744073709551610"). `nova_uint` counterpart, `%llu`. */
static inline nova_str nova_uint_to_str(nova_uint v) {
    char* buf = (char*)nova_alloc(24);
    int n = snprintf(buf, 24, "%llu", (unsigned long long)v);
    return nova_str_of( buf, (size_t)(n < 0 ? 0 : n) );
}

/* ---- shortest round-trip float → decimal (Plan 180 [M-180-f64-shortest-roundtrip]) ----
 *
 * SINGLE SOURCE OF TRUTH for every float→str path in the language: `str.from`,
 * `@display`/`@debug`, `${x}` interpolation, `StringBuilder.append`, AND direct
 * `println(float)` all funnel here — directly (`f64_fmt`/`f32_fmt`,
 * `std/src/runtime/fmt_buf.nv`, and the print helpers below) since Plan 208
 * Ф.4R Ш4 retired the conv.h `nova_f64_to_str`/`nova_f32_to_str` wrappers
 * that used to sit in front of this engine.
 *
 * Prior formatting was `snprintf("%g")` = 6 significant figures — LOSSY for
 * arbitrary f64 (`3.141592653589793` → "3.14159", `1234567.89` → "1.23457e+06"),
 * silently breaking `decode(encode(v)) == v`. These emit the MINIMAL decimal
 * string whose `strtod`/`strtof` re-parses bit-for-bit to `v`.
 *
 * Method (style-preserving, zero-churn on legacy output): try default `%g`
 * (6 sig-figs) first — every value already faithful in <=6 sig-figs keeps its
 * historical rendering (incl. "100000", "0.1"); otherwise escalate precision
 * (7..17 for f64, 7..9 for f32) and take the FIRST exact round-trip. `%.17g`
 * (f64) / `%.9g` (f32) is an exact round-trip for every finite value, so the
 * loop always terminates. Non-finite (inf/-inf/nan): `%g` renders them and the
 * decimal probe is skipped (NaN != NaN, inf has no decimal form).
 *
 * Writes into caller `buf` (>= 32 bytes; worst case `%.17g` == 24 chars + NUL),
 * returns the byte length. */
static inline int nova_f64_shortest(nova_f64 v, char* buf) {
    int n;
    if (isnan(v) || isinf(v)) { n = snprintf(buf, 32, "%g", v); return n < 0 ? 0 : n; }
    n = snprintf(buf, 32, "%g", v);
    if (n >= 0 && strtod(buf, NULL) == v) return n;
    for (int prec = 7; prec <= 17; prec++) {
        n = snprintf(buf, 32, "%.*g", prec, v);
        if (n < 0) return 0;
        if (strtod(buf, NULL) == v) return n;
    }
    return n < 0 ? 0 : n;
}
static inline int nova_f32_shortest(nova_f32 v, char* buf) {
    double dv = (double)v;
    int n;
    if (isnan(dv) || isinf(dv)) { n = snprintf(buf, 32, "%g", dv); return n < 0 ? 0 : n; }
    n = snprintf(buf, 32, "%g", dv);
    if (n >= 0 && strtof(buf, NULL) == v) return n;
    for (int prec = 7; prec <= 9; prec++) {
        n = snprintf(buf, 32, "%.*g", prec, dv);
        if (n < 0) return 0;
        if (strtof(buf, NULL) == v) return n;
    }
    return n < 0 ? 0 : n;
}

/* Plan 208 Ф.1 (D422 §5) — buffer-form float formatter. Originally ADDITIVE
 * alongside the then-existing str-returning `nova_f64_to_str`/
 * `nova_fmt_f64_body` (conv.h); Ф.4R Ш4 retired both of those, so this IS
 * the float-rendering engine now (via `f64_fmt`/`f32_fmt`,
 * `std/src/runtime/fmt_buf.nv`). This is the SOLE C-extern surface the
 * Unified Formatter design keeps (D422 §5:
 * "float — ЕДИНСТВЕННЫЙ C-extern, dtoa непортируем"); everything else
 * (int/bool/char/радикс/pad) moves to `.nv` (`std/src/runtime/fmt_buf.nv`).
 *
 * Literal C symbol name — [D282](../../spec/decisions/
 * 08-runtime.md#d282) `extern "C" fn` contract: the `.nv`-side declaration
 * (`extern "C" fn nova_f64_fmt(...)`) calls this exact name, resolved purely
 * via header visibility (nova_rt.h is `#include`d into every generated C
 * translation unit — no separate forward-declaration emitted by codegen for
 * `extern "C" fn`, Plan 91.12 Ф.-1). Kept `static inline` (like every other
 * nova_rt.h primitive) so multiple .c translation units that include this
 * header do NOT collide with duplicate external-linkage definitions.
 *
 * Plan 208 Ф.4R §10R-Д3 (owner 2026-07-21, `docs/plans/208-unified-formatter.md`
 * §10R-Д, source of truth): renamed from `f64_fmt_into` — the `_into` suffix
 * is retired repo-wide (it meant two different things: this C-extern AND the
 * now-retired `.nv` bridge functions, while every member of the family writes
 * into `(buf, cap)` regardless of suffix). `nova_`-prefixed header-style name
 * (matches `nova_f64_shortest`/`nova_print_f64` siblings in this same file) —
 * still a D282 literal name (whatever the `.nv` extern declares IS the C
 * symbol, no compiler mangling), just a different literal than before.
 *
 * kind: 0=Shortest (delegates to `nova_f64_shortest`, the existing
 *       round-trip-minimal engine — reused verbatim, not reimplemented),
 *       1=Fixed    (`%.*f` fixed-point, `prec` decimal places),
 *       2=Sci      (`%.*e` scientific, `prec` decimal places).
 * `FloatKind` is a `.nv`-side enum (`std/src/runtime/fmt_buf/core.nv`); the
 * `.nv`-wrapper `f64_fmt` converts it to this `int` at the ABI boundary
 * (enums do not cross `extern "C"` directly, D422 §5).
 *
 * Writes at most `cap` bytes into `buf` (TRUNCATING defensively if `cap` is
 * smaller than the rendered length — no overflow, matches the buffer-safety
 * discipline of `int_fmt`/`bool_fmt`/`char_fmt` in fmt_buf.nv). Returns the
 * number of bytes actually written. `tmp[400]` covers the worst case: a
 * `%.*f` render of `DBL_MAX` (~309 integer digits) at the widest clamped
 * precision (40) plus sign/decimal-point — comfortably under 400. */
static inline nova_int nova_f64_fmt(double v, uint8_t* buf, nova_int cap, nova_int kind, nova_int prec) {
    char tmp[400];
    int n;
    if (kind == 1) {
        int p = (prec < 0) ? 6 : ((prec > 340) ? 340 : (int)prec);
        n = snprintf(tmp, sizeof(tmp), "%.*f", p, v);
    } else if (kind == 2) {
        int p = (prec < 0) ? 6 : ((prec > 40) ? 40 : (int)prec);
        n = snprintf(tmp, sizeof(tmp), "%.*e", p, v);
    } else {
        n = nova_f64_shortest(v, tmp);
    }
    if (n < 0) n = 0;
    if (cap < 0) cap = 0;
    nova_int result = (nova_int)n;
    if (result > cap) result = cap;
    if (result > 0) memcpy(buf, tmp, (size_t)result);
    return result;
}

/* f32-собрат nova_f64_fmt (2026-07-20, владелец: SB @append(f32) без
 * str-аллокации): shortest-only — оси Fixed/Sci для f32 не нужны (D422:
 * пользовательский spec-путь идёт через f64-ось). Тот же
 * defensive-truncate контракт. Разрешается D282 literal-name extern'ом.
 * Переименован из `f32_fmt_into` (Ф.4R §10R-Д3, тот же мотив, что у
 * `nova_f64_fmt` выше — суффикс `_into` упразднён репо-wide). */
static inline nova_int nova_f32_fmt(nova_f32 v, uint8_t* buf, nova_int cap) {
    char tmp[64];
    int n = nova_f32_shortest(v, tmp);
    if (n < 0) n = 0;
    nova_int m = (nova_int)n < cap ? (nova_int)n : cap;
    memcpy(buf, tmp, (size_t)m);
    return m;
}

/* ---- println ---- */
/* Variadic nova_println is generated per call-site. Each arg is printed
 * with its own helper depending on type. */

static inline void nova_print_int(nova_int v)  { printf("%lld", (long long)v); }
/* [M-u64-uint-to-str-prints-signed] (ICE-пачка п.9): unsigned counterpart —
 * see `nova_uint_to_str` above for the full rationale. */
static inline void nova_print_uint(nova_uint v) { printf("%llu", (unsigned long long)v); }
/* Plan 180: direct println(float) uses the same shortest-round-trip formatter
 * as str.from / interpolation — no more `%g` 6-sig divergence between
 * `println(x)` and `println("${x}")`. */
static inline void nova_print_f64(nova_f64 v)  { char buf[32]; int n = nova_f64_shortest(v, buf); fwrite(buf, 1, (size_t)n, stdout); }
static inline void nova_print_f32(nova_f32 v)  { char buf[32]; int n = nova_f32_shortest(v, buf); fwrite(buf, 1, (size_t)n, stdout); }
static inline void nova_print_bool(nova_bool v) { printf("%s", v ? "true" : "false"); }
static inline void nova_print_str(nova_str v)   { fwrite(v.ptr, 1, v.len, stdout); }
static inline void nova_print_char(nova_int cp) {
    nova_byte buf[4];
    size_t n = nova_utf8_encode_replacing(buf, cp);
    fwrite(buf, 1, n, stdout);
}
static inline void nova_print_newline(void)     { putchar('\n'); }
/* Registry 221.1 #1655: the end of every print/println call. C's `stdout` is
 * FULLY buffered when it is not a terminal (a file, a pipe), so without this
 * a program's output sat in the C buffer until exit -- invisible to a reader
 * of the file and LOST if the process was stopped -- while std promises
 * "the fd is unbuffered on the Nova side". One flush per call: the call's
 * pieces still go out as one write. */
static inline void nova_print_end(void)         { fflush(stdout); }

/* ---- Unit ---- */
typedef struct { char _dummy; } nova_unit;
#define NOVA_UNIT ((nova_unit){0})

/* ---- Plan 61 Ф.1: TypeId runtime infrastructure ---- *
 * Должен идти до effects.h — позже Plan 61 Ф.2 effects.h будет
 * использовать NovaTypeId в Fail[any] erased path. */
#include "typeid.h"

/* ---- Arrays (Phase 6) ---- */
#include "array.h"

/* ---- Effects (Phase 4) — also defines NovaTestFrame + nova_assert ---- */
#include "effects.h"

/* ---- Plan 44.2 Etap 1: per-thread fiber stack arena (Linux/macOS only) ---- */
#include "fiber_arena.h"

/* ---- Plan 44.1 Ф.1: thread-safety primitives — moved up для Plan 44.5 L5
 * NovaFiberQueue.pending_remote / first_error_atomic в fibers.h. ---- */
#include "sync.h"

/* ---- Fibers / spawn (Phase 5) ---- */
#include "fibers.h"

/* ---- Plan 04 Этап 6: Buffer удалён, заменён split'ом ---- */
/* string_builder.h retains string helpers for the C bootstrap.
 * StringBuilder type сам теперь
 * Nova-defined в std/runtime/string_builder.nv.
 * write_buffer.h / read_buffer.h — Plan 91.12 (D126 retract, 2026-06-01)
 * удалены целиком: WriteBuffer/ReadBuffer теперь Nova-defined records
 * в std/runtime/{write,read}_buffer.nv (no C-side helpers needed). */
#include "string_builder.h"

/* ---- Plan 13: umbrella headers для runtime stdlib API ----
 *
 * `string.h` / `math.h` — stable include-points для str и f64/f32
 * runtime-функций. Сейчас просто re-export'ят nova_rt.h (str) и
 * `<math.h>` (math). Future migration переносит фактические
 * декларации сюда.
 *
 * Включаются в конце чтобы не было forward-decl issues.
 */
/* Note: эти headers re-include nova_rt.h, поэтому помещаем в самый
 * низ — header-guard в nova_rt.h защищает от re-entry. Для
 * generated кода они не критичны (codegen использует nova_rt.h),
 * но нужны как stable include-points для future C-кода. */
/* Не включаем здесь — circular из-за того что они #include
 * "nova_rt.h". Вместо этого они доступны как отдельные include'ы
 * в C-output codegen'а. См. docs/plans/13-runtime-stdlib-and-autogen.md.
 */

/* ---- Plan 22 Ф.2: глобальный uv_loop_t lifecycle ---- */
#include "eventloop.h"

/* Exact ABI for the prelude and std.os callbacks. In particular MSVC
 * returns a bool in AL, not the full int register of an implicit call. */
nova_bool app_shutdown_subscribe(NovaCancelToken* token);
nova_int app_shutdown_reason(void);
nova_int app_shutdown_wait(void);
void nova_request_wait(NovaCancelToken* token);

/* ---- Plan 22 Ф.3 (D93): нормативный park/wake API ---- */
/* После fibers.h (NovaFiberQueue полный тип). */
#include "nova_sched.h"  /* renamed from sched.h to avoid Linux <sched.h> collision */

/* sync.h уже включён выше (перед fibers.h, для NovaFiberQueue
 * atomic-полей Plan 44.5 L5). Header guard защитит от re-entry. */

/* Plan 44.5 Layer 5: declarations для nova_runtime_is_initialized,
 * nova_runtime_spawn_into, nova_runtime_signal_main — codegen эмитит
 * эти вызовы в каждой spawn-call-site и entry-function. Без явного
 * include'а компилятор использует implicit-int declaration → ABI
 * mismatch (bool vs int return) → reads garbage. */
#include "runtime.h"

/* ---- Plan 21 (D91): capability-split Channels ---- */
/* После sched.h — channels.h использует nova_sched_park/wake/register. */
#include "channels.h"

/* ---- Plan 18 std.sync: fiber-aware AtomicInt / Mutex / WaitGroup ----
 * После nova_sched.h (park/wake API) + fibers.h (TLS scope/slot). */
#include "sync_primitives.h"

/* ---- Plan 83.12: std/net — async TCP/UDP via libuv ----
 * После sync_primitives.h (nova_alloc_uncollectable) + nova_sched.h
 * (park/wake) + eventloop.h (nova_loop_defer_close). Only when libuv
 * is available. */
#ifdef NOVA_USE_LIBUV
#  include "net.h" /* Plan 183 Ф.1 / Plan 182 Ф.1: reworked std/net substrate (D407); file renamed from net2.h */
#  include "fs.h"   /* Plan 176 Ф.2: std/fs — async uv_fs_* via libuv */
#  include "process.h" /* Plan 265 Ф.1 (D453): std/os subprocess — uv_spawn/uv_process_t */
#endif

/* ---- Plan 33.1 Ф.4 (D24): contracts runtime helper ----
 * После effects.h + fibers.h — nova_contract_violation использует
 * NovaFailFrame routing + NovaTestFrame. */
#include "contracts.h"

/* Plan 22 Ф.4: Windows headers подтянутые libuv (rpcndr.h, etc.)
 * захламляют namespace макросами типа `small`, `interface` и т.д.
 * Это collides с Nova-generated кодом (e.g. `int32_t small = ...`).
 * Undef'им известные коллизии чтобы generated .c компилировался. */
#ifdef NOVA_USE_LIBUV
#  ifdef small
#    undef small
#  endif
#  ifdef interface
#    undef interface
#  endif
#  ifdef ERROR
#    undef ERROR
#  endif
#endif

/* Plan 56 Ф.1: vtable dispatch для bound-K methods в erased generics.
 * Must be included AFTER nova_str / nova_int / array.h т.к. зависит
 * от nova_str_eq, nova_str_hash, etc. */
#include "vtables.h"

/* Plan 57: bench DSL runtime (header-only). Подключается после alloc.h
 * (uses nova_gc_alloc_count) и eventloop.h (optional uv_hrtime). */
#include "bench.h"

/* Plan 176 Ф.1 (D322 §3c): std/io console byte hooks (io_read_fd / io_write_fd)
 * for the `Io` effect real handler. Header-only (C stdio FILE*). */
#include "io_console.h"

/* Plan 176 Ф.3 (D324): std/os native hooks (env / args / cwd / dirs / process)
 * for the `Os` effect real handler. Header-only (getenv/getcwd/...); argv is
 * captured by main() via os_set_args. Included after nova_str / nova_alloc
 * are defined (used by its nova_str wrappers). */
#include "os_env.h"

/* Plan 115 D214 Ф.2: tuple-return FFI test shim. Header-only inline
 * helpers used by `nova_tests/plan115/t2_external_fn_tuple_ok.nv`.
 * Plan 115 v1 ships minimum FFI scaffolding here; full user-side shim
 * pipeline (`nova build --c-shim path/to/file.c`) — followup
 * `[M-115-ffi-build-pipeline]`. */
#include "plan115_ffi_test.h"

/* Plan 115 D214 Ф.3 / A7: sqlite_mini_ffi.h moved → `examples/ffi/`
 * (user-side location). Now wired through `[M-115-ffi-build-pipeline]` —
 * `nova_tests/nova.toml [ffi] c_shims` force-includes header per package.
 * См. examples/ffi/sqlite_mini_ffi.h + nova_tests/nova.toml. */

/* D216 bulk memory operations (plan 174.5, Oracle 0.1.12): the raw
 * pointer's unsafe methods `copy_from` / `copy_from_nonoverlapping` /
 * `copy_to` / `copy_to_nonoverlapping` / `zero_elements` / `fill_bytes` /
 * `compare_bytes` lower to these helpers. The count is in ELEMENTS; it is
 * judged before anything is touched (negative, or a byte size that does not
 * fit size_t, panics), and a zero count touches no memory. For a positive
 * size the caller owns the validity of the ranges (unsafe contract).
 *
 * Plan 118.1's RawMem byte-level intrinsics (`Nova_RawMem_static_copy`,
 * `_copy_nonoverlapping`, `_fill`, `_compare`) were retired by the same
 * amendment; RawMem keeps allocation and free only.
 */
/* D216: validate the signed count before converting it to a byte size. */
static inline size_t nova_ptr_bulk_size(nova_int count, size_t element_size) {
    if (count < 0 || (uintmax_t)count > (uintmax_t)(SIZE_MAX / element_size)) {
        static const char message[] = "pointer bulk operation: invalid element count";
        nv_panic(nova_str_of((const uint8_t*)message, sizeof(message) - 1));
        return 0;
    }
    return (size_t)count * element_size;
}

/* Which of the two a call needs is known where the call is emitted
 * (`copy_from` or `copy_from_nonoverlapping`), so the choice is the
 * emitter's: one helper per libc routine, no flag to test at run time. */
static inline void nova_ptr_bulk_move(void* dst, const void* src, nova_int count,
                                      size_t element_size) {
    size_t size = nova_ptr_bulk_size(count, element_size);
    if (size == 0) return;
    memmove(dst, src, size);
}

static inline void nova_ptr_bulk_copy(void* dst, const void* src, nova_int count,
                                      size_t element_size) {
    size_t size = nova_ptr_bulk_size(count, element_size);
    if (size == 0) return;
    memcpy(dst, src, size);
}

/* `dst.fill_bytes(v, n)` / `dst.zero_elements(n)`: memset over a checked
 * size -- the count is judged first, so a bad one panics before the range is
 * touched. */
static inline void nova_ptr_bulk_fill(void* dst, int value, nova_int count,
                                     size_t element_size) {
    size_t size = nova_ptr_bulk_size(count, element_size);
    if (size == 0) return;
    memset(dst, value, size);
}

/* `a.compare_bytes(b, n)`: unsigned lexicographic byte order, the result
 * normalized to exactly -1 / 0 / +1 (libc memcmp's non-zero value is
 * implementation-defined). A zero count compares equal without a read. */
static inline int nova_ptr_bulk_compare(const void* a, const void* b, nova_int count) {
    size_t size = nova_ptr_bulk_size(count, 1);
    if (size == 0) return 0;
    /* memcmp compares unsigned chars (C 7.24.5.1): the byte order is already
     * the unsigned lexicographic one. Only its non-zero value is
     * implementation-defined -- normalized here, as RawMem.compare did. */
    int r = memcmp(a, b, size);
    return r > 0 ? 1 : (r < 0 ? -1 : 0);
}

/* Plan 131 Ф.1: GC-allocation intrinsics exposed to Nova.
 *
 * Nova naming: RawMem.alloc / RawMem.alloc_uncollectable /
 *              RawMem.free_uncollectable.
 * Codegen mangles static-method external fn as
 *   Nova_<Type>_static_<method> (ExternalRegistry convention).
 *
 * Return type `nova_byte*` matches Nova `*mut u8` → C `nova_byte*`
 * mapping in external_registry.rs (TypeRef::Mut(TypeRef::Pointer(u8))).
 *
 * CONTRACT: both alloc functions return zeroed memory (alloc.h guarantee).
 * nova_free_uncollectable signature: `void nova_free_uncollectable(void*)`.
 */
static inline nova_byte* Nova_RawMem_static_alloc(uint64_t n) {
    return (nova_byte*)nova_alloc((size_t)n);
}
static inline nova_byte* Nova_RawMem_static_alloc_uncollectable(uint64_t n) {
    return (nova_byte*)nova_alloc_uncollectable((size_t)n);
}
static inline void Nova_RawMem_static_free_uncollectable(nova_byte* ptr) {
    nova_free_uncollectable((void*)ptr);
}

#endif /* NOVA_RT_H */
