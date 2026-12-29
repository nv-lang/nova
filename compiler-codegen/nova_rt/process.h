/* SPDX-License-Identifier: MIT OR Apache-2.0
 * nova_rt/process.h — std/os subprocess substrate (Plan 265 Ф.1, D453).
 *
 * ONE layer of FFI (net.h/fs.h precedent, D407 rule 2): a plain `os_process_run`
 * C-ABI function — scalars, pointer+length, out-parameter, return code. NO
 * `nova_str`, no persistent handle exposed to Nova. The Nova types
 * (`Command`/`ExitStatus`) and all logic live in `.nv` on top of
 * `extern "C"` (model: std/net on net.c, std/fs on fs.c).
 *
 * SINGLE-SHOT (D453 §Реализация note 1): unlike `TcpStream` (a handle that
 * survives across many separate calls), `os_process_run` spawns AND waits for
 * exit IN ONE C call — same shape as `net_dns_lookup`, not
 * `net_tcp_connect`. That is a deliberate scope cut (owner, 2026-08-10): no
 * stdio redirection this wave, so there is no reason to hand Nova a live
 * `Process` handle at all. A future `spawn()`+`Process` split (streaming)
 * is DEFERRABLE — gated on the stdio-redirection decision, not designed here.
 *
 * Cancellation: `os_process_run` parks the calling fiber (D93 park/wake) and
 * registers a stop_cb (`nova_sched_register_pending`) so an enclosing
 * `supervised(timeout:)`/`(cancel:)` — including a DIRECT body statement, no
 * `spawn` needed (D439 amend/№165) — kills the child (best-effort) and the
 * call reports `NOVA_PROCESS_CANCELLED` once woken, exactly mirroring
 * net.c's own `cancel_requested`-after-park check.
 */
#ifndef NOVA_RT_PROCESS_H
#define NOVA_RT_PROCESS_H

#ifndef NOVA_USE_LIBUV
#  error "Plan 265: NOVA_USE_LIBUV required for std/os process."
#endif

#include <uv.h>
#include <stdint.h>
#include "nova_rt.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Reserved sentinel `rc` value meaning "interrupted by scope
 * cancellation/timeout, not a real spawn error" (D453). Since No.2361 (D442) a structural
 * cancellation ends the caller with the scope's CANCEL at the wait's safe exit, and this value
 * is returned only under the cancel mask (a cleanup): an unmasked wait cut in its PARK and one
 * ENTERED with the scope already cancelled throw at the wait's safe exit
 * (`nova_sched_note_set` / `_proc_cancel_at_entry`). Chosen far outside
 * any real POSIX/Windows errno range (at most a few hundred) so it can never
 * collide with a genuine `-errno` returned by a failed spawn. Mirrored on the
 * Nova side (`std/os/os.nv`, `PROCESS_CANCELLED`) — keep the two in sync. */
#define NOVA_PROCESS_CANCELLED ((nova_int)-100000)

/* Spawn `program` with `argc` NUL-separated arguments from `argv` (program
 * itself is NOT included in `argv` — the C side builds args[0] = program),
 * wait for it to exit, and report the outcome via the return code +
 * `*out_exit_code`:
 *
 *   0                    — the process ran to completion; `*out_exit_code`
 *                          is its exit code (0.., or 128+signal if it died
 *                          from a signal we did NOT send via cancellation).
 *   NOVA_PROCESS_CANCELLED — the enclosing supervised(timeout:)/(cancel:)
 *                          cut the wait (returned under the cancel mask only, see
 *                          NOVA_PROCESS_CANCELLED above); the child was killed
 *                          best-effort. `*out_exit_code` is meaningless.
 *   <0 (other)           — failed to SPAWN (PATH lookup / ENOENT / EACCES /
 *                          …), `-errno`-compatible (same convention as
 *                          `os_env.h`'s `_os_fail()`). `*out_exit_code` is
 *                          meaningless.
 *
 * `env`/`envc` are read only when `use_env` is true (NUL-separated
 * "KEY=VALUE" entries, envc of them — envc==0 is a valid, explicit EMPTY
 * environment); when `use_env` is false the child inherits the parent's
 * environment (libuv default, `env=NULL`). `cwd_len==0` inherits the
 * parent's current working directory. */
