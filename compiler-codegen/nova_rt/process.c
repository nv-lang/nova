/* SPDX-License-Identifier: MIT OR Apache-2.0
 * nova_rt/process.c — std/os subprocess substrate (Plan 265 Ф.1, D453).
 * See process.h for the design contract; net.c's header comment documents the
 * general park/wake/cancel pattern this file follows (D93).
 *
 * SINGLE-SHOT (unlike TcpStream): `os_process_run` spawns AND waits for exit in
 * ONE call. Its request is nevertheless UNCOLLECTABLE with two existence
 * units (the waiter's and the exit/close chain's): a cancelled waiter leaves
 * before the exit_cb / close_cb chain is done with the request.
 *
 * Cancel is a flag, not an action (rule В5, mn-coding-conventions.md §16;
 * the protocol is io_wait.h). Every stop callback of this file publishes the
 * cancel on the wait's outcome word and returns SYNC; the cancel walk readies
 * the parked fiber, and the OWNER applies the cancel in its own one site
 * (_proc_cancel_apply, _pp_cancel_apply, _pc_kill, _pty_kill) after its wake.
 * One outcome per wait (rule В6): readiness published before the cancel
 * returns its result.
 */

#ifndef _WIN32
#  ifndef _GNU_SOURCE
#    define _GNU_SOURCE
#  endif
#endif

#ifndef NOVA_USE_LIBUV
#  error "Plan 265: NOVA_USE_LIBUV required."
#endif

#include "process.h"
#include "io_wait.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <errno.h>
#ifdef _WIN32
#  include "eventloop.h"
#  include <windows.h>
#  include <tlhelp32.h>
#  include <winternl.h>
#  include <io.h>
#else
#  include <unistd.h>
#  include <fcntl.h>
#  include <sys/ioctl.h>
#  include <sys/wait.h>
#  include <termios.h>
#  include <pthread.h>
extern char** environ;
#endif

/* ─── Cancel-scope helper (same pattern as net.c's _nn2_cancel_scope) ───── */

/* Windows: every process creation of this file holds this lock — uv_spawn SHARED (they may run
 * side by side), the pseudo terminal's CreateProcess EXCLUSIVE, because it briefly clears this
 * process's "ignore Ctrl-C" flag, which CreateProcess copies into every child (plan 294 F.4,
 * D492). Holding it shared here keeps a concurrent Child.start / Command.run from inheriting the
 * cleared value. */
#ifdef _WIN32
static SRWLOCK _proc_spawn_lock = SRWLOCK_INIT;
#  define PROC_SPAWN_SHARED_BEGIN() AcquireSRWLockShared(&_proc_spawn_lock)
#  define PROC_SPAWN_SHARED_END()   ReleaseSRWLockShared(&_proc_spawn_lock)
#else
#  define PROC_SPAWN_SHARED_BEGIN() ((void)0)
#  define PROC_SPAWN_SHARED_END()   ((void)0)
#endif

static inline NovaFiberQueue* _proc_cancel_scope(NovaFiberQueue* scope) {
    mco_coro* rc = mco_running();
    if (rc) {
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(rc);
        if (base && base->_nova_parent_scope) {
            return (NovaFiberQueue*)base->_nova_parent_scope;
        }
    }
    return scope;
}

/* ─── Request struct (park state) ────────────────────────────────────────── */

typedef struct NovaProcessReq {
    uv_process_t    proc;
    NovaIoWaitNode   wait;       /* the parked fiber (wait rule В2: woken by pointer) */
    NovaIoOutcome    outcome;     /* one word: READY / CANCELLED, and which was first */
    nova_atomic_int owners;       /* the waiter's unit + the exit/close chain's */
    nova_atomic_int killing;   /* 0/1 guard: uv_process_kill issued at most once */
    int64_t         exit_status;
    int             term_signal;
} NovaProcessReq;

static nova_bool _proc_ready(void* ctx) {
    NovaProcessReq* req = (NovaProcessReq*)ctx;
    return nova_io_settled(&req->outcome);
}

static void _proc_release(NovaProcessReq* req) {
    if (nova_aint_fetch_sub_release(&req->owners) == 1) {
        nova_thread_fence_acquire();
        nova_free_uncollectable(req);
    }
}

static void _proc_close_cb(uv_handle_t* h) {
    NovaProcessReq* req = (NovaProcessReq*)h->data;
    (void)nova_io_publish_ready(&req->outcome);
    nova_wait_wake(&req->wait);
    _proc_release(req);   /* the exit/close chain's unit */
}

/* libuv requires uv_close() after exit_cb fires — do that here, and publish
 * the completion latch + wake only once uv_close's own close_cb confirms
 * libuv is fully done with the handle (mirrors net.c's listener close_cb,
 * which wakes at CLOSE time, not at the earlier "event happened" callback). */
/* A spawn that failed. uv_spawn keeps the handle it initialised in the
 * loop's list (libuv only unlinks it when a stdio slot fails to open, not
 * when the exec does), so the request must stay alive until libuv is done
 * with it: the handle is closed here and this callback releases the chain's
 * unit. Before, the request was freed at once and the exit walk of the loop
 * closed freed memory (registry 221.1, the X1 entry). No waiter is woken:
 * the owner has already left with the spawn error. */
static void _proc_spawn_fail_close_cb(uv_handle_t* h) {
    NovaProcessReq* req = (NovaProcessReq*)h->data;
    _proc_release(req);
}

static void _proc_exit_cb(uv_process_t* proc, int64_t exit_status, int term_signal) {
    NovaProcessReq* req = (NovaProcessReq*)proc->data;
    req->exit_status = exit_status;
    req->term_signal = term_signal;
    uv_close((uv_handle_t*)proc, _proc_close_cb);
}

/* Cancel-flow stop_cb (D93 Ф.8 contract): best-effort-kill, then ASYNC — the
 * real wake happens later, once the (now-triggered) exit_cb/close_cb chain
 * actually completes. Guarded so a cancel racing a natural exit never issues
 * a kill against an already-exited/closing handle twice. */
/* The one site that applies a cancel to a run -- run by the owner after its
 * wake (rule В5), or by the owner right after uv_spawn when the cancel
 * landed while the spawn was in flight. */
static void _proc_cancel_apply(NovaProcessReq* req) {
    int32_t was = __atomic_exchange_n((volatile int32_t*)&req->killing, 1, __ATOMIC_ACQ_REL);
    /* №2038: the pending slot is registered BEFORE uv_spawn, and a cancel can
     * be delivered from another worker while uv_spawn is still in flight (or
     * after it failed) -- then req->proc.pid is still 0, and the vendored
     * libuv's uv_process_kill has no pid guard: kill(0, SIGKILL) would
     * SIGKILL OUR OWN process group (kill(-1) would hit every process we
     * may signal). Never signal a nonpositive pid; when the spawn does
     * succeed, os_process_run applies the deferred cancel below. */
    if (!was && req->proc.pid > 0) {
        uv_process_kill(&req->proc, SIGKILL);
    }
}

/* Cancel is a flag (rule В5): publish it, nothing else. The cancel walk
 * readies the parked fiber; the owner applies the cancel above. A cancel
 * that runs before uv_spawn finished is applied by os_process_run itself. */
static NovaStopMode _proc_stop_cb(void* handle) {
    NovaProcessReq* req = (NovaProcessReq*)handle;
    nova_io_publish_cancel(&req->outcome);
    return NOVA_STOP_SYNC;
}

/* ─── argv/env blob helpers ───────────────────────────────────────────────
 * Nova crosses program/args/env as NUL-separated byte blobs (D453 §2,
 * byte-first — same convention os_env.h uses for env keys/values). `count`
 * is explicit (not inferred from a double-NUL terminator). */

static char* _proc_dupz(const uint8_t* s, nova_int len) {
    char* p = (char*)malloc((size_t)len + 1);
    if (len > 0 && s) memcpy(p, s, (size_t)len);
    p[len < 0 ? 0 : len] = '\0';
    return p;
}

/* Split `count` NUL-separated entries out of blob[0..blob_len) into
 * out[0..count), each a freshly malloc'd NUL-terminated C string. */
static void _proc_split_into(const uint8_t* blob, nova_int blob_len,
                              nova_int count, char** out) {
    nova_int pos = 0;
    for (nova_int i = 0; i < count; i++) {
        nova_int start = pos;
        while (pos < blob_len && blob[pos] != 0) pos++;
        out[i] = _proc_dupz(blob + start, pos - start);
        if (pos < blob_len) pos++;  /* skip the separating NUL */
    }
}

/* Free `n` string ELEMENTS of `arr` — NOT `arr` itself. `arr` may be an
 * interior pointer (e.g. `&args[1]`, a sub-view into a larger malloc'd
 * array) — only a pointer `malloc` itself returned may ever be passed to
 * `free()`; freeing an interior pointer is heap corruption (found the hard
 * way: an earlier version of this helper also did `free(arr)`, which
 * crashed with STATUS_HEAP_CORRUPTION on Windows the moment `_proc_split_
 * into` filled more than zero args — see D453 §Реализация). Callers free
 * the true array pointer (`args`, `envp`) separately, exactly once. */
static void _proc_free_str_elems(char** arr, nova_int n) {
    if (!arr) return;
    for (nova_int i = 0; i < n; i++) free(arr[i]);
}

/* No.2361 (D442): the scope is ALREADY cancelled when a wait enters it - nothing is parked
 * yet. Unmasked, the wait ends here with the scope's CANCEL, the form `nova_fiber_yield` gives
 * a direct sleep of an already cancelled scope. Under the cancel mask (a cleanup) nothing is
 * noted: no wait was interrupted, and the cancellation that runs the cleanup is already on its
 * way - a note here would be delivered a second time, after the block (measured: fixture N5). */
static void _proc_cancel_at_entry(NovaFiberQueue* cancel_sc) {
    if (nova_cancel_mask_active()) return;
    nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"),
                             nova_sched_wait_reason(cancel_sc));
}

/* ─── os_process_run — spawn, park until exit, report (rc, exit_code) ───────── */

nova_int os_process_run(const uint8_t* program, nova_int program_len,
                      const uint8_t* argv_blob, nova_int argv_blob_len, nova_int argc,
                      const uint8_t* env_blob, nova_int env_blob_len, nova_int envc,
                      nova_bool use_env,
                      const uint8_t* cwd, nova_int cwd_len,
                      nova_int* out_exit_code) {
    if (out_exit_code) *out_exit_code = 0;

    uv_loop_t* loop = nova_current_loop();
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { fprintf(stderr, "nova/os: process run outside scope\n"); abort(); }

    NovaFiberQueue* cancel_sc = _proc_cancel_scope(scope);
    if (nova_abool_load(&cancel_sc->cancel_requested)) {
        /* Nothing is started yet, so this is the safe exit. */
        _proc_cancel_at_entry(cancel_sc);
        return NOVA_PROCESS_CANCELLED;
    }

    /* Build args[] : args[0] = program, args[1..argc] = split(argv_blob),
     * args[argc+1] = NULL (uv_process_options_t.args convention). */
    char* progz = _proc_dupz(program, program_len);
    char** args = (char**)malloc(sizeof(char*) * (size_t)(argc + 2));
    args[0] = progz;
    _proc_split_into(argv_blob, argv_blob_len, argc, &args[1]);
    args[argc + 1] = NULL;

    char** envp = NULL;
    if (use_env) {
        envp = (char**)malloc(sizeof(char*) * (size_t)(envc + 1));
        _proc_split_into(env_blob, env_blob_len, envc, envp);
        envp[envc] = NULL;
    }

    char* cwdz = (cwd_len > 0) ? _proc_dupz(cwd, cwd_len) : NULL;

    /* Uncollectable, two units: a cancelled waiter leaves before the exit_cb
     * / close_cb chain is done with the request (io_wait.h). */
    NovaProcessReq* req = (NovaProcessReq*)nova_alloc_uncollectable(sizeof(NovaProcessReq));
    memset(req, 0, sizeof(*req));
    req->proc.data = req;
    nova_io_outcome_init(&req->outcome);
    nova_aint_init(&req->owners, 2);
    nova_aint_init(&req->killing, 0);

    uv_process_options_t opts;
    memset(&opts, 0, sizeof(opts));
    opts.exit_cb = _proc_exit_cb;
    opts.file    = progz;
    opts.args    = args;
    opts.env     = envp;   /* NULL = inherit parent's environment (libuv default) */
    opts.cwd     = cwdz;   /* NULL = inherit parent's cwd */
    /* stdio: the child's stdin/stdout/stderr go to the OS null device (NOT
     * inherited from the parent). Deliberate for this wave (D453 §4): no stdio
     * redirection yet, and this default never blocks on a full pipe or leaks
     * into the parent's own descriptors. libuv does the same for stdio_count 0
     * (verified against src/unix/process.c), but the slots are passed EXPLICITLY
     * (UV_IGNORE = the null device): on Windows libuv adds CREATE_NO_WINDOW for
     * UV_PROCESS_WINDOWS_HIDE_CONSOLE only when every slot it can see is not
     * inherited, and with stdio_count 0 it sees none (№2157). */
    uv_stdio_container_t io[3];
    memset(io, 0, sizeof(io));
    io[0].flags = UV_IGNORE;
    io[1].flags = UV_IGNORE;
    io[2].flags = UV_IGNORE;
    opts.stdio_count = 3;
    opts.stdio = io;
#ifdef _WIN32
    /* №2157: a child of a process without a console session gets a NEW console,
     * and the default console host (Windows Terminal) shows a window for each
     * one — a daemon polling git opened a window per run. Hide the console
     * window and any GUI window; NOT UV_PROCESS_DETACHED: that would leave the
     * child without the console the handles above may belong to. */
    opts.flags |= UV_PROCESS_WINDOWS_HIDE_CONSOLE | UV_PROCESS_WINDOWS_HIDE_GUI;
#endif

    nova_wait_publish(&req->wait);
    nova_sched_register_pending(scope, slot, req, _proc_stop_cb);

    PROC_SPAWN_SHARED_BEGIN();
#ifndef _WIN32
    /* №2163: detach from the collector across the fork — see proc_spawn. */
    int gc_detached = nova_gc_thread_detach();
#endif
    int rc = uv_spawn(loop, &req->proc, &opts);
#ifndef _WIN32
    nova_gc_thread_reattach(gc_detached);
#endif
    PROC_SPAWN_SHARED_END();

    /* uv_spawn (posix_spawn/fork+exec on Unix, CreateProcess on Windows) has
     * consumed file/args/env/cwd SYNCHRONOUSLY by the time it returns — libuv
     * does not retain these pointers past the call. Safe to free now. */
    free(progz);
    free(cwdz);
    _proc_free_str_elems(&args[1], argc);
    free(args);
    _proc_free_str_elems(envp, use_env ? envc : 0);
    free(envp);

    if (rc != 0) {
        nova_sched_unregister_pending(scope, slot);
        nova_wait_retract(&req->wait);
        /* No exit_cb will come: the handle is closing. Two units stay --
         * this one and the close callback's (see _proc_spawn_fail_close_cb). */
        uv_close((uv_handle_t*)&req->proc, _proc_spawn_fail_close_cb);
        _proc_release(req);
        return (nova_int)rc;  /* -errno-compatible spawn failure */
    }

    /* №2038: a cancel delivered while uv_spawn was in flight found pid == 0
     * and could not kill (see _proc_stop_cb) — deliver the deferred kill now
     * that the pid is real. A second SIGKILL after a delivered one is a
     * harmless no-op on a dying process. */
    if (nova_io_cancelled(&req->outcome)
        || nova_abool_load(&cancel_sc->cancel_requested)) {
        _proc_cancel_apply(req);
    }

    nova_sched_park_until(scope, slot, _proc_ready, req);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&req->wait);

    /* One outcome (rule В6): the exit that was published before the cancel
     * reports its code; a cancel that was first is applied by this fiber --
     * the owner's one site -- whatever the exit_cb reports afterwards. For a
     * DIRECT `supervised(timeout:)` body statement the cancel reaches this
     * slot through nova_sched_cancel_pending_slot, which sets no
     * scope->cancel_requested: the flag on the request is that signal. */
    if (!nova_io_ready_won(&req->outcome)) {
        if (nova_io_cancelled(&req->outcome)
            || nova_abool_load(&cancel_sc->cancel_requested)) {
            _proc_cancel_apply(req);
            _proc_release(req);
            /* No.2361 (D442): the cancel was first, so this wait was cut by a structural
             * cancellation. Reached only on that verdict (the exit that was published first
             * reports its code above), after every release of this wait: the note is the
             * protocol's safe exit (throws at once; a cleanup under the cancel mask is left
             * to its value, as in proc_child_wait). */
            if (!nova_cancel_mask_active()) nova_sched_note_set();
            return NOVA_PROCESS_CANCELLED;
        }
    }
    nova_int code = (nova_int)req->exit_status;
    if (req->term_signal != 0) code = 128 + req->term_signal;
    if (out_exit_code) *out_exit_code = code;
    _proc_release(req);
    return 0;
}


