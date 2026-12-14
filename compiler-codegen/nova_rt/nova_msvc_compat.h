/* SPDX-License-Identifier: MIT OR Apache-2.0
 *
 * nova_msvc_compat.h — Plan 82 followup (2026-05-23):
 * GCC/Clang builtin compat-слой для MSVC cl.exe.
 *
 * Runtime (sync.h / sync_primitives.h / deque.h / runtime.c) использует
 * `__atomic_*` GCC/Clang builtins; sync.h §Tier-1 называет Windows clang
 * как поддерживаемый toolchain, но MSVC cl.exe этих builtin'ов не имеет
 * → C2065 «необъявленный идентификатор». effects.h использует
 * `__builtin_*_overflow` для checked-arith, fibers.h — `__builtin_expect`,
 * channels.h — `__builtin_readcyclecounter`.
 *
 * Этот header **force-инклюдится** test_runner'ом (`/FI`) в каждый TU
 * под MSVC → нулевые правки call-sites; clang-toolchain не затрагивается.
 *
 * Что предоставлено:
 *   - `__atomic_load_n / store_n / fetch_add / fetch_sub /
 *      compare_exchange_n / exchange_n / thread_fence`
 *   - `__ATOMIC_RELAXED / ACQUIRE / RELEASE / ACQ_REL / SEQ_CST`
 *   - `__builtin_expect / ctzll / readcyclecounter / *_overflow`
 *
 * Дизайн дисппатча: `sizeof(*(p))` (не C11 `_Generic`). _Generic требует
 * `/std:c11`, но та же опция отключает MS-extension struct-cast'ов,
 * которые эмитит codegen (`(nova_str)(t.f1)` → C2440 под /std:c11).
 * sizeof-диспатч работает в permissive MS-режиме без /std:; цена —
 * helper'ы возвращают канонический целочисленный тип, вызывающая сторона
 * получает implicit-conversion warnings (silenced под /W0). Это
 * стандартный паттерн compat-shim'ов (libuv, mimalloc, etc.).
 *
 * Целевая платформа: x86_64 Windows. x64 — TSO модель памяти:
 *   - aligned ≤8B load/store атомарны;
 *   - HW даёт acquire на loads / release на stores «бесплатно»;
 *   - единственный реордеринг HW — store→load (StoreLoad);
 *     блокируется `mfence`/`xchg`.
 * Отображение GCC `__atomic_*` → MSVC:
 *   - load/store любого порядка КРОМЕ seq_cst → volatile-доступ +
 *     `_ReadWriteBarrier()` (compiler barrier, HW даёт остальное);
 *   - seq_cst store → `_InterlockedExchange*` (xchg, full HW barrier);
 *   - все RMW → `_Interlocked*` (full HW barrier — корректно для любого
 *     запрошенного порядка, потенциально over-strong, но не слабее).
 *
 * Корректность: над-сильный порядок никогда не нарушает контракт
 * lock-free-структуры (Chase-Lev deque в deque.h); ту же математику
 * применяют портирования `__atomic_*` в libuv, libsodium, mimalloc.
 *
 *  Активен ТОЛЬКО под `_MSC_VER && !__clang__` (clang-cl определяет
 *  `__clang__` и берёт штатные builtin'ы).
 */
#ifndef NOVA_MSVC_COMPAT_H
#define NOVA_MSVC_COMPAT_H

#if defined(_MSC_VER) && !defined(__clang__)

#include <intrin.h>
#include <stdint.h>
#include <stdbool.h>

/* ── C11 keyword fallback (MS permissive mode) ──────────────────
 * _Alignas — C11 keyword; в MSVC доступен только под /std:c11+.
 * Runtime (channels.h §B7) использует `_Alignas(N) char _pad[1];`
 * для cache-line padding. В permissive MS-режиме `_Alignas` —
 * undefined identifier → C2061. Maps to MSVC __declspec(align(N))
 * (тот же эффект — alignment-атрибут на следующем объявлении). */
#ifndef _Alignas
#define _Alignas(n) __declspec(align(n))
#endif

/* ── C11 _Static_assert fallback (MS permissive mode) ───────────
 * _Static_assert — C11 keyword; в MSVC он доступен только под
 * /std:c11+. Раннер компилит БЕЗ /std:c11 (та опция ломает MS-extension
 * struct-cast'ы codegen'а, см. шапку), поэтому в permissive MS-режиме
 * `_Static_assert` — undefined → C2143. Runtime использует его в
 * fiber_arena.h (Plan 149, slot-count invariant). Map на классический
 * negative-array-size трюк (работает в C89+); __COUNTER__ даёт уникальное
 * имя typedef на каждое использование. Сообщение игнорируется (как и в
 * negative-size трюке — диагностика будет «отрицательный размер массива»). */