nova_int os_process_run(const uint8_t* program, nova_int program_len,
                      const uint8_t* argv, nova_int argv_len, nova_int argc,
                      const uint8_t* env, nova_int env_len, nova_int envc,
                      nova_bool use_env,
                      const uint8_t* cwd, nova_int cwd_len,
                      nova_int* out_exit_code);

/* --- Plan 294 F.1 (D492): spawn with a live handle + piped child stdio -----
 *
 * `os_process_run` above stays as is (D453). The functions below give Nova a
 * persistent child handle and byte streams over its stdin/stdout/stderr.
 * Everything is plain C-ABI (pointer + length, int rc); the rich types
 * (`Child`, `ChildStdin`, ...) and every Result are built in std/os/proc.nv.
 *
 * Stdio modes (`stdio_modes` packs three 2-bit fields: stdin | stdout<<2 |
 * stderr<<4): NOVA_STDIO_NULL / NOVA_STDIO_INHERIT / NOVA_STDIO_PIPED.
 *
 * Errors are returned as NEGATIVE errno-style values (-ENOENT = -2, ...),
 * translated from libuv codes in process.c so the Windows and POSIX
 * projections agree (IoError.from_os reads POSIX errno numbers).
 *
 * Streams PULL: `proc_pipe_read` does uv_read_start, takes exactly one chunk
 * straight into the caller's buffer and does uv_read_stop in the callback, so
 * a child writing faster than the reader is blocked by the OS pipe: back
 * pressure with no queue of our own. `proc_pipe_write` parks until libuv has
 * flushed the whole buffer. Read and write use independent park slots.
 */
#define NOVA_STDIO_NULL    0
#define NOVA_STDIO_INHERIT 1
#define NOVA_STDIO_PIPED   2

void proc_close_input(nova_int fd);

/* input_fd is borrowed until uv_spawn returns (-1 uses the command modes).
 * Returns the child handle or NULL with *out_err = -errno on failure. */
void*    proc_spawn(const uint8_t* program, nova_int program_len,
                    const uint8_t* argv, nova_int argv_len, nova_int argc,
                    const uint8_t* env, nova_int env_len, nova_int envc,
                    nova_bool use_env,
                    const uint8_t* cwd, nova_int cwd_len,
                    nova_int stdio_modes, nova_int input_fd, nova_int* out_err);
/* The parent end of the child's stdin(0)/stdout(1)/stderr(2) pipe, or NULL.
 * Marks it taken: the caller now owns it and closes it with proc_pipe_close. */
void*    proc_child_pipe(void* child, nova_int which);
nova_int proc_child_pid(void* child);
/* Park until the child exits. 0 = exited (*out_code / *out_signal valid);
 * NOVA_PROCESS_CANCELLED = enclosing scope cancelled (child was killed; see the sentinel). */
nova_int proc_child_wait(void* child, nova_int* out_code, nova_int* out_signal);
/* 0 = exited (out valid), 1 = still running. Never parks. */
nova_int proc_child_try_wait(void* child, nova_int* out_code, nova_int* out_signal);
/* Drop the Nova-side ownership (Child.cleanup): a still-running child gets
 * Terminate, NOVA_PROC_RELEASE_GRACE_MS to leave, then Kill (the whole tree
 * with Tree.Group); returns only after the process is gone, so a following
 * kill_pid finds nothing. Closes every pipe the caller never took. Idempotent. */
#define NOVA_PROC_RELEASE_GRACE_MS 500
void     proc_child_release(void* child);

/* --- Plan 294 F.2 (D492): process control ---------------------------------
 *
 * `stdio_modes` bit 6 (value 64) of proc_spawn selects Tree.Group: the child
 * leads its own process group (POSIX: setsid via UV_PROCESS_DETACHED) or Job
 * Object (Windows: assigned right after uv_spawn, KILL_ON_JOB_CLOSE), and every
 * kill below — explicit, scope cancellation, release — hits the whole tree.
 *
 * Signals cross as plain numbers (Interrupt 2, Terminate 15, Kill 9, Hangup 1,
 * Other(n) = n). Windows has no signals: 9 and 15 terminate (Terminate has no
 * gentler form there — named in the plan, table 3.4); every other number is
 * NOVA_PROC_UNSUPPORTED.
 */
#define NOVA_STDIO_TREE_GROUP 64
#define NOVA_PROC_UNSUPPORTED ((nova_int)-100001)
/* "no such process" for kill_pid: Windows and POSIX agree on this value (ESRCH). */
#define NOVA_PROC_NO_SUCH ((nova_int)-3)

