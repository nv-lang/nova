# Nova Oracle 0.1.19 (alpha)

Oracle 0.1.19 adds value-returning loops, dedicated OS threads and macOS
packages for Apple Silicon and Intel. Linux applications can pass a file to a child process and
opt into shutdown notifications. **SIGINT no longer cancels main by default.**

## Upgrading

This alpha includes breaking changes from 0.1.18. Pin the exact Oracle
version, matching standard library and native runtime together. Rebuild
native dependencies. Keep the complete 0.1.18 toolchain until your sources,
handlers and dependencies are ready.

### Shutdown and process handlers

- **Migrate SIGINT handling.** Previously Nova requested cancellation of main.
  Now SIGINT and SIGTERM retain their OS dispositions, including inherited
  ignore settings. With normal OS defaults either signal can terminate the
  process before cleanup runs. In the default Linux runtime with Boehm GC, the first successful
  `AppEvents.shutdown_token()?` installs both handlers for the process lifetime.
  A library can activate delivery by calling this operation. Imports cannot.
  Dropping or cancelling all tokens does not deactivate delivery.
  During installation each signal switches separately. For example, TERM can
  still terminate the process after INT has switched. If installation fails,
  Nova restores the old handlers and replays a captured INT without preserving
  signal metadata. Do not change handlers concurrently.
  Set `shutdown = "managed"` in the root manifest's `[runtime]` section to
  start delivery before main on Linux. Announce readiness only after activation.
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
  cancel active work. Test SIGINT and SIGTERM in separate runs after
  readiness and verify that cleanup finishes before exit.

- Custom `Fs` handlers now implement `open_checked(path []u8, regular bool, no_follow_final bool) -> Result[File, IoError]`.
  Import `File` from `std.fs`. Providers without OS file input return
  `Err` with `ErrorKind.Unsupported`.
- Custom `Proc` handlers now implement `accepts_file_input() -> bool` and
  `launch_ports(cmd Command, ports Ports) -> Result[Child, IoError]`.
  Return false and an unsupported error if the backend cannot launch with
  these descriptors. Existing callers of `Command.start()` need no changes.

### Thread ownership

Replace `#os_thread` with `#thread(new)`. For a function requiring its owner,
replace `#thread_affine` with `SameThread`
in the effect row, as in `fn read(x i32) SameThread -> i32`. Propagate the
requirement through wrappers and callback types. Use `MainThread` for an explicit main-thread requirement.

For native bindings, check the library's thread contract. Mark constructors
with `#owner_create(main)` or `#owner_create(current)` and operations on a
handle with `#owner_use(handle)`, using the actual parameter name. These
annotations belong on `extern` declarations with `SameThread`.
`current` requires an already pinned context. Keep creation,
use and cleanup on the owning thread. Pass independent data across threads.
Check indirect calls, captured handlers and blocking pool work too.

For an `Exclusive` native operation, list the protected parameters on the
`extern` declaration with `#exclusive_use(conn)`. Use `#exclusive_fresh()`
only for a constructor that returns an independent resource and accesses
no protected inputs. The binding author is responsible for these guarantees.
Two wrappers around one connection still share that connection. Wait for
the child to join before using it again, or give each child a separate
connection with proven independent origin. Joining does not restore a
moved value.

### Consuming methods

An empty consuming method can now fail with `D133-not-consumed`. If the
method deliberately disarms cleanup, make that decision explicit.

```nova
fn Fuse672 consume @defuse() -> () { consume @ }
```

Only a consuming method in the type's defining module can use
`consume @`. It needs no `unsafe` block. The statement ends ownership
without running cleanup. First transfer or consume every owned
`consume` field. If the resource needs closing, perform that operation
before ending ownership. Check early returns as well as the final path.

### Locks and permits

The following operations in `std.runtime.sync` used to return a boolean.
Match the option and consume the successful result exactly once.

| Operation | Result |
|---|---|
| `Mutex.try_lock()`, `Mutex.lock_for(d)` | `Option[MutexGuard]` |
| `RwLock.try_read()`, `RwLock.read_for(d)` | `Option[ReadGuard]` |
| `RwLock.try_write()`, `RwLock.write_for(d)` | `Option[WriteGuard]` |
| `Semaphore.acquire_for(d)` | `Option[Permit]` |

Replace `mu.unlock()`, `rw.read_unlock()` and `rw.write_unlock()` with
`unlock()` on the corresponding guard. For example, replace a boolean
test of `mu.try_lock()` with this pattern.