#ifndef _Static_assert
#define NOVA_SA_CAT_(a, b) a##b
#define NOVA_SA_CAT(a, b) NOVA_SA_CAT_(a, b)
#define _Static_assert(cond, msg) \
    typedef char NOVA_SA_CAT(nova_static_assert_, __COUNTER__)[(cond) ? 1 : -1]
#endif

/* ── Memory-ordering константы (имена GCC builtin'ов) ───────────── */
#ifndef __ATOMIC_RELAXED
#define __ATOMIC_RELAXED  0
#define __ATOMIC_CONSUME  1   /* alias на ACQUIRE — runtime не использует */
#define __ATOMIC_ACQUIRE  2
#define __ATOMIC_RELEASE  3
#define __ATOMIC_ACQ_REL  4
#define __ATOMIC_SEQ_CST  5
#endif

/* ── Барьеры ────────────────────────────────────────────────────── */

static __forceinline void _nova_compat_compiler_barrier(void) {
    _ReadWriteBarrier();
}
static __forceinline void _nova_compat_hw_mfence(void) {
    _mm_mfence();
}

static __forceinline void __atomic_thread_fence(int order) {
    if (order == __ATOMIC_SEQ_CST) _nova_compat_hw_mfence();
    else                            _nova_compat_compiler_barrier();
}

/* ── Per-width load helpers (returning canonical __int64) ────────
 * Aligned ≤8B read атомарен на x64; HW даёт acquire-load.
 * Возвращаем __int64 единообразно — callsite получает implicit
 * conversion (C4244/C4312/C4047 silenced под /W0). */

static __forceinline __int64 _nova_compat_load_sz(const volatile void* p, size_t sz) {
    __int64 v;
    if (sz == 1)      v = (__int64)*(const volatile char*)p;
    else if (sz == 4) v = (__int64)*(const volatile long*)p;
    else /* 8 */      v =          *(const volatile __int64*)p;
    _ReadWriteBarrier();
    return v;
}

/* Store. SEQ_CST → xchg (full HW barrier, обеспечивает StoreLoad).
 * Иначе — volatile-write + compiler barrier (HW release на x64). */
static __forceinline void _nova_compat_store_sz(volatile void* p, __int64 v, size_t sz, int order) {
    if (order == __ATOMIC_SEQ_CST) {
        if (sz == 1)      (void)_InterlockedExchange8 ((volatile char*)p,    (char)v);
        else if (sz == 4) (void)_InterlockedExchange  ((volatile long*)p,    (long)v);
        else              (void)_InterlockedExchange64((volatile __int64*)p, v);
    } else {
        _ReadWriteBarrier();
        if (sz == 1)      *(volatile char*)p    = (char)v;
        else if (sz == 4) *(volatile long*)p    = (long)v;
        else              *(volatile __int64*)p = v;
    }
}

/* RMW — _Interlocked*: lock-prefix, full HW barrier. Корректно для
 * любого порядка (over-strong, но не слабее). */

static __forceinline __int64 _nova_compat_fadd_sz(volatile void* p, __int64 v, size_t sz) {
    if (sz == 4) return (__int64)_InterlockedExchangeAdd((volatile long*)p, (long)v);
    else         return          _InterlockedExchangeAdd64((volatile __int64*)p, v);
}

static __forceinline __int64 _nova_compat_xchg_sz(volatile void* p, __int64 v, size_t sz) {
    if (sz == 1)      return (__int64)_InterlockedExchange8 ((volatile char*)p,    (char)v);
    else if (sz == 4) return (__int64)_InterlockedExchange  ((volatile long*)p,    (long)v);
    else              return          _InterlockedExchange64((volatile __int64*)p, v);
}

/* CAS — GCC семантика: возвращает bool; на неуспехе *expected ← текущее.
 * Все sizeof-ветки делают одну и ту же логику на своей ширине. */
static __forceinline bool _nova_compat_cas_sz(volatile void* p, void* expected,
                                              __int64 desired, size_t sz) {
    if (sz == 1) {
        char e = *(char*)expected;
        char prev = _InterlockedCompareExchange8((volatile char*)p, (char)desired, e);
        if (prev == e) return true;
        *(char*)expected = prev; return false;
    } else if (sz == 4) {
        long e = *(long*)expected;
        long prev = _InterlockedCompareExchange((volatile long*)p, (long)desired, e);
        if (prev == e) return true;
        *(long*)expected = prev; return false;
    } else {
        __int64 e = *(__int64*)expected;
        __int64 prev = _InterlockedCompareExchange64((volatile __int64*)p, desired, e);
        if (prev == e) return true;
        *(__int64*)expected = prev; return false;
    }
}

