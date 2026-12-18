/* Plan 176 Ф.2 (D323); M:N-safety redesign [M-fs-tls-mn-race] (2026-07-08):
 * nova_rt/fs.c — async filesystem stdlib via libuv uv_fs_*.
 *
 * Park/wake/cancel pattern (identical to net.c / process.c; the eight waiting
 * rules, mn-coding-conventions.md §16):
 *   1. Allocate a request UNCOLLECTABLE with two existence units: the
 *      waiter's and the completion callback's. Whoever releases the last unit
 *      cleans the uv_fs_t up and frees the request.
 *   2. Issue uv_fs_* on nova_current_loop() with _fs_cb.
 *   3. register_pending(stop_cb) + park; the completion callback (loop thread)
 *      wakes the waiter by pointer through the wait node.
 *   4. Resume: read req.result, drop the waiter's unit.
 *
 * Cancel is a flag, not an action (rule В5). _fs_stop_cb — whoever runs it,
 * the cancel walk of a scope or the deadline of a `supervised` block — only
 * publishes `cancelled` and returns SYNC: the walk readies the parked fiber,
 * the canceller closes nothing. The OWNER applies the cancel, in one site
 * (_fs_cancel_apply): readiness first (rule В6 — a request whose callback
 * already landed returns its result), then uv_cancel, then the owner leaves.
 * An in-flight syscall cannot be interrupted: its callback lands later on a
 * request the waiter has left. That is why the request is uncollectable and
 * why `keepalive` roots the caller's buffer until the callback: the pool
 * thread still writes into it after the fiber is gone.
 *
 * Errors: UV_E* is translated to a stable POSIX errno (so the Nova-side
 * kind_from_errno is platform-independent) and returned NEGATED.
 *
 * NO __thread/__declspec(thread) result slots (net.c Д2 fix, applied here —
 * see fs.h for the full rationale): stat lands in a caller-owned image buffer,
 * realpath returns its GC string directly from the resolving call, and scandir
 * is handle-based. Invariant: grep -n "thread)" fs.c == 0.
 */
#ifndef NOVA_USE_LIBUV
#  error "Plan 176 Ф.2: NOVA_USE_LIBUV required."
#endif

#include "fs.h"
#include "io_wait.h"
#include <string.h>
#include <stdlib.h>
#include <stdio.h>
#include <sys/stat.h>
#if !defined(_WIN32)
#  include <fcntl.h>
#  include <unistd.h>
#  include <errno.h>
#endif

/* ─── UV error → POSIX errno (kind_from_errno-stable) ───────────────── */

static int _fs_errno(int uvrc) {
    switch (uvrc) {
        case UV_ENOENT:    return 2;
        case UV_EPERM:     return 1;
        case UV_EINTR:     return 4;
        case UV_EAGAIN:    return 11;
        case UV_EACCES:    return 13;
        case UV_EEXIST:    return 17;
        case UV_EXDEV:     return 18;
        case UV_ENOTDIR:   return 20;
        case UV_EISDIR:    return 21;
        case UV_EINVAL:    return 22;
        case UV_ENOSPC:    return 28;
        case UV_EROFS:     return 30;
        case UV_EPIPE:     return 32;
        case UV_ENOTEMPTY: return 39;
        /* Unmapped: return a positive code that kind_from_errno funnels to
         * Other(raw). Negate the UV code so it stays distinctive. */
        default:           return uvrc < 0 ? -uvrc : uvrc;
    }
}

/* Negative POSIX errno for a failed uv result (what the Nova hooks return). */
static nova_int _fs_fail(int uvrc) {
    return (nova_int)(-_fs_errno(uvrc));
}

/* ─── Request + park/wake plumbing ─────────────────────────────────── */

