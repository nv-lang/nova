/* Plan 183 Ф.1 / Plan 182 Ф.1: nova_rt/net.c — std/net C substrate.
 * (Renamed from net2.c once the legacy pre-D407 net.c/net.h was removed —
 * this file IS the std/net substrate now, not a parallel generation.)
 *
 * See net.h for the design contract (one FFI layer, byte transport, zero-copy,
 * no static result slots, M:N-safe park/wake). ALL internal helpers are
 * `static`.
 *
 * Park/wake/cancel follow the classic net.c mechanism (Plan 22 / D93) with one
 * hard-won correction (lost-wake, see below):
 *   1. Allocate the handle on the GC heap (nova_alloc_uncollectable — a live uv
 *      handle references the struct, so GC must not move/collect it).
 *   2. Register a stop_cb for cancel integration (D93).
 *   3. Park the current fiber via nova_sched_park_until (predicate!).
 *   4. The libuv callback (on the owning loop thread) stores the result INTO the
 *      per-operation fields of the handle, publishes READY on the op's
 *      outcome word, and wakes the fiber by pointer: nova_wait_wake() on the
 *      op's wait node.
 *   5. The fiber resumes, unregisters, and reads the outcome of its wait.
 *
 * CANCEL IS A FLAG, NOT AN ACTION (wait rules В5 and В6,
 * mn-coding-conventions.md §16; the protocol is io_wait.h). Every stop_cb of
 * this file publishes CANCELLED on the outcome word of the wait it is asked
 * to interrupt and returns NOVA_STOP_SYNC -- that is all it does: it closes
 * no handle, on no thread. The cancel walk readies the parked fiber, and the
 * OWNER of the wait applies the cancel in its own one site after its wake
 * (_nn2_listener_cancel_apply, _nn2_stream_abort, _nn2_udp_cancel_apply;
 * a DNS lookup has nothing to close). One outcome per wait: a completion
 * published before the cancel returns its result, a cancel that was first
 * is applied whatever the callback reports afterwards. A waiter cancelled
 * before its operation completed may leave while libuv still references the
 * stream: the stream's own reference units keep it alive, and the close
 * callback drops what the waiter did not (read_ptr, write_req).
 * The result never transits a __thread slot — it lands in the parked fiber's own
 * handle struct, which is exactly what fixes the M:N data race (Д2).
 *
 * WAIT NODE (wait rule В2, mn-coding-conventions.md §16; rework 2026-12-08):
 * the fiber publishes itself into the op's NovaIoWaitNode (nova_wait_publish)
 * BEFORE the op is issued, and takes the publication back (nova_wait_retract)
 * on every exit after the park. The waker Claims the node by CAS -- only the
 * claimant calls nova_goready, on a pointer it took from the node under that
 * same CAS. A fiber that already retracted is never woken, so nobody readies
 * a fiber that left its wait (the CountDownLatch class, registry 221.1
 * c03a38c85); a wake that lands before the park latches READY on the parking
 * fiber (nova_goready R3) and the predicate path returns it at once.
 *
 * LOST-WAKE CORRECTION (Plan 183 Ф.1, found by UDP smoke TIMEOUT ~3/10):
 * a libuv callback runs on the loop-owning thread, concurrently with the
 * issuing fiber's worker under M:N -- a callback firing between the op issue
 * and the park must not be dropped. The pattern (same as channels/sync):
 * publish the wait node + reset the atomic `done` flag BEFORE issuing the op;
 * the callback stores results, then `done=1`, then wakes the node; the fiber
 * parks with nova_sched_park_until(pred) — the pred fast-path consumes a
 * completion that beat the park, re-park absorbs spurious wakes. The node is
 * published (SEQ_CST) before the predicate is re-read after the slot mark,
 * the waker publishes `done` before its CAS on the node: at least one side
 * sees the other (Dekker), a completion is never lost. Predicates also treat
 * stage >= CLOSING as completion so a close from another fiber is never
 * waited out. A scope cancel reaches a parked fiber as its stop_cb's flag
 * plus the wake of the cancel walk (nova_sched.h); that wake is the
 * scheduler's, not this file's.
 *
 * LOOP-AFFINITY CONTRACT (Plan 183 Ф.4, found by UDP flake ~2/10 TIMEOUT):
 * a uv handle is pinned to the loop it was created on (nova_current_loop() at
 * bind/connect/accept time), and libuv loops are NOT thread-safe. Under M:N
 * every worker owns its own loop, so an op issued on a handle from a different
 * worker (or from a worker fiber on a main-thread-bound handle while the main
 * thread pumps _evloop in the supervised drain) is concurrent cross-thread
 * loop mutation: the req is mis-queued and its completion callback never
 * fires — the parked fiber hangs. This is NOT a lost-wake (the latch is
 * sound) and NOT datagram loss. The only cross-thread-safe libuv entry point
 * is uv_async_send (used by nova_loop_defer_close) — everything else must run
 * on the loop's own thread. Callers (std/net tests, user code) must
 * therefore create a socket INSIDE the fiber that operates it. Lifting the
 * constraint = marshalling op issue to the owning loop thread via a defer-op
 * queue (generalisation of nova_loop_defer_close) — backlog
 * [M-183-net2-loop-affinity-cross-thread-op].
 */

#ifndef NOVA_USE_LIBUV
#  error "Plan 183: NOVA_USE_LIBUV required."
#endif

#include "net.h"
#include "io_wait.h"
#include "timer_start.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Canonical error strings for the two codes std/net classifies into typed
 * NetError variants (kept byte-identical to net.c so the Nova match is stable). */
#define NN2_MSG_PERMISSION_DENIED "permission denied"
#define NN2_MSG_CONNECTION_RESET  "connection reset by peer"

/* ─── Stage enum (shared by all net handle types) ─────────────────────────── */

enum {
    NN2_IDLE    = 0,
    NN2_PENDING = 1,
    NN2_CLOSING = 2,
    NN2_CLOSED  = 3,
};

/* ─── [M-183-net2-loop-affinity-cross-thread-op] fix: cross-thread uv-op
 * issue marshal ────────────────────────────────────────────────────────────
 *
 * Root cause (backlog-followups.md, filed OPEN before this fix): a fiber can
 * be moved to a different worker by work-stealing while parked waiting on a
 * socket op. Its NEXT libuv call against a handle created earlier (bound to
 * the ORIGINAL worker's loop via nova_current_loop() at create time) then
 * runs on the WRONG OS thread — concurrent, unsynchronized mutation of that
 * loop's internal bookkeeping (libuv loops are single-thread-owned; the only
 * cross-thread-safe entry point is uv_async_send). The issued op's
 * completion callback is silently mis-queued/lost — the parked fiber never
 * wakes. Measured ~1/300 on the std/tls handshake smoke
 * ([M-116-handshake-socket-deadlock]): two fibers doing back-to-back
 * write-then-read on their own socket are exactly the pattern that exposes
 * the window (a park between two ops on the SAME handle is exactly the
 * work-steal opportunity).
 *
 * Fix: every ISSUE call that touches a handle created in a PRIOR park cycle
 * (read/write/accept/udp send/recv) checks `nova_current_loop() ==
 * <handle-owning-loop>` at each call site. Fast path (same thread — the
 * overwhelming common case) calls the raw uv_* function DIRECTLY and
 * handles its return code SYNCHRONOUSLY, byte-for-byte like the pre-fix
 * code — no latch, no wake. Slow path (genuine cross-thread mismatch)
 * marshals a small "_deferred" wrapper onto the owning thread via
 * nova_loop_defer_call (mutex-queue + uv_async_send, same shape as
 * nova_loop_defer_close/Plan 83.10.2); that wrapper — and ONLY that
 * wrapper — publishes the op's completion latch and wakes the wait node,
 * because in that path the call genuinely runs on a different thread than
 * the parked caller.
 *
 * Why the same-thread path must NEVER wake the node (real regression,
 * not a theoretical concern): an earlier version of this fix routed BOTH
 * paths through one unconditional "issue-then-latch-then-wake" helper. For
 * ops with no callback of their own (uv_tcp_init+uv_accept complete
 * synchronously, no async completion) this woke the node of
 * CALLING fiber's own (scope, slot) BEFORE that fiber had parked for this
 * wait — a reentrant self-wake racing the by-co gopark/goready park-state
 * machine (nova_sched.h). It surfaced as ~50% hangs/crashes in
 * std/net/split_test.nv (accept-heavy) despite the std/tls handshake smoke
 * passing 720/720 (read/write rarely hit their synchronous-failure branch,
 * so the same reentrancy window was almost never exercised there). Splitting
 * "raw direct call" from "deferred latch+wake wrapper" per call site removes
 * the reentrancy entirely: the wake-capable path only ever runs on a thread
 * OTHER than the one doing the parking. */

/* ─── Cancel-scope helper (same pattern as net.c _net_cancel_scope) ─────── */

static inline NovaFiberQueue* _nn2_cancel_scope(NovaFiberQueue* scope) {
    mco_coro* rc = mco_running();
    if (rc) {
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(rc);
        if (base && base->_nova_parent_scope) {
            return (NovaFiberQueue*)base->_nova_parent_scope;
        }
    }
    return scope;
}

/* ─── Address helpers ──────────────────────────────────────────────────────── */

static NovaNetAddr* _nn2_alloc_addr(void) {
    NovaNetAddr* a = (NovaNetAddr*)nova_alloc(sizeof(NovaNetAddr));
    memset(a, 0, sizeof(*a));
    return a;
}

static void _nn2_addr_to_ss(const NovaNetAddr* a, struct sockaddr_storage* ss) {
    memset(ss, 0, sizeof(*ss));
    if (a->family == 6) {
        struct sockaddr_in6* in6 = (struct sockaddr_in6*)ss;
        in6->sin6_family = AF_INET6;
        in6->sin6_port   = htons(a->port);
        memcpy(&in6->sin6_addr, a->bytes, 16);
    } else {
        struct sockaddr_in* in4 = (struct sockaddr_in*)ss;
        in4->sin_family = AF_INET;
        in4->sin_port   = htons(a->port);
        memcpy(&in4->sin_addr, a->bytes, 4);
    }
}

/* One of the named, unavoidable OS-transfers (D407 §2а): sockaddr_storage → the
 * 16-byte value address. NOT in the read/write hot path. */
static void _nn2_addr_from_ss(const struct sockaddr_storage* ss, NovaNetAddr* a) {
    memset(a, 0, sizeof(*a));
    if (ss->ss_family == AF_INET6) {
        const struct sockaddr_in6* in6 = (const struct sockaddr_in6*)ss;
        a->family = 6;
        a->port   = ntohs(in6->sin6_port);
        memcpy(a->bytes, &in6->sin6_addr, 16);
    } else {
        const struct sockaddr_in* in4 = (const struct sockaddr_in*)ss;
        a->family = 4;
        a->port   = ntohs(in4->sin_port);
        memcpy(a->bytes, &in4->sin_addr, 4);
    }
}

NovaNetAddr* net_addr_loopback(uint16_t port) {
    NovaNetAddr* a = _nn2_alloc_addr();
    struct sockaddr_in in4;
    uv_ip4_addr("127.0.0.1", port, &in4);
    struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
    memcpy(&ss, &in4, sizeof(in4));
    _nn2_addr_from_ss(&ss, a);
    return a;
}

NovaNetAddr* net_addr_loopback_v6(uint16_t port) {
    NovaNetAddr* a = _nn2_alloc_addr();
    struct sockaddr_in6 in6;
    uv_ip6_addr("::1", port, &in6);
    struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
    memcpy(&ss, &in6, sizeof(in6));
    _nn2_addr_from_ss(&ss, a);
    return a;
}

NovaNetAddr* net_addr_v4(uint8_t a, uint8_t b, uint8_t c, uint8_t d,
                              uint16_t port) {
    NovaNetAddr* out = _nn2_alloc_addr();
    out->family  = 4;
    out->port    = port;
    out->bytes[0] = a; out->bytes[1] = b; out->bytes[2] = c; out->bytes[3] = d;
    return out;
}

/* Ф.2: value-record construction straight into the caller's 20-byte []u8 image
 * (NovaNetAddr POD) — no nova_alloc, no C-owned handle. The Nova SocketAddr
 * value owns these bytes; layout stays C-owned here so the .nv side never bakes
 * struct offsets / endianness (D407 §5). */
void net_addr_loopback_into(uint16_t port, uint8_t* out) {
    NovaNetAddr* a = (NovaNetAddr*)out;
    struct sockaddr_in in4;
    uv_ip4_addr("127.0.0.1", port, &in4);
    struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
    memcpy(&ss, &in4, sizeof(in4));
    _nn2_addr_from_ss(&ss, a);
}

void net_addr_loopback_v6_into(uint16_t port, uint8_t* out) {
    NovaNetAddr* a = (NovaNetAddr*)out;
    struct sockaddr_in6 in6;
    uv_ip6_addr("::1", port, &in6);
    struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
    memcpy(&ss, &in6, sizeof(in6));
    _nn2_addr_from_ss(&ss, a);
}

void net_addr_v4_into(uint8_t a, uint8_t b, uint8_t c, uint8_t d,
                           uint16_t port, uint8_t* out) {
    NovaNetAddr* r = (NovaNetAddr*)out;
    memset(r, 0, sizeof(*r));
    r->family = 4;
    r->port   = port;
    r->bytes[0] = a; r->bytes[1] = b; r->bytes[2] = c; r->bytes[3] = d;
}