/* ===========================================================================
 * Plan 294 F.1 (D492): live child handle + piped stdio
 *
 * Lifetime protocol (net.c's intrusive-refcount idiom, [M-boehm-...] variant b):
 *   - NovaProcPipe: refcount starts at 2 = "existence" unit (released by the
 *     uv_close callback) + "Nova owner" unit (released exactly once by
 *     proc_pipe_close / proc_child_release). Every read/write holds one more
 *     unit across park + wake. On Boehm the last release drops the native root;
 *     reachable Nova copies keep the closed pipe identity alive.
 *   - NovaProcChild: same shape; existence unit released by the process close
 *     callback (fired from exit_cb), Nova unit by proc_child_release.
 * Native references outlive individual Nova calls and may be interior pointers.
 * =========================================================================== */

#define PP_IDLE    0
#define PP_CLOSING 1
#define PP_CLOSED  2

/* libuv code -> NEGATIVE POSIX errno number, identical on Windows and POSIX
 * (IoError.from_os projects POSIX numbers; raw libuv Windows codes are -4058...). */
static nova_int _proc_neg_errno(int uv) {
    switch (uv) {
        case UV_EPERM:     return -1;
        case UV_ENOENT:    return -2;
        case UV_EINTR:     return -4;
        case UV_ECANCELED: return NOVA_PROC_CLOSED;   /* a stream op cut short by close / cancel */
        case UV_EIO:       return -5;
        case UV_EAGAIN:    return -11;
        case UV_ENOMEM:    return -12;
        case UV_EACCES:    return -13;
        case UV_EEXIST:    return -17;
        case UV_ENOTDIR:   return -20;
        case UV_EISDIR:    return -21;
        case UV_EINVAL:    return -22;
        case UV_EPIPE:     return -32;
        case UV_EOF:       return -32;  /* only reached on the WRITE path (Windows ERROR_BROKEN_PIPE) */
        default:           return uv < 0 ? uv : -uv;
    }
}

typedef struct { struct NovaProcPipe* p; uv_buf_t ubuf; } ProcWriteIssueCtx;

typedef struct NovaProcPipe {
    uv_pipe_t       handle;        /* must be first (uv_close compat) */
    uv_loop_t*      loop;
    nova_atomic_int stage;         /* PP_IDLE / PP_CLOSING / PP_CLOSED */
    nova_atomic_int refcount;
    nova_atomic_int user_release_done;
#ifdef NOVA_GC_BOEHM
    struct NovaProcPipe** live_root;
#endif

    /* read slot */
    NovaIoWaitNode read_wait;     /* the parked fiber (wait rule В2: woken by pointer) */
    uint8_t*        read_ptr;
    nova_int        read_cap;
    nova_int        read_n;
    int             read_err;      /* UV code */
    int             read_eof;
    int             eio_eof;       /* PTY master: EIO means the child side is gone */
    NovaIoOutcome    read_out;     /* one word: READY / CANCELLED, and which was first */

    /* write slot (independent: stdin writer and stdout reader are different fibers) */
    uv_write_t      write_req;
    NovaIoWaitNode write_wait;    /* the parked fiber (wait rule В2: woken by pointer) */
    nova_int        write_n;
    int             write_err;
    NovaIoOutcome    write_out;    /* one word: READY / CANCELLED, and which was first */
    ProcWriteIssueCtx wctx;        /* the write issue context: the loop thread may read it
                                    * after a cancelled waiter has left its stack */
} NovaProcPipe;

static inline void _pp_acquire(NovaProcPipe* p) { (void)nova_aint_inc(&p->refcount); }
static inline void _pp_release(NovaProcPipe* p) {
    if (nova_aint_fetch_sub_release(&p->refcount) == 1) {
        nova_thread_fence_acquire();
#ifdef NOVA_GC_BOEHM
        nova_free_uncollectable(p->live_root);
#else
        nova_free_uncollectable(p);
#endif
    }
}

static nova_bool _pp_read_ready(void* ctx) {
    NovaProcPipe* p = (NovaProcPipe*)ctx;
    return nova_io_settled(&p->read_out) || nova_aint_load(&p->stage) >= PP_CLOSING;
}
static nova_bool _pp_write_ready(void* ctx) {
    NovaProcPipe* p = (NovaProcPipe*)ctx;
    return nova_io_settled(&p->write_out) || nova_aint_load(&p->stage) >= PP_CLOSING;
}

static void _pp_close_cb(uv_handle_t* h) {
    NovaProcPipe* p = (NovaProcPipe*)h->data;
    nova_aint_store(&p->stage, PP_CLOSED);
    /* A waiter cancelled before this close (rule В5) has left without
     * dropping its references: libuv is done with them here. */
    p->read_ptr = NULL;
    memset(&p->write_req, 0, sizeof(p->write_req));
    nova_wait_wake(&p->read_wait);
    nova_wait_wake(&p->write_wait);
    _pp_release(p);   /* existence unit */
}

/* Scope-cancel for a parked read/write: close the pipe (a cancelled stream is dead,
 * like a cancelled TcpStream); the close callback wakes the parked fiber. */
/* The one site that applies a cancel to a pipe -- run by the owner of the
 * cancelled wait after its wake (rule В5). A cancelled stream is dead, like
 * a cancelled TcpStream: close the pipe. */
static void _pp_cancel_apply(NovaProcPipe* p) {
    int32_t expected = PP_IDLE;
    if (__atomic_compare_exchange_n((volatile int32_t*)&p->stage, &expected, PP_CLOSING, 0,
                                    __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_loop_defer_close(p->loop, (uv_handle_t*)&p->handle, _pp_close_cb);
    }
}

/* Cancel is a flag (rule В5): publish it on both waits of the pipe (the
 * registration names the pipe, not the wait) and nothing else. The cancel
 * walk readies the parked fiber; the owner applies the cancel above. */
static NovaStopMode _pp_stop_cb(void* handle) {
    NovaProcPipe* p = (NovaProcPipe*)handle;
    nova_io_publish_cancel(&p->read_out);
    nova_io_publish_cancel(&p->write_out);
    return NOVA_STOP_SYNC;
}

static NovaProcPipe* _pp_new(uv_loop_t* loop) {
#ifdef NOVA_GC_BOEHM
    /* libuv owns a native reference. After close, a reachable ChildPipe
     * can still refer to this address and observe the closed state. */
    NovaProcPipe* p = (NovaProcPipe*)nova_alloc(sizeof(*p));
    p->live_root = (NovaProcPipe**)nova_alloc_uncollectable(sizeof(*p->live_root));
    *p->live_root = p;
#else
    NovaProcPipe* p = (NovaProcPipe*)nova_alloc_uncollectable(sizeof(*p));
#endif
    nova_aint_init(&p->stage, PP_IDLE);
    nova_aint_init(&p->refcount, 2);          /* existence + Nova owner */
    nova_aint_init(&p->user_release_done, 0);
    p->loop = loop;
    p->handle.data = p;
    p->write_req.data = p;
    return p;
}

/* Drop the Nova owner unit exactly once and close the handle if still open. */
static void _pp_user_close(NovaProcPipe* p) {
    int32_t expected = PP_IDLE;
    if (__atomic_compare_exchange_n((volatile int32_t*)&p->stage, &expected, PP_CLOSING, 0,
                                    __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_loop_defer_close(p->loop, (uv_handle_t*)&p->handle, _pp_close_cb);
    }
    int32_t zero = 0;
    if (nova_aint_cas(&p->user_release_done, &zero, 1)) _pp_release(p);
}

void proc_pipe_close(void* pv) { if (pv) _pp_user_close((NovaProcPipe*)pv); }

static void _pp_alloc_cb(uv_handle_t* h, size_t suggested, uv_buf_t* buf) {
    (void)suggested;
    NovaProcPipe* p = (NovaProcPipe*)h->data;
    buf->base = (char*)p->read_ptr;
    buf->len  = (unsigned long)p->read_cap;
}

/* PULL: take exactly one chunk, then stop reading until the next proc_pipe_read.
 * The OS pipe fills and blocks the child: that is the back pressure. */
static void _pp_read_cb(uv_stream_t* stream, ssize_t nread, const uv_buf_t* buf) {
    (void)buf;
    NovaProcPipe* p = (NovaProcPipe*)stream->data;
    if (nread == 0) return;  /* spurious wake-up: stay parked */
    uv_read_stop(stream);
    if (nread == UV_EOF || (p->eio_eof && nread == UV_EIO)) { p->read_n = 0; p->read_eof = 1; p->read_err = 0; }
    else if (nread < 0)    { p->read_n = 0; p->read_err = (int)nread; }
    else                   { p->read_n = (nova_int)nread; p->read_err = 0; }
    /* Item 19 root 1 (repro_child_pipes): the registration must not be
     * erased under the NEXT operation. The worker, once it sees read_done ==
     * 1, returns and may publish the NEXT operation's wait node at any
     * moment; a late plain NULL store from this callback used to erase that
     * new registration and the fiber parked forever ("WRITER STUCK" /
     * "echo missing" under load). The node closes the class instead of
     * ordering it: nova_wait_wake claims by CAS, so it only ever clears the
     * publication it read, never a later one. Order kept: done -> wake. */
    (void)nova_io_publish_ready(&p->read_out);
    nova_wait_wake(&p->read_wait);
}

static void _pp_do_read_start_deferred(void* argp) {
    NovaProcPipe* p = (NovaProcPipe*)argp;
    if (nova_aint_load(&p->stage) >= PP_CLOSING || nova_io_cancelled(&p->read_out)) {
        return;   /* the waiter is gone or leaving: nothing to start */
    }
    int rc = uv_read_start((uv_stream_t*)&p->handle, _pp_alloc_cb, _pp_read_cb);
    if (rc != 0) {
        p->read_n = 0; p->read_err = rc;
        (void)nova_io_publish_ready(&p->read_out);
        nova_wait_wake(&p->read_wait);   /* Item 19 root 1: see _pp_read_cb */
    }
}

nova_int proc_pipe_read(void* pv, uint8_t* buf, nova_int cap) {
    NovaProcPipe* p = (NovaProcPipe*)pv;
    nova_int result;
    _pp_acquire(p);

    if (nova_aint_load(&p->stage) >= PP_CLOSING) { result = NOVA_PROC_CLOSED; goto out; }
    if (cap <= 0) { result = 0; goto out; }

    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { fprintf(stderr, "nova/os: pipe read outside scope\n"); abort(); }
    NovaFiberQueue* cancel_sc = _proc_cancel_scope(scope);
    if (nova_abool_load(&cancel_sc->cancel_requested)) { result = NOVA_PROC_CLOSED; goto out; }

    p->read_ptr = buf; p->read_cap = cap; p->read_n = 0; p->read_eof = 0; p->read_err = 0;
    nova_io_outcome_init(&p->read_out);
    nova_wait_publish(&p->read_wait);
    nova_sched_register_pending(scope, slot, p, _pp_stop_cb);

    if (nova_current_loop() == p->loop) {
        int rc = uv_read_start((uv_stream_t*)&p->handle, _pp_alloc_cb, _pp_read_cb);
        if (rc != 0) {
            nova_sched_unregister_pending(scope, slot);
            nova_wait_retract(&p->read_wait);
            result = _proc_neg_errno(rc); goto out;
        }
    } else {
        nova_loop_defer_call(p->loop, _pp_do_read_start_deferred, p);
    }

    nova_sched_park_until(scope, slot, _pp_read_ready, p);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&p->read_wait);
    if (!nova_io_ready_won(&p->read_out)) {
        /* Cancelled (the owner applies it), closed from elsewhere, or its
         * scope cancelled: `read_ptr` stays -- a read started on the loop
         * thread may still land in the caller's buffer before the close;
         * the close callback drops it. */
        if (nova_io_cancelled(&p->read_out)) _pp_cancel_apply(p);
        if (nova_io_cancelled(&p->read_out)
            || nova_abool_load(&cancel_sc->cancel_requested)
            || nova_aint_load(&p->stage) >= PP_CLOSING) { result = NOVA_PROC_CLOSED; goto out; }
    }
    p->read_ptr = NULL;   /* do not root the caller's buffer through an uncollectable struct */
    if (p->read_err != 0) { result = _proc_neg_errno(p->read_err); goto out; }
    if (p->read_eof)      { result = 0; goto out; }
    result = p->read_n;
out:
    _pp_release(p);
    return result;
}

static void _pp_write_cb(uv_write_t* req, int status) {
    NovaProcPipe* p = (NovaProcPipe*)req->data;
    p->write_err = status;
    (void)nova_io_publish_ready(&p->write_out);
    nova_wait_wake(&p->write_wait);   /* Item 19 root 1: see _pp_read_cb */
}


static void _pp_write_issue(ProcWriteIssueCtx* c, int* out_rc) {
    *out_rc = uv_write(&c->p->write_req, (uv_stream_t*)&c->p->handle, &c->ubuf, 1, _pp_write_cb);
}
static void _pp_do_write_deferred(void* argp) {
    ProcWriteIssueCtx* c = (ProcWriteIssueCtx*)argp;
    NovaProcPipe* p = c->p;
    if (nova_aint_load(&p->stage) >= PP_CLOSING || nova_io_cancelled(&p->write_out)) {
        return;   /* the waiter is gone or leaving: nothing to issue */
    }
    int rc;
    _pp_write_issue(c, &rc);
    if (rc != 0) {
        p->write_err = rc;
        (void)nova_io_publish_ready(&p->write_out);
        nova_wait_wake(&p->write_wait);   /* Item 19 root 1: see _pp_read_cb */
    }
}

nova_int proc_pipe_write(void* pv, const uint8_t* buf, nova_int len) {
    NovaProcPipe* p = (NovaProcPipe*)pv;
    nova_int result;
    _pp_acquire(p);

    if (nova_aint_load(&p->stage) >= PP_CLOSING) { result = NOVA_PROC_CLOSED; goto out; }
    if (len <= 0) { result = 0; goto out; }

    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { fprintf(stderr, "nova/os: pipe write outside scope\n"); abort(); }
    NovaFiberQueue* cancel_sc = _proc_cancel_scope(scope);
    if (nova_abool_load(&cancel_sc->cancel_requested)) { result = NOVA_PROC_CLOSED; goto out; }

    uv_buf_t ubuf = uv_buf_init((char*)(uintptr_t)buf, (unsigned int)len);
    ProcWriteIssueCtx wctx = { p, ubuf };
    memset(&p->write_req, 0, sizeof(p->write_req));
    p->write_req.data = p;
    p->write_n = len; p->write_err = 0;
    nova_io_outcome_init(&p->write_out);
    p->wctx.p = p; p->wctx.ubuf = ubuf;
    nova_wait_publish(&p->write_wait);
    nova_sched_register_pending(scope, slot, p, _pp_stop_cb);

    if (nova_current_loop() == p->loop) {
        int rc;
        _pp_write_issue(&wctx, &rc);
        if (rc != 0) {
            nova_sched_unregister_pending(scope, slot);
            nova_wait_retract(&p->write_wait);
            result = _proc_neg_errno(rc); goto out;
        }
    } else {
        nova_loop_defer_call(p->loop, _pp_do_write_deferred, &p->wctx);
    }

    nova_sched_park_until(scope, slot, _pp_write_ready, p);
    nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&p->write_wait);
    if (!nova_io_ready_won(&p->write_out)) {
        /* Cancelled, or closed from elsewhere: libuv finishes the write_req
         * before the close callback, which drops the buffer pointer. */
        if (nova_io_cancelled(&p->write_out)) _pp_cancel_apply(p);
        if (nova_io_cancelled(&p->write_out)
            || nova_abool_load(&cancel_sc->cancel_requested)
            || nova_aint_load(&p->stage) >= PP_CLOSING) { result = NOVA_PROC_CLOSED; goto out; }
    }
    memset(&p->write_req, 0, sizeof(p->write_req));   /* drop the pointer to the caller's buffer */
    if (p->write_err != 0) { result = _proc_neg_errno(p->write_err); goto out; }
    result = p->write_n;
out:
    _pp_release(p);
    return result;
}