typedef struct {
    NovaFiberQueue* scope;       /* where the request's fiber parks (cancel reach) */
    NovaFiberQueue* cancel_scope;
    int             slot;
    nova_bool       drain;
    nova_bool       interrupted;
    NovaIoWaitNode    wait;        /* the parked fiber (wait rule В2: woken by pointer) */
    NovaIoOutcome    outcome;     /* one word: READY / CANCELLED, and which was first */
    nova_atomic_int  owners;     /* waiter unit + callback unit */
    const void*      keepalive;  /* the caller's buffer, rooted until the callback */
    uv_fs_t         req;
    uv_dirent_t     cur_ent;     /* valid until the next cursor advance */
} _NovaFsReq;

static void _fs_done(_NovaFsReq* fr);

static void _fs_release(_NovaFsReq* fr) {
    if (nova_aint_fetch_sub_release(&fr->owners) == 1) {
        nova_thread_fence_acquire();
        uv_fs_req_cleanup(&fr->req);
        nova_free_uncollectable(fr);
    }
}

/* The waiter is through with the request. The uv_fs_t is cleaned here only
 * once its callback has landed: a cancelled waiter leaves while the pool
 * thread may still be inside the syscall, reading the request's buffers --
 * then the callback's own release cleans up. */
static void _fs_done(_NovaFsReq* fr) {
    /* Both the normal return and an unwinding CANCEL relinquish the waiter.
     * Snapshot before dropping the reference: the callback may be done. */
    nova_bool interrupted = fr->interrupted;
    NovaFiberQueue* source = fr->cancel_scope;
    _fs_release(fr);
    if (interrupted) nova_sched_wait_cancelled(source);
}

/* The loop a late completion of this request is delivered on. */
static uv_loop_t* req_loop(_NovaFsReq* fr) { return fr->req.loop; }

static void _fs_discard_close_cb(uv_fs_t* req) {
    uv_fs_req_cleanup(req);
    free(req);
}

/* Only for a rejected submission: no callback or worker owns the fd.
 * Never retry a completed close, even on error: the number may be reused. */
static int _fs_close_sync(uv_file fd) {
    uv_fs_t fallback;
    int rc = uv_fs_close(NULL, &fallback, fd, NULL);
    uv_fs_req_cleanup(&fallback);
    return rc;
}

/* A cancelled request that completes anyway leaves no resource behind: an
 * open that went through in the pool thread produced a descriptor nobody
 * will close -- close it here, on the loop thread, after the callback. */
static void _fs_discard(_NovaFsReq* fr) {
    if (fr->req.fs_type == UV_FS_OPEN && fr->req.result >= 0) {
        uv_fs_t* creq = (uv_fs_t*)malloc(sizeof(*creq));
        uv_file fd = (uv_file)fr->req.result;
        if (creq) {
            if (uv_fs_close(req_loop(fr), creq, fd, _fs_discard_close_cb) == 0) return;
            uv_fs_req_cleanup(creq);
            free(creq);
        }
        /* No callback owns the descriptor if allocation or submission failed. */
        (void)_fs_close_sync(fd);
    }
}

static void _fs_cb(uv_fs_t* req) {
    _NovaFsReq* fr = (_NovaFsReq*)req->data;
    /* The pool thread is done with the caller's buffer. */
    fr->keepalive = NULL;
    if (!nova_io_publish_ready(&fr->outcome)) {
        /* The cancel was first: the waiter has left. */
        _fs_discard(fr);
    }
    nova_wait_wake(&fr->wait);
    _fs_release(fr);
}

/* Rule В5: publish the flag, nothing else. The cancel walk readies the
 * parked fiber (SYNC); the owner applies the cancel in _fs_cancel_apply. */
static NovaStopMode _fs_stop_cb(void* handle) {
    _NovaFsReq* fr = (_NovaFsReq*)handle;
    nova_io_publish_cancel(&fr->outcome);
    return NOVA_STOP_SYNC;
}

static inline NovaFiberQueue* _fs_cancel_scope(NovaFiberQueue* scope) {
    mco_coro* rc = mco_running();
    if (rc) {
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(rc);
        if (base && base->_nova_parent_scope) {
            return (NovaFiberQueue*)base->_nova_parent_scope;
        }
    }
    return scope;
}