/* [M-socket-addr-port-only-form]: IPv6 "any interface" wildcard [::]:port. */
void net_addr_any_v6_into(uint16_t port, uint8_t* out) {
    NovaNetAddr* a = (NovaNetAddr*)out;
    struct sockaddr_in6 in6;
    uv_ip6_addr("::", port, &in6);
    struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
    memcpy(&ss, &in6, sizeof(in6));
    _nn2_addr_from_ss(&ss, a);
}

nova_int net_addr_parse(const uint8_t* s, nova_int len, NovaNetAddr* out) {
    char* buf = (char*)alloca((size_t)len + 1);
    memcpy(buf, s, (size_t)len);
    buf[len] = '\0';

    char* colon = strrchr(buf, ':');
    if (!colon) return 1;

    /* №563: порт 0 — НЕ ошибка, а стандартная просьба «выбери свободный
     * порт сам» (POSIX и Windows одинаково). Без неё параллельные сетевые
     * тесты вынуждены выбирать порты руками и сталкиваются на общей машине —
     * наши собственные смоуки так и написаны.
     *
     * Почему нельзя просто снять `port_n <= 0`: `atoi` возвращает 0 и на строке
     * "0", и на мусоре ("abc", ""), то есть мусор стал бы законным адресом.
     * Поэтому разбор становится строгим: цифры и только цифры, хотя бы одна,
     * и уже после этого ноль признаётся законным. */
    /* Проба «подсунь негодное» вернёт сюда `if (port_n <= 0) return 2;` — фикстура
     * standalone/m563_bind_port_zero обязана покраснеть. */
    const char* pstr = colon + 1;
    if (*pstr == '\0') return 2;
    long port_l = 0;
    for (const char* p = pstr; *p; ++p) {
        if (*p < '0' || *p > '9') return 2;
        port_l = port_l * 10 + (*p - '0');
        if (port_l > 65535) return 2;
    }
    int port_n = (int)port_l;
    /* [M-socket-addr-port-only-form]: empty host before the colon (":8080")
     * is the Go/nginx "any interface" convention — 0.0.0.0, NOT loopback.
     * Must be decided BEFORE truncating `buf` at the colon (after which the
     * host substring is unconditionally empty). */
    nova_bool wildcard_host = (colon == buf);
    *colon = '\0';

    struct sockaddr_in in4;
    if (uv_ip4_addr(wildcard_host ? "0.0.0.0" : buf, port_n, &in4) == 0) {
        struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
        memcpy(&ss, &in4, sizeof(in4));
        _nn2_addr_from_ss(&ss, out);
        return 0;
    }

    char* host = buf;
    if (host[0] == '[') {
        host++;
        char* rbrace = strchr(host, ']');
        if (rbrace) *rbrace = '\0';
    }
    struct sockaddr_in6 in6;
    if (uv_ip6_addr(host, port_n, &in6) == 0) {
        struct sockaddr_storage ss; memset(&ss, 0, sizeof(ss));
        memcpy(&ss, &in6, sizeof(in6));
        _nn2_addr_from_ss(&ss, out);
        return 0;
    }
    return 1;
}

uint16_t net_addr_port(const NovaNetAddr* a) { return a->port; }
nova_bool net_addr_is_v4(const NovaNetAddr* a) { return a->family == 4; }
nova_bool net_addr_is_v6(const NovaNetAddr* a) { return a->family == 6; }

nova_int net_addr_ip(const NovaNetAddr* a, uint8_t* buf, nova_int cap) {
    char tmp[64];
    struct sockaddr_storage ss;
    _nn2_addr_to_ss(a, &ss);
    if (a->family == 6) {
        uv_ip6_name((const struct sockaddr_in6*)&ss, tmp, sizeof(tmp));
    } else {
        uv_ip4_name((const struct sockaddr_in*)&ss, tmp, sizeof(tmp));
    }
    nova_int n = (nova_int)strlen(tmp);
    if (n > cap) n = cap;
    memcpy(buf, tmp, (size_t)n);
    return n;
}

nova_int net_addr_to_str(const NovaNetAddr* a, uint8_t* buf, nova_int cap) {
    char host[64];
    char tmp[128];
    struct sockaddr_storage ss;
    _nn2_addr_to_ss(a, &ss);
    if (a->family == 6) {
        uv_ip6_name((const struct sockaddr_in6*)&ss, host, sizeof(host));
        snprintf(tmp, sizeof(tmp), "[%s]:%u", host, (unsigned)a->port);
    } else {
        uv_ip4_name((const struct sockaddr_in*)&ss, host, sizeof(host));
        snprintf(tmp, sizeof(tmp), "%s:%u", host, (unsigned)a->port);
    }
    nova_int n = (nova_int)strlen(tmp);
    if (n > cap) n = cap;
    memcpy(buf, tmp, (size_t)n);
    return n;
}

nova_int net_strerror(nova_int code, uint8_t* buf, nova_int cap) {
    const char* msg;
    switch (code) {
        case UV_ENOTCONN:   msg = "connection closed";          break;
        case UV_EACCES:     msg = NN2_MSG_PERMISSION_DENIED; break;
        case UV_ECONNRESET: msg = NN2_MSG_CONNECTION_RESET;  break;
        default:            msg = uv_strerror(code);         break;
    }
    nova_int n = (nova_int)strlen(msg);
    if (n > cap) n = cap;
    memcpy(buf, msg, (size_t)n);
    return n;
}

/* ═══════════════════════════════════════════════════════════════════════════
 * TCP
 * ═══════════════════════════════════════════════════════════════════════════ */

typedef struct NovaNet2Listener {
    uv_tcp_t        handle;        /* must be first (uv_close compat) */
    uv_loop_t*      loop;
    nova_atomic_int stage;
    NovaIoWaitNode accept_wait;   /* the parked fiber (wait rule В2: woken by pointer) */
    NovaIoOutcome  accept_out;    /* one word: READY / CANCELLED, and which was first */
    nova_atomic_int pending_conns; /* incremented by connection_cb (loop thread) */
    nova_atomic_int refcount;      /* [M-boehm-...] variant (b), see below */
    nova_atomic_int close_release_done; /* [#456] one-shot release guard, see below */
} NovaNet2Listener;

typedef struct { struct NovaNet2Stream* s; uv_buf_t ubuf; } Nn2WriteIssueCtx;

typedef struct NovaNet2Stream {
    uv_tcp_t        handle;        /* must be first */
    uv_loop_t*      loop;
    nova_atomic_int stage;
    nova_atomic_int refcount;      /* [M-boehm-...] variant (b), see below */

    /* connect path */
    uv_connect_t    connect_req;
    NovaIoWaitNode op_wait;   /* the parked fiber (wait rule В2: woken by pointer) */
    int             op_err;        /* UV code (0 = ok) */
    NovaIoOutcome    op_out;      /* one word: READY / CANCELLED, and which was first */

    /* read path (independent slot → full-duplex without a split C-API) */
    NovaIoWaitNode read_wait;   /* the parked fiber (wait rule В2: woken by pointer) */
    uint8_t*        read_ptr;      /* caller's buffer — libuv reads straight in */
    nova_int        read_cap;
    nova_int        read_n;        /* >0 bytes / 0 EOF (via read_eof) */
    int             read_err;      /* UV code (0 = ok) */
    int             read_eof;
    NovaIoOutcome    read_out;    /* one word: READY / CANCELLED, and which was first */

    /* write path (independent slot) */
    uv_write_t      write_req;
    NovaIoWaitNode write_wait;   /* the parked fiber (wait rule В2: woken by pointer) */
    nova_int        write_n;
    int             write_err;
    NovaIoOutcome    write_out;   /* one word: READY / CANCELLED, and which was first */
    /* The cross-thread write issue context: the loop thread may read it
     * after a cancelled waiter has left its stack. */
    Nn2WriteIssueCtx write_ictx;

    /* shutdown (half-close) */
    uv_shutdown_t   shutdown_req;
    /* Ordinary close uses its own request: it must wait for FIN before
     * uv_close can release a stream whose peer still has unread input. */
    uv_shutdown_t   close_shutdown_req;

    /* Graceful-close drain (see _nn2_stream_graceful_close_issue): after the
     * FIN, inbound bytes are drained to EOF (bounded by an idle timer and a
     * total cap) BEFORE uv_close. Windows sends RST for closesocket with
     * unread inbound data, and that RST aborts the outbound path -- an
     * already-acknowledged response can still be destroyed. Draining removes
     * the unread-inbound condition so the handle releases with a clean FIN
     * close and TCP delivers everything we sent.
     * The drain timer lives in its OWN heap allocation (NovaDrainCtx), NOT
     * embedded here: each uv handle's close callback frees exactly its own
     * allocation (the libuv contract), so no close callback can free memory
     * another still-open handle points into, whatever order the endgame
     * processes them in. */
    void*           drain_ctx;     /* NovaDrainCtx* while draining, else NULL */

    volatile int32_t split_refcount; /* 0 = unsplit / 2 / 1 */
    nova_atomic_int  close_release_done; /* [#456] one-shot release guard, see below */
} NovaNet2Stream;

/* ─── [M-boehm-large-buffer-retention-fiber-reuse] variant (b): free-on-close
 * refcount protocol ───────────────────────────────────────────────────────
 *
 * Variant (a) (merged) stopped the buffer-scaling leak (read_ptr/write_req
 * cleared after each op). The RESIDUAL leak variant (b) fixes: the
 * NovaNet2Listener/Stream/Udp structs themselves are nova_alloc_uncollectable
 * (a permanent GC root — see the file-header rationale) and were NEVER
 * nova_free_uncollectable'd — a fixed-size leak per accepted/connected
 * socket. `_nn2_*_close_cb` only flipped stage=CLOSED and woke waiters.
 *
 * Naive `nova_free_uncollectable(s)` inside close_cb is a use-after-free
 * (mn-coding-conventions.md §9 class): a fiber parked in net_tcp_read/write/
 * connect/accept/udp_send_to/udp_recv_from is woken BY close_cb (the CLOSING
 * predicate) but resumes on its OWN schedule — it dereferences `s`/`lst`/
 * `sock` (stage, op_err, read_err, …) strictly AFTER close_cb has already
 * run. A concurrent net_tcp_close()/net_listener_close()/net_udp_close()
 * from a DIFFERENT fiber than the one parked reading/writing (the supported
 * "close from elsewhere to unblock a park" pattern — split TcpReadHalf/
 * TcpWriteHalf, or a supervisor closing a listener during shutdown) makes
 * this a genuine cross-fiber race, not just a same-fiber ordering question.
 *
 * Fix — classic intrusive atomic refcount (same idiom as
 * `nova_chan_writer_close` in channels.h / R1 A1 in sync.h:
 * nova_aint_fetch_sub_release + acquire-fence-before-destroy on the
 * thread that drives the count to zero):
 *   - `refcount` starts at 1 ("existence" unit — the handle/struct is alive,
 *     libuv references it, the Nova-side handle value may still be used).
 *   - Every function that may touch struct fields AFTER a park (read/write/
 *     connect/accept/udp send/recv — exactly the ops with a CLOSING-aware
 *     predicate) acquires ONE unit for its entire body (from entry to every
 *     return, via a single acquire()/goto-release()/return exit) — this
 *     covers the whole "issue → maybe-park → read result fields" window,
 *     including any cross-thread `nova_loop_defer_call` completion running
 *     concurrently while this fiber is parked.
 *   - `_nn2_*_close_cb` (runs once uv_close completes — libuv guarantees no
 *     other callback fires on the handle afterward) releases the "existence"
 *     unit AFTER doing its wake-work.
 *   - The struct is freed by whichever release drives refcount to 0 — could
 *     be an in-flight op finishing after close_cb already ran, or close_cb
 *     itself if no op is in flight when it runs. Both orders are safe: the
 *     side that observes the OTHER side's contribution already retired sees
 *     count 0 and frees exactly once (single atomic fetch_sub per release,
 *     no double-free).
 *   - `net_tcp_shutdown`'s cross-thread path is fire-and-forget (no park) —
 *     the ISSUING call cannot release after itself. It acquires before
 *     queuing the deferred job; the deferred job itself releases after
 *     calling uv_shutdown (mirrors mn-conventions §9: a pointer crossing a
 *     thread/queue boundary needs the crossing to be covered by an explicit
 *     lifetime unit, not by the issuing frame's already-returned stack).
 *   - Scope: only nova_alloc_uncollectable'd net.c objects. Never-freed DNS
 *     `NovaNet2DnsReq` is nova_alloc (regular GC memory) — untouched. */

static inline void _nn2_stream_acquire(NovaNet2Stream* s) {
    (void)nova_aint_inc(&s->refcount);
}
static inline void _nn2_stream_release(NovaNet2Stream* s) {
    if (nova_aint_fetch_sub_release(&s->refcount) == 1) {
        nova_thread_fence_acquire();
        nova_free_uncollectable(s);
    }
}
static inline void _nn2_listener_acquire(NovaNet2Listener* lst) {
    (void)nova_aint_inc(&lst->refcount);
}
static inline void _nn2_listener_release(NovaNet2Listener* lst) {
    if (nova_aint_fetch_sub_release(&lst->refcount) == 1) {
        nova_thread_fence_acquire();
        nova_free_uncollectable(lst);
    }
}

