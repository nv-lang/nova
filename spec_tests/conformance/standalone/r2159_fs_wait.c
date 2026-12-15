// SPDX-License-Identifier: MIT OR Apache-2.0
// D442 / D501. Run with real libuv, controlling only the order of the park,
// callback and cancellation. Build from the repository root:
// clang -DNOVA_USE_LIBUV -iquote compiler-codegen/nova_rt spec_tests/conformance/standalone/r2159_fs_wait.c -luv -o probe
#ifdef NDEBUG
#error This test requires assertions
#endif
#include "fs.h"
#include "io_wait.h"
#include <assert.h>
#include <setjmp.h>

static NovaFiberQueue scope_for_test;
static jmp_buf landing;
static int scans_cleaned;
static int released, cleaned, discarded, wrong, fd;
static enum { READY_FIRST, CANCEL_FIRST, LATE, NO_MEMORY, REJECT_CLOSE, NORMAL, ISSUE_FAILED } mode;
static void park(void* ctx);

static void cleanup(uv_fs_t* req) {
    if (req->fs_type == UV_FS_SCANDIR) ++scans_cleaned;
    if (req->fs_type == UV_FS_OPEN) {
        ++cleaned;
        if (req->result >= 0) fd = (int)req->result;
    }
    if (req->fs_type == UV_FS_CLOSE && req->result == 0) ++discarded;
    uv_fs_req_cleanup(req);
}

static int close_attempts;
static int submit_close(uv_loop_t* loop, uv_fs_t* req, uv_file f, uv_fs_cb cb) {
    ++close_attempts;
    if (mode == REJECT_CLOSE && cb) {
        memset(req, 0, sizeof(*req));
        req->fs_type = UV_FS_CLOSE;
        req->result = UV_ENOMEM;
        return UV_ENOMEM;
    }
    return uv_fs_close(loop, req, f, cb);
}
#define uv_fs_close submit_close
#define malloc(n) (mode == NO_MEMORY ? NULL : malloc(n))
#undef _nova_active_scope
#undef _nova_active_slot
#define _nova_active_scope (&scope_for_test)
#define _nova_active_slot (-1)
#define mco_running() NULL
#define mco_get_user_data(c) NULL
#define nova_current_loop() uv_default_loop()
#define nova_sched_wait_mark(...) 0
#define nova_sched_wait_interrupted(...) false
#define nova_sched_register_pending(...) ((void)0)
#define nova_sched_unregister_pending(...) ((void)0)
#define nova_sched_park_until(q, i, pred, ctx) park(ctx)
#define nova_wait_publish(w) ((void)0)
#define nova_wait_retract(w) ((void)0)
#define nova_wait_wake(w) do { if (fr->req.result >= 0) fd = (int)fr->req.result; } while (0)
#define nova_alloc(n) calloc(1, n)
#define nova_alloc_uncollectable(n) calloc(1, n)
#define nova_free_uncollectable(p) (++released, free(p))
#define nova_cancel_mask_active() 0
#define nova_sched_note_set() longjmp(landing, 1)
#define nova_sched_wait_cancelled(q) longjmp(landing, 1)
#define nova_sched_wait_interrupt_note(...) ((void)0)
#define uv_fs_req_cleanup(req) cleanup(req)
// Model a syscall already in flight. Its callback must still run.
#define uv_cancel(req) UV_EBUSY
#include "fs.c"
#undef uv_fs_req_cleanup
#undef malloc
#undef uv_fs_close

static void park(void* ctx) {
    _NovaFsReq* fr = ctx;
    if (mode == READY_FIRST || mode == NORMAL) uv_run(uv_default_loop(), UV_RUN_DEFAULT);
    if (mode == NORMAL) return;
    nova_abool_store(&scope_for_test.cancel_requested, true);
    _fs_stop_cb(fr);
    if (mode == CANCEL_FIRST) uv_run(uv_default_loop(), UV_RUN_DEFAULT);
    _fs_stop_cb(fr);  /* repeated cancel cannot change the winning side */
}