/* --- Child handle ------------------------------------------------------- */

typedef struct NovaProcChild {
    uv_process_t    proc;          /* must be first */
    uv_loop_t*      loop;
    nova_atomic_int refcount;      /* existence (close_cb) + Nova owner + in-flight wait */
    nova_atomic_int exited;        /* set in exit_cb */
    nova_atomic_int killing;       /* a kill was issued on purpose (cancel / release) */
    nova_atomic_int release_done;
    int64_t         exit_status;
    int             term_signal;
    int             pid;
    NovaIoWaitNode   wait;       /* the parked fiber (wait rule В2: woken by pointer) */
    NovaIoOutcome    outcome;    /* one word: READY / CANCELLED, and which was first */
    NovaProcPipe*   pipes[3];
    nova_atomic_int taken[3];
    int             group;         /* Tree.Group: every kill hits the whole tree */
#ifdef _WIN32
    HANDLE          job;           /* mandatory for a published group */
    HANDLE          group_process;
    HANDLE          group_wait;
    uv_async_t      group_notify;
#else
    int             pty;           /* this is a forked PTY child, reaped by sigchld */
    uv_signal_t     sigchld;
    NovaProcPipe*   master;
#endif
} NovaProcChild;

static inline void _pc_acquire(NovaProcChild* c) { (void)nova_aint_inc(&c->refcount); }
static inline void _pc_release(NovaProcChild* c) {
    if (nova_aint_fetch_sub_release(&c->refcount) == 1) {
        nova_thread_fence_acquire();
        nova_free_uncollectable(c);
    }
}

static nova_bool _pc_exited(void* ctx) {
    return nova_aint_load(&((NovaProcChild*)ctx)->exited) != 0;
}

static void _pc_close_cb(uv_handle_t* h) {
    NovaProcChild* c = (NovaProcChild*)h->data;
    _pc_release(c);   /* existence unit */
}

static void _pc_note_exit(NovaProcChild* c, int64_t exit_status, int term_signal) {
    c->exit_status = exit_status;
#ifdef _WIN32
    /* Windows has no signals: libuv reports its own uv_process_kill as "signal 9", while a
     * TerminateProcess from anywhere else is a plain exit code. Report both the same way —
     * the code TerminateProcess left (1), signal() == None (D492 table 3.4). */
    (void)term_signal;
    c->term_signal = 0;
#else
    c->term_signal = term_signal;
#endif
    /* Tree.Group: the tree does not outlive its leader — stragglers die HERE, the moment
     * the leader's exit is known, and never later. On POSIX this is the only safe moment:
     * the group id stays reserved only while some member lives, so once the group is empty
     * the number is free and the OS may hand it to an unrelated process that leads its own
     * group; a later kill(-pgid) — from Child.kill or cleanup, maybe hours afterwards —
     * would SIGKILL that stranger (registry 1866). Here the leader has just been reaped:
     * a non-empty group still holds the id, an empty one leaves at most the microseconds
     * since waitpid. Windows: the Job Object handle cannot be reused; same rule for the
     * same behaviour on both systems. After this point nothing is ever signalled. */
    if (c->group) {
#ifdef _WIN32
        if (c->job) TerminateJobObject(c->job, 1);
#else
        /* №2038: never signal a nonpositive group id — kill(0) is OUR OWN
         * process group, kill(-1) is every process we may signal. A child
         * struct whose pid was never recorded has no group to sweep. */
        if (c->pid > 0) (void)kill(-(pid_t)c->pid, SIGKILL);
#endif
    }
    nova_aint_store(&c->exited, 1);
    int ready_first = nova_io_publish_ready(&c->outcome);
    if (ready_first &&
        __atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_ACQUIRE) ==
            NOVA_TEST_PARK_DOOR_PROCESS_EXIT) {
        nova_goready_test_process_exit(nova_wait_claim(&c->wait));
    } else {
        nova_wait_wake(&c->wait);
    }
}

static void _pc_exit_cb(uv_process_t* proc, int64_t exit_status, int term_signal) {
    NovaProcChild* c = (NovaProcChild*)proc->data;
    _pc_note_exit(c, exit_status, term_signal);
    uv_close((uv_handle_t*)proc, _pc_close_cb);
}

/* Deliver `sig` to the child, or to its whole tree with Tree.Group. 0 also when
 * there is nothing left to signal; < 0 = -errno or NOVA_PROC_UNSUPPORTED.
 * Once the child has exited NOTHING is sent, single or group: its pid / pgid may
 * already belong to another process (registry 1866; a group's stragglers were
 * swept by _pc_exit_cb). The remaining window — libuv's waitpid has reaped the
 * child but its exit_cb has not stored `exited` yet — is the same one libuv's
 * own uv_process_kill has. */
static nova_int _pc_send(NovaProcChild* c, int sig) {
#ifdef _WIN32
    if (sig != 9 && sig != 15) return NOVA_PROC_UNSUPPORTED;   /* no signals on Windows */
    if (nova_aint_load(&c->exited) != 0) return 0;
    if (c->job) { TerminateJobObject(c->job, 1); return 0; }
    int rc = uv_process_kill(&c->proc, SIGKILL);
    return (rc == 0 || rc == UV_ESRCH) ? 0 : _proc_neg_errno(rc);
#else
    if (nova_aint_load(&c->exited) != 0) return 0;
    /* №2038: no recorded pid — nothing we may signal. kill(0) would hit our
     * own process group, kill(-1) every process we may signal; ESRCH from a
     * live-pid kill below already ends the escalation the same way (0). */
    if (c->pid <= 0) return 0;
    int r;
    if (c->group) {
        r = kill(-(pid_t)c->pid, sig);     /* the child is its group's leader (setsid) */
    } else {
        r = kill((pid_t)c->pid, sig);
    }
    if (r == 0 || errno == ESRCH) return 0;
    return -(nova_int)errno;
#endif
}

/* Scope cancellation / release path: SIGKILL, at most once; the `killing` marker is
 * what lets wait() tell "cancelled" from "died by itself". */
static void _pc_kill(NovaProcChild* c) {
    int32_t was = __atomic_exchange_n((volatile int32_t*)&c->killing, 1, __ATOMIC_ACQ_REL);
    if (!was && nova_aint_load(&c->exited) == 0) (void)_pc_send(c, 9);
}

static int64_t _proc_now_ms(void) { return (int64_t)(uv_hrtime() / 1000000ULL); }

#ifdef _WIN32
/* D492. libuv cannot enroll a suspended child before the first instruction.
 * Keep its overlapped pipes and loop, and use the PTY quoting/env helpers.
 * The callback only wakes the loop. The loop owns cleanup and publication. */
static wchar_t* _pty_wide(const uint8_t*, nova_int);
static wchar_t* _pty_cmdline(const uint8_t*, nova_int, const uint8_t*, nova_int, nova_int);
static wchar_t* _pty_env_block(const uint8_t*, nova_int, nova_int);
static int _pty_open_pipe(NovaProcPipe*, uv_file);

static VOID CALLBACK _pc_group_ready(PVOID arg, BOOLEAN expired) {
    (void)expired;
    (void)nova_wake_signal((uv_async_t*)arg);
}

static void _pc_group_exit(uv_async_t* notify) {
    NovaProcChild* c = notify->data;
    DWORD code = 1;
    UnregisterWaitEx(c->group_wait, INVALID_HANDLE_VALUE);
    GetExitCodeProcess(c->group_process, &code);
    CloseHandle(c->group_process);
    _pc_note_exit(c, code, 0);
    uv_close((uv_handle_t*)notify, _pc_close_cb);
}

/* Only the parent's pipe end is overlapped. Duplicate the child's end, or
 * an inherited descriptor, without changing the original inheritance flag. */