/* ─── Park predicates (lost-wake-free, see file header) ──────────────────────
 * Each returns true when the op's completion latch is set OR the handle is
 * closing/closed (close_cb / cancel path). Reads are SEQ_CST via nova_aint_load;
 * callbacks publish results BEFORE the latch store. */

static nova_bool _nn2_accept_ready(void* ctx) {
    NovaNet2Listener* lst = (NovaNet2Listener*)ctx;
    return nova_io_settled(&lst->accept_out)
        || nova_aint_load(&lst->pending_conns) > 0
        || nova_aint_load(&lst->stage) >= NN2_CLOSING;
}
static nova_bool _nn2_stream_op_ready(void* ctx) {
    NovaNet2Stream* s = (NovaNet2Stream*)ctx;
    return nova_io_settled(&s->op_out)
        || nova_aint_load(&s->stage) >= NN2_CLOSING;
}
static nova_bool _nn2_stream_read_ready(void* ctx) {
    NovaNet2Stream* s = (NovaNet2Stream*)ctx;
    return nova_io_settled(&s->read_out)
        || nova_aint_load(&s->stage) >= NN2_CLOSING;
}
static nova_bool _nn2_stream_write_ready(void* ctx) {
    NovaNet2Stream* s = (NovaNet2Stream*)ctx;
    return nova_io_settled(&s->write_out)
        || nova_aint_load(&s->stage) >= NN2_CLOSING;
}

/* forward decls */
static void         _nn2_stream_close_cb(uv_handle_t* h);
static NovaStopMode _nn2_stream_stop_cb(void* handle);
static void         _nn2_listener_close_cb(uv_handle_t* h);
static NovaStopMode _nn2_listener_stop_cb(void* handle);

/* ─── TcpListener ──────────────────────────────────────────────────────────── */

static void _nn2_connection_cb(uv_stream_t* srv, int status) {
    NovaNet2Listener* lst = (NovaNet2Listener*)srv->data;
    if (status >= 0) {
        /* Publish BEFORE the wake attempt — the accept predicate reads it. */
        __atomic_fetch_add((volatile int32_t*)&lst->pending_conns, 1,
                           __ATOMIC_ACQ_REL);
        (void)nova_io_publish_ready(&lst->accept_out);
    }
    nova_wait_wake(&lst->accept_wait);
}

void* net_tcp_listen(const NovaNetAddr* addr, nova_int backlog, nova_int* out_err) {
    uv_loop_t* loop = nova_current_loop();
    NovaNet2Listener* lst =
        (NovaNet2Listener*)nova_alloc_uncollectable(sizeof(NovaNet2Listener));
    memset(lst, 0, sizeof(*lst));
    nova_aint_init(&lst->stage, NN2_IDLE);
    nova_aint_init(&lst->refcount, 1);   /* [M-boehm-...] variant (b): existence unit */
    nova_aint_init(&lst->close_release_done, 0);  /* [#456] one-shot release guard */
    lst->loop = loop;
    lst->handle.data = lst;

    int rc = uv_tcp_init(loop, &lst->handle);
    if (rc != 0) { if (out_err) *out_err = rc; return NULL; }
    uv_tcp_simultaneous_accepts(&lst->handle, 1);

    struct sockaddr_storage ss;
    _nn2_addr_to_ss(addr, &ss);
    rc = uv_tcp_bind(&lst->handle, (const struct sockaddr*)&ss, 0);
    if (rc != 0) {
        if (out_err) *out_err = rc;
        uv_close((uv_handle_t*)&lst->handle, _nn2_listener_close_cb);
        return NULL;
    }
    rc = uv_listen((uv_stream_t*)&lst->handle,
                   backlog > 0 ? backlog : 128, _nn2_connection_cb);
    if (rc != 0) {
        if (out_err) *out_err = rc;
        uv_close((uv_handle_t*)&lst->handle, _nn2_listener_close_cb);
        return NULL;
    }
    if (out_err) *out_err = 0;
    /* [M-nv-cancel-loop-accept-swallowed] fix (222.7): from here on `lst`
     * is handed to the caller as a live `TcpListener` — bump the refcount
     * to add a SECOND, independent release trigger for the Nova-level
     * `consume` handle's own eventual close (`net_listener_close`, called
     * by `TcpListener consume @close()`/its D432 auto-`@cleanup`, exactly
     * once). Until THIS unit is also released, `_nn2_listener_release`
     * (below/`_nn2_listener_close_cb`) cannot free the struct.
     *
     * Root cause this closes: previously there was only ONE unit, released
     * unconditionally by `_nn2_listener_close_cb` — whether that callback
     * fired because of the user's own `.close()` OR because `supervised
     * (timeout:)`/`(deadline:)` cancellation auto-closed the listener via
     * `_nn2_listener_stop_cb`. A cancelled, in-flight `accept()` call's own
     * transient acquire (`_nn2_listener_acquire`/`_nn2_listener_release`,
     * held only for that ONE call) was the only thing keeping the struct
     * alive past that close — so the struct was freed the moment the
     * FIRST cancelled `accept()` call returned. Any well-behaved retry
     * loop that (reasonably) calls `.accept()` again afterward — e.g.
     * `serve()`'s own accept-loop shape — then dereferenced an ALREADY-
     * FREED `NovaNet2Listener*` (`_nn2_listener_acquire` incrementing a
     * freed refcount field; `lst->stage`/`->pending_conns` read and
     * `lst->accept_scope` written through freed memory): undefined
     * behavior, not a well-defined "re-parks and never wakes" — observed
     * manifestations ranged from a plausible-looking-but-bogus immediate
     * Err() to a full process-shutdown hang (corrupted uncollectable-heap
     * bookkeeping wedging a later, unrelated `GC_gcollect()` at process
     * exit). Deferring the free until BOTH the OS-close AND the user's own
     * close/cleanup have happened keeps the struct allocated — `stage`
     * safely observable as `>= NN2_CLOSING` — for as long as the Nova
     * `consume` value can still legally have methods called on it. */
    (void)nova_aint_inc(&lst->refcount);
    return lst;
}

/* The one site that applies a cancel to a listener -- run by the owner of
 * the cancelled accept after its wake (rule В5). */