static _NovaFsReq* _fs_begin(void* keepalive) {
    _NovaFsReq* fr = (_NovaFsReq*)nova_alloc_uncollectable(sizeof(_NovaFsReq));
    memset(fr, 0, sizeof(*fr));
    nova_io_outcome_init(&fr->outcome);
    nova_aint_init(&fr->owners, 2);
    fr->keepalive = keepalive;
    fr->req.data = fr;
    fr->scope = _nova_active_scope;
    fr->slot  = _nova_active_slot;
    if (!fr->scope) {
        fprintf(stderr, "nova/fs: filesystem op outside a supervised scope\n");
        abort();
    }
    fr->cancel_scope = _fs_cancel_scope(fr->scope);
    /* Published before any request is issued: the completion callback may
     * land before the park (see _fs_wait). */
    nova_wait_publish(&fr->wait);
    return fr;
}

static nova_bool _fs_ready(void* arg) {
    _NovaFsReq* fr = (_NovaFsReq*)arg;
    return nova_io_settled(&fr->outcome);
}

/* The one site that applies a cancel — run by the owner after its wake. */
static void _fs_cancel_apply(_NovaFsReq* fr) {
    /* Best-effort: uv_cancel reaches a request that is still queued; one
     * already inside the syscall runs to its callback. */
    uv_cancel((uv_req_t*)&fr->req);
}

/* Park until the issued request completes. Returns req.result (>= 0 or the
 * negative UV code). */
static ssize_t _fs_wait(_NovaFsReq* fr, int issue_rc) {
    if (issue_rc < 0) {
        nova_wait_retract(&fr->wait);
        nova_aint_store(&fr->owners, 1);  /* no callback, caller owns cleanup */
        return issue_rc;
    }
    NovaFiberQueue* scope = fr->scope;
    int slot = fr->slot;
    /* A submitted close must finish even during cancellation. The directory
     * fsync protocol also owns an fd until its final close. */
    nova_bool protected_op = fr->req.fs_type == UV_FS_CLOSE || fr->drain;
    if (!protected_op) {
        nova_sched_register_pending(scope, slot, fr, _fs_stop_cb);
        if (nova_abool_load(&fr->cancel_scope->cancel_requested)) _fs_stop_cb(fr);
    }
    nova_sched_park_until(scope, slot, _fs_ready, fr);
    if (!protected_op) nova_sched_unregister_pending(scope, slot);
    nova_wait_retract(&fr->wait);
    /* A winning open transfers the descriptor. A later cancel cannot jump
     * over the caller taking possession of it. */
    if (nova_io_ready_won(&fr->outcome)) return (ssize_t)fr->req.result;

    if (!nova_io_ready(&fr->outcome)) _fs_cancel_apply(fr);
    fr->interrupted = true;
    return UV_ECANCELED;  /* _fs_done delivers after dropping our unit */
}

/* Result → Nova int (fd / count on success, negated POSIX errno on failure). */
static nova_int _fs_ret(ssize_t r) {
    return (r < 0) ? _fs_fail((int)r) : (nova_int)r;
}

static nova_str _fs_cstr(const char* s) {
    if (!s) { nova_str z; z.ptr = NULL; z.len = 0; return z; }
    size_t n = strlen(s);
    char* p = (char*)nova_alloc(n + 1);
    memcpy(p, s, n + 1);
    nova_str out;
    out.ptr = (const uint8_t*)p;
    out.len = (nova_int)n;
    return out;
}

/* Portable OPEN_* bitset → platform UV_FS_O_* flags (ffi.nv: 1/2/4/8/16/32). */
static int _open_flags(int nf) {
    int rd = nf & 1, wr = nf & 2, ap = nf & 4, tr = nf & 8, cr = nf & 16, ex = nf & 32;
    int f = 0;
    if (rd && (wr || ap))   f |= UV_FS_O_RDWR;
    else if (wr || ap)      f |= UV_FS_O_WRONLY;
    else                    f |= UV_FS_O_RDONLY;
    if (ap) f |= UV_FS_O_APPEND;
    if (tr) f |= UV_FS_O_TRUNC;
    if (cr) f |= UV_FS_O_CREAT;
    if (ex) f |= UV_FS_O_EXCL;
    return f;
}