```nova
match mu.try_lock() {
    Some(consume held) => {
        // Work under the lock.
        held.unlock()
    }
    None => ()
}
```

Replace `sem.release()` with `permit.release()` for an acquired permit.
Use `sem.release_n(1)` to add one independently. `try_acquire()` already
returns an optional permit. Recursive `ReentrantMutex` attempts still
return a boolean and each success requires an `unlock()`.

Replace `Once.run()` and `Once.done()` with `call_once(body)` or match
`start()`. On `Some(consume guard)`, call `guard.commit()` after successful
initialization or `guard.abort()` to allow a retry. On `None`, skip the body.

### Conditional compilation and dependencies

Oracle rejects the old key-value syntax, including attributes that mix
old and dotted predicates. Convert application and dependency sources,
including tests. From the Nova checkout, substitute your source directory
below and review the preview before writing.

| Previous syntax | Replacement |
|---|---|
| `#cfg(target_os = "linux")` | `#cfg(os.linux)` |
| `#cfg(!feature = "tls")` | `#cfg(!feature.tls)` |
| `#cfg(feature = "http-2")` | `#cfg(feature."http-2")` |

```sh
python3 scripts/tools/migrate-cfg-dotted.py -r path/to/src
python3 scripts/tools/migrate-cfg-dotted.py --write -r path/to/src
python3 scripts/tools/migrate-cfg-dotted.py --check -r path/to/src
```