static void _nn2_listener_cancel_apply(NovaNet2Listener* lst) {
    int32_t expected = NN2_IDLE;
    if (__atomic_compare_exchange_n((volatile int32_t*)&lst->stage,
            &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_loop_defer_close(lst->loop, (uv_handle_t*)&lst->handle,
                              _nn2_listener_close_cb);
    }
}

/* Cancel is a flag (rule В5): publish it, nothing else. The cancel walk
 * readies the parked fiber; the owner applies the cancel above. */
static NovaStopMode _nn2_listener_stop_cb(void* handle) {
    nova_io_publish_cancel(&((NovaNet2Listener*)handle)->accept_out);
    return NOVA_STOP_SYNC;
}

static void _nn2_listener_close_cb(uv_handle_t* h) {
    NovaNet2Listener* lst = (NovaNet2Listener*)h->data;
    nova_aint_store(&lst->stage, NN2_CLOSED);
    nova_wait_wake(&lst->accept_wait);
    /* [M-boehm-...] variant (b): libuv is done with `lst` (uv_close
     * completed — no further callback will touch it). Release the
     * "existence" unit; frees now iff no net_tcp_accept() call is
     * currently in flight (holding its own acquire). */
    _nn2_listener_release(lst);
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: the accept-issue step
 * (uv_tcp_init + uv_accept) MUST run on the loop that owns `lst` — uv_accept
 * mutates the listener's pending-accept queue. The accepted stream inherits
 * lst->loop (NOT nova_current_loop(): the accepting fiber may have been
 * work-stolen since the wait-for-pending_conns park started).
 *
 * IMPORTANT (lesson from a real regression caught by split_test.nv stress):
 * uv_tcp_init/uv_accept are SYNCHRONOUS libuv calls (no completion callback
 * of their own) — unlike read/write/connect they never had a "wake the
 * parked fiber" step in the original code. The fast (same-thread) path below
 * therefore must NOT wake the node either: doing so unconditionally
 * (as an earlier version of this fix did) reentrantly wakes the CALLING
 * fiber's own slot BEFORE it has parked for this op, racing the by-co
 * gopark/goready park-state machine (nova_sched.h) against itself. The
 * latch+wake protocol is only correct — and only used — on the genuine
 * cross-thread path, where the job runs on a DIFFERENT thread than the
 * caller and the caller unconditionally parks waiting for it. */
static void _nn2_accept_issue_raw(NovaNet2Listener* lst, NovaNet2Stream* st,
                                   int* out_rc) {
    int rc = uv_tcp_init(lst->loop, &st->handle);
    if (rc == 0) {
        rc = uv_accept((uv_stream_t*)&lst->handle, (uv_stream_t*)&st->handle);
        if (rc != 0) {
            uv_close((uv_handle_t*)&st->handle, NULL);
        }
    }
    *out_rc = rc;
}

typedef struct {
    NovaNet2Listener* lst;
    NovaNet2Stream*   st;
    int               rc;          /* out: 0 or a UV error code */
    NovaIoWaitNode wait;       /* the parked fiber (wait rule В2: woken by pointer) */
    nova_atomic_int   done;         /* completion latch (cross-thread path only) */
} Nn2AcceptIssueCtx;

/* Cross-thread-only: runs on lst->loop's owning thread via defer_call. The
 * calling fiber is guaranteed to be parked (or about to park) on `done` by
 * the time this fires, so publish-then-wake here is the standard
 * lost-wake-free pattern — safe precisely BECAUSE this executes on a
 * different thread than the parking fiber. */
static void _nn2_do_accept_issue_deferred(void* argp) {
    Nn2AcceptIssueCtx* ctx = (Nn2AcceptIssueCtx*)argp;
    _nn2_accept_issue_raw(ctx->lst, ctx->st, &ctx->rc);
    nova_aint_store(&ctx->done, 1);
    nova_wait_wake(&ctx->wait);
}
static nova_bool _nn2_accept_issue_ready(void* ctx) {
    return nova_aint_load(&((Nn2AcceptIssueCtx*)ctx)->done) != 0;
}

void* net_tcp_accept(void* lstv, nova_int* out_err) {
    NovaNet2Listener* lst = (NovaNet2Listener*)lstv;
    void* result;
    /* [M-boehm-large-buffer-retention-fiber-reuse] variant (b): op-in-flight
     * unit held for the WHOLE call (covers the park + every post-park read
     * of `lst` below) so a concurrent net_listener_close()/scope-cancel
     * cannot free `lst` out from under us. Released exactly once at every
     * exit via the `out:` label. */
    _nn2_listener_acquire(lst);

    /* [221.1 №2060] the deadline-interrupt count of this slot at entry: a
     * `supervised(timeout:/deadline:)` block this op is written directly in
     * the body of addresses its interrupt to the slot (nova_sched.h).
     *
     * [221.1 №2133] Taken at ENTRY, before any `goto out`: the exit lines
     * read the wait mark and cancellation scope on EVERY path. The fast-fail
     * paths below (a handle already closing, an empty buffer) used to reach
     * them with an uninitialized wait mark -- the interrupt check then locked
     * whatever the fiber's stack happened to hold at those slots (an infinite
     * spin in `nova_sched_pre_cancel_lock` on a random address). Same order
     * in accept / connect / read / write / recv_from. */
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    int _nv_wm = nova_sched_wait_mark(scope, slot);
    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);

    int32_t s = nova_aint_load(&lst->stage);
    if (s >= NN2_CLOSING) { if (out_err) *out_err = UV_ECANCELED; result = NULL; goto out; }

    if (!scope) { fprintf(stderr, "nova/net: accept outside scope\n"); abort(); }

    if (nova_abool_load(&cancel_sc->cancel_requested)) {
        if (out_err) *out_err = UV_ECANCELED; result = NULL; goto out;
    }

    for (;;) {
        /* CAS-claim one pending connection (connection_cb increments on the
         * loop thread — plain -- would race). */
        int32_t pc = nova_aint_load(&lst->pending_conns);
        if (pc > 0) {
            if (__atomic_compare_exchange_n(
                    (volatile int32_t*)&lst->pending_conns, &pc, pc - 1,
                    0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                break; /* claimed */
            }
            continue;  /* lost the CAS — retry */
        }
        if (nova_aint_load(&lst->stage) >= NN2_CLOSING) {
            if (out_err) *out_err = UV_ECANCELED; result = NULL; goto out;
        }
        /* Publish the waiter BEFORE parking; the predicate absorbs a
         * connection_cb that fires in the gap (lost-wake-free). */
        nova_io_outcome_init(&lst->accept_out);
        nova_wait_publish(&lst->accept_wait);
        nova_sched_register_pending(scope, slot, lst, _nn2_listener_stop_cb);
        nova_sched_park_until(scope, slot, _nn2_accept_ready, lst);
        nova_sched_unregister_pending(scope, slot);
        nova_wait_retract(&lst->accept_wait);

        /* One outcome (rule В6): a connection published before the cancel
         * is accepted below; a cancel that was first is applied here, by
         * the owner. */
        if (!nova_io_ready_won(&lst->accept_out)) {
            if (nova_io_cancelled(&lst->accept_out)) _nn2_listener_cancel_apply(lst);
            if (nova_io_cancelled(&lst->accept_out)
                || nova_abool_load(&cancel_sc->cancel_requested)) {
                if (out_err) *out_err = UV_ECANCELED; result = NULL; goto out;
            }
        }
        if (nova_aint_load(&lst->stage) >= NN2_CLOSING) {
            if (out_err) *out_err = UV_ECANCELED; result = NULL; goto out;
        }
    }

    NovaNet2Stream* st =
        (NovaNet2Stream*)nova_alloc_uncollectable(sizeof(NovaNet2Stream));
    memset(st, 0, sizeof(*st));
    nova_aint_init(&st->stage, NN2_IDLE);
    nova_aint_init(&st->refcount, 1);   /* [M-boehm-...] variant (b): existence unit */
    nova_aint_init(&st->close_release_done, 0);  /* [#456] one-shot release guard */
    /* Accepted stream inherits the LISTENER's loop (see Nn2AcceptIssueCtx
     * comment) — not nova_current_loop(), which may now be a different
     * worker than the one lst was created/bound on. */
    st->loop = lst->loop;
    st->handle.data = st;

    int rc;
    if (nova_current_loop() == lst->loop) {
        /* Common case: same thread as the listener — direct call, exactly
         * like the pre-fix code, no latch/wake involved at all. */
        _nn2_accept_issue_raw(lst, st, &rc);
    } else {
        /* Genuine cross-thread case (work-steal moved this fiber off the
         * listener's worker between parks): marshal to lst->loop's thread
         * and park for the result. Bare park (no register_pending): this
         * window is bounded by how fast the deferred call runs — a scope
         * cancel during it is picked up by nova_sched_cancel_all_pending's
         * bare-park fallback (wakes unconditionally; the predicate still
         * requires actx.done, so a cancel-wake alone just re-parks until the
         * real completion lands). */
        Nn2AcceptIssueCtx actx;
        actx.lst = lst;
        actx.st  = st;
        actx.rc  = 0;
        nova_wait_publish(&actx.wait);
        nova_aint_init(&actx.done, 0);

        nova_loop_defer_call(lst->loop, _nn2_do_accept_issue_deferred, &actx);
        nova_sched_park_until(scope, slot, _nn2_accept_issue_ready, &actx);
        nova_wait_retract(&actx.wait);
        rc = actx.rc;
    }

    if (rc != 0) { if (out_err) *out_err = rc; result = NULL; goto out; }
    if (out_err) *out_err = 0;
    /* [M-net2stream-close-refcount-uaf] fix: `st` (the freshly-accepted
     * stream) is handed to the caller as a live `TcpStream` — same second,
     * independent "user owns me" unit as net_tcp_connect's matching comment
     * above (and net_tcp_listen's `[M-nv-cancel-loop-accept-swallowed]`
     * fix). Bumps `st->refcount`, NOT `lst->refcount` (the listener is a
     * separate object, released below as before). */
    (void)nova_aint_inc(&st->refcount);
    result = st;

out:
    _nn2_listener_release(lst);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this op is written directly in the body of. The
     * op is through with its own state (the release above): the CANCEL
     * ends the body here, as the post-wake check of a sleep ends it. */
    if (!result) {
        if (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested)) nova_sched_note_set();
        else nova_sched_wait_interrupt_note(scope, slot, _nv_wm);
    }
    return result;
}

uint16_t net_listener_local_port(void* lstv) {
    NovaNet2Listener* lst = (NovaNet2Listener*)lstv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    if (uv_tcp_getsockname(&lst->handle, (struct sockaddr*)&ss, &n) != 0) return 0;
    if (ss.ss_family == AF_INET)  return ntohs(((struct sockaddr_in*)&ss)->sin_port);
    if (ss.ss_family == AF_INET6) return ntohs(((struct sockaddr_in6*)&ss)->sin6_port);
    return 0;
}

void net_listener_local_addr(void* lstv, NovaNetAddr* out) {
    NovaNet2Listener* lst = (NovaNet2Listener*)lstv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    memset(&ss, 0, sizeof(ss));
    uv_tcp_getsockname(&lst->handle, (struct sockaddr*)&ss, &n);
    _nn2_addr_from_ss(&ss, out);
}

void net_listener_set_reuse_address(void* lstv, nova_bool on) {
    (void)lstv; (void)on;  /* libuv sets SO_REUSEADDR by default at bind */
}

void net_listener_close(void* lstv) {
    NovaNet2Listener* lst = (NovaNet2Listener*)lstv;
    int32_t expected = NN2_IDLE;
    if (__atomic_compare_exchange_n((volatile int32_t*)&lst->stage,
            &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_loop_defer_close(lst->loop, (uv_handle_t*)&lst->handle,
                              _nn2_listener_close_cb);
    }
    /* [M-nv-cancel-loop-accept-swallowed] fix (222.7): release the Nova-
     * level "user owns me" unit acquired at the end of `net_tcp_listen`
     * — regardless of whether THIS call won the CAS above (ordinary
     * user-driven close) or the listener was already cancelled/closed
     * internally by `_nn2_listener_stop_cb` (the CAS lost the race).
     * `TcpListener consume @close()`/its D432 auto-`@cleanup` is INTENDED
     * to call this exactly once per listener (linear-consume discipline)
     * — independent of which side actually won the OS-level close race.
     * See `net_tcp_listen`'s matching `nova_aint_inc` for the full
     * root-cause note.
     *
     * [#456] one-shot guard, ADDED: same defensive fix as
     * `net_tcp_close`'s matching guard above — see that comment for the
     * full root-cause (compiler-generated redundant `@cleanup` calls from
     * the `spawn`/`detach consume`-multivar desugar). `TcpListener` is not
     * split-able, so this repo's #456 repro does not exercise this exact
     * function, but the vulnerability is IDENTICAL: an unconditional
     * release here is exactly as unsafe against a redundant extra call as
     * it was in `net_tcp_close`, for the same reason (frees `lst`,
     * embedding the `uv_tcp_t` handle, while its deferred `uv_close` may
     * still be in flight). Fixed symmetrically rather than left latent. */
    {
        int32_t expected_rd = 0;
        if (nova_aint_cas(&lst->close_release_done, &expected_rd, 1)) {
            _nn2_listener_release(lst);
        }
    }
}

/* ─── TcpStream ────────────────────────────────────────────────────────────── */

static void _nn2_connect_cb(uv_connect_t* req, int status) {
    NovaNet2Stream* s = (NovaNet2Stream*)req->data;
    s->op_err = status;
    (void)nova_io_publish_ready(&s->op_out);
    nova_wait_wake(&s->op_wait);
}

/* The wait owner aborts a failed connect or a cancelled operation.
 * Claim the close once, then dispatch to the handle's loop (the owner
 * may have resumed on another worker). */
static void _nn2_stream_abort(NovaNet2Stream* s) {
    int32_t expected = NN2_IDLE;
    if (!__atomic_compare_exchange_n((volatile int32_t*)&s->stage,
            &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        expected = NN2_PENDING;
        if (!__atomic_compare_exchange_n((volatile int32_t*)&s->stage,
                &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            return;  /* already closing/closed */
        }
    }
    nova_loop_defer_close(s->loop, (uv_handle_t*)&s->handle, _nn2_stream_close_cb);
}

/* Cancel is a flag (rule В5): publish it on all three waits of the stream
 * (the registration names the stream, not the wait) and nothing else. The
 * cancel walk readies the parked fiber; the owner applies the cancel above. */
static NovaStopMode _nn2_stream_stop_cb(void* handle) {
    NovaNet2Stream* s = (NovaNet2Stream*)handle;
    nova_io_publish_cancel(&s->op_out);
    nova_io_publish_cancel(&s->read_out);
    nova_io_publish_cancel(&s->write_out);
    return NOVA_STOP_SYNC;
}

static void _nn2_stream_close_cb(uv_handle_t* h) {
    NovaNet2Stream* s = (NovaNet2Stream*)h->data;
    nova_aint_store(&s->stage, NN2_CLOSED);
    /* Registry 221.1, row TBD (found during the №2054 investigation): a
     * write cancelled while queued keeps its buffer pointer in write_req
     * until uv_close finished the req above (write_cb
     * with UV_ECANCELED runs strictly before this close_cb). Drop it here,
     * where libuv no longer touches the req — the deferred half of the
     * M-boehm clear in net_tcp_write. */
    memset(&s->write_req, 0, sizeof(s->write_req));
    /* A read cancelled before this close (rule В5) left its buffer pointer:
     * a read started on the loop thread may still have landed in it. */
    s->read_ptr = NULL;
    /* Wake every parked waiter so each unwinds with "closed". */
    nova_wait_wake(&s->op_wait);
    nova_wait_wake(&s->read_wait);
    nova_wait_wake(&s->write_wait);
    /* [M-boehm-...] variant (b): libuv is done with `s` (uv_close completed —
     * no further read_cb/write_cb/connect_cb will fire). Release the
     * "existence" unit; frees now iff no read/write/connect call is
     * currently in flight (each holds its own acquire across park+wake). */
    _nn2_stream_release(s);
}

void* net_tcp_connect(const NovaNetAddr* addr, nova_int* out_err) {
    uv_loop_t* loop = nova_current_loop();
    NovaNet2Stream* s =
        (NovaNet2Stream*)nova_alloc_uncollectable(sizeof(NovaNet2Stream));
    memset(s, 0, sizeof(*s));
    nova_aint_init(&s->stage, NN2_IDLE);
    nova_aint_init(&s->refcount, 1);   /* [M-boehm-...] variant (b): existence unit */
    nova_aint_init(&s->close_release_done, 0);  /* [#456] one-shot release guard */
    s->loop = loop;
    s->handle.data = s;
    s->connect_req.data = s;

    void* result;
    /* [M-boehm-large-buffer-retention-fiber-reuse] variant (b): op-in-flight
     * unit for the WHOLE call — a scope-cancel can invoke _nn2_stream_stop_cb
     * (registered below) concurrently on another thread once `s` is
     * registered pending; without this acquire that could drive the
     * existence unit to 0 and free `s` while we are still parked / reading
     * its fields. Released exactly once at every exit via `out:`. */
    _nn2_stream_acquire(s);

    /* [221.1 №2060] The mark at entry, on every path -- see net_tcp_accept
     * for why it precedes the first `goto out` ([221.1 №2133]). */
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    int _nv_wm = nova_sched_wait_mark(scope, slot);
    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);

    int rc = uv_tcp_init(loop, &s->handle);
    if (rc != 0) { if (out_err) *out_err = rc; result = NULL; goto out; }

    if (!scope) { fprintf(stderr, "nova/net: connect outside scope\n"); abort(); }

    if (nova_abool_load(&cancel_sc->cancel_requested)) {
        if (out_err) *out_err = UV_ECANCELED;
        uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        result = NULL; goto out;
    }

    /* Publish waiter + latch BEFORE issuing the op (lost-wake-free): the
     * connect_cb may fire on the loop thread before we park. */
    nova_aint_store(&s->stage, NN2_PENDING);
    nova_io_outcome_init(&s->op_out);
    nova_wait_publish(&s->op_wait);
    nova_sched_register_pending(scope, slot, s, _nn2_stream_stop_cb);

    struct sockaddr_storage ss;
    _nn2_addr_to_ss(addr, &ss);
    rc = uv_tcp_connect(&s->connect_req, &s->handle,
                        (const struct sockaddr*)&ss, _nn2_connect_cb);
    if (rc != 0) {
        nova_sched_unregister_pending(scope, slot);
        nova_wait_retract(&s->op_wait);
        if (out_err) *out_err = rc;
        uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        result = NULL; goto out;
    }

    nova_sched_park_until(scope, slot, _nn2_stream_op_ready, s);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&s->op_wait);

    /* One outcome (rule В6): a connect that reported before the cancel
     * returns its result; a cancel that was first is applied here, by the
     * owner. */
    if (!nova_io_ready_won(&s->op_out)
        && (nova_io_cancelled(&s->op_out)
            || nova_abool_load(&cancel_sc->cancel_requested)
            || nova_aint_load(&s->stage) == NN2_CLOSED)) {
        rc = UV_ECANCELED;
    } else {
        rc = s->op_err;
    }
    if (rc != 0) {
        /* #2316: no caller will own this stream. Preserve the completion
         * error and let close_cb drop the existence reference. */
        if (out_err) *out_err = rc;
        _nn2_stream_abort(s);
        result = NULL; goto out;
    }

    nova_aint_store(&s->stage, NN2_IDLE);
    if (out_err) *out_err = 0;
    /* [M-net2stream-close-refcount-uaf] fix: from here on `s` is handed to
     * the caller as a live `TcpStream` — bump the refcount to add a SECOND,
     * independent release trigger for the Nova-level `consume` handle's own
     * eventual close (`net_tcp_close`, called by `TcpStream consume
     * @close()`/its D432 auto-`@cleanup`, exactly once — see net_tcp_close's
     * matching release below). Mirrors net_tcp_listen's identical fix for
     * `[M-nv-cancel-loop-accept-swallowed]`: without this, there is only ONE
     * unit (the "existence" unit released by `_nn2_stream_close_cb`), so an
     * internal supervised(timeout:)/(deadline:) cancellation auto-close
     * frees `s` the moment the first cancelled read/write call returns —
     * any retry loop that calls .read()/.write() again then dereferences an
     * already-freed `NovaNet2Stream*` (`_nn2_stream_acquire` incrementing a
     * freed refcount field). */
    (void)nova_aint_inc(&s->refcount);
    result = s;

out:
    _nn2_stream_release(s);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this op is written directly in the body of. The
     * op is through with its own state (the release above): the CANCEL
     * ends the body here, as the post-wake check of a sleep ends it. */
    if (!result) {
        if (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested)) nova_sched_note_set();
        else nova_sched_wait_interrupt_note(scope, slot, _nv_wm);
    }
    return result;
}

/* alloc_cb: hand libuv the CALLER's buffer slice (zero-copy read). */
static void _nn2_read_alloc_cb(uv_handle_t* h, size_t suggested, uv_buf_t* buf) {
    (void)suggested;
    NovaNet2Stream* s = (NovaNet2Stream*)h->data;
    buf->base = (char*)s->read_ptr;
    buf->len  = (unsigned long)s->read_cap;
}

static void _nn2_read_cb(uv_stream_t* stream, ssize_t nread,
                         const uv_buf_t* buf) {
    (void)buf;
    NovaNet2Stream* s = (NovaNet2Stream*)stream->data;
    if (nread == 0) return;  /* EAGAIN: no data yet — stay parked */
    uv_read_stop(stream);
    if (nread == UV_EOF) {
        s->read_n   = 0;
        s->read_eof = 1;
        s->read_err = 0;
    } else if (nread < 0) {
        s->read_n   = 0;
        s->read_err = (int)nread;
    } else {
        s->read_n   = nread;   /* data already in the caller's buffer */
        s->read_err = 0;
    }
    (void)nova_io_publish_ready(&s->read_out);
    nova_wait_wake(&s->read_wait);
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: issue uv_read_start on the
 * handle's owning thread. Same-thread path (the overwhelming common case)
 * is a direct call with rc handled synchronously by the caller, byte-for-
 * byte like the pre-fix code — NO latch/wake here (see the accept-fix
 * comment above for why a same-thread reentrant wake is a real bug, not
 * just theoretical: it raced this exact fiber's own not-yet-parked
 * park-state and was caught by split_test.nv stress). The deferred
 * (cross-thread) wrapper below is the only place that publishes read_done +
 * wakes, and only because in that case the call runs on a different thread
 * than the parked caller. */
static void _nn2_read_start_raw(NovaNet2Stream* s, int* out_rc) {
    *out_rc = uv_read_start((uv_stream_t*)&s->handle, _nn2_read_alloc_cb, _nn2_read_cb);
}

static void _nn2_do_read_start_deferred(void* argp) {
    NovaNet2Stream* s = (NovaNet2Stream*)argp;
    if (nova_aint_load(&s->stage) >= NN2_CLOSING || nova_io_cancelled(&s->read_out)) {
        return;   /* the waiter is gone or leaving: nothing to start */
    }
    int rc;
    _nn2_read_start_raw(s, &rc);
    if (rc != 0) {
        s->read_n   = 0;
        s->read_err = rc;
        (void)nova_io_publish_ready(&s->read_out);
        nova_wait_wake(&s->read_wait);
    }
}

nova_int net_tcp_read(void* sv, uint8_t* buf, nova_int cap) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    nova_int result;
    /* [M-boehm-large-buffer-retention-fiber-reuse] variant (b): op-in-flight
     * unit for the WHOLE call (covers the park + every post-park read of `s`
     * below) — a concurrent net_tcp_close()/scope-cancel from a DIFFERENT
     * fiber (the supported "close from elsewhere to unblock a parked read"
     * pattern) must not free `s` while we are still using it. Released
     * exactly once at every exit via `out:`. */
    _nn2_stream_acquire(s);

    /* [221.1 №2060] The mark at entry, on every path -- see net_tcp_accept
     * for why it precedes the first `goto out` ([221.1 №2133]). */
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    int _nv_wm = nova_sched_wait_mark(scope, slot);
    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);

    int32_t st = nova_aint_load(&s->stage);
    if (st >= NN2_CLOSING) {
        /* #1862: preserve an active cancellation, but a later operation
         * in a live scope cannot retry a terminal stream as EINTR. */
        result = (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested))
              || nova_sched_wait_interrupted(scope, slot, _nv_wm)
              ? UV_ECANCELED : UV_ENOTCONN;
        goto out;
    }
    if (cap <= 0) { result = 0; goto out; }

    if (!scope) { fprintf(stderr, "nova/net: read outside scope\n"); abort(); }

    if (nova_abool_load(&cancel_sc->cancel_requested) || nova_sched_wait_interrupted(scope, slot, _nv_wm)) { result = UV_ECANCELED; goto out; }

    /* Publish waiter + buffer + latch BEFORE uv_read_start (lost-wake-free).
     * NOTE: no stage transition here — read and write halves run full-duplex
     * concurrently on the same handle (independent scopes + latches); stage is
     * only IDLE/CLOSING/CLOSED for streams after connect. */
    s->read_ptr = buf;
    s->read_cap = cap;
    s->read_n   = 0;
    s->read_eof = 0;
    s->read_err = 0;
    nova_io_outcome_init(&s->read_out);
    nova_wait_publish(&s->read_wait);
    nova_sched_register_pending(scope, slot, s, _nn2_stream_stop_cb);

    if (nova_current_loop() == s->loop) {
        /* Common case: direct call, exactly like the pre-fix code. */
        int rc;
        _nn2_read_start_raw(s, &rc);
        if (rc != 0) {
            nova_sched_unregister_pending(scope, slot);
            nova_wait_retract(&s->read_wait);
            result = rc; goto out;
        }
    } else {
        /* Genuine cross-thread case: marshal to s->loop's thread. */
        nova_loop_defer_call(s->loop, _nn2_do_read_start_deferred, s);
    }

    nova_sched_park_until(scope, slot, _nn2_stream_read_ready, s);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&s->read_wait);

    /* [M-boehm-large-buffer-retention-fiber-reuse]: the read is complete and
     * the bytes are already in the caller's buffer. `s` is an uncollectable
     * (permanently GC-scanned) stream that is never freed, so leaving
     * `s->read_ptr` pointing at the caller's []u8 backing ROOTS that buffer
     * forever — a real leak that grows ∝ buffer size per connection. Drop the
     * reference now that libuv is done with it (the next read re-sets it). */
    /* One outcome (rule В6): data published before the cancel -- or before
     * the deadline of the block this read is written in -- is returned. A
     * cancel that was first is applied here, by the owner; `read_ptr` then
     * stays until the close callback (see _nn2_do_read_start_deferred). */
    if (!nova_io_ready_won(&s->read_out)) {
        if (nova_io_cancelled(&s->read_out)) _nn2_stream_abort(s);
        if (nova_io_cancelled(&s->read_out)
            || nova_abool_load(&cancel_sc->cancel_requested)
            || nova_sched_wait_interrupted(scope, slot, _nv_wm)
            || nova_aint_load(&s->stage) >= NN2_CLOSING) { result = UV_ECANCELED; goto out; }
    }
    s->read_ptr = NULL;

    if (s->read_err != 0) { result = s->read_err; goto out; }
    if (s->read_eof)      { result = 0; goto out; }   /* clean EOF: 0 bytes */
    result = s->read_n;