static int _pc_group_stdio(NovaProcChild* c, int i, uv_stdio_container_t* io, HANDLE* out) {
    HANDLE source = INVALID_HANDLE_VALUE;
    int fd = -1;
    if (c->pipes[i]) {
        uv_file ends[2];
        int rc = uv_pipe(ends, i ? UV_NONBLOCK_PIPE : 0, i ? 0 : UV_NONBLOCK_PIPE);
        if (rc) return rc;
        fd = ends[i ? 1 : 0];
        rc = _pty_open_pipe(c->pipes[i], ends[i ? 0 : 1]);
        if (rc) { _close(fd); return rc; }
        source = (HANDLE)uv_get_osfhandle(fd);
    } else if (io->flags == UV_INHERIT_FD) {
        source = (HANDLE)uv_get_osfhandle(io->data.fd);
    }
    if (source == NULL || source == INVALID_HANDLE_VALUE) {
        if (fd >= 0) { _close(fd); return UV_EBADF; }
        SECURITY_ATTRIBUTES sa = {sizeof(sa), NULL, TRUE};
        HANDLE h = CreateFileW(L"NUL", i ? GENERIC_WRITE : GENERIC_READ,
                               FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
        if (h == INVALID_HANDLE_VALUE) return uv_translate_sys_error(GetLastError());
        *out = h;
        return 0;
    }
    BOOL ok = DuplicateHandle(GetCurrentProcess(), source, GetCurrentProcess(), out,
                              0, TRUE, DUPLICATE_SAME_ACCESS);
    DWORD error = ok ? 0 : GetLastError();
    if (fd >= 0) _close(fd);
    return ok ? 0 : uv_translate_sys_error(error);
}

/* CreateProcessW(NULL, ...) would search the observer's environment.
 * Resolve the executable against the command's cwd and PATH, without
 * changing the parent's process-wide current directory or environment. */
static int _pc_has_root(const wchar_t* name) {
    return name[0] == L'/' || name[0] == L'\\' || (name[0] && name[1] == L':');
}

static wchar_t* _pc_group_exe(const wchar_t* name, const wchar_t* cwd, const wchar_t* env) {
    if (!name[0]) return NULL;
    const wchar_t* path = NULL;
    if (env) {
        for (const wchar_t* e = env; *e; e += wcslen(e)+1)
            if (!_wcsnicmp(e, L"PATH=", 5)) { path = e+5; break; }
    }
    wchar_t* inherited = NULL;
    if (!path) {
        DWORD n = GetEnvironmentVariableW(L"PATH", NULL, 0);
        if (n) {
            inherited = malloc((size_t)n * sizeof(wchar_t));
            if (!inherited) return NULL;
            DWORD got = GetEnvironmentVariableW(L"PATH", inherited, n);
            if (got && got < n) path = inherited;
        }
    }
    int explicit_name = wcspbrk(name, L"\\/:") != NULL;
    const wchar_t* leaf = name;
    for (const wchar_t* p = name; *p; ++p)
        if (*p == L'/' || *p == L'\\' || *p == L':') leaf = p+1;
    const wchar_t* ext[] = {L"", L".com", L".exe"};
    size_t base = cwd ? wcslen(cwd) : 0;
    size_t cap = base + (path ? wcslen(path) : 0) + wcslen(name) + 8;
    wchar_t* file = malloc(cap * sizeof(wchar_t));
    if (!file) { free(inherited); return NULL; }
    for (int first = 1; first || (path && *path); first = 0) {
        const wchar_t* dir = L"";
        size_t len = 0;
        if (first) {
            if (!explicit_name && !NeedCurrentDirectoryForExePathW(name)) continue;
        } else {
            dir = path;
            path += wcscspn(path, L";");
            len = (size_t)(path-dir);
            if (*path) ++path;
            if (len >= 2 && dir[0] == L'"' && dir[len-1] == L'"') { ++dir; len -= 2; }
            if (!len) continue;
        }
        size_t used = 0;
        if (base && !_pc_has_root(name) && (!len || !_pc_has_root(dir))) {
            memcpy(file, cwd, base * sizeof(wchar_t));
            used = base;
            if (file[used-1] != L'\\' && file[used-1] != L'/') file[used++] = L'\\';
        }
        if (len) {
            memcpy(file + used, dir, len * sizeof(wchar_t));
            used += len;
            if (file[used-1] != L'\\' && file[used-1] != L'/') file[used++] = L'\\';
        }
        memcpy(file + used, name, wcslen(name) * sizeof(wchar_t));
        used += wcslen(name);
        for (int k = wcschr(leaf, L'.') ? 0 : 1; k < 3; ++k) {
            memcpy(file + used, ext[k], (wcslen(ext[k])+1) * sizeof(wchar_t));
            DWORD attr = GetFileAttributesW(file);
            if (attr != INVALID_FILE_ATTRIBUTES && !(attr & FILE_ATTRIBUTE_DIRECTORY)) {
                free(inherited);
                return file;
            }
        }
        if (explicit_name) break;
    }
    free(inherited);
    free(file);
    return NULL;
}

/* A monotonic counter cannot identify a previous boot. Keep the optional
 * native API out of the import table. Unknown layouts fail closed. */
nova_int nova_proc_boot_id_v1(uint8_t *dst, nova_int size) {
    typedef LONG (WINAPI *query_fn)(ULONG, PVOID, ULONG, PULONG);
    HMODULE lib = GetModuleHandleW(L"ntdll.dll");
    query_fn query = lib ? (query_fn)GetProcAddress(lib, "NtQuerySystemInformation") : NULL;
    struct { GUID id; ULONG firmware; ULONG pad; ULONGLONG flags; } info = {0};
    ULONG written = 0;
    GUID zero = {0};
    if (!query || !dst || size != sizeof(GUID)) return 0;
    /* SystemBootEnvironmentInformation, Windows 10+. */
    if (query(90, &info, sizeof(info), &written) != 0 ||
        written != sizeof(info) || !memcmp(&info.id, &zero, sizeof(GUID))) return 0;
    memcpy(dst, &info.id, sizeof(GUID));
    return sizeof(GUID);
}

/* The observer owns its payload job independently of the dispatcher.
 * UV_PROCESS_DETACHED excludes the libuv dispatcher job. It does not
 * request breakaway from an administrative job enclosing the executor. */
static void _observer_spawn_closed(uv_handle_t *handle) { free(handle); }

nova_int nova_proc_observe_v1(const uint8_t *exe, const uint8_t *config,
                              const uint8_t *key) {
    uv_process_t *child = calloc(1, sizeof(*child));
    if (!child) return UV_ENOMEM;
    char *args[] = {(char *)exe, "observe-job", (char *)config, (char *)key, NULL};
    uv_stdio_container_t io[3] = {0};
    uv_process_options_t opts = {0};
    opts.file = (const char *)exe;
    opts.args = args;
    opts.stdio = io;
    opts.stdio_count = 3;
    opts.flags = UV_PROCESS_DETACHED | UV_PROCESS_WINDOWS_HIDE;
    uv_loop_t *loop = nova_current_loop();
    PROC_SPAWN_SHARED_BEGIN();
    int rc = uv_spawn(loop, child, &opts);
    PROC_SPAWN_SHARED_END();
    uv_close((uv_handle_t *)child, _observer_spawn_closed);
    return rc;
}

/* D492 internal link contract for consumers requiring atomic group launch.
 * This is the attribute actually used by the launcher, not an SDK version.
 * The operating system can still refuse the attribute at launch time. */
nova_int nova_proc_group_job_list_v1(void) {
    return (nova_int)PROC_THREAD_ATTRIBUTE_JOB_LIST;
}

static int _pc_group_start(NovaProcChild* c, uv_stdio_container_t* io,
                           const uint8_t* program, nova_int program_len,
                           const uint8_t* argv_blob, nova_int argv_blob_len, nova_int argc,
                           const uint8_t* env_blob, nova_int env_blob_len, nova_int envc,
                           nova_bool use_env, const uint8_t* cwd, nova_int cwd_len) {
    STARTUPINFOEXW si = {0};
    PROCESS_INFORMATION pi = {0};
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
    HANDLE streams[3] = {NULL, NULL, NULL};
    SIZE_T size = 0;
    BOOL ready = FALSE, member = FALSE;
    DWORD flags = CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT;
    wchar_t* line = _pty_cmdline(program, program_len, argv_blob, argv_blob_len, argc);
    wchar_t* env = use_env ? _pty_env_block(env_blob, env_blob_len, envc) : NULL;
    wchar_t* dir = cwd_len ? _pty_wide(cwd, cwd_len) : NULL;
    wchar_t* programw = _pty_wide(program, program_len);
    wchar_t* app = _pc_group_exe(programw, dir, env);
    free(programw);
    int rc = 0;
    if (!app) { rc = UV_ENOENT; goto cleanup; }
    c->job = CreateJobObjectW(NULL, NULL);
    if (!c->job) goto fail;
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (!SetInformationJobObject(c->job, JobObjectExtendedLimitInformation, &limits, sizeof limits))
        goto fail;
    if (io[0].flags != UV_INHERIT_FD && io[1].flags != UV_INHERIT_FD && io[2].flags != UV_INHERIT_FD)
        flags |= CREATE_NO_WINDOW;
    for (int i = 0; i < 3; ++i) {
        rc = _pc_group_stdio(c, i, &io[i], &streams[i]);
        if (rc) goto cleanup;
    }
    si.StartupInfo.cb = sizeof si;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.StartupInfo.wShowWindow = SW_HIDE;
    si.StartupInfo.hStdInput = streams[0];
    si.StartupInfo.hStdOutput = streams[1];
    si.StartupInfo.hStdError = streams[2];
    InitializeProcThreadAttributeList(NULL, 2, 0, &size);
    si.lpAttributeList = malloc(size);
    if (!si.lpAttributeList) { rc = UV_ENOMEM; goto cleanup; }
    ready = InitializeProcThreadAttributeList(si.lpAttributeList, 2, 0, &size);
    if (!ready ||
        !UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                   streams, sizeof streams, NULL, NULL) ||
        !UpdateProcThreadAttribute(si.lpAttributeList, 0, (DWORD_PTR)nova_proc_group_job_list_v1(),
                                   &c->job, sizeof c->job, NULL, NULL)) goto fail;
    if (!CreateProcessW(app, line, NULL, NULL, TRUE, flags, env, dir, &si.StartupInfo, &pi)) goto fail;
    if (!IsProcessInJob(pi.hProcess, c->job, &member)) goto fail;
    if (!member) { rc = UV_EPERM; goto cleanup; }
    c->pid = (int)pi.dwProcessId;
    c->group_process = pi.hProcess;
    if (!RegisterWaitForSingleObject(&c->group_wait, pi.hProcess, _pc_group_ready,
                                     &c->group_notify, INFINITE, WT_EXECUTEONLYONCE)) goto fail;
    if (ResumeThread(pi.hThread) == (DWORD)-1) {
        rc = uv_translate_sys_error(GetLastError());
        UnregisterWaitEx(c->group_wait, INVALID_HANDLE_VALUE);
    }
    goto cleanup;
fail:
    rc = uv_translate_sys_error(GetLastError());
    if (!rc) rc = UV_EIO;
cleanup:
    if (pi.hThread) CloseHandle(pi.hThread);
    if (rc) {
        if (pi.hProcess) {
            TerminateProcess(pi.hProcess, 1);
            WaitForSingleObject(pi.hProcess, INFINITE);
            CloseHandle(pi.hProcess);
        }
        if (c->job) { CloseHandle(c->job); c->job = NULL; }
    }
    if (ready) DeleteProcThreadAttributeList(si.lpAttributeList);
    free(si.lpAttributeList);
    for (int i = 0; i < 3; ++i) if (streams[i]) CloseHandle(streams[i]);
    free(app); free(line); free(env); free(dir);
    return rc;
}
#endif

/* Cancel is a flag (rule В5): publish it, nothing else. The cancel walk
 * readies the parked fiber; the owner of the wait applies the kill. */
static NovaStopMode _pc_stop_cb(void* handle) {
    nova_io_publish_cancel(&((NovaProcChild*)handle)->outcome);
    return NOVA_STOP_SYNC;
}

static nova_bool _pc_wait_settled(void* ctx) {
    NovaProcChild* c = (NovaProcChild*)ctx;
    return nova_aint_load(&c->exited) != 0 || nova_io_cancelled(&c->outcome);
}

void* proc_spawn(const uint8_t* program, nova_int program_len,
                 const uint8_t* argv_blob, nova_int argv_blob_len, nova_int argc,
                 const uint8_t* env_blob, nova_int env_blob_len, nova_int envc,
                 nova_bool use_env,
                 const uint8_t* cwd, nova_int cwd_len,
                 nova_int stdio_modes, nova_int input_fd, nova_int* out_err) {
    if (out_err) *out_err = 0;
    NovaFiberQueue* owner = _nova_active_scope;
    int owner_slot = _nova_active_slot;
    NovaFiberQueue* cancel = input_fd >= 0 ? _proc_cancel_scope(owner) : NULL;
    int mark = cancel ? nova_sched_wait_mark(owner, owner_slot) : 0;
    if (cancel && (nova_abool_load(&cancel->cancel_requested) ||
                   nova_sched_wait_interrupted(owner, owner_slot, mark))) {
        if (out_err) *out_err = NOVA_PROCESS_CANCELLED;
        _proc_cancel_at_entry(cancel);
        return NULL;
    }
    uv_loop_t* loop = nova_current_loop();

    char* progz = _proc_dupz(program, program_len);
    char** args = (char**)malloc(sizeof(char*) * (size_t)(argc + 2));
    args[0] = progz;
    _proc_split_into(argv_blob, argv_blob_len, argc, &args[1]);
    args[argc + 1] = NULL;
    char** envp = NULL;
    if (use_env) {
        envp = (char**)malloc(sizeof(char*) * (size_t)(envc + 1));
        _proc_split_into(env_blob, env_blob_len, envc, envp);
        envp[envc] = NULL;
    }
    char* cwdz = (cwd_len > 0) ? _proc_dupz(cwd, cwd_len) : NULL;

    NovaProcChild* c = (NovaProcChild*)nova_alloc_uncollectable(sizeof(NovaProcChild));
    memset(c, 0, sizeof(*c));
    nova_aint_init(&c->refcount, 2);   /* existence + Nova owner */
    nova_aint_init(&c->exited, 0);
    nova_aint_init(&c->killing, 0);
    nova_aint_init(&c->release_done, 0);
    for (int i = 0; i < 3; i++) nova_aint_init(&c->taken[i], 0);
    c->loop = loop;
    c->proc.data = c;
    c->group = (stdio_modes & NOVA_STDIO_TREE_GROUP) != 0;

    uv_stdio_container_t io[3];
    for (int i = 0; i < 3; i++) {
        int mode = (int)((stdio_modes >> (2 * i)) & 3);
        if (i == 0 && input_fd >= 3) {
            io[i].flags = UV_INHERIT_FD;
            io[i].data.fd = (int)input_fd;
        } else if (mode == NOVA_STDIO_PIPED) {
            NovaProcPipe* p = _pp_new(loop);
            uv_pipe_init(loop, &p->handle, 0);
            c->pipes[i] = p;
            io[i].flags = (uv_stdio_flags)(UV_CREATE_PIPE | (i == 0 ? UV_READABLE_PIPE : UV_WRITABLE_PIPE));
            io[i].data.stream = (uv_stream_t*)&p->handle;
        } else if (mode == NOVA_STDIO_INHERIT) {
            io[i].flags = UV_INHERIT_FD;
            io[i].data.fd = i;
        } else {
            io[i].flags = UV_IGNORE;
        }
    }

    uv_process_options_t opts;
    memset(&opts, 0, sizeof(opts));
    opts.exit_cb = _pc_exit_cb;
    opts.file = progz;
    opts.args = args;
    opts.env = envp;
    opts.cwd = cwdz;
    opts.stdio_count = 3;
    opts.stdio = io;
#ifndef _WIN32
    /* Tree.Group (POSIX): UV_PROCESS_DETACHED = setsid() in the child, so its pid is
     * also its process group id and kill(-pid) reaches every descendant. The child
     * loses the parent's controlling terminal (plan 294, risk R4). */
    if (c->group) opts.flags |= UV_PROCESS_DETACHED;
#else
    /* №2157: no console window, no GUI window for the child (see os_process_run).
     * With a Stdio.Inherit slot libuv keeps the inherited console (no
     * CREATE_NO_WINDOW): the child writes to THIS process's console, whose
     * window is the parent's to show or hide. */
    opts.flags |= UV_PROCESS_WINDOWS_HIDE_CONSOLE | UV_PROCESS_WINDOWS_HIDE_GUI;
#endif

    int rc;
    uv_handle_t* spawn_handle = (uv_handle_t*)&c->proc;
#ifdef _WIN32
    if (c->group) {
        spawn_handle = NULL;
        rc = uv_async_init(loop, &c->group_notify, _pc_group_exit);
        if (!rc) {
            spawn_handle = (uv_handle_t*)&c->group_notify;
            spawn_handle->data = c;
            /* No parallel uv_spawn may inherit our temporary stdio duplicates. */
            AcquireSRWLockExclusive(&_proc_spawn_lock);
            rc = _pc_group_start(c, io, program, program_len, argv_blob, argv_blob_len,
                                 argc, env_blob, env_blob_len, envc, use_env, cwd, cwd_len);
            ReleaseSRWLockExclusive(&_proc_spawn_lock);
        }
    } else
#endif
    {
        PROC_SPAWN_SHARED_BEGIN();
#ifndef _WIN32
        /* №2163: glibc blocks all signals (including the GC suspend signal)
         * across fork, and bdwgc's atfork prepare handler then waits on
         * GC_lock, which a stop-the-world collection holds while waiting for
         * THIS thread's ack — a deadlock the collector ends by aborting the
         * process ("Signals delivery fails constantly"). Detach the calling
         * thread from the collector across the spawn: it is never signaled,
         * the collection completes without it, and the atfork handler proceeds
         * once GC_lock is free. The window covers only uv_spawn — no GC
         * allocation may happen inside it. */
        int gc_detached = nova_gc_thread_detach();
#endif
        rc = uv_spawn(loop, &c->proc, &opts);
#ifndef _WIN32
        nova_gc_thread_reattach(gc_detached);
#endif
        PROC_SPAWN_SHARED_END();
        if (!rc) c->pid = c->proc.pid;
    }

    free(progz); free(cwdz);
    _proc_free_str_elems(&args[1], argc);
    free(args);
    _proc_free_str_elems(envp, use_env ? envc : 0);
    free(envp);

    if (rc != 0) {
        /* Spawn failed: nothing is running. Close the (initialised, never started)
         * handles; the close callbacks release the existence units. The Nova
         * units are dropped right here since no Nova value will ever exist. */
        for (int i = 0; i < 3; i++) if (c->pipes[i]) {
            NovaProcPipe* p = c->pipes[i];
            nova_aint_store(&p->stage, PP_CLOSING);
            uv_close((uv_handle_t*)&p->handle, _pp_close_cb);
            int32_t zero = 0;
            if (nova_aint_cas(&p->user_release_done, &zero, 1)) _pp_release(p);
        }
        nova_aint_store(&c->exited, 1);
        if (spawn_handle) uv_close(spawn_handle, _pc_close_cb);
        else _pc_release(c);
        _pc_release(c);   /* Nova unit */
        if (out_err) *out_err = _proc_neg_errno(rc);
        return NULL;
    }
    /* Last cancellation check before publishing the owner. Reap before
     * unwinding through the scoped Ports cleanup in the adapter. */
    if (cancel && (nova_abool_load(&cancel->cancel_requested) ||
                   nova_sched_wait_interrupted(owner, owner_slot, mark))) {
        _pc_kill(c);
        proc_child_release(c);
        if (out_err) *out_err = NOVA_PROCESS_CANCELLED;
        _proc_cancel_at_entry(cancel);
        return NULL;
    }
    return c;
}