/* ─── open / close / read / write ──────────────────────────────────── */

nova_int fs_open(const uint8_t* path, nova_int flags, nova_int mode) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_open(nova_current_loop(), &fr->req, (const char*)path,
                        _open_flags((int)flags), (int)mode, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_close(nova_int fd) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_close(nova_current_loop(), &fr->req, (uv_file)fd, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    if (rc < 0) r = _fs_close_sync((uv_file)fd);
    return _fs_ret(r);
}

/* The open object, not its path, is checked. Never occupy a missing
 * standard descriptor across spawn. A FIFO with no writer cannot park us. */
nova_int fs_open_checked(const uint8_t* path, nova_bool regular, nova_bool no_follow_final) {
#ifdef __linux__
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_open(nova_current_loop(), &fr->req, (const char*)path,
                        O_RDONLY | O_CLOEXEC | (no_follow_final ? O_NOFOLLOW : 0) | O_NONBLOCK | O_NOCTTY, 0, _fs_cb);
    ssize_t opened = _fs_wait(fr, rc);
    _fs_done(fr);
    if (opened < 0) return _fs_ret(opened);
    int fd = (int)opened;
    struct stat st;
    int err = fstat(fd, &st) < 0 ? errno : 0;
    if (!err && !S_ISREG(st.st_mode)) {
        if (regular) err = EINVAL;
        else if (!S_ISDIR(st.st_mode)) err = ENOTSUP;
    }
    if (!err && fcntl(fd, F_SETFL, 0) < 0) err = errno;
    if (err) { close(fd); return -err; }
    if (fd < 3) {
        int copy = fcntl(fd, F_DUPFD_CLOEXEC, 3);
        err = errno;
        close(fd);
        return copy < 0 ? -err : copy;
    }
    return fd;
#else
    (void)path; (void)regular; (void)no_follow_final;
    return -95; /* Unsupported */
#endif
}

void proc_close_input(nova_int fd) {
#ifdef __linux__
    /* UV_FS_CLOSE is a protected operation in _fs_wait. */
    if (fd >= 3) (void)fs_close(fd);
#else
    (void)fd;
#endif
}

nova_int fs_read(nova_int fd, uint8_t* buf, nova_int len) {
    _NovaFsReq* fr = _fs_begin(NULL);
    uv_buf_t b = uv_buf_init((char*)buf, (unsigned int)len);
    fr->keepalive = buf;
    int rc = uv_fs_read(nova_current_loop(), &fr->req, (uv_file)fd, &b, 1, -1, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_write(nova_int fd, const uint8_t* buf, nova_int len) {
    _NovaFsReq* fr = _fs_begin(NULL);
    uv_buf_t b = uv_buf_init((char*)(uintptr_t)buf, (unsigned int)len);
    fr->keepalive = buf;
    int rc = uv_fs_write(nova_current_loop(), &fr->req, (uv_file)fd, &b, 1, -1, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_read_at(nova_int fd, uint8_t* buf, nova_int len, nova_int offset) {
    _NovaFsReq* fr = _fs_begin(NULL);
    uv_buf_t b = uv_buf_init((char*)buf, (unsigned int)len);
    fr->keepalive = buf;
    int rc = uv_fs_read(nova_current_loop(), &fr->req, (uv_file)fd, &b, 1, (int64_t)offset, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_write_at(nova_int fd, const uint8_t* buf, nova_int len, nova_int offset) {
    _NovaFsReq* fr = _fs_begin(NULL);
    uv_buf_t b = uv_buf_init((char*)(uintptr_t)buf, (unsigned int)len);
    fr->keepalive = buf;
    int rc = uv_fs_write(nova_current_loop(), &fr->req, (uv_file)fd, &b, 1, (int64_t)offset, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_fsync(nova_int fd) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_fsync(nova_current_loop(), &fr->req, (uv_file)fd, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_fdatasync(nova_int fd) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_fdatasync(nova_current_loop(), &fr->req, (uv_file)fd, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

/* ─── stat / lstat / fstat → caller-owned image (no TLS) ───────────────
 *
 * NovaFsStat is the C POD the []u8 image wraps (Nova side: STAT_IMAGE_BYTES =
 * fs_stat_image_bytes(), exactly the net_addr_size()/NovaNetAddr pattern).
 * Field order/packing is private to this file — the Nova side never bakes
 * offsets, only calls the pointer-taking accessors below. */
typedef struct {
    int64_t size;
    int64_t mtime_ns;
    int64_t atime_ns;
    int64_t ctime_ns;
    int32_t mode;
    int32_t kind;
} NovaFsStat;

nova_int fs_stat_image_bytes(void) { return (nova_int)sizeof(NovaFsStat); }

static int _kind_from_mode(uint64_t m) {
    unsigned t = (unsigned)(m & (uint64_t)S_IFMT);
    if (t == (unsigned)S_IFDIR) return 2;   /* KIND_DIR */
#ifdef S_IFLNK
    if (t == (unsigned)S_IFLNK) return 3;   /* KIND_SYMLINK */
#endif
    if (t == (unsigned)S_IFREG) return 1;   /* KIND_FILE */
    return 0;                               /* KIND_OTHER */
}

static void _fill_stat_image(uint8_t* img, const uv_stat_t* st) {
    NovaFsStat* s = (NovaFsStat*)img;
    s->size = (int64_t)st->st_size;
    s->mtime_ns = (int64_t)st->st_mtim.tv_sec * 1000000000LL + (int64_t)st->st_mtim.tv_nsec;
    s->atime_ns = (int64_t)st->st_atim.tv_sec * 1000000000LL + (int64_t)st->st_atim.tv_nsec;
    /* Prefer birth time (creation); fall back to 0 → Nova @created() == None. */
    s->ctime_ns = (int64_t)st->st_birthtim.tv_sec * 1000000000LL + (int64_t)st->st_birthtim.tv_nsec;
    s->mode = (int32_t)st->st_mode;
    s->kind = (int32_t)_kind_from_mode(st->st_mode);
}

nova_int fs_stat_into(const uint8_t* path, uint8_t* img) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_stat(nova_current_loop(), &fr->req, (const char*)path, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    if (r >= 0) _fill_stat_image(img, &fr->req.statbuf);
    _fs_done(fr);
    return (r < 0) ? _fs_fail((int)r) : 0;
}

nova_int fs_lstat_into(const uint8_t* path, uint8_t* img) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_lstat(nova_current_loop(), &fr->req, (const char*)path, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    if (r >= 0) _fill_stat_image(img, &fr->req.statbuf);
    _fs_done(fr);
    return (r < 0) ? _fs_fail((int)r) : 0;
}

nova_int fs_fstat_into(nova_int fd, uint8_t* img) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_fstat(nova_current_loop(), &fr->req, (uv_file)fd, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    if (r >= 0) _fill_stat_image(img, &fr->req.statbuf);
    _fs_done(fr);
    return (r < 0) ? _fs_fail((int)r) : 0;
}

nova_int fs_stat_size(const uint8_t* img)      { return (nova_int)((const NovaFsStat*)img)->size; }
nova_int fs_stat_mode(const uint8_t* img)      { return (nova_int)((const NovaFsStat*)img)->mode; }
nova_int fs_stat_kind(const uint8_t* img)      { return (nova_int)((const NovaFsStat*)img)->kind; }
int64_t  fs_stat_mtime_ns(const uint8_t* img)  { return ((const NovaFsStat*)img)->mtime_ns; }
int64_t  fs_stat_atime_ns(const uint8_t* img)  { return ((const NovaFsStat*)img)->atime_ns; }
int64_t  fs_stat_ctime_ns(const uint8_t* img)  { return ((const NovaFsStat*)img)->ctime_ns; }

void fs_stat_build_into(uint8_t* img, nova_int size, int64_t mtime_ns,
                         int64_t atime_ns, int64_t ctime_ns, nova_int mode, nova_int kind) {
    NovaFsStat* s = (NovaFsStat*)img;
    s->size = (int64_t)size;
    s->mtime_ns = mtime_ns;
    s->atime_ns = atime_ns;
    s->ctime_ns = ctime_ns;
    s->mode = (int32_t)mode;
    s->kind = (int32_t)kind;
}

/* ─── mkdir / unlink / rmdir / rename / symlink / chmod / copyfile ──── */

nova_int fs_mkdir(const uint8_t* path, nova_int mode) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_mkdir(nova_current_loop(), &fr->req, (const char*)path, (int)mode, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_unlink(const uint8_t* path) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_unlink(nova_current_loop(), &fr->req, (const char*)path, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_rmdir(const uint8_t* path) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_rmdir(nova_current_loop(), &fr->req, (const char*)path, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_rename(const uint8_t* from, const uint8_t* to) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_rename(nova_current_loop(), &fr->req, (const char*)from, (const char*)to, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_symlink(const uint8_t* target, const uint8_t* link) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_symlink(nova_current_loop(), &fr->req, (const char*)target, (const char*)link, 0, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_chmod(const uint8_t* path, nova_int mode) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_chmod(nova_current_loop(), &fr->req, (const char*)path, (int)mode, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    _fs_done(fr);
    return _fs_ret(r);
}

nova_int fs_copyfile(const uint8_t* from, const uint8_t* to) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_copyfile(nova_current_loop(), &fr->req, (const char*)from, (const char*)to, 0, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    /* On success uv reports 0; the caller wants the byte count → stat the dest is
     * overkill, so report the source size best-effort via the copyfile result if
     * libuv exposed it. libuv sets result=0 on success; return 0 → the Nova
     * `copy` reports Ok(0). (Byte-accurate copy count → followup.) */
    _fs_done(fr);
    return (r < 0) ? _fs_fail((int)r) : 0;
}

/* ─── realpath → GC string, returned directly (no TLS) ─────────────── */

nova_str fs_realpath_into(const uint8_t* path, nova_int* out_err) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_realpath(nova_current_loop(), &fr->req, (const char*)path, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    nova_str out;
    if (r >= 0) {
        out = _fs_cstr((const char*)fr->req.ptr);
        if (out_err) *out_err = 0;
    } else {
        out.ptr = NULL;
        out.len = 0;
        if (out_err) *out_err = _fs_fail((int)r);
    }
    _fs_done(fr);
    return out;
}

/* ─── parent-dir fsync (write_atomic step 5) ───────────────────────── */

nova_int fs_fsync_dir(const uint8_t* path) {
#if defined(_WIN32)
    /* Directory fsync is not supported by the Win32 API — the atomic MoveFileEx
     * rename is already durable enough for the write_atomic contract (§3c). */
    (void)path;
    return 0;
#else
    _NovaFsReq* fo = _fs_begin(NULL);
    int rc = uv_fs_open(nova_current_loop(), &fo->req, (const char*)path, O_RDONLY, 0, _fs_cb);
    ssize_t r = _fs_wait(fo, rc);
    _fs_done(fo);
    if (r < 0) return 0;   /* best-effort */
    uv_file dfd = (uv_file)r;
    _NovaFsReq* fsn = _fs_begin(NULL);
    fsn->drain = true;
    int rc2 = uv_fs_fsync(nova_current_loop(), &fsn->req, dfd, _fs_cb);
    (void)_fs_wait(fsn, rc2);
    _fs_done(fsn);
    (void)fs_close(dfd);
    return 0;
#endif
}

/* #2321. An integer can outlive the request, cross a worker boundary and
 * survive reuse of the same address. Give it a non-recycled identity.
 * The table holds one reference. Lookup takes a reader reference under the
 * same lock that removes the entry. No I/O or final release under that lock.
 * The uncollectable request stays rooted independently of the integer. */
typedef struct NovaScan {
    nova_int id;
    struct NovaScan* next;
    _NovaFsReq* request;
    nova_atomic_int refs;
    uv_mutex_t cursor;
    nova_bool done;
} NovaScan;

static uv_once_t scan_once = UV_ONCE_INIT;
static uv_mutex_t scan_lock;
static NovaScan* scans;
static nova_int last_scan_id;

static void _scan_init(void) {
    if (uv_mutex_init(&scan_lock) != 0) abort();
}

static void _scan_drop(NovaScan* scan) {
    if (nova_aint_fetch_sub_release(&scan->refs) == 1) {
        nova_thread_fence_acquire();
        uv_mutex_destroy(&scan->cursor);
        _fs_done(scan->request);
        free(scan);
    }
}

/* remove transfers the table's reference to the closer. */
static NovaScan* _scan_lookup(nova_int id, nova_bool remove) {
    if (id <= 0) return NULL;
    uv_once(&scan_once, _scan_init);
    uv_mutex_lock(&scan_lock);
    NovaScan** link = &scans;
    while (*link && (*link)->id != id) link = &(*link)->next;
    NovaScan* scan = *link;
    if (scan) {
        if (remove) *link = scan->next;
        else (void)nova_aint_inc(&scan->refs);
    }
    uv_mutex_unlock(&scan_lock);
    return scan;
}

nova_int fs_scandir_open(const uint8_t* path) {
    _NovaFsReq* fr = _fs_begin(NULL);
    int rc = uv_fs_scandir(nova_current_loop(), &fr->req, (const char*)path, 0, _fs_cb);
    ssize_t r = _fs_wait(fr, rc);
    if (r < 0) {
        _fs_done(fr);
        return _fs_fail((int)r);
    }
    NovaScan* scan = (NovaScan*)calloc(1, sizeof(*scan));
    if (!scan || uv_mutex_init(&scan->cursor) != 0) {
        free(scan);
        _fs_done(fr);
        return _fs_fail(UV_ENOMEM);
    }
    scan->request = fr;
    nova_aint_init(&scan->refs, 1);
    uv_once(&scan_once, _scan_init);
    uv_mutex_lock(&scan_lock);
    if (last_scan_id == INTPTR_MAX) {
        uv_mutex_unlock(&scan_lock);
        _scan_drop(scan);
        return _fs_fail(UV_EOVERFLOW);
    }
    nova_int id = ++last_scan_id;
    scan->id = id;
    scan->next = scans;
    scans = scan;
    uv_mutex_unlock(&scan_lock);
    return id;
}

void fs_scandir_close(nova_int h) {
    NovaScan* scan = _scan_lookup(h, true);
    if (scan) _scan_drop(scan);
}

nova_int fs_scandir_next(nova_int h) {
    NovaScan* scan = _scan_lookup(h, false);
    if (!scan) return 0;
    uv_mutex_lock(&scan->cursor);
    _NovaFsReq* fr = scan->request;
    /* scandir_next only advances the in-memory result of the completed
     * request. The loop and the thread pool never run under this lock. */
    nova_bool more = !scan->done && uv_fs_scandir_next(&fr->req, &fr->cur_ent) == 0;
    scan->done = !more;
    uv_mutex_unlock(&scan->cursor);
    if (!more) fs_scandir_close(h);
    _scan_drop(scan);
    return more;
}

nova_str fs_scandir_name(nova_int h) {
    nova_str name = {0};
    NovaScan* scan = _scan_lookup(h, false);
    if (!scan) return name;
    uv_mutex_lock(&scan->cursor);
    if (!scan->done && scan->request->cur_ent.name)
        name = _fs_cstr(scan->request->cur_ent.name);
    uv_mutex_unlock(&scan->cursor);
    _scan_drop(scan);
    return name;
}

nova_int fs_scandir_kind(nova_int h) {
    NovaScan* scan = _scan_lookup(h, false);
    if (!scan) return 0;
    uv_mutex_lock(&scan->cursor);
    uv_dirent_type_t type = scan->done ? UV_DIRENT_UNKNOWN : scan->request->cur_ent.type;
    uv_mutex_unlock(&scan->cursor);
    _scan_drop(scan);
    switch (type) {
        case UV_DIRENT_DIR:  return 2;
        case UV_DIRENT_LINK: return 3;
        case UV_DIRENT_FILE: return 1;
        default:             return 0;
    }
}