out:
    _nn2_stream_release(s);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this op is written directly in the body of. The
     * op is through with its own state (the release above): the CANCEL
     * ends the body here, as the post-wake check of a sleep ends it. */
    if (result == UV_ECANCELED) {
        if (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested)) nova_sched_note_set();
        else nova_sched_wait_interrupt_note(scope, slot, _nv_wm);
    }
    return result;
}

static void _nn2_write_cb(uv_write_t* req, int status) {
    NovaNet2Stream* s = (NovaNet2Stream*)req->data;
    s->write_err = status;
    (void)nova_io_publish_ready(&s->write_out);
    nova_wait_wake(&s->write_wait);
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: issue uv_write on the
 * handle's owning thread. Same-thread path: direct call, rc handled
 * synchronously by the caller — NO latch/wake (see the read-fix comment for
 * why this matters: a same-thread reentrant wake here would race THIS
 * fiber's own not-yet-parked park-state). `ctx` for the deferred path is
 * the stream's own write_ictx, not a stack local: a cancelled write returns
 * before the deferred job runs. */
static void _nn2_write_issue_raw(Nn2WriteIssueCtx* ctx, int* out_rc) {
    NovaNet2Stream* s = ctx->s;
    *out_rc = uv_write(&s->write_req, (uv_stream_t*)&s->handle, &ctx->ubuf, 1,
                       _nn2_write_cb);
}

static void _nn2_do_write_issue_deferred(void* argp) {
    Nn2WriteIssueCtx* ctx = (Nn2WriteIssueCtx*)argp;
    NovaNet2Stream* s = ctx->s;
    if (nova_aint_load(&s->stage) >= NN2_CLOSING || nova_io_cancelled(&s->write_out)) {
        return;   /* the waiter is gone or leaving: nothing to issue */
    }
    int rc;
    _nn2_write_issue_raw(ctx, &rc);
    if (rc != 0) {
        s->write_err = rc;
        (void)nova_io_publish_ready(&s->write_out);
        nova_wait_wake(&s->write_wait);
    }
}

nova_int net_tcp_write(void* sv, const uint8_t* buf, nova_int len) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    nova_int result;
    /* [M-boehm-large-buffer-retention-fiber-reuse] variant (b): op-in-flight
     * unit for the WHOLE call — same rationale as net_tcp_read above.
     * Released exactly once at every exit via `out:`. */
    _nn2_stream_acquire(s);

    /* [221.1 №2060] The mark at entry, on every path -- see net_tcp_accept
     * for why it precedes the first `goto out` ([221.1 №2133]). */
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    int _nv_wm = nova_sched_wait_mark(scope, slot);
    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);

    int32_t st = nova_aint_load(&s->stage);
    if (st >= NN2_CLOSING) {
        /* #1862: preserve an active cancellation, but a later operation
         * in a live scope cannot retry a terminal stream as EINTR. */
        result = (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested))
              || nova_sched_wait_interrupted(scope, slot, _nv_wm)
              ? UV_ECANCELED : UV_ENOTCONN;
        goto out;
    }
    if (len == 0) { result = 0; goto out; }

    if (!scope) { fprintf(stderr, "nova/net: write outside scope\n"); abort(); }

    if (nova_abool_load(&cancel_sc->cancel_requested) || nova_sched_wait_interrupted(scope, slot, _nv_wm)) { result = UV_ECANCELED; goto out; }

    /* Zero-copy: uv_write points straight at the caller's []u8 memory, which the
     * Nova caller keeps alive on its fiber stack across this parked call.
     * Publish waiter + latch BEFORE uv_write (lost-wake-free); no stage
     * transition (full-duplex with a concurrent read, see read comment). */
    uv_buf_t ubuf = uv_buf_init((char*)(uintptr_t)buf, (unsigned int)len);
    s->write_req.data = s;
    s->write_n   = len;
    s->write_err = 0;
    nova_io_outcome_init(&s->write_out);
    nova_wait_publish(&s->write_wait);
    nova_sched_register_pending(scope, slot, s, _nn2_stream_stop_cb);

    if (nova_current_loop() == s->loop) {
        /* Common case: direct call, exactly like the pre-fix code. */
        Nn2WriteIssueCtx wctx = { s, ubuf };
        int rc;
        _nn2_write_issue_raw(&wctx, &rc);
        if (rc != 0) {
            nova_sched_unregister_pending(scope, slot);
            nova_wait_retract(&s->write_wait);
            result = rc; goto out;
        }
    } else {
        /* Genuine cross-thread case: `wctx` is a local of THIS function call
         * (not the else-block) — its storage lives until net_tcp_write
         * returns, which only happens after the unconditional park below, so
         * the deferred job always sees a live pointer. */
        s->write_ictx.s = s;
        s->write_ictx.ubuf = ubuf;
        nova_loop_defer_call(s->loop, _nn2_do_write_issue_deferred, &s->write_ictx);
    }

    nova_sched_park_until(scope, slot, _nn2_stream_write_ready, s);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&s->write_wait);

    /* [M-boehm-large-buffer-retention-fiber-reuse]: uv_write copied the
     * caller's buffer pointer into s->write_req.bufsml[]. The write is now
     * complete (write_cb has fired) so libuv no longer needs the req, but the
     * stale pointer would keep the caller's []u8 alive forever via the
     * uncollectable, never-freed `s`. Clear the whole req (re-inited on the
     * next write) to release it.
     *
     * Registry 221.1, row TBD (see _nn2_stream_close_cb): ONLY when
     * write_cb really fired. The park above
     * also returns when a scope cancel drove the stream to CLOSING
     * (`_nn2_stream_stop_cb`, `_nn2_stream_write_ready` treats >= CLOSING as
     * completion) — with the req STILL LINKED in libuv's write_queue: the
     * deferred uv_close finishes it later. Zeroing it here from the woken
     * fiber's thread (which may not even be the loop's owner) nulls its
     * queue links, `data` and `cb` under libuv's feet. Measured: SIGSEGV in
     * uv__write_callbacks / `_nn2_write_cb` (carrier
     * spec_tests/conformance/standalone/m2211_2054_cancel_stalled_write.nv),
     * and a parked joiner that never wakes when the corrupted close never
     * reaches close_cb. The stale buffer pointer is dropped in
     * `_nn2_stream_close_cb` instead, once libuv is done with the handle. */
    /* One outcome (rule В6): a write that reported before the cancel is
     * returned as written. A cancel that was first is applied here, by the
     * owner; the req stays linked for libuv to finish (close_cb drops it). */
    if (!nova_io_ready_won(&s->write_out)) {
        if (nova_io_cancelled(&s->write_out)) _nn2_stream_abort(s);
        if (nova_io_cancelled(&s->write_out)
            || nova_abool_load(&cancel_sc->cancel_requested)
            || nova_sched_wait_interrupted(scope, slot, _nv_wm)
            || nova_aint_load(&s->stage) >= NN2_CLOSING) { result = UV_ECANCELED; goto out; }
    }
    if (nova_io_ready(&s->write_out)) {
        memset(&s->write_req, 0, sizeof(s->write_req));
    }

    if (s->write_err != 0) { result = s->write_err; goto out; }
    result = s->write_n;