void* proc_child_pipe(void* cv, nova_int which) {
    NovaProcChild* c = (NovaProcChild*)cv;
    if (which < 0 || which > 2 || !c->pipes[which]) return NULL;
    int32_t zero = 0;
    if (!nova_aint_cas(&c->taken[which], &zero, 1)) return NULL;   /* handed out once */
    return c->pipes[which];
}

nova_int proc_child_pid(void* cv) { return (nova_int)((NovaProcChild*)cv)->pid; }

nova_int proc_child_try_wait(void* cv, nova_int* out_code, nova_int* out_signal) {
    NovaProcChild* c = (NovaProcChild*)cv;
    if (nova_aint_load(&c->exited) == 0) return 1;
    if (out_code) *out_code = (nova_int)c->exit_status;
    if (out_signal) *out_signal = (nova_int)c->term_signal;
    return 0;
}

nova_int proc_child_wait(void* cv, nova_int* out_code, nova_int* out_signal) {
    NovaProcChild* c = (NovaProcChild*)cv;
    nova_int result = 0;
    int entry_cancel = 0;                           /* the scope was cancelled before the park */
    _pc_acquire(c);
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { fprintf(stderr, "nova/os: child wait outside scope\n"); abort(); }
    NovaFiberQueue* cancel_sc = _proc_cancel_scope(scope);

    if (nova_aint_load(&c->exited) == 0) {
        if (nova_abool_load(&cancel_sc->cancel_requested)) {
            _pc_kill(c);
            entry_cancel = 1;
            goto out;
        }
        nova_wait_publish(&c->wait);
        nova_sched_register_pending(scope, slot, c, _pc_stop_cb);
        nova_sched_park_until(scope, slot, _pc_wait_settled, c);
        nova_sched_unregister_pending(scope, slot);
        nova_wait_retract(&c->wait);
        /* One outcome (rule В6): an exit published before the cancel reports
         * its code; a cancel that was first is applied here, by the owner. */
        if (!nova_io_ready_won(&c->outcome)
            && (nova_io_cancelled(&c->outcome)
                || nova_abool_load(&cancel_sc->cancel_requested))) {
            _pc_kill(c);
            result = NOVA_PROCESS_CANCELLED; goto out;
        }
    }
    if (out_code) *out_code = (nova_int)c->exit_status;
    if (out_signal) *out_signal = (nova_int)c->term_signal;
    result = 0;
out:
    if (entry_cancel) {
        /* The scope was already cancelled when the wait entered: nothing was parked. */
        _pc_release(c);
        _proc_cancel_at_entry(cancel_sc);
        return NOVA_PROCESS_CANCELLED;
    }
    _pc_release(c);
    /* No.2361 (D442): reached only when the PARK was cut by a structural cancellation (the
     * exit that was published first reports its code and never sets `result`). The unit is
     * released, so `c` is not read again. The note is the protocol's safe exit of a cut wait:
     * it throws here unless the cancel mask defers the delivery past the cleanup. */
    /* Not under the cancel mask: a masked wait is one in a cleanup, which runs because that
     * CANCEL is already unwinding -- a note there outlives the cleanup and is delivered a
     * second time, after the block (measured: fixture N5). There the wait answers by value. */
    if (result == NOVA_PROCESS_CANCELLED && !nova_cancel_mask_active()) nova_sched_note_set();
    return result;
}

nova_int proc_child_kill(void* cv, nova_int sig) {
    return _pc_send((NovaProcChild*)cv, (int)sig);
}

nova_int proc_child_wait_ms(void* cv, nova_int ms, nova_int* out_code, nova_int* out_signal) {
    NovaProcChild* c = (NovaProcChild*)cv;
    int64_t deadline = _proc_now_ms() + (ms > 0 ? (int64_t)ms : 0);
    for (;;) {
        if (nova_aint_load(&c->exited) != 0) {
            if (out_code) *out_code = (nova_int)c->exit_status;
            if (out_signal) *out_signal = (nova_int)c->term_signal;
            return 0;
        }
        int64_t left = deadline - _proc_now_ms();
        if (left <= 0) return 1;
        /* A fiber sleep: parks (never blocks the OS thread) and unwinds on scope cancellation. */
        (void)time_sleep_ms((nova_int)(left < 5 ? left : 5));
    }
}

/* Child.cleanup: Terminate, a short grace, Kill (the tree with Tree.Group), then wait
 * until the OS has really reaped the process — callers (and kill_pid) must find it gone. */
static void _pc_reap(NovaProcChild* c) {
    int alive = nova_aint_load(&c->exited) == 0;
    if (!alive) return;            /* gone: its stragglers were swept at exit (_pc_exit_cb) */
    {
        (void)_pc_send(c, 15);
        NovaFiberQueue* scope = _nova_active_scope;
        int64_t deadline = _proc_now_ms() + NOVA_PROC_RELEASE_GRACE_MS;
        while (nova_aint_load(&c->exited) == 0 && _proc_now_ms() < deadline) {
            /* No wait on an interrupted slot (D93). Unshielded, the sleep would throw in
             * the middle of a cleanup; under the mask it answers at once, and the loop
             * spun the whole grace away with the child still alive, leaving a note per
             * turn on the owner -- the last one came out as a foreign, reason-less CANCEL
             * after the block (No.2361: the cut wait unwinds while the child is still
             * dying). A cancelled scope or a fired deadline: skip the grace, go to Kill. */
            if (!scope || !mco_running()) break;
            if (nova_abool_load(&_proc_cancel_scope(scope)->cancel_requested)) break;
            if (nova_sched_pre_cancelled(scope, _nova_active_slot)) break;
            (void)time_sleep_ms(2);
        }
    }
    (void)_pc_send(c, 9);          /* still alive after the grace (a no-op once it exited) */
    if (nova_aint_load(&c->exited) == 0) {
        NovaFiberQueue* scope = _nova_active_scope;
        int slot = _nova_active_slot;
        if (scope) {
            nova_wait_publish(&c->wait);
            nova_sched_park_until(scope, slot, _pc_exited, c);   /* no stop_cb: not cancellable */
            nova_wait_retract(&c->wait);
        }
    }
}

void proc_child_release(void* cv) {
    NovaProcChild* c = (NovaProcChild*)cv;
    if (!c) return;
#ifndef _WIN32
    if (c->pty) { proc_pty_close(c); return; }
#endif
    int32_t zero = 0;
    if (!nova_aint_cas(&c->release_done, &zero, 1)) return;
    _pc_reap(c);                         /* no orphan survives its owner (D492 rule 6) */
    for (int i = 0; i < 3; i++) {
        int32_t z = 0;
        if (c->pipes[i] && nova_aint_cas(&c->taken[i], &z, 1)) _pp_user_close(c->pipes[i]);
    }
#ifdef _WIN32
    if (c->job) { CloseHandle(c->job); c->job = NULL; }
#endif
    _pc_release(c);                      /* Nova unit */
}

/* ─── kill_pid: a process this program holds no Child for ─────────────────── */

#ifdef _WIN32
static nova_int _win_terminate_pid(DWORD pid) {
    HANDLE h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!h) {
        DWORD e = GetLastError();
        if (e == ERROR_INVALID_PARAMETER) return NOVA_PROC_NO_SUCH;
        return e == ERROR_ACCESS_DENIED ? -1 : -5;
    }
    nova_int r = 0;
    if (!TerminateProcess(h, 1)) {
        DWORD code = 0;
        if (GetExitCodeProcess(h, &code) && code != STILL_ACTIVE) r = NOVA_PROC_NO_SUCH;
        else r = -1;
    }
    CloseHandle(h);
    return r;
}
#endif

nova_int proc_kill_pid(nova_int pid, nova_int sig, nova_bool tree) {
    if (pid <= 0) return -22;     /* never "my own group" / "every process" */
#ifdef _WIN32
    if (sig != 9 && sig != 15) return NOVA_PROC_UNSUPPORTED;
    if (!tree) return _win_terminate_pid((DWORD)pid);
    /* One snapshot of the process table, then every descendant of `pid` (parent-id links) and
     * `pid` itself. Between the snapshot and the kill a listed process may die and its number go to
     * a stranger, and a parent id in the snapshot may itself be stale (registry 1866, plan 294 R6).
     * So every kill goes through a HANDLE (a number cannot be reused while a handle is open) and is
     * checked by creation time first: everything must predate the snapshot, and a descendant must be
     * younger than the parent it was listed under. What stays best effort: when `pid` itself is
     * already gone, its listed children cannot be told from children of an earlier holder of the
     * same number — they are taken if they predate the snapshot (documented in D492). */
    FILETIME t0_ft; GetSystemTimeAsFileTime(&t0_ft);
    ULONGLONG t0 = ((ULONGLONG)t0_ft.dwHighDateTime << 32) | t0_ft.dwLowDateTime;
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) return _win_terminate_pid((DWORD)pid);
    size_t cap = 256, n = 0;
    DWORD* pids = (DWORD*)malloc(cap * sizeof(DWORD));
    DWORD* ppids = (DWORD*)malloc(cap * sizeof(DWORD));
    PROCESSENTRY32W e; e.dwSize = sizeof e;
    for (BOOL ok = Process32FirstW(snap, &e); ok; ok = Process32NextW(snap, &e)) {
        if (n == cap) {
            cap *= 2;
            pids = (DWORD*)realloc(pids, cap * sizeof(DWORD));
            ppids = (DWORD*)realloc(ppids, cap * sizeof(DWORD));
        }
        pids[n] = e.th32ProcessID; ppids[n] = e.th32ParentProcessID; n++;
    }
    CloseHandle(snap);
    DWORD* set = (DWORD*)malloc((n + 1) * sizeof(DWORD));
    size_t* parent = (size_t*)malloc((n + 1) * sizeof(size_t));
    size_t m = 0;
    set[m] = (DWORD)pid; parent[m] = (size_t)-1; m++;
    for (size_t i = 0; i < m; i++)                 /* breadth first; m grows while we walk */
        for (size_t j = 0; j < n; j++)
            if (ppids[j] == set[i] && pids[j] != set[i]) {
                int seen = 0;
                for (size_t k = 0; k < m; k++) if (set[k] == pids[j]) { seen = 1; break; }
                if (!seen && m <= n) { set[m] = pids[j]; parent[m] = i; m++; }
            }
    /* Open everything first (handles pin the numbers), then judge by creation time. */
    HANDLE* hs = (HANDLE*)calloc(m, sizeof(HANDLE));
    ULONGLONG* ct = (ULONGLONG*)calloc(m, sizeof(ULONGLONG));
    nova_int root_err = NOVA_PROC_NO_SUCH;
    for (size_t i = 0; i < m; i++) {
        hs[i] = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, set[i]);
        if (!hs[i]) {
            if (i == 0 && GetLastError() == ERROR_ACCESS_DENIED) root_err = -1;
            continue;
        }
        FILETIME c_ft, x_ft, k_ft, u_ft;
        if (GetProcessTimes(hs[i], &c_ft, &x_ft, &k_ft, &u_ft))
            ct[i] = ((ULONGLONG)c_ft.dwHighDateTime << 32) | c_ft.dwLowDateTime;
    }
    nova_int result = root_err;
    for (size_t i = m; i-- > 0;) {                 /* descendants first, the root last */
        if (!hs[i]) continue;
        int ours = ct[i] != 0 && ct[i] < t0;       /* not born after the snapshot */
        if (ours && parent[i] != (size_t)-1 && hs[parent[i]] && ct[parent[i]] != 0)
            ours = ct[i] >= ct[parent[i]];         /* a child is never older than its parent */
        if (ours) {
            if (TerminateProcess(hs[i], 1)) result = 0;
            else {
                DWORD code = 0;
                if (!(GetExitCodeProcess(hs[i], &code) && code != STILL_ACTIVE) && result != 0) result = -1;
            }
        }
        CloseHandle(hs[i]);
    }
    free(pids); free(ppids); free(set); free(parent); free(hs); free(ct);
    return result;
#else
    int r = tree ? kill(-(pid_t)pid, (int)sig) : kill((pid_t)pid, (int)sig);
    if (r == 0) return 0;
    return errno == ESRCH ? NOVA_PROC_NO_SUCH : -(nova_int)errno;
#endif
}

/* ===========================================================================
 * Plan 294 F.4 (D492): pseudo terminal. Windows: ConPTY.
 *
 * Shape (process.h has the contract):
 *   - two uv_pipe pairs; ConPTY gets the blocking ends, we keep the overlapped
 *     ones and open them with uv_pipe_open as two NovaProcPipe (read = the
 *     child's screen, write = its keyboard): the F.1 pull-style read / parked
 *     write code serves the terminal unchanged;
 *   - our own CreateProcessW (libuv cannot attach a pseudo console), started
 *     CREATE_SUSPENDED, put into its Job Object, then resumed: the tree has no
 *     window to escape through (plan 294 probe (b));
 *   - one watcher thread per terminal: waits for the child's exit (or a hang-up
 *     request), kills the stragglers, closes the console. The output pipe ends
 *     only after ClosePseudoConsole (probe (c)), and that call may wait until the
 *     output is drained (R8), so it never runs on a loop thread. The watcher
 *     reports to the loop through a uv_async_t; nothing else crosses threads.
 *
 * Refcount: Nova owner (proc_pty_close) + watcher (released when the async
 * handle is closed, after the watcher thread has ended). Freed on the loop.
 * =========================================================================== */

