<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Child-process streams (`std.os`)

**English** | [Русский](process-streams.ru.md)

`Command.run()` (D453) starts a program, waits and gives you the exit code — nothing else.
`Command.start()` (Plan 294, [D492](../../spec/decisions/04-effects.md#d492)) gives you a **live
child** and **byte streams** over its stdin, stdout and stderr; the same page covers stopping
such a child, its whole tree, and running it on a pseudo terminal. Everything parks the *fiber*,
never the OS thread; where Windows and POSIX differ is listed in [Platforms](#platforms).

> `spawn` is a reserved word in Nova (it starts a fiber), so the method is **`start`**.

Runnable examples: [`examples/os/agent_runner.nv`](../../examples/os/agent_runner.nv) (streams and
a time budget), [`examples/os/pty_session.nv`](../../examples/os/pty_session.nv) (a terminal),
[`examples/os/proc_no_window.nv`](../../examples/os/proc_no_window.nv) (children without windows).

## Quickstart

```nova
import std.io.{IoError, read_to_end, write_all}
import std.os.{Child, ChildStdout, Command, Stdio}

// The running child out of its Result, or fail loudly.
fn started(r Result[Child, IoError]) -> Child {
    match r { Ok(consume c) => c, Err(e) => panic("${e}") }
}

// The child's stdout reader; None would mean stdout was not set to Piped.
fn stdout_of(o Option[ChildStdout]) -> ChildStdout {
    match o { Some(consume s) => s, None => panic("stdout was not piped") }
}

fn run() Proc Io -> Result[(), IoError] {
    consume child = started(Command.new("sort").stdin(Stdio.Piped).stdout(Stdio.Piped).start())
    consume tx = child.take_stdin().unwrap()      // ChildStdin  - io.Write
    consume rx = stdout_of(child.take_stdout())   // ChildStdout - io.Read
    write_all(tx, "b\r\na\r\n".bytes())?  // CRLF works with Windows sort.exe and POSIX sort
    tx.close()                                    // end of input
    ro out = read_to_end(rx)?                     // "a\r\nb\r\n"
    ro status = child.wait()?                     // parks the fiber
    ro text = out.to_str() ?? panic("sort output is not UTF-8")
    print(text.replace("\r\n", "\n"))            // a, then b, each on its own line
    Ok(())
}

fn main() Proc Io -> () {
    match run() { Ok(_) => (), Err(e) => println("${e}") }
}
```

After sorting, the program prints two lines.

```text
a
b
```

The two small helpers unpack `Result` / `Option` for the `consume` bindings.

(`consume child = …` makes leaving the scope clean up: a child still running is stopped and
killed, pipes you never took are closed.)

## API

| call | what it does |
|---|---|
| `Command.stdin(s)` / `.stdout(s)` / `.stderr(s)` | `Stdio.Null` (default), `Stdio.Inherit`, `Stdio.Piped` |
| `Command.tree(t)` | `Tree.Single` (default) or `Tree.Group`: how far kill and cancellation reach |
| `Command.start() Proc -> Result[Child, IoError]` | start without waiting |
| `Command.output() Proc -> Result[Output, IoError]` | run to completion, collect stdout + stderr (`Output { status, stdout, stderr }`) |
| `Child.pid()` | OS process id |
| `Child.take_stdin()` / `take_stdout()` / `take_stderr()` | `Some(stream)` **once**, only if that stream was `Piped` |
| `Child.wait()` | wait for exit → `ExitStatus` (`code()`, `success()`, `signal()`) |
| `Child.try_wait()` | `Ok(None)` while running, `Ok(Some(status))` after |
| `Child.wait_timeout(d)` | `Ok(None)` when `d` passed and the child still runs — it never kills |
| `Child.kill(sig)` | send `sig`; `Ok` again for a child already gone (then nothing is sent) |
| `Child.stop(grace)` | `Terminate`, wait up to `grace`, then `Kill`, then wait for the exit |
| `kill_pid(pid, sig, tree)` | the same signal for a pid you hold no `Child` for |
| `ChildStdin.write(data)` | writes the **whole** buffer, `Ok(n)`; dead reader → `Err(BrokenPipe)` |
| `ChildStdin.close()` | the child sees end of input |
| `ChildStdout.read(buf)` / `ChildStderr.read(buf)` | `Ok(n)` bytes, **`Ok(0)` = end of stream** |
| `ChildStdout.close()` | stop reading; the process itself is unaffected, `wait()` still waits for it |

The streams are `io.Read` / `io.Write`, so `read_to_end`, `write_all` and `copy` work on them.

## Rules worth knowing

* **Back pressure is automatic.** `read` pulls one chunk and stops; nothing is queued inside the
  runtime. A child that writes faster than you read is blocked by the OS pipe (64 KiB on Linux,
  a few KiB on Windows) — no memory growth, no loss.
* **Deadlock rule.** If the child fills stderr while you read only stdout, both wait forever. Read
  the two from separate fibers, send the unused one to `Stdio.Null`, or use `output()`, which
  drains both in parallel.
* **Bytes, not text.** No re-encoding, no newline translation.
* **Failures are typed.** No such program → `NotFound`; not runnable → `PermissionDenied` (Windows:
  the platform's equivalent); missing `dir(...)` → `NotFound`/`NotADirectory`; the raw OS code is
  in `raw_os`. The full table: [Failures](#failures).
* **Exit status.** A non-zero exit is `Ok(status)`, not `Err`. A POSIX signal death reports
  `128 + signal` in `code()` and the number in `signal()` (always `None` on Windows).
* **Windows: no window for the child.** `Command.run()` and `Command.start()` create the child with its
  console window and GUI windows hidden, whatever console session the parent has: a daemon without
  one polling `git` opens none. The child's streams are not affected. The one exception is a stream
  set to `Stdio.Inherit`: the child then writes to THIS process's console, whose window is the
  parent's to show or hide. A PTY child (`start_pty`) is not affected either: its console is the
  terminal you read.

## Stopping a child, its tree, and waiting with a limit

* **`kill(sig)` does not wait.** `wait()` after it returns the real cause of death (`signal() ==
  Some(9)` after `Kill` on POSIX), not an `Err`. Killing a child that already exited is `Ok` and
  sends nothing — its process number may belong to someone else by now.
* **`stop(grace)` is the polite form.** A child that leaves on `Terminate` reports its own status;
  one that ignores it dies by `Kill` once `grace` has passed. On Windows `Terminate` already ends
  the process at once, so the grace is never spent.
* **`wait_timeout(d)` never kills.** `Ok(None)` means "still running, your call".
* **`Tree.Single` (default) reaches the child only.** A grandchild it started keeps running — and
  keeps the stdout pipe open, so `read_to_end` does not return until it is gone too.
* **`Tree.Group` reaches the whole tree**: the child leads its own process group (POSIX) or Job
  Object (Windows), and `kill`, `stop`, cancellation and cleanup hit every member. The tree does not
  outlive its leader: when the leader exits — even by itself with code 0 — the rest is killed at
  once, and the pipes reach their end. A `Group` child on POSIX loses the parent's controlling
  terminal.
* **Leaving the scope cleans up.** A child still alive when its `consume` scope ends gets
  `Terminate`, a pause of 500 ms, then `Kill` (the whole tree with `Tree.Group`), and only then does
  the block end. Pipes you never took are closed.
* **`kill_pid(pid, sig, tree)` is for a pid you have no `Child` for** (read from a file, a service
  that restarted). It is best effort: a number is reused once its owner is dead, so prefer
  `Child.kill` while you still hold the child. `tree` means the group led by `pid` on POSIX and
  `pid` with its descendants on Windows. `pid <= 0` is refused (`InvalidInput`) — never "my group"
  or "everything".

```nova
import std.io.{IoError}
import std.os.{Child, Command, Stdio, Tree}
import std.time.duration

fn started(r Result[Child, IoError]) -> Child {
    match r { Ok(consume c) => c, Err(e) => panic("${e}") }
}

fn run() Proc Io -> Result[(), IoError] {
    // A tool that may ignore a polite request: ask, wait 2 s, make it leave - with everything it started.
    consume child = started(Command.new("tool").arg("build").tree(Tree.Group).stdout(Stdio.Null).start())
    ro status = child.stop(2.to_seconds())?
    println("exit ${status.code()}")

    // A budget without a kill: None = the time is up and the child still runs.
    consume other = started(Command.new("tool").arg("probe").start())
    match other.wait_timeout(500.to_millis())? {
        Some(st) => println("finished: ${st.code()}")
        None => println("still running")
    }
    Ok(())
}

fn main() Proc Io -> () {
    match run() { Ok(_) => (), Err(e) => println("${e}") }
}
```

For example, the first process exits with code 0 and the second is still running after 500 ms.

```text
exit 0
still running
```

## Cancellation

* **A cancelled scope ends the wait itself.** When `supervised(timeout: …)` / `(cancel: …)` is
  cancelled while it covers `wait()`, `Command.run()` or a PTY `wait()`, the runtime kills the
  child (the whole tree with `Tree.Group`), finishes the wait's own cleanup and stops the body
  **at the wait** with the scope's cancellation: the code after the wait does not run, in the
  block's own body and in a `spawn`ed fiber alike. The block then ends with its own outcome —
  `TimeoutError` for `timeout:` (D442).
* **Inside a cleanup the wait keeps its value.** Under the cancel mask a cut wait answers
  `Err(Interrupted)` and the cleanup runs to its end; the cancellation is delivered after it.
* **A child that exited before the cancellation** reports its status as usual — `Ok(status)`,
  and the code after the wait runs.
* **A cancelled read or write closes that stream.** Every later call on it answers
  `Err(NotConnected)`, so the `std.io` helpers return instead of retrying for ever.

What a cancelled scope does with the code around the wait is governed by
[structured concurrency](structured-concurrency.md) (D442); this page only lists what it means
for a child process.

## Pseudo terminal (PTY)

Some programs behave differently when nobody is "at the keyboard" (no colours, no prompts, block
buffering). `Command.start_pty(size)` runs the child on a pseudo terminal instead of pipes: one
duplex byte channel that is its keyboard and its screen, plus a window size.

```nova
import std.io.{IoError, write_all}
import std.os.{Command, PtyChild, PtySize}

fn terminal(r Result[PtyChild, IoError]) -> PtyChild {
    match r { Ok(consume p) => p, Err(e) => panic("${e}") }
}

fn run() Proc Io -> Result[(), IoError] {
    consume pty = terminal(Command.new("sh").start_pty(PtySize { rows: 24, cols: 80 }))   // Windows: "cmd"
    write_all(pty, "echo hello\r".bytes())?    // typing; Enter is "\r"
    pty.resize(PtySize { rows: 40, cols: 120 })?
    mut buf []u8 = []u8.new()
    buf.resize(4096, 0 as u8)
    ro n = pty.read(buf)?                      // the screen; Ok(0) = the terminal is gone
    println("${n} bytes of the screen")
    write_all(pty, "exit\r".bytes())?         // let the shell leave
    ro status = pty.wait()?
    println("exit ${status.code()}")
    Ok(())
}

fn main() Proc Io -> () {
    match run() { Ok(_) => (), Err(e) => println("${e}") }
}
```

Example output for a read of 24 bytes and an exit code of 0.

```text
24 bytes of the screen
exit 0
```

| `PtyChild` | does |
|---|---|
| `read(buf)` / `write(data)` / `flush()` | screen / keyboard (`io.Read` / `io.Write`) |
| `resize(size)` | new window size; the child sees it (SIGWINCH / a console resize event) |
| `pid()`, `wait()`, `try_wait()` | as `Child` |
| `kill(sig)` | the child's whole tree, as `Child` with `Tree.Group` |
| `close()` / leaving the scope | hang up, 500 ms, kill the tree, return once it is gone |

* **What you read is the terminal's, not the child's bytes.** Typing is echoed; `\n` becomes
  `\r\n`. POSIX passes the child's output through the terminal line discipline. Windows ConPTY
  renders it into a screen and sends *that* — the same picture, not the same bytes: `ESC[0m` arrives
  as `ESC[m`, a clear repaints, a start-up prefix comes first. Match what the program shows
  (substrings), never exact byte strings.
* **Enter is `\r`**, as a real keyboard sends (ConPTY does not end a line on `\n`).
* **Ctrl-C** is the byte 3: `write([3])`. The child gets SIGINT / `CTRL_C_EVENT` (Windows: it
  usually exits with `0xC000013A`). A PTY child starts with Ctrl-C enabled even if your own process
  ignores it.
* **End of the screen.** `read` returns `Ok(0)` only after the last byte; on Linux that is the
  master's `EIO` after the child side is gone. `resize` after that is `Err(NotConnected)`.
* **The tree and the terminal do not outlive the child.** When it exits, whatever it started is
  killed and `read` returns `Ok(0)` after the last byte.
* **`stdin` / `stdout` / `stderr` / `tree` settings do not apply** to `start_pty`: the terminal is
  all three streams, and the tree is always the child's.
* **One fiber.** `PtyChild` is one `consume` value: read and write from the same fiber (type, then
  read). Splitting it into a reader and a writer for two fibers is not there yet.

## Failures

| situation | result |
|---|---|
| no such program | `Err(NotFound)`, `raw_os` is the OS code |
| program is not runnable (a directory) | `Err` with a raw OS code: `PermissionDenied` or the platform's equivalent |
| `dir(...)` missing | `Err(NotFound)` or `Err(NotADirectory)` |
| writing to stdin of a child that exited | `Err(BrokenPipe)`, no panic |
| child killed from outside while you `wait()` | `Ok(status)` — not an `Err` |
| a signal the OS has no (`Signal.Other(999)`) | `Err`: `InvalidInput` on POSIX, `Unsupported` on Windows |
| `kill_pid` of a pid that does not exist | `Err(NotFound)` |
| `kill_pid` with `pid <= 0` | `Err(InvalidInput)` |
| a closed stream, or a stream operation cut by cancellation | `Err(NotConnected)` — and so on every later call |
| `start_pty` with a size outside 1..32767 | `Err(InvalidInput)` |
| `start_pty` on a system without a pseudo terminal | `Err(Unsupported)` |

`Interrupted` is deliberately not used for a dead stream: the `std.io` helpers retry it, and a
closed stream would answer every retry the same way.

## Platforms

| | POSIX | Windows |
|---|---|---|
| tree | `setsid`, signal to the whole group | Job Object; `kill` ends the job |
| `Interrupt`, `Terminate` | the real signals | no signals: `Kill` and `Terminate` both end the process at once; every other value is `Err(Unsupported)`. In a PTY Ctrl-C goes through the keyboard (`write([3])`) |
| `stop(grace)` | `Terminate`, grace, `Kill` | `Terminate` is final, the grace is never spent |
| death by signal | `code() == 128 + n`, `signal() == Some(n)` | `signal()` is always `None`, also after our own `kill` (`code() == 1`) |
| tree on Windows | — | a grandchild born in the instant between the child's creation and its assignment to the job stays outside it; a PTY child has no such window |
| PTY | controlling terminal; the child's bytes pass through the line discipline | ConPTY, Windows 10 1809+; the output is a rendered screen (see above) |
| end of the PTY screen | master `EIO` → `Ok(0)` | the output pipe closes when the console is closed, which the runtime does itself when the child exits |

**What is verified where.** Linux: the fixtures `std/src/os/proc_streams`, `std/src/os/proc_control`
and `std/src/os/pty` run in CI and cover everything on this page. Windows: the same fixtures run in
the `windows-process-acceptance` job (clang gives the verdict, MSVC is informational); its
`std/src/os` step is still allowed to fail (`continue-on-error` in the workflow). macOS: not
claimed — the PTY path there has not been verified.

## Not in this wave

`stderr_to_stdout`; a reader/writer split of `PtyChild`; a test handler for `Proc` (code that
spawns is tested with real processes). macOS is not verified.

## Testing code that spawns

`Proc` is a plumbing effect like `Os` and `Net`: production code gets `real_proc()` automatically
(`#default_handler`). The fixtures in `std/src/os/proc_streams/proc_streams_test.nv` show portable helper
children (`sh`/`cat` on POSIX, `powershell` on Windows).