Run `nova update` in your package and review the resolved commits.
Older locks can still select sources with the previous syntax. The
examples pin [compress](https://github.com/nv-lang/nova-compress) 0.3.0,
[tls](https://github.com/nv-lang/nova-tls) 0.4.0,
[http](https://github.com/nv-lang/nova-http) 0.4.0,
[polaris](https://github.com/nv-lang/nova-polaris) 0.3.0 and
[socks](https://github.com/nv-lang/nova-socks) 0.1.3.

Check stacked `#cfg` attributes together. All must hold. Check that folder
peers declare the same module and that imports remain available when
`_module.nv` disables a folder. Run `nova check` for each feature set and
target you ship. The migration script only rewrites predicates.

### Test scripts

When a module contains both `fn main` and test blocks, `nova test` now
runs the tests even if they live in a separate file in the same module.
Previously a successful `main` could hide failing tests. If a fixture
also specifies program output, exit status or a runtime panic, the runner
starts `main` in a separate process after the tests pass.

`nova test` rejects `--include-slow` and `--slow-only`. Use `--slow` to
include slow tests in the selected categories. Use `--full` for all
categories including slow tests. To run only slow tests, narrow the input
paths to the intended slow files and enable their categories with `--full`.

### Stricter source checks

- Calls that used private methods or protocol implementations across modules
  can fail. Export the intended public declarations or use a public wrapper.
  Remove file visibility from receiver methods. Check receiver mutability
  and parameter and result types against each required protocol.
- A mutable record can still have a field whose contents are read-only.
  Copy the contents before modifying them.
- Check the actual receiver type when a method is missing, including when
  a function returns a fixed array. A method on another type with the same
  name cannot satisfy the call. For raw pointers to primitives or `()`,
  use `==` to compare with a null pointer instead of calling `.is_null()`.
- Use at most one `..` in an array pattern. If a method returns a tuple,
  unpack it before assigning an element to a scalar.
- Pass mandatory arguments positionally and each named argument once.
  Defaults may refer only to earlier parameters. Move generic defaults
  after the parameters they reference. Pass compile-time values to
  `const` parameters even when other arguments are evaluated at runtime.
- Supply a result on every reachable path of a value-returning function
  or callback. Attach trailing closures only to callable final parameters.
  Match `Option` and `Result` before reading payload fields.
- Bind and consume resource temporaries even in statement position.
  Check loop paths for reuse after a move. Move concurrent work out of
  cleanup methods and copy read-only data before mutating it.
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

## Changed

- **Breaking:** SIGINT no longer cancels main automatically. Linux applications can opt into managed shutdown. Custom file and process handlers need the additional operations in Upgrading.
- **Breaking:** Consuming methods must discharge receiver ownership. Transfer owned fields before ending ownership explicitly with `consume @`.
- **Breaking:** Concurrent access through wrappers of the same exclusive resource requires proof of isolation or a join. Independent connections can still run in parallel.
- **Breaking:** Import synchronization types explicitly and migrate conditional compilation attributes to dotted predicates.

- Oracle evaluates compile-time calls during checking and specializes
  functions that combine constant and runtime parameters.
- Documentation diagnostics flag misplaced and redundant comments.
  Trailing documentation ends at the physical line boundary.
- The standard library exports reflection implementations for primitives
  and containers and serialization support for decimal wrappers.

## Fixed

- A child that sleeps inside a parallel loop launched by a detached task wakes on its worker even when only one worker is available.
- Nested `Result` constructors and patterns use the type of each payload. Returning a resource through `Err(Ok(resource))` transfers ownership to the caller without running cleanup at the return site.
- If the native compiler writes a warning to standard error and the build failure to standard output, the CLI now shows both messages.
- Record literals and field reads on parameters use the declaration selected by the import alias when two modules define records with the same name.
- Generic methods that accept a sum type now wrap eligible arguments in the selected variant. For example, inserting a string into a map of JSON values evaluates the argument once and stores a JSON string.
- A single violation of an `Exclusive` requirement at a fiber boundary produces one diagnostic. An independent thread ownership violation at the same call still gets its own diagnostic.
- A selectively imported function keeps its identity when a local type has the same original name.

- If the runtime cannot queue an asynchronous file close, it closes the
  descriptor synchronously. This also covers file input handed to a child
  process. A close already accepted by the queue is never retried.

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

- Fixed array repetition, spread checks and generic variadic calls now
  preserve element types. A vector annotation can supply the element type
  for `Vec.new()`.
- Mutable captures follow lexical bindings even when a name is reused.
  Functions stored in record fields retain their signatures after destructuring.
- A closed-only `select` arm no longer receives a channel value. The
  scheduler limits consecutive priority handoffs so queued children can run.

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
  Leave the command's stdin mode at its default. The provider borrows
  the ports only for the synchronous launch.

- A `loop` can produce a value, for example
  `ro answer = loop { break 6 * 7 }`. Keep the operand on the same line as
  `break`. Exits from the same loop must agree on a result type. A bare
  `break` yields `()`, and a loop without an exit has type `never`.
  Only the nearest loop receives the result. A resource moves to the
  recipient before remaining scope cleanup runs. Use bare exits in
  `for` and `while`.
- Declare generic inputs and receivers with `gen[T]` or a protocol bound.
  A result such as `-> gen[View]` hides one concrete type per specialization.
  Use `fn []gen[T]` in place of the old `fn [T] []T` receiver prefix.
- Collect block items with `#from_items`, including an explicit builder on a
  protocol requirement. Eligible calls can omit empty parentheses before
  a trailing block. The last parameter must accept a function.
- Embed JavaScript source with `js! { ... }`. The result is a string.
- Use `MainThread` and `SameThread` to state execution requirements.
  Place tasks with `#thread(main)`, `#thread(same)`, `#thread(new)` or
  `#thread(pool)`. Module variables support `#thread(local)` for OS thread
  storage and `#thread(main)` for main-thread access.
- Mark a function with `#thread(new)` to run each invocation on a dedicated
  OS thread. The caller joins the invocation after cleanup. A dedicated
  thread can own its own resources but cannot take over a main-thread handle.

## Known issues

When a function takes a mutable protocol parameter, storing the function
in a local variable can hide that requirement from the callback checker.
This can allow a callback to modify a read-only value. Pass the function
directly so the compiler can check the parameter mode.

[Managed shutdown and protected file input](https://github.com/nv-lang/nova/blob/oracle-v0.1.19/std/src/os/proc.nv) for child processes are Linux
features. On Windows and macOS, use platform-specific shutdown handling
and keep using the existing child stream APIs. The `no_follow_final` option protects
only the final path component against symlinks. Use trusted parent directories.

## Artifacts

| Target | Archive |
|---|---|
| Linux x86_64 | `nova-oracle-0.1.19-linux-x86_64.tar.gz` |
| Windows x86_64 | `nova-oracle-0.1.19-windows-x86_64.zip` |
| macOS ARM64 | `nova-oracle-0.1.19-macos-arm64.tar.gz` |
| macOS Intel x86_64 | `nova-oracle-0.1.19-macos-x86_64.tar.gz` |
| Source with pinned submodules | `nova-oracle-0.1.19-src.tar.gz` |

Compare each download's SHA-256 digest with its entry in `SHA256SUMS`.
With all five archives and the checksum file in one directory, run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.18...oracle-v0.1.19)