#ifdef _WIN32

typedef void* NovaHPCON;
typedef HRESULT (WINAPI *NovaPtyCreateFn)(COORD, HANDLE, HANDLE, DWORD, NovaHPCON*);
typedef HRESULT (WINAPI *NovaPtyResizeFn)(NovaHPCON, COORD);
typedef void    (WINAPI *NovaPtyCloseFn)(NovaHPCON);
#ifndef PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
#  define PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE 0x00020016
#endif

/* Looked up at run time: ConPTY exists from Windows 10 1809; older systems get
 * NOVA_PROC_UNSUPPORTED instead of a loader failure of the whole program. */
static NovaPtyCreateFn _pty_create_fn;
static NovaPtyResizeFn _pty_resize_fn;
static NovaPtyCloseFn  _pty_close_fn;
static INIT_ONCE       _pty_api_once = INIT_ONCE_STATIC_INIT;


static BOOL CALLBACK _pty_api_init(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once; (void)param; (void)ctx;
    HMODULE k = GetModuleHandleW(L"kernel32.dll");
    if (k) {
        _pty_create_fn = (NovaPtyCreateFn)(void*)GetProcAddress(k, "CreatePseudoConsole");
        _pty_resize_fn = (NovaPtyResizeFn)(void*)GetProcAddress(k, "ResizePseudoConsole");
        _pty_close_fn  = (NovaPtyCloseFn)(void*)GetProcAddress(k, "ClosePseudoConsole");
    }
    return TRUE;
}

static int _pty_api_ready(void) {
    InitOnceExecuteOnce(&_pty_api_once, _pty_api_init, NULL, NULL);
    return _pty_create_fn && _pty_resize_fn && _pty_close_fn;
}

/* "This process ignores CTRL+C": bit 0 of RTL_USER_PROCESS_PARAMETERS.ConsoleFlags, what
 * SetConsoleCtrlHandler(NULL, TRUE) sets and CreateProcess copies into every child. The field
 * is UNDOCUMENTED and there is no documented getter; winternl.h declares the structure with it
 * hidden in Reserved2[1] (x64 offset 0x18; measured on Windows 10.0.26300.9550). Reading it
 * cannot fault or corrupt anything: the slot lies inside the structure winternl.h declares,
 * whatever it holds. What a WRONG reading could do is worse — clear and then re-set a flag the
 * process never had, leaving a parent that took Ctrl-C ignoring it, silently. So the layout is
 * confirmed once before the flag is ever trusted (_pty_flag_layout_ok), and when it is not, the
 * flag is never touched: the child then inherits the parent's state, as with any CreateProcess. */
#ifndef NOVA_PTY_CONSOLE_FLAGS_SLOT
#  define NOVA_PTY_CONSOLE_FLAGS_SLOT 1
#endif

static RTL_USER_PROCESS_PARAMETERS* _pty_params(void) {
    PEB* peb = (PEB*)NtCurrentTeb()->ProcessEnvironmentBlock;
    return peb ? peb->ProcessParameters : NULL;
}

static int _pty_flag_read(void) {
    RTL_USER_PROCESS_PARAMETERS* pp = _pty_params();
    return pp && ((ULONG)(ULONG_PTR)pp->Reserved2[NOVA_PTY_CONSOLE_FLAGS_SLOT] & 1u) != 0;
}

/* -1 = not decided yet, 0 = rejected (never touch the flag), 1 = confirmed. Decided ONCE, by the
 * first start_pty, under the exclusive _proc_spawn_lock (so no process is created meanwhile). */
static int _pty_flag_layout = -1;

static int _pty_flag_layout_ok(void) {
    if (_pty_flag_layout >= 0) return _pty_flag_layout;
    int ok = 0;
    RTL_USER_PROCESS_PARAMETERS* pp = _pty_params();
    /* 1. Without touching anything: the neighbours are fields documented calls return.
     *    CommandLine (declared by winternl.h) is GetCommandLineW's buffer, and the three slots
     *    after ConsoleFlags are StandardInput / Output / Error, which GetStdHandle reads. */
    if (pp && pp->CommandLine.Buffer == GetCommandLineW() &&
        pp->Reserved2[NOVA_PTY_CONSOLE_FLAGS_SLOT + 1] == GetStdHandle(STD_INPUT_HANDLE) &&
        pp->Reserved2[NOVA_PTY_CONSOLE_FLAGS_SLOT + 2] == GetStdHandle(STD_OUTPUT_HANDLE) &&
        pp->Reserved2[NOVA_PTY_CONSOLE_FLAGS_SLOT + 3] == GetStdHandle(STD_ERROR_HANDLE)) {
        /* 2. The bit must follow SetConsoleCtrlHandler both ways: flip, read, flip back, read. */
        int b = _pty_flag_read();
        SetConsoleCtrlHandler(NULL, b ? FALSE : TRUE);
        int flipped = _pty_flag_read();
        SetConsoleCtrlHandler(NULL, b ? TRUE : FALSE);
        int back = _pty_flag_read();
        ok = flipped == !b && back == b;
    }
    _pty_flag_layout = ok;
    return ok;
}

/* --- UTF-16 command line / environment ---------------------------------- */

typedef struct { wchar_t* p; size_t n, cap; } NovaWBuf;

static void _wb_put(NovaWBuf* b, const wchar_t* s, size_t n) {
    if (b->n + n + 1 > b->cap) {
        size_t cap = b->cap ? b->cap : 256;
        while (b->n + n + 1 > cap) cap *= 2;
        b->p = (wchar_t*)realloc(b->p, cap * sizeof(wchar_t));
        b->cap = cap;
    }
    if (n) memcpy(b->p + b->n, s, n * sizeof(wchar_t));
    b->n += n;
    b->p[b->n] = 0;
}
static void _wb_ch(NovaWBuf* b, wchar_t c) { _wb_put(b, &c, 1); }

/* UTF-8 bytes -> malloc'd NUL-terminated UTF-16. */
static wchar_t* _pty_wide(const uint8_t* s, nova_int len) {
    int n = len > 0 ? MultiByteToWideChar(CP_UTF8, 0, (const char*)s, (int)len, NULL, 0) : 0;
    wchar_t* w = (wchar_t*)malloc(((size_t)n + 1) * sizeof(wchar_t));
    if (n > 0) MultiByteToWideChar(CP_UTF8, 0, (const char*)s, (int)len, w, n);
    w[n] = 0;
    return w;
}

/* One argument, quoted the way CommandLineToArgvW / the MSVC CRT split it back
 * (backslashes double only before a quote). */
static void _pty_quote_arg(NovaWBuf* b, const wchar_t* a) {
    if (a[0] && !wcspbrk(a, L" \t\n\v\"")) { _wb_put(b, a, wcslen(a)); return; }
    _wb_ch(b, L'"');
    for (const wchar_t* p = a;; p++) {
        size_t bs = 0;
        while (*p == L'\\') { bs++; p++; }
        if (!*p) { for (size_t i = 0; i < 2 * bs; i++) _wb_ch(b, L'\\'); break; }
        if (*p == L'"') { for (size_t i = 0; i < 2 * bs + 1; i++) _wb_ch(b, L'\\'); }
        else { for (size_t i = 0; i < bs; i++) _wb_ch(b, L'\\'); }
        _wb_ch(b, *p);
    }
    _wb_ch(b, L'"');
}

static wchar_t* _pty_cmdline(const uint8_t* program, nova_int program_len,
                             const uint8_t* blob, nova_int blob_len, nova_int argc) {
    NovaWBuf b = { NULL, 0, 0 };
    wchar_t* w = _pty_wide(program, program_len);
    _pty_quote_arg(&b, w);
    free(w);
    nova_int pos = 0;
    for (nova_int i = 0; i < argc; i++) {
        nova_int start = pos;
        while (pos < blob_len && blob[pos] != 0) pos++;
        w = _pty_wide(blob + start, pos - start);
        _wb_ch(&b, L' ');
        _pty_quote_arg(&b, w);
        free(w);
        if (pos < blob_len) pos++;
    }
    return b.p;
}

static int _pty_env_cmp(const void* x, const void* y) {
    return CompareStringOrdinal(*(const wchar_t* const*)x, -1, *(const wchar_t* const*)y, -1, TRUE) - 2;
}

/* The explicit environment as a sorted UTF-16 block. Like libuv's uv_spawn (so Command.start
 * and start_pty see the same thing), the variables Windows programs cannot start without are
 * copied from our own environment when the caller left them out. */
static wchar_t* _pty_env_block(const uint8_t* blob, nova_int blob_len, nova_int envc) {
    static const wchar_t* required[] = { L"HOMEDRIVE", L"HOMEPATH", L"LOGONSERVER", L"PATH",
        L"SYSTEMDRIVE", L"SYSTEMROOT", L"TEMP", L"USERDOMAIN", L"USERNAME", L"USERPROFILE", L"WINDIR" };
    size_t nreq = sizeof required / sizeof required[0];
    wchar_t** ents = (wchar_t**)malloc(((size_t)envc + nreq + 1) * sizeof(wchar_t*));
    size_t n = 0;
    nova_int pos = 0;
    for (nova_int i = 0; i < envc; i++) {
        nova_int start = pos;
        while (pos < blob_len && blob[pos] != 0) pos++;
        ents[n++] = _pty_wide(blob + start, pos - start);
        if (pos < blob_len) pos++;
    }
    for (size_t r = 0; r < nreq; r++) {
        size_t klen = wcslen(required[r]);
        int have = 0;
        for (size_t i = 0; i < n && !have; i++)
            have = _wcsnicmp(ents[i], required[r], klen) == 0 && ents[i][klen] == L'=';
        if (have) continue;
        DWORD vlen = GetEnvironmentVariableW(required[r], NULL, 0);
        if (vlen == 0) continue;
        wchar_t* e = (wchar_t*)malloc((klen + 1 + vlen) * sizeof(wchar_t));
        memcpy(e, required[r], klen * sizeof(wchar_t));
        e[klen] = L'=';
        GetEnvironmentVariableW(required[r], e + klen + 1, vlen);
        ents[n++] = e;
    }
    qsort(ents, n, sizeof(wchar_t*), _pty_env_cmp);
    NovaWBuf b = { NULL, 0, 0 };
    for (size_t i = 0; i < n; i++) { _wb_put(&b, ents[i], wcslen(ents[i]) + 1); free(ents[i]); }
    _wb_ch(&b, 0);                       /* the block ends with an empty string */
    if (n == 0) _wb_ch(&b, 0);
    free(ents);
    return b.p;
}

/* --- The terminal handle -------------------------------------------------- */

typedef struct NovaPtyChild {
    uv_async_t      notify;          /* must be first: watcher thread -> loop */
    uv_loop_t*      loop;
    nova_atomic_int refcount;        /* Nova owner + watcher */
    nova_atomic_int exit_seen;       /* the watcher saw the exit (any thread may read) */
    nova_atomic_int exited;          /* published on the loop; wait() parks on it */
    nova_atomic_int watch_done;      /* the watcher is about to end */
    nova_atomic_int notify_closing;
    nova_atomic_int notify_token; /* В7 wake token: one signal is owed while it is 1 */
    nova_atomic_int killing;         /* a kill on purpose (scope cancellation) */
    nova_atomic_int release_done;
    nova_atomic_int console_closed;
    int64_t         exit_status;
    int             pid;
    NovaIoWaitNode   wait;       /* the parked fiber (wait rule В2: woken by pointer) */
    NovaIoOutcome    outcome;    /* one word: READY / CANCELLED, and which was first */
    NovaProcPipe*   in;              /* our write end: the child's keyboard */
    NovaProcPipe*   out;             /* our read end: the child's screen */
    HANDLE          process;
    HANDLE          job;
    HANDLE          hangup;          /* event: close the console now */
    HANDLE          watcher;
    NovaHPCON       hpc;
    SRWLOCK         hpc_lock;
} NovaPtyChild;

static inline void _pty_release(NovaPtyChild* c) {
    if (nova_aint_fetch_sub_release(&c->refcount) == 1) {
        nova_thread_fence_acquire();
        nova_free_uncollectable(c);
    }
}

static nova_bool _pty_exited(void* ctx) { return nova_aint_load(&((NovaPtyChild*)ctx)->exited) != 0; }

/* ClosePseudoConsole exactly once. Any thread; may wait until the output is drained. */
static void _pty_close_console(NovaPtyChild* c) {
    int32_t zero = 0;
    if (!nova_aint_cas(&c->console_closed, &zero, 1)) return;
    AcquireSRWLockExclusive(&c->hpc_lock);
    NovaHPCON h = c->hpc;
    c->hpc = NULL;
    ReleaseSRWLockExclusive(&c->hpc_lock);
    if (h) _pty_close_fn(h);
}

/* Wait rule В7 (mn-coding-conventions.md §16), one wake site per driver: the
 * watcher publishes its state FIRST, then takes the token, and signals the
 * loop only when it took it -- a signal that is already owed is not sent
 * twice. The loop's callback gives the token back BEFORE it re-reads the
 * watcher's state, so whichever side runs second sees the other. */
static void _pty_notify_wake(NovaPtyChild* c) {
    int32_t expected = 0;
    if (nova_aint_cas(&c->notify_token, &expected, 1)) {
        uv_async_send(&c->notify);
    }
}

static void _pty_notify_close_cb(uv_handle_t* h) {
    NovaPtyChild* c = (NovaPtyChild*)h->data;
    if (c->watcher) { CloseHandle(c->watcher); c->watcher = NULL; }
    if (c->process) { CloseHandle(c->process); c->process = NULL; }
    if (c->hangup)  { CloseHandle(c->hangup); c->hangup = NULL; }
    if (c->job)     { CloseHandle(c->job); c->job = NULL; }   /* the tree is already dead */
    _pty_release(c);                                          /* watcher unit */
}

static void _pty_notify_cb(uv_async_t* a) {
    NovaPtyChild* c = (NovaPtyChild*)a->data;
    /* Give the token back first, then read what the watcher published. */
    __atomic_store_n(&c->notify_token, 0, __ATOMIC_SEQ_CST);
    if (nova_aint_load(&c->exit_seen) != 0 && nova_aint_load(&c->exited) == 0) {
        nova_aint_store(&c->exited, 1);
        (void)nova_io_publish_ready(&c->outcome);
        nova_wait_wake(&c->wait);
    }
    int32_t zero = 0;
    if (nova_aint_load(&c->watch_done) != 0 && nova_aint_cas(&c->notify_closing, &zero, 1)) {
        /* The watcher's last act is one more wake signal: let it finish, so that signal is
         * either delivered, or skipped because its token is still owed (libuv closes a handle
         * with a pending signal safely). */
        WaitForSingleObject(c->watcher, INFINITE);
        uv_close((uv_handle_t*)a, _pty_notify_close_cb);
    }
}