/* ── Builtin-имена через макросы. side-effects в (p) НЕ допускаются
 * (макрос раскрывает p многократно — в sizeof и в helper-вызове).
 * В runtime все call-site'ы используют &var. ─────────────────────── */

#define __atomic_load_n(p, order) \
    _nova_compat_load_sz((const volatile void*)(p), sizeof(*(p)))

#define __atomic_store_n(p, val, order) \
    _nova_compat_store_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)), (order))

#define __atomic_fetch_add(p, val, order) \
    _nova_compat_fadd_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))

#define __atomic_fetch_sub(p, val, order) \
    _nova_compat_fadd_sz((volatile void*)(p), -(__int64)(val), sizeof(*(p)))

#define __atomic_exchange_n(p, val, order) \
    _nova_compat_xchg_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))

/* GCC: __atomic_compare_exchange_n(p, expected_ptr, desired, weak, succ_o, fail_o).
 * `weak` на x64 не имеет значения (CAS всегда strong). */
#define __atomic_compare_exchange_n(p, expected, desired, weak, succ, fail) \
    _nova_compat_cas_sz((volatile void*)(p), (void*)(expected), \
                        (__int64)(desired), sizeof(*(p)))

/* ── Plan 145: дошимить остальные __atomic_* (Plan 103/83.12 атомики,
 * добавленные после Plan 82 compat-слоя; иначе LNK2019/C2065 на MSVC).
 * Bitwise RMW → _InterlockedAnd/Or/Xor (возвращают OLD, как GCC fetch_*).
 * nand/max — нет прямого intrinsic → CAS-loop. add/sub_fetch → fetch ± delta.
 * Все полно-барьерные (over-strong, но sound для любого order на x64 TSO). ── */

static __forceinline __int64 _nova_compat_and_sz(volatile void* p, __int64 v, size_t sz) {
    if (sz == 1)      return (__int64)_InterlockedAnd8((volatile char*)p, (char)v);
    else if (sz == 4) return (__int64)_InterlockedAnd  ((volatile long*)p, (long)v);
    else              return          _InterlockedAnd64((volatile __int64*)p, v);
}
static __forceinline __int64 _nova_compat_or_sz(volatile void* p, __int64 v, size_t sz) {
    if (sz == 1)      return (__int64)_InterlockedOr8((volatile char*)p, (char)v);
    else if (sz == 4) return (__int64)_InterlockedOr  ((volatile long*)p, (long)v);
    else              return          _InterlockedOr64((volatile __int64*)p, v);
}
static __forceinline __int64 _nova_compat_xor_sz(volatile void* p, __int64 v, size_t sz) {
    if (sz == 1)      return (__int64)_InterlockedXor8((volatile char*)p, (char)v);
    else if (sz == 4) return (__int64)_InterlockedXor  ((volatile long*)p, (long)v);
    else              return          _InterlockedXor64((volatile __int64*)p, v);
}
/* nand: new = ~(old & v); возвращает OLD (CAS-loop). */
static __forceinline __int64 _nova_compat_nand_sz(volatile void* p, __int64 v, size_t sz) {
    for (;;) {
        __int64 old = _nova_compat_load_sz((const volatile void*)p, sz);
        __int64 neu = ~(old & v);
        __int64 e = old;
        if (_nova_compat_cas_sz(p, &e, neu, sz)) return old;
    }
}
/* signed max; возвращает OLD (CAS-loop). */
static __forceinline __int64 _nova_compat_max_sz(volatile void* p, __int64 v, size_t sz) {
    for (;;) {
        __int64 old = _nova_compat_load_sz((const volatile void*)p, sz);
        if (old >= v) return old;
        __int64 e = old;
        if (_nova_compat_cas_sz(p, &e, v, sz)) return old;
    }
}

#define __atomic_fetch_and(p, val, order) \
    _nova_compat_and_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))
#define __atomic_fetch_or(p, val, order) \
    _nova_compat_or_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))
#define __atomic_fetch_xor(p, val, order) \
    _nova_compat_xor_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))
#define __atomic_fetch_nand(p, val, order) \
    _nova_compat_nand_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))
#define __atomic_fetch_max(p, val, order) \
    _nova_compat_max_sz((volatile void*)(p), (__int64)(val), sizeof(*(p)))

/* add_fetch/sub_fetch: GCC возвращают НОВОЕ значение (fetch ± delta). */
#define __atomic_add_fetch(p, val, order) \
    (_nova_compat_fadd_sz((volatile void*)(p), (__int64)(val), sizeof(*(p))) + (__int64)(val))
#define __atomic_sub_fetch(p, val, order) \
    (_nova_compat_fadd_sz((volatile void*)(p), -(__int64)(val), sizeof(*(p))) - (__int64)(val))