out:
    _nn2_stream_release(s);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this op is written directly in the body of. The
     * op is through with its own state (the release above): the CANCEL
     * ends the body here, as the post-wake check of a sleep ends it. */
    if (result == UV_ECANCELED) {
        if (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested)) nova_sched_note_set();
        else nova_sched_wait_interrupt_note(scope, slot, _nv_wm);
    }
    return result;
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: uv_shutdown is fire-and-
 * forget here (close_cb NULL, no park) — a cross-thread call would race the
 * owning loop's own uv_run same as read/write/accept. Unlike those, this
 * function does not park, so it cannot safely wait for the (possibly
 * deferred) issue to publish a real return code without introducing a new
 * blocking point; we accept a best-effort `0` on the cross-thread path —
 * callers of shutdown() do not depend on this rc for correctness (half-close
 * is already advisory).
 *
 * [M-boehm-large-buffer-retention-fiber-reuse] variant (b): `s` is no longer
 * "safe to touch whenever this job runs" for free — it is only alive while
 * refcount > 0. Since net_tcp_shutdown() does NOT park (its own frame
 * returns to the caller before this job necessarily runs — mn-conventions
 * §9 class: a pointer crossing a thread/queue boundary needs the crossing
 * itself covered by a lifetime unit, not by the issuing frame's stack,
 * which may already be gone), net_tcp_shutdown() acquires ONE unit before
 * queuing and THIS job releases it after touching `s` — mirroring the
 * park-based ops' acquire/release but shifted to bracket the deferred call
 * itself rather than net_tcp_shutdown()'s (already-returned) frame. */
static void _nn2_do_shutdown_issue(void* argp) {
    NovaNet2Stream* s = (NovaNet2Stream*)argp;
    uv_shutdown(&s->shutdown_req, (uv_stream_t*)&s->handle, NULL);
    _nn2_stream_release(s);
}

nova_int net_tcp_shutdown(void* sv) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    s->shutdown_req.data = s;
    if (nova_current_loop() == s->loop) {
        return uv_shutdown(&s->shutdown_req, (uv_stream_t*)&s->handle, NULL);
    }
    _nn2_stream_acquire(s);   /* released by _nn2_do_shutdown_issue itself */
    nova_loop_defer_call(s->loop, _nn2_do_shutdown_issue, s);
    return 0;
}

uint16_t net_tcp_local_port(void* sv) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    if (uv_tcp_getsockname(&s->handle, (struct sockaddr*)&ss, &n) != 0) return 0;
    if (ss.ss_family == AF_INET)  return ntohs(((struct sockaddr_in*)&ss)->sin_port);
    if (ss.ss_family == AF_INET6) return ntohs(((struct sockaddr_in6*)&ss)->sin6_port);
    return 0;
}

uint16_t net_tcp_peer_port(void* sv) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    if (uv_tcp_getpeername(&s->handle, (struct sockaddr*)&ss, &n) != 0) return 0;
    if (ss.ss_family == AF_INET)  return ntohs(((struct sockaddr_in*)&ss)->sin_port);
    if (ss.ss_family == AF_INET6) return ntohs(((struct sockaddr_in6*)&ss)->sin6_port);
    return 0;
}

void net_tcp_local_addr(void* sv, NovaNetAddr* out) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    memset(&ss, 0, sizeof(ss));
    uv_tcp_getsockname(&s->handle, (struct sockaddr*)&ss, &n);
    _nn2_addr_from_ss(&ss, out);
}

void net_tcp_peer_addr(void* sv, NovaNetAddr* out) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    memset(&ss, 0, sizeof(ss));
    uv_tcp_getpeername(&s->handle, (struct sockaddr*)&ss, &n);
    _nn2_addr_from_ss(&ss, out);
}

void net_tcp_set_nodelay(void* sv, nova_bool on) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    uv_tcp_nodelay(&s->handle, on ? 1 : 0);
}

void net_tcp_set_keepalive(void* sv, nova_bool on) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    uv_tcp_keepalive(&s->handle, on ? 1 : 0, 60);
}

void net_tcp_mark_split(void* sv) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    __atomic_store_n(&s->split_refcount, 2, __ATOMIC_RELEASE);
}

/* ── Graceful close (owner loop only) ─────────────────────────────────
 *
 * closesocket with unread inbound data makes Windows send RST, and that
 * RST aborts the outbound path: an already-written (even acknowledged)
 * response can still be destroyed before the peer delivers it. Sequence:
 * uv_shutdown (FIN flushes the outbound queue) -> drain inbound to EOF
 * (bounded: idle timer + total cap) -> uv_close. With no unread inbound
 * bytes the release is a clean FIN close and TCP guarantees delivery of
 * everything we sent. */
/* ── Graceful-close drain: separate drain context ─────────────────────
 *
 * NovaDrainCtx owns the drain uv_timer_t. libuv may still touch a handle
 * while unwinding the endgame pass that runs its close callback, so each
 * close callback frees ONLY the allocation its own handle lives in (the
 * documented libuv contract) and the stream is kept alive by an extra
 * reference until the timer's close callback releases it. EOF, the idle
 * timer, a drained-cap overflow and a failed uv_read_start all funnel
 * into the same single-shot finish. */
typedef struct NovaDrainCtx {
    uv_timer_t      timer;
    NovaNet2Stream* s;
    char            buf[1024];
    uint64_t        left;          /* bytes still allowed to drain */
    int             finished;      /* EOF and the idle timer can race */
} NovaDrainCtx;

static void _nn2_drain_timer_close_cb(uv_handle_t* h) {
    /* The timer's own endgame is complete: its wrapper allocation may go,
     * and the stream reference it held goes home. The stream handle is
     * already fully closed by now (either its close callback ran earlier
     * without freeing, because this reference was outstanding, or it runs
     * after this and simply does not reach zero itself). */
    NovaDrainCtx* d = (NovaDrainCtx*)h->data;
    _nn2_stream_release(d->s);   /* may free the stream -- read d first */
    nova_free_uncollectable(d);
}

static void _nn2_drain_finish(NovaDrainCtx* d) {
    if (d->finished) return;  /* EOF and the idle timer can race */
    d->finished = 1;
    uv_timer_stop(&d->timer);
    uv_close((uv_handle_t*)&d->timer, _nn2_drain_timer_close_cb);
    /* The drain pointed the stream's handle.data at this context so the
     * drain read callbacks could find it; _nn2_stream_close_cb reads
     * h->data as NovaNet2Stream*. Restore it BEFORE the stream close is
     * queued, whatever order the endgame processes the two handles in. */
    d->s->handle.data = d->s;
    if (!uv_is_closing((uv_handle_t*)&d->s->handle)) {
        uv_close((uv_handle_t*)&d->s->handle, _nn2_stream_close_cb);
    }
}

static void _nn2_drain_timer_cb(uv_timer_t* t) {
    /* Peer went idle without closing its side -- stop waiting and release
     * with whatever the kernel decides; the outbound data has been flushed
     * (our FIN preceded this), so any residual RST lands after delivery. */
    NovaDrainCtx* d = (NovaDrainCtx*)t->data;
    uv_read_stop((uv_stream_t*)&d->s->handle);
    _nn2_drain_finish(d);
}

static void _nn2_drain_alloc(uv_handle_t* h, size_t suggested,
                             uv_buf_t* buf) {
    (void)suggested;
    NovaDrainCtx* d = (NovaDrainCtx*)h->data;
    buf->base = d->buf;
    buf->len = sizeof d->buf;
}

static void _nn2_drain_read_cb(uv_stream_t* st, ssize_t nread,
                               const uv_buf_t* buf) {
    (void)buf;
    NovaDrainCtx* d = (NovaDrainCtx*)st->data;
    if (nread < 0 || (uint64_t)nread >= d->left) {
        /* EOF (peer saw our FIN and closed), an error, or the total cap --
         * all end the drain. */
        uv_read_stop(st);
        _nn2_drain_finish(d);
        return;
    }
    d->left -= (uint64_t)nread;
    /* nread == 0: no data right now, keep the read armed until EOF. */
}

static void _nn2_stream_close_after_shutdown(uv_shutdown_t* req, int status) {
    NovaNet2Stream* s = (NovaNet2Stream*)req->data;
    if (status != 0 || uv_is_closing((uv_handle_t*)&s->handle)) {
        /* Shutdown itself failed (already half-closed, disconnected):
         * closing is still the only valid teardown, and no drain context
         * exists yet -- release straight away. */
        if (!uv_is_closing((uv_handle_t*)&s->handle)) {
            uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        }
        return;
    }
    /* Drain inbound to EOF so the handle releases without unread data (no
     * RST). An in-flight parked user read would make uv_read_start fail --
     * then fall back to closing right away, as before this fix. */
    NovaDrainCtx* d = (NovaDrainCtx*)nova_alloc_uncollectable(sizeof *d);
    if (!d) {
        if (!uv_is_closing((uv_handle_t*)&s->handle)) {
            uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        }
        return;
    }
    d->s = s;
    d->left = 1u << 20;  /* 1 MiB total cap */
    d->finished = 0;
    d->timer.data = d;
    s->drain_ctx = d;
    if (uv_timer_init(s->loop, &d->timer) != 0) {
        /* No timer resource created -- finish without the drain wait;
         * the (unused) context goes back and nothing else was created. */
        s->drain_ctx = NULL;
        nova_free_uncollectable(d);
        if (!uv_is_closing((uv_handle_t*)&s->handle)) {
            uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        }
        return;
    }
    /* Hold the stream until the timer's close callback released it (see
     * _nn2_drain_timer_close_cb). */
    _nn2_stream_acquire(s);
    if (nova_timer_start_rel(&d->timer, _nn2_drain_timer_cb, 300) != 0) {
        /* Armed nothing: tear down the created timer (its close callback
         * frees the context and releases the held reference) and finish
         * the close without waiting for EOF. */
        uv_close((uv_handle_t*)&d->timer, _nn2_drain_timer_close_cb);
        if (!uv_is_closing((uv_handle_t*)&s->handle)) {
            uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        }
        return;
    }
    s->handle.data = d;  /* drain read callbacks route to the context */
    if (uv_read_start((uv_stream_t*)&s->handle,
                      _nn2_drain_alloc,
                      _nn2_drain_read_cb) != 0) {
        s->handle.data = s;
        uv_close((uv_handle_t*)&d->timer, _nn2_drain_timer_close_cb);
        if (!uv_is_closing((uv_handle_t*)&s->handle)) {
            uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
        }
    }
}

static void _nn2_stream_graceful_close_issue(void* argp) {
    NovaNet2Stream* s = (NovaNet2Stream*)argp;
    s->close_shutdown_req.data = s;
    int rc = uv_shutdown(&s->close_shutdown_req, (uv_stream_t*)&s->handle,
                         _nn2_stream_close_after_shutdown);
    if (rc != 0 && !uv_is_closing((uv_handle_t*)&s->handle)) {
        uv_close((uv_handle_t*)&s->handle, _nn2_stream_close_cb);
    }
}