static DWORD WINAPI _pty_watch(LPVOID arg) {
    NovaPtyChild* c = (NovaPtyChild*)arg;
    HANDLE hs[2] = { c->process, c->hangup };
    DWORD n = 2;
    for (;;) {
        DWORD r = WaitForMultipleObjects(n, hs, FALSE, INFINITE);
        if (n == 2 && r == WAIT_OBJECT_0 + 1) { _pty_close_console(c); n = 1; continue; }
        break;                                   /* the child exited (or the wait failed) */
    }
    DWORD code = 0;
    GetExitCodeProcess(c->process, &code);
    c->exit_status = (int64_t)code;
    if (c->job) TerminateJobObject(c->job, 1);   /* the tree does not outlive its leader */
    nova_aint_store(&c->exit_seen, 1);
    _pty_notify_wake(c);                         /* wait() returns now, even if the close below waits */
    _pty_close_console(c);                       /* the reader gets end of stream after the last byte */
    nova_aint_store(&c->watch_done, 1);
    _pty_notify_wake(c);
    return 0;
}

/* Kill / Terminate: the whole tree (Job Object), or the child alone when the job could not be
 * set up. Nothing is sent once the child has exited. */
static nova_int _pty_send(NovaPtyChild* c, int sig) {
    if (sig != 9 && sig != 15) return NOVA_PROC_UNSUPPORTED;
    if (nova_aint_load(&c->exit_seen) != 0) return 0;
    if (c->job) { TerminateJobObject(c->job, 1); return 0; }
    if (TerminateProcess(c->process, 1)) return 0;
    DWORD code = 0;
    return (GetExitCodeProcess(c->process, &code) && code != STILL_ACTIVE) ? 0 : -1;
}

static void _pty_kill(NovaPtyChild* c) {
    int32_t was = __atomic_exchange_n((volatile int32_t*)&c->killing, 1, __ATOMIC_ACQ_REL);
    if (!was) (void)_pty_send(c, 9);
}

/* Cancel is a flag (rule В5): publish it, nothing else. The cancel walk
 * readies the parked fiber; the owner of the wait applies the kill. */
static NovaStopMode _pty_stop_cb(void* handle) {
    nova_io_publish_cancel(&((NovaPtyChild*)handle)->outcome);
    return NOVA_STOP_SYNC;
}

static nova_bool _pty_wait_settled(void* ctx) {
    NovaPtyChild* c = (NovaPtyChild*)ctx;
    return nova_aint_load(&c->exited) != 0 || nova_io_cancelled(&c->outcome);
}

/* A pipe that never reached Nova: close it and drop the Nova unit too. */
static void _pty_drop_pipe(NovaProcPipe* p) {
    if (!p) return;
    nova_aint_store(&p->stage, PP_CLOSING);
    uv_close((uv_handle_t*)&p->handle, _pp_close_cb);
    int32_t zero = 0;
    if (nova_aint_cas(&p->user_release_done, &zero, 1)) _pp_release(p);
}

/* uv_pipe_open owns the fd from here on, except for fds 0..2, which libuv duplicates
 * and leaves to us. */
static int _pty_open_pipe(NovaProcPipe* p, uv_file fd) {
    int rc = uv_pipe_open(&p->handle, fd);
    if (rc != 0 || fd <= 2) _close(fd);
    return rc;
}

void* proc_pty_spawn(const uint8_t* program, nova_int program_len,
                     const uint8_t* argv_blob, nova_int argv_blob_len, nova_int argc,
                     const uint8_t* env_blob, nova_int env_blob_len, nova_int envc,
                     nova_bool use_env,
                     const uint8_t* cwd, nova_int cwd_len,
                     nova_int rows, nova_int cols, nova_int* out_err) {
    if (out_err) *out_err = 0;
    if (rows < 1 || cols < 1 || rows > 32767 || cols > 32767) { if (out_err) *out_err = -22; return NULL; }
    if (!_pty_api_ready()) { if (out_err) *out_err = NOVA_PROC_UNSUPPORTED; return NULL; }
    uv_loop_t* loop = nova_current_loop();

    /* Keyboard: ConPTY reads in_fd[0], we write in_fd[1]. Screen: ConPTY writes out_fd[1],
     * we read out_fd[0]. Only our ends are overlapped (UV_NONBLOCK_PIPE). */
    uv_file in_fd[2] = { -1, -1 }, out_fd[2] = { -1, -1 };
    int rc = uv_pipe(in_fd, 0, UV_NONBLOCK_PIPE);
    if (rc != 0) { if (out_err) *out_err = _proc_neg_errno(rc); return NULL; }
    rc = uv_pipe(out_fd, UV_NONBLOCK_PIPE, 0);
    if (rc != 0) {
        _close(in_fd[0]); _close(in_fd[1]);
        if (out_err) *out_err = _proc_neg_errno(rc);
        return NULL;
    }

    NovaProcPipe* pin = _pp_new(loop);
    NovaProcPipe* pout = _pp_new(loop);
    uv_pipe_init(loop, &pin->handle, 0);
    uv_pipe_init(loop, &pout->handle, 0);
    rc = _pty_open_pipe(pin, in_fd[1]);
    int rc2 = _pty_open_pipe(pout, out_fd[0]);
    if (rc == 0) rc = rc2;

    NovaHPCON hpc = NULL;
    if (rc == 0) {
        COORD sz = { (SHORT)cols, (SHORT)rows };
        HRESULT hr = _pty_create_fn(sz, (HANDLE)uv_get_osfhandle(in_fd[0]),
                                    (HANDLE)uv_get_osfhandle(out_fd[1]), 0, &hpc);
        if (FAILED(hr)) { hpc = NULL; rc = (hr == E_INVALIDARG) ? UV_EINVAL : UV_EIO; }
    }

    PROCESS_INFORMATION pi;
    memset(&pi, 0, sizeof pi);
    if (rc == 0) {
        wchar_t* cmdline = _pty_cmdline(program, program_len, argv_blob, argv_blob_len, argc);
        wchar_t* envw = use_env ? _pty_env_block(env_blob, env_blob_len, envc) : NULL;
        wchar_t* cwdw = cwd_len > 0 ? _pty_wide(cwd, cwd_len) : NULL;
        STARTUPINFOEXW si;
        memset(&si, 0, sizeof si);
        si.StartupInfo.cb = sizeof si;
        /* Without STARTF_USESTDHANDLES a child of a process whose own stdio is redirected
         * inherits those handles and writes PAST the terminal (plan 294 probe (c): "hello"
         * landed in the parent's stdout). Empty handles = the pseudo console's. */
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        SIZE_T alen = 0;
        InitializeProcThreadAttributeList(NULL, 1, 0, &alen);
        si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(alen);
        BOOL ok = InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &alen);
        int list_ready = ok;
        if (ok) ok = UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                                               hpc, sizeof hpc, NULL, NULL);
        DWORD err = ok ? 0 : GetLastError();
        if (ok) {
            /* A fresh terminal starts with Ctrl-C ON (POSIX: libuv's child resets every signal to
             * SIG_DFL). The "ignore Ctrl-C" flag of THIS process would otherwise be copied into
             * the child, and 0x03 written to the terminal would do nothing (measured: a test run
             * under a shell that ignores Ctrl-C). Cleared just around CreateProcess, then put back
             * - and only when the flag's layout is confirmed (_pty_flag_layout_ok); otherwise the
             * child inherits our state and Ctrl-C may not reach it if we ignore it. */
            AcquireSRWLockExclusive(&_proc_spawn_lock);
            int ignored = _pty_flag_layout_ok() && _pty_flag_read();
            if (ignored) SetConsoleCtrlHandler(NULL, FALSE);
            ok = CreateProcessW(NULL, cmdline, NULL, NULL, FALSE,
                                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                                envw, cwdw, &si.StartupInfo, &pi);
            err = ok ? 0 : GetLastError();
            if (ignored) SetConsoleCtrlHandler(NULL, TRUE);
            ReleaseSRWLockExclusive(&_proc_spawn_lock);
        }
        if (list_ready) DeleteProcThreadAttributeList(si.lpAttributeList);
        free(si.lpAttributeList);
        free(cmdline); free(envw); free(cwdw);
        if (!ok) rc = uv_translate_sys_error((int)err);
    }
    /* ConPTY holds its own copies of its pipe ends; ours must go, or the screen never ends. */
    _close(in_fd[0]);
    _close(out_fd[1]);

    if (rc != 0) {
        if (hpc) _pty_close_fn(hpc);
        _pty_drop_pipe(pin);
        _pty_drop_pipe(pout);
        if (out_err) *out_err = _proc_neg_errno(rc);
        return NULL;
    }

    NovaPtyChild* c = (NovaPtyChild*)nova_alloc_uncollectable(sizeof(NovaPtyChild));
    memset(c, 0, sizeof(*c));
    nova_aint_init(&c->refcount, 2);
    nova_aint_init(&c->exit_seen, 0);
    nova_aint_init(&c->exited, 0);
    nova_aint_init(&c->watch_done, 0);
    nova_aint_init(&c->notify_closing, 0);
    nova_aint_init(&c->killing, 0);
    nova_aint_init(&c->release_done, 0);
    nova_aint_init(&c->console_closed, 0);
    InitializeSRWLock(&c->hpc_lock);
    c->loop = loop;
    c->in = pin;
    c->out = pout;
    c->hpc = hpc;
    c->process = pi.hProcess;
    c->pid = (int)pi.dwProcessId;

    /* The Job Object is assigned while the child is still suspended: no grandchild can be born
     * outside it (the window [M-294-win-job-suspended] leaves open for Child does not exist here). */
    HANDLE j = CreateJobObjectW(NULL, NULL);
    if (j) {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION li;
        memset(&li, 0, sizeof li);
        li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (SetInformationJobObject(j, JobObjectExtendedLimitInformation, &li, sizeof li) &&
            AssignProcessToJobObject(j, pi.hProcess)) c->job = j;
        else CloseHandle(j);           /* degrades to a single-process kill */
    }

    uv_async_init(loop, &c->notify, _pty_notify_cb);
    c->notify.data = c;
    c->hangup = CreateEventW(NULL, TRUE, FALSE, NULL);
    c->watcher = c->hangup ? CreateThread(NULL, 64 * 1024, _pty_watch, c, 0, NULL) : NULL;
    if (!c->watcher) {
        /* Cannot watch it: do not leave it running. */
        TerminateProcess(pi.hProcess, 1);
        ResumeThread(pi.hThread);
        CloseHandle(pi.hThread);
        WaitForSingleObject(pi.hProcess, 5000);
        _pty_close_console(c);
        if (c->hangup) CloseHandle(c->hangup);
        c->hangup = NULL;
        CloseHandle(c->process);
        c->process = NULL;
        if (c->job) { CloseHandle(c->job); c->job = NULL; }
        _pty_drop_pipe(pin);
        _pty_drop_pipe(pout);
        nova_aint_store(&c->notify_closing, 1);
        uv_close((uv_handle_t*)&c->notify, NULL);
        /* the struct is leaked on purpose: the closing async handle still points into it */
        if (out_err) *out_err = -12;
        return NULL;
    }
    ResumeThread(pi.hThread);
    CloseHandle(pi.hThread);
    return c;
}

nova_int proc_pty_read(void* pv, uint8_t* buf, nova_int cap) {
    return proc_pipe_read(((NovaPtyChild*)pv)->out, buf, cap);
}

nova_int proc_pty_write(void* pv, const uint8_t* buf, nova_int len) {
    return proc_pipe_write(((NovaPtyChild*)pv)->in, buf, len);
}

nova_int proc_pty_resize(void* pv, nova_int rows, nova_int cols) {
    NovaPtyChild* c = (NovaPtyChild*)pv;
    if (rows < 1 || cols < 1 || rows > 32767 || cols > 32767) return -22;
    nova_int r;
    AcquireSRWLockShared(&c->hpc_lock);
    if (!c->hpc) r = NOVA_PROC_CLOSED;
    else {
        COORD sz = { (SHORT)cols, (SHORT)rows };
        r = SUCCEEDED(_pty_resize_fn(c->hpc, sz)) ? 0 : -5;
    }
    ReleaseSRWLockShared(&c->hpc_lock);
    return r;
}

nova_int proc_pty_pid(void* pv) { return (nova_int)((NovaPtyChild*)pv)->pid; }

nova_int proc_pty_try_wait(void* pv, nova_int* out_code, nova_int* out_signal) {
    NovaPtyChild* c = (NovaPtyChild*)pv;
    if (nova_aint_load(&c->exited) == 0) return 1;
    if (out_code) *out_code = (nova_int)c->exit_status;
    if (out_signal) *out_signal = 0;   /* Windows: never a signal (D492 table 3.4) */
    return 0;
}

nova_int proc_pty_wait(void* pv, nova_int* out_code, nova_int* out_signal) {
    NovaPtyChild* c = (NovaPtyChild*)pv;
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    if (!scope) { fprintf(stderr, "nova/os: pty wait outside scope\n"); abort(); }
    NovaFiberQueue* cancel_sc = _proc_cancel_scope(scope);
    if (nova_aint_load(&c->exited) == 0) {
        if (nova_abool_load(&cancel_sc->cancel_requested)) {
            _pty_kill(c);
            /* Nothing is parked yet (see _proc_cancel_at_entry). */
            _proc_cancel_at_entry(cancel_sc);
            return NOVA_PROCESS_CANCELLED;
        }
        nova_wait_publish(&c->wait);
        nova_sched_register_pending(scope, slot, c, _pty_stop_cb);
        nova_sched_park_until(scope, slot, _pty_wait_settled, c);
        nova_sched_unregister_pending(scope, slot);
        nova_wait_retract(&c->wait);
        /* One outcome (rule В6): an exit published before the cancel reports
         * its code; a cancel that was first is applied here, by the owner. */
        if (!nova_io_ready_won(&c->outcome)
            && (nova_io_cancelled(&c->outcome)
                || nova_abool_load(&cancel_sc->cancel_requested))) {
            _pty_kill(c);
            /* No.2361 (D442): the park is unregistered and the wait retracted above; the
             * exit that was published first reports its code instead. */
            if (!nova_cancel_mask_active()) nova_sched_note_set();   /* as proc_child_wait */
            return NOVA_PROCESS_CANCELLED;
        }
    }
    if (out_code) *out_code = (nova_int)c->exit_status;
    if (out_signal) *out_signal = 0;
    return 0;
}

nova_int proc_pty_kill(void* pv, nova_int sig) { return _pty_send((NovaPtyChild*)pv, (int)sig); }