static void probe(void) {
    close_attempts = 0;
    released = cleaned = discarded = 0;
    fd = -1;
    nova_abool_store(&scope_for_test.cancel_requested, false);
    int jumped = setjmp(landing);
    if (!jumped) {
        if (mode == ISSUE_FAILED) {
            _NovaFsReq* fr = _fs_begin(NULL);
            fr->req.fs_type = UV_FS_OPEN;
            fr->req.result = UV_EINVAL;
            assert(_fs_wait(fr, UV_EINVAL) == UV_EINVAL);
            _fs_done(fr);
        } else {
            nova_int result = fs_open((const uint8_t*)__FILE__, 1, 0);
            if ((mode == READY_FIRST || mode == NORMAL) && result != fd) ++wrong;
        }
    }
    uv_run(uv_default_loop(), UV_RUN_DEFAULT);
    int lost = mode >= CANCEL_FIRST && mode <= REJECT_CLOSE;
    if (close_attempts != lost + (mode == REJECT_CLOSE)) ++wrong;
    printf("case %d: cancel=%d released=%d cleanup=%d discarded=%d fd=%d\n",
           mode, jumped, released, cleaned, discarded, fd);
    if (jumped != lost || released != 1 || cleaned != 1 || discarded != lost)
        ++wrong;
    if (mode != ISSUE_FAILED) {
        if (fd < 0) { ++wrong; return; }
        uv_fs_t stat_req;
        int rc = uv_fs_fstat(NULL, &stat_req, fd, NULL);
        uv_fs_req_cleanup(&stat_req);
        printf("fstat=%d expected=%d\n", rc, lost ? UV_EBADF : 0);
        if ((lost && rc != UV_EBADF) || (!lost && rc != 0)) ++wrong;
        if (rc == 0) {
            uv_fs_t close_req;
            assert(uv_fs_close(NULL, &close_req, fd, NULL) == 0);
            uv_fs_req_cleanup(&close_req);
        }
    }
}

// #2321: EOF and explicit close both retire the handle. Closing the
// previous cursor must leave the next one live, even on address reuse.
static void scan_probe(void) {
    mode = NORMAL;
    nova_abool_store(&scope_for_test.cancel_requested, false);
    released = 0;
    nova_int old = fs_scandir_open((const uint8_t*)".");
    assert(old > 0 && fs_scandir_next(old));
    nova_str name = fs_scandir_name(old);
    assert(name.len > 0);
    while (fs_scandir_next(old)) {}
    assert(scans_cleaned == 1 && released == 1);
    nova_int current = fs_scandir_open((const uint8_t*)".");
    assert(current > 0 && current != old);
    fs_scandir_close(old);
    assert(!fs_scandir_next(old) && !fs_scandir_name(old).len && !fs_scandir_kind(old));
    assert(fs_scandir_next(current));
    assert(scans_cleaned == 1 && released == 1);
    fs_scandir_close(current);
    fs_scandir_close(current);
    assert(!fs_scandir_next(current));
    assert(scans_cleaned == 2 && released == 2);
    free((void*)name.ptr);  // the probe substitutes calloc for nova_alloc
    puts("scandir: EOF and early close each released once");
}

// Pass an empty directory as argv[1] to check immediate EOF. The caller
// owns the directory, and the probe never changes its contents.
static void empty_scan_probe(const char* path) {
    int before = scans_cleaned;
    released = 0;
    nova_int id = fs_scandir_open((const uint8_t*)path);
    assert(id > 0);
    assert(!fs_scandir_next(id));
    assert(scans_cleaned == before + 1 && released == 1);
    fs_scandir_close(id);
    fs_scandir_close(id);
    assert(scans_cleaned == before + 1 && released == 1);
    puts("scandir: immediate EOF released once");
}

int main(int argc, char** argv) {
    for (mode = READY_FIRST; mode <= ISSUE_FAILED; ++mode) probe();
    scan_probe();
    if (argc == 2) empty_scan_probe(argv[1]);
    assert(uv_loop_close(uv_default_loop()) == 0);
    return wrong != 0;
}