void net_tcp_close(void* sv) {
    NovaNet2Stream* s = (NovaNet2Stream*)sv;
    /* Split streams: only the last half actually closes the handle. Each
     * half's own `consume @close()` (std/src/net/tcp.nv TcpReadHalf/
     * TcpWriteHalf) calls this exactly once, but only ONE extra "user owns
     * me" unit was ever acquired (once, at net_tcp_connect/net_tcp_accept
     * success — splitting a stream does not re-acquire); the release below
     * is placed AFTER this gate so it fires exactly once too, when the
     * LAST half actually proceeds past it — never on the early return of
     * the first half to close. */
    if (__atomic_load_n(&s->split_refcount, __ATOMIC_ACQUIRE) > 0) {
        int32_t left = __atomic_sub_fetch(&s->split_refcount, 1, __ATOMIC_ACQ_REL);
        if (left > 0) return;
    }
    int32_t expected = NN2_IDLE;
    nova_bool _nv456_won_cas = __atomic_compare_exchange_n((volatile int32_t*)&s->stage,
            &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
    if (_nv456_won_cas) {
        nova_loop_defer_call(s->loop, _nn2_stream_graceful_close_issue, s);
    }
    /* [M-net2stream-close-refcount-uaf] fix: release the Nova-level "user
     * owns me" unit acquired once at net_tcp_connect/net_tcp_accept success
     * — regardless of whether THIS call won the CAS above (ordinary
     * user-driven close) or the stream was already cancelled/closed
     * internally by `_nn2_stream_stop_cb` (the CAS lost the race, an
     * internal supervised(timeout:)/(deadline:) auto-close already fired
     * it). `TcpStream consume @close()`/its D432 auto-`@cleanup` (or, for a
     * split stream, whichever half's close() drives split_refcount to 0
     * above) is INTENDED to call this exactly once per underlying stream
     * — mirrors net_listener_close's identical release. See
     * net_tcp_connect's matching `nova_aint_inc` for the full root-cause
     * note (same UAF class as the already-fixed
     * `[M-nv-cancel-loop-accept-swallowed]` on TcpListener).
     *
     * [#456] one-shot guard, ADDED: "exactly once" above is an intent, not
     * an enforced invariant — `net_tcp_close` (this C function) can be
     * reached MORE than once per split half. Proven root cause: the
     * `spawn consume a, b { … }` / `detach consume a, b { … }` desugar
     * (parser `parse_spawn_detach_consume_multivar`, D415 §4) wraps each
     * captured half in a `Stmt::ConsumeScope` with `re_consume` hardcoded
     * `false` ("spawn-form has its own rules, move-out tracking was not
     * introduced" — see parser/mod.rs comment at the call site) — so the
     * auto-`@cleanup` at fiber-body-exit fires UNCONDITIONALLY even when
     * the body already explicitly called `.close()` on that half earlier
     * (a legitimate, existing pattern — see `examples/_wip/
     * http_proxy_chain/main.nv`'s `pipe_bidirectional`/`pump`). Each
     * split half then drives 2 calls into this function instead of 1 (4
     * per underlying stream instead of 2): the first of the pair still
     * early-returns via `split_refcount`/loses the `stage` CAS exactly as
     * before, but with the OLD unconditional release below, EVERY such
     * redundant call still executed `_nn2_stream_release(s)` — an extra
     * release past the ONE unit this function is entitled to, freeing `s`
     * (and its embedded `uv_tcp_t handle`, first member) while the real,
     * already-deferred `uv_close` for it is still in flight. libuv's
     * endgame dispatcher later dereferences that freed memory's `->type`
     * field and hits `default: assert(0)` (`libuv/src/win/core.c:694`).
     * This is NOT a data race — reproduces identically under
     * `NOVA_MAXPROCS=1` — and is a DIFFERENT class from №390 (escape
     * analysis / stack-lifetime): here the compiler-emitted call count
     * itself is wrong. The proper fix belongs in the `spawn`/`detach
     * consume`-multivar desugar's linear tracking (parser + checker); this
     * runtime-side guard is the narrow, defensive fix — make the ONE
     * legitimate release idempotent against ANY number of extra calls,
     * gated independently of `split_refcount`/`stage` (both already
     * saturated by the time a redundant call arrives, so neither can tell
     * "the" real call apart from a redundant one). Mirrors the equivalent
     * guard added to `net_listener_close` below for the same class. */
    {
        int32_t expected_rd = 0;
        if (nova_aint_cas(&s->close_release_done, &expected_rd, 1)) {
            _nn2_stream_release(s);
        }
    }
}

/* ═══════════════════════════════════════════════════════════════════════════
 * UDP
 * ═══════════════════════════════════════════════════════════════════════════ */

typedef struct NovaNet2Udp {
    uv_udp_t        handle;        /* must be first */
    uv_loop_t*      loop;
    nova_atomic_int stage;
    nova_atomic_int refcount;      /* [M-boehm-...] variant (b), see below */

    /* recv path */
    NovaIoWaitNode recv_wait;   /* the parked fiber (wait rule В2: woken by pointer) */
    uint8_t*        recv_ptr;      /* caller's buffer (zero-copy) */
    nova_int        recv_cap;
    nova_int        recv_n;
    int             recv_err;
    struct sockaddr_storage recv_sender;
    int             recv_sender_valid;
    NovaIoOutcome    recv_out;    /* one word: READY / CANCELLED, and which was first */

    /* send path */
    uv_udp_send_t   send_req;
    NovaIoWaitNode send_wait;   /* the parked fiber (wait rule В2: woken by pointer) */
    int             send_err;
    nova_atomic_int send_done;     /* completion latch */
} NovaNet2Udp;

/* [M-boehm-...] variant (b): same refcount protocol as stream/listener above. */
static inline void _nn2_udp_acquire(NovaNet2Udp* sock) {
    (void)nova_aint_inc(&sock->refcount);
}
static inline void _nn2_udp_release(NovaNet2Udp* sock) {
    if (nova_aint_fetch_sub_release(&sock->refcount) == 1) {
        nova_thread_fence_acquire();
        nova_free_uncollectable(sock);
    }
}

static void         _nn2_udp_close_cb(uv_handle_t* h);
static NovaStopMode _nn2_udp_stop_cb(void* handle);

static nova_bool _nn2_udp_recv_ready(void* ctx) {
    NovaNet2Udp* sock = (NovaNet2Udp*)ctx;
    return nova_io_settled(&sock->recv_out)
        || nova_aint_load(&sock->stage) >= NN2_CLOSING;
}
static nova_bool _nn2_udp_send_ready(void* ctx) {
    NovaNet2Udp* sock = (NovaNet2Udp*)ctx;
    return nova_aint_load(&sock->send_done) != 0
        || nova_aint_load(&sock->stage) >= NN2_CLOSING;
}

void* net_udp_bind(const NovaNetAddr* addr, nova_int* out_err) {
    uv_loop_t* loop = nova_current_loop();
    NovaNet2Udp* sock = (NovaNet2Udp*)nova_alloc_uncollectable(sizeof(NovaNet2Udp));
    memset(sock, 0, sizeof(*sock));
    nova_aint_init(&sock->stage, NN2_IDLE);
    nova_aint_init(&sock->refcount, 1);   /* [M-boehm-...] variant (b): existence unit */
    sock->loop = loop;
    sock->handle.data = sock;

    int rc = uv_udp_init(loop, &sock->handle);
    if (rc != 0) { if (out_err) *out_err = rc; return NULL; }

    struct sockaddr_storage ss;
    _nn2_addr_to_ss(addr, &ss);
    rc = uv_udp_bind(&sock->handle, (const struct sockaddr*)&ss, 0);
    if (rc != 0) {
        if (out_err) *out_err = rc;
        uv_close((uv_handle_t*)&sock->handle, _nn2_udp_close_cb);
        return NULL;
    }
    if (out_err) *out_err = 0;
    return sock;
}

static void _nn2_udp_send_cb(uv_udp_send_t* req, int status) {
    NovaNet2Udp* sock = (NovaNet2Udp*)req->data;
    sock->send_err = status;
    nova_aint_store(&sock->send_done, 1);  /* latch → wake */
    nova_wait_wake(&sock->send_wait);
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: issue uv_udp_send on the
 * socket's owning thread. Same-thread path: direct call, rc handled
 * synchronously — NO latch/wake (see the TCP read-fix comment for why: a
 * same-thread reentrant wake races THIS fiber's own not-yet-parked
 * park-state). Deferred wrapper below is cross-thread-only. */
typedef struct {
    NovaNet2Udp*            sock;
    uv_buf_t                ubuf;
    struct sockaddr_storage ss;
} Nn2UdpSendIssueCtx;

static void _nn2_udp_send_issue_raw(Nn2UdpSendIssueCtx* ctx, int* out_rc) {
    NovaNet2Udp* sock = ctx->sock;
    *out_rc = uv_udp_send(&sock->send_req, &sock->handle, &ctx->ubuf, 1,
                          (const struct sockaddr*)&ctx->ss, _nn2_udp_send_cb);
}

static void _nn2_do_udp_send_issue_deferred(void* argp) {
    Nn2UdpSendIssueCtx* ctx = (Nn2UdpSendIssueCtx*)argp;
    NovaNet2Udp* sock = ctx->sock;
    int rc;
    _nn2_udp_send_issue_raw(ctx, &rc);
    if (rc != 0) {
        sock->send_err = rc;
        nova_aint_store(&sock->send_done, 1);
        nova_wait_wake(&sock->send_wait);
    }
}

nova_int net_udp_send_to(void* sockv, const uint8_t* buf, nova_int len,
                             const NovaNetAddr* addr) {
    NovaNet2Udp* sock = (NovaNet2Udp*)sockv;
    nova_int result;
    /* [M-boehm-large-buffer-retention-fiber-reuse] variant (b): op-in-flight
     * unit for the WHOLE call — same rationale as the TCP ops above (a
     * concurrent net_udp_close() from another fiber must not free `sock`
     * while this call is parked / reading its fields). Released exactly
     * once at every exit via `out:`. */
    _nn2_udp_acquire(sock);

    if (len == 0) { result = 0; goto out; }

    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { fprintf(stderr, "nova/net: send_to outside scope\n"); abort(); }

    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);
    if (nova_abool_load(&cancel_sc->cancel_requested)) { result = UV_ECANCELED; goto out; }

    /* Zero-copy: send straight from the caller's []u8. Publish waiter + latch
     * BEFORE uv_udp_send (lost-wake-free: this exact gap timed out ~3/10). */
    uv_buf_t ubuf = uv_buf_init((char*)(uintptr_t)buf, (unsigned int)len);
    struct sockaddr_storage ss;
    _nn2_addr_to_ss(addr, &ss);
    sock->send_req.data = sock;
    sock->send_err = 0;
    nova_aint_store(&sock->send_done, 0);
    nova_wait_publish(&sock->send_wait);

    Nn2UdpSendIssueCtx sctx;
    sctx.sock = sock;
    sctx.ubuf = ubuf;
    sctx.ss   = ss;

    if (nova_current_loop() == sock->loop) {
        int rc;
        _nn2_udp_send_issue_raw(&sctx, &rc);
        if (rc != 0) { nova_wait_retract(&sock->send_wait); result = rc; goto out; }
    } else {
        nova_loop_defer_call(sock->loop, _nn2_do_udp_send_issue_deferred, &sctx);
    }

    nova_sched_park_until(scope, slot, _nn2_udp_send_ready, sock);
    nova_wait_retract(&sock->send_wait);

    if (sock->send_err != 0) { result = sock->send_err; goto out; }
    result = len;

out:
    _nn2_udp_release(sock);
    return result;
}

static void _nn2_udp_alloc_cb(uv_handle_t* h, size_t suggested, uv_buf_t* buf) {
    (void)suggested;
    NovaNet2Udp* sock = (NovaNet2Udp*)h->data;
    buf->base = (char*)sock->recv_ptr;
    buf->len  = (unsigned long)sock->recv_cap;
}

static void _nn2_udp_recv_cb(uv_udp_t* handle, ssize_t nread,
                             const uv_buf_t* buf, const struct sockaddr* sender,
                             unsigned int flags) {
    (void)buf; (void)flags;
    NovaNet2Udp* sock = (NovaNet2Udp*)handle->data;
    if (nread == 0 && sender == NULL) return;  /* empty datagram / EAGAIN */
    uv_udp_recv_stop(handle);
    if (nread < 0) {
        sock->recv_n   = 0;
        sock->recv_err = (int)nread;
    } else {
        sock->recv_n   = nread;   /* data already in caller's buffer */
        sock->recv_err = 0;
        if (sender) {
            memcpy(&sock->recv_sender, sender, sizeof(struct sockaddr_storage));
            sock->recv_sender_valid = 1;
        }
    }
    (void)nova_io_publish_ready(&sock->recv_out);
    nova_wait_wake(&sock->recv_wait);
}

/* The one site that applies a cancel to a UDP socket -- run by the owner of
 * the cancelled recv after its wake (rule В5). */
static void _nn2_udp_cancel_apply(NovaNet2Udp* sock) {
    int32_t expected = NN2_PENDING;
    if (__atomic_compare_exchange_n((volatile int32_t*)&sock->stage,
            &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_loop_defer_close(sock->loop, (uv_handle_t*)&sock->handle,
                              _nn2_udp_close_cb);
    }
}

/* Cancel is a flag (rule В5): publish it, nothing else. The cancel walk
 * readies the parked fiber; the owner applies the cancel above. */
static NovaStopMode _nn2_udp_stop_cb(void* handle) {
    nova_io_publish_cancel(&((NovaNet2Udp*)handle)->recv_out);
    return NOVA_STOP_SYNC;
}

static void _nn2_udp_close_cb(uv_handle_t* h) {
    NovaNet2Udp* sock = (NovaNet2Udp*)h->data;
    nova_aint_store(&sock->stage, NN2_CLOSED);
    sock->recv_ptr = NULL;   /* a recv cancelled before this close may have started */
    nova_wait_wake(&sock->recv_wait);
    /* [M-boehm-...] variant (b): libuv is done with `sock`. Release the
     * "existence" unit; frees now iff no send/recv call is currently in
     * flight (each holds its own acquire across park+wake). */
    _nn2_udp_release(sock);
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: issue uv_udp_recv_start on
 * the socket's owning thread (mirrors TCP read's split above: same-thread =
 * direct call, no latch/wake; deferred wrapper is cross-thread-only). */
static void _nn2_udp_recv_start_raw(NovaNet2Udp* sock, int* out_rc) {
    *out_rc = uv_udp_recv_start(&sock->handle, _nn2_udp_alloc_cb, _nn2_udp_recv_cb);
}

static void _nn2_do_udp_recv_start_deferred(void* argp) {
    NovaNet2Udp* sock = (NovaNet2Udp*)argp;
    if (nova_aint_load(&sock->stage) >= NN2_CLOSING || nova_io_cancelled(&sock->recv_out)) {
        return;   /* the waiter is gone or leaving: nothing to start */
    }
    int rc;
    _nn2_udp_recv_start_raw(sock, &rc);
    if (rc != 0) {
        sock->recv_err = rc;
        (void)nova_io_publish_ready(&sock->recv_out);
        nova_wait_wake(&sock->recv_wait);
    }
}

nova_int net_udp_recv_from(void* sockv, uint8_t* buf, nova_int cap,
                               NovaNetAddr* sender) {
    NovaNet2Udp* sock = (NovaNet2Udp*)sockv;
    nova_int result;
    /* [M-boehm-large-buffer-retention-fiber-reuse] variant (b): op-in-flight
     * unit for the WHOLE call — same rationale as net_tcp_read above.
     * Released exactly once at every exit via `out:`. */
    _nn2_udp_acquire(sock);

    /* [221.1 №2060] The mark at entry, on every path -- see net_tcp_accept
     * for why it precedes the first `goto out` ([221.1 №2133]). */
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    int _nv_wm = nova_sched_wait_mark(scope, slot);
    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);

    int32_t s = nova_aint_load(&sock->stage);
    if (s >= NN2_CLOSING) { result = UV_ECANCELED; goto out; }
    if (cap <= 0) { result = 0; goto out; }

    if (!scope) { fprintf(stderr, "nova/net: recv_from outside scope\n"); abort(); }

    if (nova_abool_load(&cancel_sc->cancel_requested) || nova_sched_wait_interrupted(scope, slot, _nv_wm)) { result = UV_ECANCELED; goto out; }

    /* Publish waiter + buffer + latch BEFORE uv_udp_recv_start (lost-wake-free). */
    sock->recv_ptr = buf;
    sock->recv_cap = cap;
    sock->recv_n   = 0;
    sock->recv_err = 0;
    sock->recv_sender_valid = 0;
    nova_io_outcome_init(&sock->recv_out);
    nova_aint_store(&sock->stage, NN2_PENDING);
    nova_wait_publish(&sock->recv_wait);
    nova_sched_register_pending(scope, slot, sock, _nn2_udp_stop_cb);

    if (nova_current_loop() == sock->loop) {
        int rc;
        _nn2_udp_recv_start_raw(sock, &rc);
        if (rc != 0) {
            nova_sched_unregister_pending(scope, slot);
            nova_wait_retract(&sock->recv_wait);
            nova_aint_store(&sock->stage, NN2_IDLE);
            result = rc; goto out;
        }
    } else {
        nova_loop_defer_call(sock->loop, _nn2_do_udp_recv_start_deferred, sock);
    }

    nova_sched_park_until(scope, slot, _nn2_udp_recv_ready, sock);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&sock->recv_wait);

    /* One outcome (rule В6): a datagram published before the cancel is
     * returned. A cancel that was first is applied here, by the owner;
     * `recv_ptr` stays until the close callback. */
    if (!nova_io_ready_won(&sock->recv_out)) {
        if (nova_io_cancelled(&sock->recv_out)) _nn2_udp_cancel_apply(sock);
        if (nova_io_cancelled(&sock->recv_out)
            || nova_abool_load(&cancel_sc->cancel_requested)
            || nova_sched_wait_interrupted(scope, slot, _nv_wm)
            || nova_aint_load(&sock->stage) >= NN2_CLOSING) { result = UV_ECANCELED; goto out; }
    }
    nova_aint_store(&sock->stage, NN2_IDLE);

    if (sock->recv_err != 0) { result = sock->recv_err; goto out; }
    if (sender) {
        if (sock->recv_sender_valid) _nn2_addr_from_ss(&sock->recv_sender, sender);
        else memset(sender, 0, sizeof(*sender));
    }
    result = sock->recv_n;

out:
    _nn2_udp_release(sock);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this op is written directly in the body of. The
     * op is through with its own state (the release above): the CANCEL
     * ends the body here, as the post-wake check of a sleep ends it. */
    if (result == UV_ECANCELED) {
        if (cancel_sc && nova_abool_load(&cancel_sc->cancel_requested)) nova_sched_note_set();
        else nova_sched_wait_interrupt_note(scope, slot, _nv_wm);
    }
    return result;
}