void proc_pty_close(void* pv) {
    NovaPtyChild* c = (NovaPtyChild*)pv;
    if (!c) return;
    int32_t zero = 0;
    if (!nova_aint_cas(&c->release_done, &zero, 1)) return;
    /* Our ends first: a console whose output nobody drains would hold the hang-up (R8). */
    _pp_user_close(c->in);
    _pp_user_close(c->out);
    if (nova_aint_load(&c->exited) == 0) {
        SetEvent(c->hangup);                 /* hang up: the console goes, its processes are told */
        NovaFiberQueue* scope = _nova_active_scope;
        int64_t deadline = _proc_now_ms() + NOVA_PROC_RELEASE_GRACE_MS;
        while (nova_aint_load(&c->exited) == 0 && _proc_now_ms() < deadline) {
            if (!scope || !mco_running()) break;             /* No.2361, as _pc_reap: no wait on an
             * interrupted slot -- under the mask it answers at once and notes the owner. */
            if (nova_abool_load(&_proc_cancel_scope(scope)->cancel_requested)) break;
            if (nova_sched_pre_cancelled(scope, _nova_active_slot)) break;
            (void)time_sleep_ms(2);
        }
        (void)_pty_send(c, 9);               /* still there after the grace */
        if (nova_aint_load(&c->exited) == 0) {
            scope = _nova_active_scope;
            int slot = _nova_active_slot;
            if (scope) {
                nova_wait_publish(&c->wait);
                nova_sched_park_until(scope, slot, _pty_exited, c);   /* not cancellable */
                nova_wait_retract(&c->wait);
            }
        }
    }
    _pty_release(c);                         /* Nova unit */
}

#else  /* POSIX: plan 294 F.3, controlling terminal through a PTY master. */


static int _pty_size_ok(nova_int rows, nova_int cols) {
    return rows >= 1 && rows <= 32767 && cols >= 1 && cols <= 32767;
}

/* libuv reaps only the children IT spawned (waitpid on each of their pids), so this
 * fork is reaped here — by its own pid, never waitpid(-1), which would steal libuv's. */
static void _pty_sigchld_cb(uv_signal_t* h, int signum) {
    (void)signum;
    NovaProcChild* c = (NovaProcChild*)h->data;
    if (nova_aint_load(&c->exited) != 0) return;
    /* №2038: without a recorded pid, waitpid(0) would reap ANY child of our
     * own process group (stealing one of libuv's) and the exit path would
     * then sweep a group id of 0 — kill(0) is our own group. */
    if (c->pid <= 0) return;
    int status = 0;
    pid_t r;
    do r = waitpid((pid_t)c->pid, &status, WNOHANG); while (r == -1 && errno == EINTR);
    if (r == 0) return;                          /* the SIGCHLD of another child */
    int64_t code = -1;                           /* r == -1: reaped by someone else, cause unknown */
    int sig = 0;
    if (r == (pid_t)c->pid) {
        if (WIFEXITED(status)) code = WEXITSTATUS(status);
        else if (WIFSIGNALED(status)) { code = 0; sig = WTERMSIG(status); }
        else return;                             /* not an exit (no WUNTRACED: cannot happen) */
    }
    uv_signal_stop(h);
    _pc_note_exit(c, code, sig);
    uv_close((uv_handle_t*)h, _pc_close_cb);     /* existence unit */
}

static int _pty_cloexec_pipe(int fds[2]) {
#ifdef __linux__
    return pipe2(fds, O_CLOEXEC);
#else
    if (pipe(fds) != 0) return -1;
    (void)fcntl(fds[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(fds[1], F_SETFD, FD_CLOEXEC);
    return 0;
#endif
}

/* In the forked child: async-signal-safe calls only. Never returns. */
static void _pty_child_exec(int slave, int errfd, const char* file, char** args,
                            char** envp, const char* cwd) {
    int n;
    for (n = 1; n < 32; n++) {                   /* the parent's dispositions (SIG_IGN of SIGPIPE, ...) */
        if (n == SIGKILL || n == SIGSTOP) continue;
        (void)signal(n, SIG_DFL);
    }
    if (setsid() < 0) goto fail;                 /* a new session, no controlling terminal yet */
    if (ioctl(slave, TIOCSCTTY, 0) < 0) goto fail;   /* ... and now the PTY is it */
    if (dup2(slave, 0) < 0 || dup2(slave, 1) < 0 || dup2(slave, 2) < 0) goto fail;
    if (slave > 2) (void)close(slave);
    if (cwd && chdir(cwd) < 0) goto fail;
    if (envp) environ = envp;
    {
        sigset_t none;
        sigemptyset(&none);
        (void)sigprocmask(SIG_SETMASK, &none, NULL);
    }
    execvp(file, args);
fail:
    {
        int e = errno;
        ssize_t w;
        do w = write(errfd, &e, sizeof e); while (w < 0 && errno == EINTR);
    }
    _exit(127);
}

void* proc_pty_spawn(const uint8_t* program, nova_int program_len,
                     const uint8_t* argv_blob, nova_int argv_blob_len, nova_int argc,
                     const uint8_t* env_blob, nova_int env_blob_len, nova_int envc,
                     nova_bool use_env,
                     const uint8_t* cwd, nova_int cwd_len,
                     nova_int rows, nova_int cols, nova_int* out_err) {
    if (out_err) *out_err = 0;
    if (!_pty_size_ok(rows, cols)) { if (out_err) *out_err = -22; return NULL; }
    uv_loop_t* loop = nova_current_loop();

    /* 1. The terminal: the master stays here, the slave becomes the child's stdio. Both
     *    close-on-exec, so no other child spawned meanwhile keeps the terminal open. */
#ifdef __linux__
    int master = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC);
#else
    int master = posix_openpt(O_RDWR | O_NOCTTY);
    if (master >= 0) (void)fcntl(master, F_SETFD, FD_CLOEXEC);
#endif
    if (master < 0) { if (out_err) *out_err = -(nova_int)errno; return NULL; }
    char slave_name[128];
    int slave = -1;
    if (grantpt(master) != 0 || unlockpt(master) != 0 ||
        ptsname_r(master, slave_name, sizeof slave_name) != 0 ||
        (slave = open(slave_name, O_RDWR | O_NOCTTY | O_CLOEXEC)) < 0) {
        int e = errno;
        (void)close(master);
        if (out_err) *out_err = -(nova_int)(e ? e : EIO);
        return NULL;
    }
    struct winsize ws;
    memset(&ws, 0, sizeof ws);
    ws.ws_row = (unsigned short)rows;
    ws.ws_col = (unsigned short)cols;
    (void)ioctl(master, TIOCSWINSZ, &ws);        /* the size the child sees from its first instruction */

    /* 2. Everything the child needs, made before fork. */
    int errpipe[2];
    if (_pty_cloexec_pipe(errpipe) != 0) {
        int e = errno;
        (void)close(slave); (void)close(master);
        if (out_err) *out_err = -(nova_int)e;
        return NULL;
    }
    char* progz = _proc_dupz(program, program_len);
    char** args = (char**)malloc(sizeof(char*) * (size_t)(argc + 2));
    args[0] = progz;
    _proc_split_into(argv_blob, argv_blob_len, argc, &args[1]);
    args[argc + 1] = NULL;
    char** envp = NULL;
    if (use_env) {
        envp = (char**)malloc(sizeof(char*) * (size_t)(envc + 1));
        _proc_split_into(env_blob, env_blob_len, envc, envp);
        envp[envc] = NULL;
    }
    char* cwdz = (cwd_len > 0) ? _proc_dupz(cwd, cwd_len) : NULL;

    NovaProcChild* c = (NovaProcChild*)nova_alloc_uncollectable(sizeof(NovaProcChild));
    memset(c, 0, sizeof(*c));
    nova_aint_init(&c->refcount, 2);   /* existence (sigchld close_cb) + Nova owner */
    nova_aint_init(&c->exited, 0);
    nova_aint_init(&c->killing, 0);
    nova_aint_init(&c->release_done, 0);
    for (int i = 0; i < 3; i++) nova_aint_init(&c->taken[i], 1);   /* no pipes to hand out */
    c->loop = loop;
    c->group = 1;                      /* the child leads its session: kill reaches the tree */
    c->pty = 1;
    uv_signal_init(loop, &c->sigchld);
    c->sigchld.data = c;
    /* Watching BEFORE fork: an exit cannot slip between fork and the watch. */
    int src = uv_signal_start(&c->sigchld, _pty_sigchld_cb, SIGCHLD);

    pid_t pid = -1;
    int fork_errno = 0;
    if (src == 0) {
        /* Signals blocked across fork (libuv's uv_spawn does the same): the child must not
         * run a parent handler before it has reset the dispositions. */
        sigset_t all, old;
        sigfillset(&all);
        sigdelset(&all, SIGKILL); sigdelset(&all, SIGSTOP); sigdelset(&all, SIGTRAP);
        sigdelset(&all, SIGSEGV); sigdelset(&all, SIGBUS);  sigdelset(&all, SIGILL);
        sigdelset(&all, SIGSYS);  sigdelset(&all, SIGABRT);
        /* №2163: detach from the collector across the signal-blocked fork —
         * see proc_spawn. */
        int gc_detached = nova_gc_thread_detach();
        (void)pthread_sigmask(SIG_BLOCK, &all, &old);
        pid = fork();
        if (pid == 0) _pty_child_exec(slave, errpipe[1], progz, args, envp, cwdz);
        fork_errno = errno;
        (void)pthread_sigmask(SIG_SETMASK, &old, NULL);
        nova_gc_thread_reattach(gc_detached);
    }
    (void)close(slave);
    (void)close(errpipe[1]);

    /* 3. Did exec happen? The pipe closes on exec (0 bytes) or carries the child's errno. */
    int child_errno = 0;
    if (pid > 0) {
        ssize_t n;
        do n = read(errpipe[0], &child_errno, sizeof child_errno); while (n < 0 && errno == EINTR);
        if (n != (ssize_t)sizeof child_errno) child_errno = 0;
        else if (child_errno == 0) child_errno = EIO;
    }
    (void)close(errpipe[0]);
    free(progz); free(cwdz);
    _proc_free_str_elems(&args[1], argc);
    free(args);
    _proc_free_str_elems(envp, use_env ? envc : 0);
    free(envp);

    if (src != 0 || pid < 0 || child_errno != 0) {
        nova_int err = src != 0 ? _proc_neg_errno(src) : pid < 0 ? -(nova_int)fork_errno
                                                              : -(nova_int)child_errno;
        if (pid > 0) {                 /* the child is in _exit(127): reap it here */
            int st;
            while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
        }
        (void)close(master);
        nova_aint_store(&c->exited, 1);
        if (src == 0) uv_signal_stop(&c->sigchld);
        uv_close((uv_handle_t*)&c->sigchld, _pc_close_cb);   /* existence unit */
        _pc_release(c);                                      /* Nova unit */
        if (out_err) *out_err = err;
        return NULL;
    }
    c->pid = (int)pid;

    /* 4. The master as a libuv stream: read / write park the fiber like any pipe. */
    NovaProcPipe* p = _pp_new(loop);
    p->eio_eof = 1;
    uv_pipe_init(loop, &p->handle, 0);
    int orc = uv_pipe_open(&p->handle, master);
    if (orc != 0) {
        (void)close(master);           /* the hangup: SIGHUP to the session */
        (void)kill(-pid, SIGKILL);
        nova_aint_store(&p->stage, PP_CLOSING);
        uv_close((uv_handle_t*)&p->handle, _pp_close_cb);
        int32_t zero = 0;
        if (nova_aint_cas(&p->user_release_done, &zero, 1)) _pp_release(p);
        int32_t z2 = 0;
        if (nova_aint_cas(&c->release_done, &z2, 1)) _pc_release(c);   /* the watcher reaps it */
        if (out_err) *out_err = _proc_neg_errno(orc);
        return NULL;
    }
    c->master = p;
    return c;
}

nova_int proc_pty_resize(void* cv, nova_int rows, nova_int cols) {
    NovaProcChild* c = (NovaProcChild*)cv;
    if (!_pty_size_ok(rows, cols)) return -22;
    if (nova_aint_load(&c->exited) != 0) return NOVA_PROC_CLOSED;
    NovaProcPipe* p = c->master;
    if (!p || nova_aint_load(&p->stage) >= PP_CLOSING) return NOVA_PROC_CLOSED;
    uv_os_fd_t fd;
    if (uv_fileno((uv_handle_t*)&p->handle, &fd) != 0) return NOVA_PROC_CLOSED;
    struct winsize ws;
    memset(&ws, 0, sizeof ws);
    ws.ws_row = (unsigned short)rows;
    ws.ws_col = (unsigned short)cols;
    /* The kernel sends SIGWINCH to the terminal's foreground process group. */
    if (ioctl(fd, TIOCSWINSZ, &ws) != 0) return -(nova_int)errno;
    return 0;
}

void proc_pty_close(void* cv) {
    NovaProcChild* c = (NovaProcChild*)cv;
    if (!c) return;
    int32_t zero = 0;
    if (!nova_aint_cas(&c->release_done, &zero, 1)) return;
    /* Closing the master hangs the terminal up (SIGHUP); then give the session its grace. */
    if (c->master) _pp_user_close(c->master);
    if (nova_aint_load(&c->exited) == 0) {
        NovaFiberQueue* scope = _nova_active_scope;
        int64_t deadline = _proc_now_ms() + NOVA_PROC_RELEASE_GRACE_MS;
        while (nova_aint_load(&c->exited) == 0 && _proc_now_ms() < deadline) {
            if (!scope || !mco_running()) break;             /* No.2361, as _pc_reap: no wait on an
             * interrupted slot -- under the mask it answers at once and notes the owner. */
            if (nova_abool_load(&_proc_cancel_scope(scope)->cancel_requested)) break;
            if (nova_sched_pre_cancelled(scope, _nova_active_slot)) break;
            (void)time_sleep_ms(2);
        }
        (void)_pc_send(c, 9);
        if (nova_aint_load(&c->exited) == 0 && scope) {
            int slot = _nova_active_slot;
            nova_wait_publish(&c->wait);
            nova_sched_park_until(scope, slot, _pc_exited, c);
            nova_wait_retract(&c->wait);
        }
    }
    _pc_release(c);                    /* Nova unit */
}


nova_int proc_pty_read(void* pv, uint8_t* buf, nova_int cap) {
    return proc_pipe_read(((NovaProcChild*)pv)->master, buf, cap);
}
nova_int proc_pty_write(void* pv, const uint8_t* buf, nova_int len) {
    return proc_pipe_write(((NovaProcChild*)pv)->master, buf, len);
}
nova_int proc_pty_pid(void* pv) { return (nova_int)((NovaProcChild*)pv)->pid; }
nova_int proc_pty_wait(void* pv, nova_int* code, nova_int* sig) { return proc_child_wait(pv, code, sig); }
nova_int proc_pty_try_wait(void* pv, nova_int* code, nova_int* sig) { return proc_child_try_wait(pv, code, sig); }
nova_int proc_pty_kill(void* pv, nova_int sig) { return proc_child_kill(pv, sig); }
#endif
