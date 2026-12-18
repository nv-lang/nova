# Nova Oracle 0.1.19 (alpha)

This candidate adds file input for child processes and opt-in shutdown events
on Linux. The default SIGINT policy changes in this alpha.

## Upgrading

Import `std.runtime.sync` and match the result of a lock attempt. On success,
consume the guard exactly once. On failure, there is nothing to release.

| Operation | Result |
|---|---|
| `Mutex.try_lock()`, `Mutex.lock_for(d)` | `Option[MutexGuard]` |
| `RwLock.try_read()`, `RwLock.read_for(d)` | `Option[ReadGuard]` |
| `RwLock.try_write()`, `RwLock.write_for(d)` | `Option[WriteGuard]` |
| `Semaphore.acquire_for(d)` | `Option[Permit]` |

Call `unlock()` on the guard and `release()` on the permit. To add one
permit independently, use `sem.release_n(1)`. Replace `Once.run()` and
`Once.done()` with `call_once` or `start` and a consumed `OnceGuard`.
The recursive locking API of `ReentrantMutex` is unchanged.

For `nova test`, replace `--include-slow` with `--slow` and `--slow-only`
with `--full` to preserve the previous test selection.

For Oracle 0.1.19, update conditional compilation in your sources and dependencies. From the Nova checkout, replace `path/to/src` with your source directory. Preview the changes, apply them, then verify the result.

| Previous syntax | Replacement |
|---|---|
| `#cfg(target_os = "linux")` | `#cfg(os.linux)` |
| `#cfg(!feature = "tls")` | `#cfg(!feature.tls)` |
| `#cfg(feature = "http-2")` | `#cfg(feature."http-2")` |

```sh
python scripts/tools/migrate-cfg-dotted.py -r path/to/src
python scripts/tools/migrate-cfg-dotted.py --write -r path/to/src
python scripts/tools/migrate-cfg-dotted.py --check -r path/to/src
```

- For projects using these packages, update the lockfile with `nova update`
  and review the resolved commits. The examples use `compress` 0.2.4, `tls`
  0.3.6, `http` 0.3.6 and `polaris` 0.2.14. Older locks can still select sources with the
  previous conditional compilation syntax.
- Replace the compiler, standard library and native runtime together. Rebuild
  native dependencies. Keep projects that still use the old effect contracts
  pinned to the complete 0.1.18 toolchain until their handlers are updated.
- Custom `Fs` handlers now implement `open_checked(path []u8, regular bool, no_follow_final bool) -> Result[File, IoError]`.
  Import `File` from `std.fs`. Providers without OS file input return
  `Err` with `ErrorKind.Unsupported`.
- Custom `Proc` handlers now implement `accepts_file_input() -> bool` and
  `launch_ports(cmd Command, ports Ports) -> Result[Child, IoError]`.
  Return false and an unsupported error if the backend cannot launch with
  these descriptors. Existing callers of `Command.start()` need no changes.
- When a chained method returns a resource through `?`, bind the owner with
  `consume`. For example, change `mut file = options.open(path)?` to
  `consume file = options.open(path)?`.
- Consumers of text or JSON failure reports should expect suppressed errors
  in the order the handlers failed. The primary error is unchanged.

- Check explicit method type arguments against their parameters. If a type
  occurs only in the result and the surrounding expression provides no type,
  specify the type argument or annotate the result.
- For `Vec.extend`, the source supplies an iterator and the iterator supplies
  elements. Existing calls can let the compiler infer both types.

## Added

- Select conditional compilation features with `nova check --features tls src/main.nv`.
  The command-line list replaces `NOVA_FEATURES` for this invocation.
  Pass `--features=` to disable inherited features.

- On Linux use `OpenOptions.new().read(true).regular(true).no_follow_final(true).open(path)`
  for child input. Trust parent directories. Without either flag the previous
  open behavior is unchanged. Regular alone follows final links. No-follow
  alone allows directory metadata but rejects special files. Checked opens
  never wait for a FIFO writer. Only the combination is eligible for stdin.
  `ports.stdin(file)` rejects writable, unprotected and virtual handles.
  On `Err(consume rejected)`, inspect `rejected.error` and call
  `rejected.into_file()` to retrieve the file for closing under its original provider.
  Success transfers the file at its logical position. Pass the ports once
  to `Command.start_with` and open a fresh file for another launch.
- **Migrate SIGINT handling.** Previously Nova requested cancellation of main.
  Now SIGINT and SIGTERM retain their OS dispositions, including inherited
  ignore settings. With normal OS defaults either signal can terminate the
  process before cleanup runs. On Linux with Boehm the first successful
  `AppEvents.shutdown_token()?` installs both handlers for the process lifetime.
  A library can activate delivery by calling this operation. Imports cannot.
  Dropping or cancelling all tokens does not deactivate delivery.
  During installation each signal switches separately. For example, TERM can
  still terminate the process after INT has switched. If installation fails,
  Nova restores the old handlers and replays a captured INT without preserving
  signal metadata. Do not change handlers concurrently.
  Set `shutdown = "managed"` in the root manifest's `[runtime]` section to
  start delivery before main. Announce readiness only after activation.
  Call `AppEvents.wait_shutdown_request()` or poll with
  `AppEvents.shutdown_reason()`. All observers receive the first
  reason. Before activation waiting returns `Unsupported`. Cancelling one wait
  leaves the others active. The application decides when to stop accepting
  work, drain active jobs or cancel them. Repeated signals do not escalate.
  Unsupported targets reject managed shutdown before entering main.

- On Linux with Boehm GC, each call to
  `AppEvents.shutdown_token()?` returns a fresh token. Call `token.wait()`
  to wait for a signal or a local cancellation request. The first request
  wins. A local reason can also be spelled `SIGINT` or `SIGTERM`. Use
  `AppEvents.shutdown_reason()` to identify the actual process signal.
  For graceful shutdown, keep this token separate from the token used to
  cancel active work.

## Fixed

- Types with the same name in different modules can declare the same instance
  method. Calls use the receiver's declaration, including calls directly on
  a variant of a type imported under an alias.

- Calling `contains` directly on an array literal now selects the correct
  method for value records, including records with custom equality.
  Eligible constant literals use static data. Mixed literals evaluate
  each element once from left to right. The compiler uses a stack buffer
  when the representation is supported and the function's 1 KiB budget
  allows it. Other cases keep the usual `Vec` allocation.

- A cancellation requested before `supervised(cancel: token)` skips the
  entire body, including synchronous effects and child launches. Rebinding
  the same cancelled token after the scope exits also skips the body.

- Native builds retain implicit `exit_timeout_ms()` calls and their callees.
- An unimported record type no longer hides a visible nullary variant.
- Ownership checking follows resource results extracted from temporaries.

- A `match` or `if let` with one diverging branch infers the resource type
  from the branch that returns a value. The owner still needs `consume`.
- Callbacks preserve the target protocol's method order when forwarding
  a value through a different compatible protocol.
- Derived serialization handles nested vectors such as `[][]str`.
- With `CallerLoc`, long `requires` and `assert` messages keep the caller
  and the check location. Truncation respects UTF-8 character boundaries.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.18...oracle-v0.1.19)