uint16_t net_udp_local_port(void* sockv) {
    NovaNet2Udp* sock = (NovaNet2Udp*)sockv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    if (uv_udp_getsockname(&sock->handle, (struct sockaddr*)&ss, &n) != 0) return 0;
    if (ss.ss_family == AF_INET)  return ntohs(((struct sockaddr_in*)&ss)->sin_port);
    if (ss.ss_family == AF_INET6) return ntohs(((struct sockaddr_in6*)&ss)->sin6_port);
    return 0;
}

void net_udp_local_addr(void* sockv, NovaNetAddr* out) {
    NovaNet2Udp* sock = (NovaNet2Udp*)sockv;
    struct sockaddr_storage ss; int n = sizeof(ss);
    memset(&ss, 0, sizeof(ss));
    uv_udp_getsockname(&sock->handle, (struct sockaddr*)&ss, &n);
    _nn2_addr_from_ss(&ss, out);
}

void net_udp_close(void* sockv) {
    NovaNet2Udp* sock = (NovaNet2Udp*)sockv;
    int32_t expected = NN2_IDLE;
    if (__atomic_compare_exchange_n((volatile int32_t*)&sock->stage,
            &expected, NN2_CLOSING, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_loop_defer_close(sock->loop, (uv_handle_t*)&sock->handle,
                              _nn2_udp_close_cb);
    }
}

/* ═══════════════════════════════════════════════════════════════════════════
 * DNS
 * ═══════════════════════════════════════════════════════════════════════════ */

typedef struct {
    uv_getaddrinfo_t req;
    NovaIoWaitNode wait;       /* the parked fiber (wait rule В2: woken by pointer) */
    int              status;
    struct addrinfo* res;
    NovaIoOutcome    outcome;    /* one word: READY / CANCELLED, and which was first */
    /* Registry 221.1 No.2029: a cancel releases the waiter at once, while the
     * pool thread may still be inside getaddrinfo writing this request. The
     * request is therefore allocated UNCOLLECTABLE and freed by whichever
     * side finishes second: the pool callback (bit 0 of `state`) or the
     * waiter (bit 1). Each side stops touching the request before setting
     * its bit. `cancelled` is published by the cancel and read by the
     * callback, which then discards the answer. */
    nova_atomic_int  cancelled;
    nova_atomic_int  state;
} NovaNet2DnsReq;

static nova_bool _nn2_dns_ready(void* ctx) {
    return nova_io_settled(&((NovaNet2DnsReq*)ctx)->outcome);
}

/* `bit` is the caller's own side (1 = pool callback, 2 = waiter). The last
 * side frees the address list and the request. */
static void _nn2_dns_release(NovaNet2DnsReq* dr, int bit) {
    if (__atomic_fetch_or(&dr->state, bit, __ATOMIC_ACQ_REL) & (3 ^ bit)) {
        if (dr->res) uv_freeaddrinfo(dr->res);
        nova_free_uncollectable(dr);
    }
}

static void _nn2_dns_cb(uv_getaddrinfo_t* req, int status,
                        struct addrinfo* res) {
    NovaNet2DnsReq* dr = (NovaNet2DnsReq*)req->data;
    if (!nova_io_publish_ready(&dr->outcome)) {
        /* The cancel was first: the waiter has been released and no longer
         * owns this request -- the answer is not needed. */
        dr->res = res;
        _nn2_dns_release(dr, 1);
        return;
    }
    dr->status = status;
    dr->res    = res;
    /* Before the release: it may free the request that carries the node.
     * A cancelled waiter has already retracted its node: nothing is woken
     * and the late answer is dropped below. */
    nova_wait_wake(&dr->wait);
        /* A cancel may have raced the publish: it set `cancelled` and released
     * the waiter itself, and the waiter ignores the answer. Read the flag
     * before the release -- it may free the request. */
    _nn2_dns_release(dr, 1);
}

/* Cancel is a flag (rule В5): publish it, nothing else. The cancel walk
 * readies the parked fiber; the owner of the wait applies the cancel (it
 * releases the waiter's unit and reports UV_ECANCELED). uv_getaddrinfo cannot
 * be interrupted: the callback discards a late answer. */
static NovaStopMode _nn2_dns_stop_cb(void* handle) {
    nova_io_publish_cancel(&((NovaNet2DnsReq*)handle)->outcome);
    return NOVA_STOP_SYNC;
}

/* Copy the i-th NovaNetAddr image out of a GC array into a caller []u8 image
 * (used by std/net/dns.nv to build value SocketAddrs from the DNS result). */
void net_addr_copy_at(const NovaNetAddr* arr, nova_int i, uint8_t* out) {
    memcpy(out, &arr[i], sizeof(NovaNetAddr));
}

/* DNS (D407 §5 / Ф.0-map form): ONE getaddrinfo call. libuv's callback already
 * holds the whole addrinfo list, so the C layer allocates a GC array of exactly
 * `count` value-address images and hands ownership to the caller via *out_arr
 * (the single named addrinfo→array OS-transfer, §2а) — no flat pre-guess, no
 * second lookup. Returns the count (>=1), or -1 on error (UV code → *out_err). */
nova_int net_dns_lookup(const uint8_t* host, nova_int host_len, uint16_t port,
                            NovaNetAddr** out_arr, nova_int* out_err) {
    char* hostz = (char*)malloc((size_t)host_len + 1);
    if (!hostz) { if (out_err) *out_err = UV_ENOMEM; return -1; }
    memcpy(hostz, host, (size_t)host_len);
    hostz[host_len] = '\0';

    char port_str[8];
    snprintf(port_str, sizeof(port_str), "%u", (unsigned)port);

    uv_loop_t* loop = nova_current_loop();
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { free(hostz); fprintf(stderr, "nova/net: dns outside scope\n"); abort(); }

    NovaFiberQueue* cancel_sc = _nn2_cancel_scope(scope);
    if (nova_abool_load(&cancel_sc->cancel_requested)) {
        free(hostz); if (out_err) *out_err = UV_ECANCELED; return -1;
    }

    /* Uncollectable: it has to outlive a waiter that a cancel released while
     * the pool thread is still writing the request (see NovaNet2DnsReq). */
    NovaNet2DnsReq* dr = (NovaNet2DnsReq*)nova_alloc_uncollectable(sizeof(NovaNet2DnsReq));
    memset(dr, 0, sizeof(*dr));
    dr->req.data = dr;
    /* The waiter's node is published before the lookup is issued: the
     * callback may land before the park (registry 221.1, the lost-wake
     * correction in the file header). */
    nova_wait_publish(&dr->wait);

    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family   = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;

    int rc = uv_getaddrinfo(loop, &dr->req, _nn2_dns_cb, hostz, port_str, &hints);
    free(hostz);
    if (rc != 0) {
        /* Not submitted: no callback will ever come, the request is ours alone. */
        nova_free_uncollectable(dr);
        if (out_err) *out_err = rc; return -1;
    }

    nova_sched_register_pending(scope, slot, dr, _nn2_dns_stop_cb);
    nova_sched_park_until(scope, slot, _nn2_dns_ready, dr);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&dr->wait);

    /* Every path below is through with the request: the release frees the
     * address list and, once the pool callback is done, the request itself. */
    /* One outcome (rule В6): an answer published before the cancel is
     * returned; a cancel that was first is applied here, by the owner. */
    if (!nova_io_ready_won(&dr->outcome)
        && (nova_io_cancelled(&dr->outcome)
            || nova_abool_load(&cancel_sc->cancel_requested))) {
        if (out_err) *out_err = UV_ECANCELED;
        _nn2_dns_release(dr, 2);
        return -1;
    }
    if (dr->status != 0) {
        int st = dr->status;
        if (out_err) *out_err = st;
        _nn2_dns_release(dr, 2);
        return -1;
    }

    nova_int count = 0;
    for (struct addrinfo* ai = dr->res; ai; ai = ai->ai_next)
        if (ai->ai_family == AF_INET || ai->ai_family == AF_INET6) count++;
    if (count == 0) {
        _nn2_dns_release(dr, 2);
        if (out_err) *out_err = UV_EAI_NONAME; return -1;
    }

    /* Named OS-transfer (D407 §2а): addrinfo list → GC array of exactly `count`
     * value images; ownership handed to the caller via *out_arr. One pass. */
    NovaNetAddr* arr =
        (NovaNetAddr*)nova_alloc(sizeof(NovaNetAddr) * (size_t)count);
    nova_int i = 0;
    for (struct addrinfo* ai = dr->res; ai; ai = ai->ai_next) {
        if (ai->ai_family != AF_INET && ai->ai_family != AF_INET6) continue;
        struct sockaddr_storage ss;
        memset(&ss, 0, sizeof(ss));
        memcpy(&ss, ai->ai_addr, ai->ai_addrlen);
        _nn2_addr_from_ss(&ss, &arr[i++]);
    }
    _nn2_dns_release(dr, 2);

    if (out_arr) *out_arr = arr;
    if (out_err) *out_err = 0;
    return count;
}