/* Send `sig` to the child (its whole group with Tree.Group). 0 also when the
 * child is already gone (idempotent); < 0 = -errno or NOVA_PROC_UNSUPPORTED.
 * Does NOT mark the child as cancelled: a later proc_child_wait still reports
 * the real exit status. */
nova_int proc_child_kill(void* child, nova_int sig);
/* Wait up to `ms` for the child to exit WITHOUT killing it. 0 = exited (outs
 * valid), 1 = still running when the time ran out. Parks the fiber in short
 * steps; a scope cancellation unwinds like any sleep. */
nova_int proc_child_wait_ms(void* child, nova_int ms, nova_int* out_code, nova_int* out_signal);
/* Signal a process this program has no Child for. tree: the whole process group
 * led by `pid` (POSIX) / `pid` and its descendants (Windows, one snapshot).
 * 0, NOVA_PROC_NO_SUCH, -1 (EPERM), -22, NOVA_PROC_UNSUPPORTED. */
nova_int proc_kill_pid(nova_int pid, nova_int sig, nova_bool tree);

/* A read or write on a stream that is closed — by our own close, or by the scope
 * cancellation that closed it (D492 rule 3.11) — or issued from an already cancelled
 * scope. Deliberately NOT -EINTR: std.io's loop helpers (read_to_end, write_all, ...)
 * retry Interrupted, and a dead stream answers every retry the same way, so -EINTR
 * here spun those helpers for ever (found by plan 294 F.2, registry entry TBD).
 * std/os/proc.nv maps it to ErrorKind.NotConnected (std/net's `Closed` precedent). */
#define NOVA_PROC_CLOSED ((nova_int)-100002)

/* Read n > 0 bytes, 0 at end of stream, or a negative error code. */
nova_int proc_pipe_read(void* pipe, uint8_t* buf, nova_int cap);
/* Write the whole buffer or return a negative error code. */
nova_int proc_pipe_write(void* pipe, const uint8_t* buf, nova_int len);
/* Close our end (idempotent). Closing stdin delivers EOF to the child. */
void     proc_pipe_close(void* pipe);

/* POSIX F.3 uses a controlling terminal and the same typed C boundary as the Windows F.4
 * implementation below. The child is reaped by its own SIGCHLD watcher; Linux PTY-master EIO
 * is projected as end-of-stream. Platform behavior is documented in D492. */

/* --- Plan 294 F.3/F.4 (D492): pseudo terminal -----------------------------
 *
 * One duplex byte channel, its window size and the life of the attached child.
 * Windows uses ConPTY (CreatePseudoConsole, Windows 10 1809+, resolved at run
 * time); POSIX uses a controlling terminal and a SIGCHLD watcher. Both use the
 * same pull-style stream operations and return end-of-stream after the last byte.
 *
 * The child leads its tree. On Windows it is assigned to a Job Object while
 * suspended; on POSIX it leads a session. Closing hangs up the terminal, gives
 * the child NOVA_PROC_RELEASE_GRACE_MS to leave, kills the remaining tree, and
 * returns once it is gone; idempotent. Returns / outs follow the Child functions.
 */
void*    proc_pty_spawn(const uint8_t* program, nova_int program_len,
                        const uint8_t* argv, nova_int argv_len, nova_int argc,
                        const uint8_t* env, nova_int env_len, nova_int envc,
                        nova_bool use_env,
                        const uint8_t* cwd, nova_int cwd_len,
                        nova_int rows, nova_int cols, nova_int* out_err);
nova_int proc_pty_read(void* pty, uint8_t* buf, nova_int cap);
nova_int proc_pty_write(void* pty, const uint8_t* buf, nova_int len);
/* 0, -22 for a size outside 1..32767, NOVA_PROC_CLOSED once the terminal is gone. */
nova_int proc_pty_resize(void* pty, nova_int rows, nova_int cols);
nova_int proc_pty_pid(void* pty);
nova_int proc_pty_wait(void* pty, nova_int* out_code, nova_int* out_signal);
nova_int proc_pty_try_wait(void* pty, nova_int* out_code, nova_int* out_signal);
nova_int proc_pty_kill(void* pty, nova_int sig);
void     proc_pty_close(void* pty);

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_PROCESS_H */