/* Non-_n load/store: GCC __atomic_load(ptr, ret, o) -> *ret = *ptr;
 * __atomic_store(ptr, valp, o) -> *ptr = *valp. (x64 aligned <=8B атомарно.) */
#define __atomic_load(p, ret, order) \
    do { _ReadWriteBarrier(); *(ret) = *(p); } while (0)
#define __atomic_store(p, valp, order) \
    _nova_compat_store_sz((volatile void*)(p), (__int64)*(valp), sizeof(*(p)), (order))

/* ── __builtin_* shim ───────────────────────────────────────────── */

/* Branch hint — MSVC C: no portable analog; identity. */
#define __builtin_expect(x, c) (x)

/* Count trailing zeros (64-bit). _BitScanForward64 → index в [0..63].
 * UB при x == 0 (как и GCC __builtin_ctzll). */
static __forceinline int __builtin_ctzll(unsigned long long x) {
    unsigned long idx;
    _BitScanForward64(&idx, x);
    return (int)idx;
}

/* TSC — паритет с GCC __builtin_readcyclecounter. */
static __forceinline unsigned long long __builtin_readcyclecounter(void) {
    return __rdtsc();
}

/* Signed overflow checks. GCC семантика: *r пишется всегда (low-trunc
 * при overflow), функция возвращает bool overflow-flag.
 * Runtime (effects.h) использует на int64_t — NOVA_INT_OVF_PANIC. */
static __forceinline bool _nova_compat_add_ov_ll(long long a, long long b, long long* r) {
    *r = (long long)((unsigned long long)a + (unsigned long long)b);
    return ((a ^ *r) & (b ^ *r)) < 0;
}
static __forceinline bool _nova_compat_sub_ov_ll(long long a, long long b, long long* r) {
    *r = (long long)((unsigned long long)a - (unsigned long long)b);
    return ((a ^ b) & (a ^ *r)) < 0;
}
static __forceinline bool _nova_compat_mul_ov_ll(long long a, long long b, long long* r) {
    /* 128-битное умножение → overflow ↔ hi != sign-extension(lo). */
    long long hi;
    long long lo = _mul128(a, b, &hi);
    *r = lo;
    return hi != (lo >> 63);
}

/* MSVC's default C mode lacks _Generic. Nova always supplies a fresh,
 * unaliased result local (effects.h and overflowing_* lowering). Probe
 * its signedness there, then replace the probe with the low result bits.
 * Each operand is evaluated once. All supported Windows targets are LE. */
static __forceinline bool nova_msvc_overflow(uint64_t a, uint64_t b,
        void* dst, size_t width, bool uns, char op) {
    uint64_t low;
    bool overflow;
    if (uns) {
        uint64_t max = UINT64_MAX >> (64 - width * 8);
        if (op == '+') {
            low = a + b;
            overflow = a > max - b;
        } else if (op == '-') {
            low = a - b;
            overflow = a < b;
        } else {
            low = a * b;
            overflow = b != 0 && a > max / b;
        }
    } else {
        long long val;
        long long x = (long long)a, y = (long long)b;
        if (op == '+') overflow = _nova_compat_add_ov_ll(x, y, &val);
        else if (op == '-') overflow = _nova_compat_sub_ov_ll(x, y, &val);
        else overflow = _nova_compat_mul_ov_ll(x, y, &val);
        long long max = INT64_MAX >> (64 - width * 8);
        overflow = overflow || val < -max - 1 || val > max;
        low = (uint64_t)val;
    }
    __movsb((unsigned char*)dst, (const unsigned char*)&low, width);
    return overflow;
}
/* Keep pointer-sized signed arithmetic on its original direct path,
 * including in unoptimized builds where the generic helper is not inlined. */
#define NOVA_MSVC_OVERFLOW(a,b,r,op,wide) \
    (*(r) = -1, sizeof(*(r)) == 8 && *(r) < 0 \
        ? wide((long long)(a), (long long)(b), (long long*)(r)) \
        : nova_msvc_overflow((uint64_t)(a), (uint64_t)(b), \
            (r), sizeof(*(r)), *(r) > 0, (op)))
#define __builtin_add_overflow(a,b,r) NOVA_MSVC_OVERFLOW(a,b,r,'+',_nova_compat_add_ov_ll)
#define __builtin_sub_overflow(a,b,r) NOVA_MSVC_OVERFLOW(a,b,r,'-',_nova_compat_sub_ov_ll)
#define __builtin_mul_overflow(a,b,r) NOVA_MSVC_OVERFLOW(a,b,r,'*',_nova_compat_mul_ov_ll)

#endif /* _MSC_VER && !__clang__ */
#endif /* NOVA_MSVC_COMPAT_H */
