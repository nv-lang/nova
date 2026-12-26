<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/2.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
The version covers the `nova` command line and its exit codes, the Nova
language, the standard library API, the project file `nova.toml` and the
runtime behaviour of compiled programs. This file follows the Oracle compiler
line (`oracle-vX.Y.Z` tags); the Carina compiler line has its own versions and
[its own changelog](novac/CHANGELOG.md).

## [Unreleased]

## [0.1.19] - 2026-12-24

### Removed

- **Breaking:** Replace `nova test --include-slow` with `nova test --slow`.
  For the former `--slow-only` mode, pass only the intended slow files to
  `nova test --full`.
- **Breaking:** Replace `AsSlice[T]` with `Contiguous[T]` and `@as_ptr()`
  with `@ptr()`. Keep `@len()` on custom buffers.

### Changed

- **Breaking:** A `with` block rejects saved functions as handlers. Use an
  inline lambda, a handler literal or an effect value. Keep `interrupt`
  inside the handler operation. Oracle checks mutable captures when a
  function installs an effect parameter across a fiber boundary.
- **Breaking:** Replace `#thread_affine` with `SameThread` in effect rows.
  Use `#thread` for placement, native ownership and module storage.
  Unannotated tasks can migrate between threads.
- **Breaking:** Synchronization attempts return optional guards or permits.
  Release the acquired value. Replace `Once.run()` with `call_once(body)`
  or use `start()` and commit or abort the guard.
- **Breaking:** Oracle checks protocol method signatures, receiver
  mutability and effect rows when converting function values.
- **Breaking:** SIGINT no longer cancels main automatically. Linux applications can opt into managed shutdown. Custom file and process handlers need the additional operations in [Upgrading](docs/dev/oracle-release-notes-v0.1.19.md#upgrading).
- **Breaking:** Consuming methods must discharge receiver ownership. Transfer owned fields before ending ownership explicitly with `consume @`.
- **Breaking:** Concurrent access through wrappers of the same exclusive resource requires proof of isolation or a join. Independent connections can still run in parallel.
- **Breaking:** Import synchronization types explicitly and migrate conditional compilation attributes to dotted predicates.
- `MultiError.fmt_chain()` includes suppressed messages after the primary
  error. Text and JSON reports preserve the order in which handlers failed.
- Oracle evaluates compile-time calls during checking and specializes
  functions that combine constant and runtime parameters.
- Documentation diagnostics flag misplaced and redundant comments.
  Trailing documentation ends at the physical line boundary.
- The standard library exports reflection implementations for primitives
  and containers and serialization support for decimal wrappers.

### Fixed

- Installing a saved function as a handler could corrupt memory. Oracle
  rejects that form before code generation. Two fibers can now install the
  same `Effect[Fail]` value without overwriting each other's handler.
- Replacing the compiler with a different binary of the same size and
  modification time no longer reuses stale generated C.
- `nova test` runs test blocks even when the module also defines `main`.
  A successful program exit no longer hides failed assertions.
- Panic messages retain the forbidden effect's name after unwinding.
- POSIX fiber stacks remain mapped while detached tasks still use them.
- Addresses of escaping local values stay valid after the binding ends.
- A child that sleeps inside a parallel loop launched by a detached task wakes on its worker even when only one worker is available.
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

### Added

- Oracle packages are available for Apple Silicon and Intel Macs.
- `CancelToken.wait()` waits for a cancellation request without binding a
  scope. Join tasks separately to wait for cleanup.
- Fixed arrays can supply slices to verified non-escaping readers.
  A read-only view borrows the array. A mutable slice binding copies it.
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

## [0.1.18] - 2026-12-17

### Changed

- **Breaking:** JSON writes exact 64-bit integers by default. Use
  `safe_integers: true` to reject values outside the binary64 safe range.
- **Breaking:** Method results retain read-only types. Copy bytes with
  `text.bytes().clone()` before passing them to a mutable parameter.
- **Breaking:** Cancelled process and PTY waits can exit the scope immediately.
  Move essential cleanup into the scope's cleanup path.
- **Breaking:** Oracle rejects anonymous protocol value parameters, duplicate
  record spreads and incompatible handler interrupt types.
- **Breaking:** Oracle validates every OS name in `#cfg` and rejects disabled
  entry files. See [Upgrading](docs/dev/oracle-release-notes-v0.1.18.md#upgrading).

### Fixed

- A resource returned through a block stays alive for the caller. Discarding
  a tuple cleans up its owned elements.
- Disabled file bodies no longer break imports. Calls used only in pattern
  guards survive linking, and guard expressions receive escape analysis
  and cancellation warnings.
- Fixed mutable pointer inference on read-only arrays, tuple loop shadowing,
  default protocol method selection and selective imports of sum variants.
- Generic method results preserve the selected sum variant. Inline functions
  retain their inferred return type after migration.
- Corrected entry snapshots in postconditions, cross-module timer metrics,
  first-run counts and transitive FFI linking.
- AArch64 release builds use ARMv8-A. Darwin builds use Apple linker options
  and public SDK interfaces for runtime waits.

### Added

- Method calls accept trailing closures such as `people.filter{|p| p.active}`.
  The `migrate_d43` tool previews and applies call syntax changes.
- Conditional compilation accepts dotted OS and feature predicates.
- `JsonValue` implements `Serialize` for use inside records and collections.
  JSON supports decimal string fields and the Nova v1 digest profile.

## [0.1.17] - 2026-12-15

### Changed

- **Breaking:** When scope cancellation interrupts an unmasked wait, both
  owners and children skip the following statements, even inside helpers.
  Register cleanup before waiting.
- **Breaking:** Under `--strict-effects`, typed closures must declare or
  handle their own transitive effects, even with an empty or omitted row.
- **Breaking:** Inline `Fail` handlers must interrupt or diverge on every path.
  A normal return now produces `E_FAIL_HANDLER_RETURN`.
- **Breaking:** The owner handles an escalated child failure once, after
  join and cleanup. See [Upgrading](docs/dev/oracle-release-notes-v0.1.17.md#upgrading).

### Fixed

- Returning a tuple of owned resources transfers cleanup obligations to the
  caller after all elements have been evaluated.
- A `match` inside `interrupt` can bind local names while another arm reads
  a variable with the same name from the enclosing scope.
- Object literals now wrap shorthand fields and named constants in the
  expected sum variant. This also fixes JSON fields after reassignment.
- Typed errors propagated by `!!` now report the payload type in text and JSON.
- String literals containing internal C section markers keep their original bytes.
- Multi-file C builds now recognize preprocessor directives after comments,
  including in programs using `#no_prelude`.
- Record updates can spread the result of a function call. The call runs once.
- Changing field-cache settings now invalidates cached build results.
- Moving a resource to a new `consume` binding now transfers the cleanup
  obligation on the path that takes ownership. The original binding no
  longer releases the resource a second time.
- A local `on_timeout` takes precedence over an outer `Fail` handler.
  Cancelling a nested scope wakes its sleeping owner and restores the
  enclosing handlers before cleanup.
- A supervisor callback failure no longer interrupts the join before
  the scope selects the primary failure.
- TCP writes after a peer disconnect on Windows no longer retry indefinitely.
  Cancelled file opens release discarded descriptors, and directory scans
  release their handles once at end of input or explicit close.
- Borrowing a resource in an effect call keeps cleanup armed.
- Records and sum variants can hold channel endpoints without conflicting
  C declarations. Vector fields retain forward-declared record element types.
- A guarded `Vec[str].contains` can return a Boolean without a false
  `E_LOCK_VIEW_ESCAPE` diagnostic.

### Added

- Integer values now support `checked_to_unix_millis()`. It returns
  `Some(Timestamp)` for Unix milliseconds from −9,223,372,036,854 through
  9,223,372,036,854 inclusive and `None` outside that range.

## [0.1.16] - 2026-12-15

Oracle 0.1.16 (alpha) includes source-incompatible changes under a
[one-time versioning exception](docs/dev/engineering-conventions.md#2-отклонения-от-конвенции-по-описанию-релизов).
Read the [upgrade steps](docs/dev/oracle-release-notes-v0.1.16.md#upgrading)
before updating from 0.1.15.

### Changed

- **Breaking:** When `spawn consume` or `detach consume` transfers mutable
  data, Oracle must prove that the entire mutable graph is isolated.
  The parent loses access through every alias. If a helper's result cannot
  be verified, construct an independent value locally before transferring it.
  The check includes aliases captured by the child and deferred reads in
  the parent. Independent values use `=` for a snapshot and move without it.
- **Breaking:** Ordinary `consume` blocks require an initializer with applicable
  cleanup. Replace a block for plain data with a regular local binding.
- **Breaking:** To wrap a typed value in an unmarked sum, call the variant
  constructor explicitly. This also applies to `throw`, propagation with
  `?` and fallbacks with `??`.

### Fixed

- A transferred resource belongs to the child. The parent no longer runs
  its automatic cleanup after handing it off at fiber launch.
- Nested JSON objects and arrays retain their structure during serialization.
- Generic methods, imported aliases and qualified channel types resolve
  against their declaring module even when a local type has the same name.
  A local `ChanRx` record no longer passes as a standard `select` endpoint.
- Receivers drain accepted messages before reporting a closed `nvchan` channel.
- An uncancelled `Duration.sleep()` waits for at least the requested interval.
- Failed asynchronous TCP connections release their sockets and preserve
  the original error.
- On Windows, MSVC now checks integer overflow using the result's width and
  signedness. Valid arithmetic during process waits and timeouts no longer
  triggers a false overflow panic.
- Large top-level string constants use byte arrays in generated C. This lets
  MSVC compile the standard Unicode tables without error C2026.

### Added

- Sum declarations now accept `#coerce`. Oracle checks for a unique exact
  payload match after substituting generic arguments.
- A known sum target guides inference in nested map and array literals,
  including empty arrays.
- `JsonValue` and `SqlValue` accept typed values through `#coerce` when exactly
  one single-argument variant matches the payload type. Update the compiler
  and standard library together.

## [0.1.15] - 2026-12-14

### Changed

- **Breaking:** Shared records with `ro Mutex` fields now check protected
  state through the resolved lock receiver. Mark fields with
  `#guarded_by(lock_field)` where association cannot be inferred. A protected
  view can cross a function, protocol, generic or module boundary only under
  a checked `#borrow`, `#transfer` or `#isolated` contract; code that lets a
  mutable view outlive its guard must return an independent copy or transfer
  ownership with no reachable mutable alias (D446). Calls through an abstract
  slot without a verified contract no longer grant permission to pass that
  view.
- **Breaking:** A `supervised` body's final expression is evaluated before
  child joins (D414 §4, amendment of 2026-12-11). A cancelled wait in that
  body stops its continuation; typed timeout delivery follows the scoped
  outcome (D442).
- **Breaking:** `runtime.shutdown()` no longer stops and restarts the worker
  pool while a program is running. It reports that the call has no effect;
  the pool stops when `main` exits. Remove calls that rely on a mid-program
  shutdown/reinitialization cycle.
- **Breaking:** For direct users of the select support API,
  `std.concurrency.nvchan` now uses `SelectArms` registration and typed
  `ChanRx`/`ChanTx` methods such as `fire_value`, `probe_send` and
  `leave_select`. `SelectArms.recycle()` now returns `()`. The old
  `SelectRecv`/`SelectSend` probe and leave methods and `select_value`,
  `select_closed`, `select_any` and `select_send` entry points are gone.
  Ordinary `select` expressions keep their source form.
- **Breaking:** Oracle 0.1.15 reports `E_READONLY_COERCE` when a function
  returns the readonly view from `str.bytes()` as `[]u8` (D246). The view
  shares the string's storage, so a mutable result would let callers write
  into the string. Before 0.1.15, this declaration could pass type checking:

  ```nova
  fn payload_bytes(s str) -> []u8 => s.bytes()
  ```

  Return `ro []u8` when callers only need to read the bytes. If callers need
  to modify the result or the API must keep its `[]u8` return type, return
  an independent copy with `.bytes().clone()`.

  ```nova
  fn payload_view(s str) -> ro []u8 => s.bytes()
  fn payload_copy(s str) -> []u8 => s.bytes().clone()
  ```

- When `main` exits, detached tasks have one second by default to finish
  before cancellation. Set `NOVA_EXIT_GRACE_MS` to change this interval.
- Linux disables incremental garbage collection by default.

### Fixed

- A false guard on a single `select` arm no longer consumes or sends a value.
- Mutex handoff prevents two waiters from taking ownership at once.
  `Semaphore.try_acquire()` rechecks a permit count that changed during
  acquisition. A condition variable wait completes after reacquiring the mutex.
- A cancelled barrier action propagates cancellation instead of an unhandled
  `Fail`. Cancelled `OnceCell` and `Lazy` initializers poison the cell.
- Detached bodies evaluate their final expression and share captured mutable
  locals with the parent even inside nested scopes.
- Consumer test runs exclude imported standard library tests. Production
  builds omit test-only helpers.
- Windows compiler launches preserve Unicode toolchain environment paths,
  including temporary directories, when the caller has no console.
- Value-sum `==` and `!=` now use a resolved user `@equal` or `@compare`
  method where one exists, instead of always taking structural equality.
- A cancelled `OnceCell` or `Lazy` initializer no longer leaves other waiters
  waiting on a cell that cannot finish. A completed I/O or process result
  that wins before cancellation retains its result; late cancellation uses
  the same settled outcome across the wait paths.
- Eligible consume parameters, typed closure parameters and consume-scope
  results with a non-container type and an effect-free `@cleanup` now receive
  automatic cleanup on otherwise unconsumed block-body exit paths (D432
  rev-2). Types without such cleanup, including effectful `File` cleanup,
  remain linear; consume receivers are not covered by this rule. A scoped
  typed `Fail` retains its error kind when a child join reports it.
- Imported function type aliases retain the identity of their referenced
  declaration during type checking. Qualified `Option[Payload].None` uses
  the contextual generic payload type in generated C rather than `int`.
  Inline protocol arguments to value-receiver methods now receive the
  expected boxing, avoiding a native C compilation failure.
- A failed process spawn closes its native process handle. Runtime GC roots
  for workers and parked select results remain registered through their
  ownership lifetime, including collection while a select is parked.
- `std.concurrency.nvchan` select now publishes a linked arm's result through
  its typed select frame and removes registrations under the channel lock.
  This closes the unsafe waiter ownership path while retaining one delivery
  across cancellation, timer and close races.
- The native build cache now includes runtime C and header contents in its
  key, including nested headers. Changing the runtime cannot reuse an entry
  produced for a different runtime revision.
- The runtime uses a portable wait for its synchronization diagnostic doors
  on Windows; their previous `nanosleep` call caused an unresolved symbol at
  link time even when the doors were inactive.
- The join idle diagnostic keeps its active wait state with the coroutine,
  including migration and nested resumes, instead of leaving a pointer to a
  coroutine stack in an OS-thread local variable. Its timer follows the
  worker loop. A join that never resumes still has no per-join diagnostic
  tick; that diagnostic limit has not changed.
- A timed `supervised` scope now interrupts a wait that registers after its
  deadline has fired, including a wait inside a nested timed scope. A ready
  result that wins before cancellation keeps its existing priority (D408, V6).

### Added

- `std.runtime.fmt_buf.f64_shortest_decimal` returns the sign, significand
  and decimal exponent of the shortest round-trip representation. It
  preserves negative zero and returns `None` for NaN and infinities.
- `nova bench run --maxprocs N` sets `NOVA_MAXPROCS` for the measured process.
  The default remains one worker; pass a larger number to measure contention.

- Tests can require detached work to finish with `EXPECT_DETACHED_FINISH`;
  a positive exit-grace report then fails the marked test even after exit 0.

## [0.1.14] - 2026-12-11

See [Upgrading](docs/dev/oracle-release-notes-v0.1.14.md#upgrading) for
callback contracts, recursive variants and Linux linker requirements.

### Changed

- **Breaking:** Oracle infers `Exclusive` from captured state and checks
  callbacks at fiber boundaries. Both competitors in `race2` must exclude
  `Exclusive`. The `NOVA_EXCLUSIVE` and `NOVA_FIBER_INDIRECT` switches
  no longer control checking.
- **Breaking:** Supply type arguments for generic protocols in value positions.
  Use a concrete implementation instead of a generic protocol literal.
- **Breaking:** Oracle represents sums by value, including concrete generic instances,
  `Option` payloads and `Vec` elements (D477, D488, D507). Recursive variants
  need explicit `indirect` where their payload would otherwise have infinite
  size. `NOVA_KILL_A4=1` restores the previous representation.
- **Breaking:** The `std.concurrency.nvchan` property setters follow the one-name rule
  (D84, D117): `SelectArms.set_arm_at(i, v)` is the fluent writer
  `arm_at(i, v) -> @` of the reader `arm_at(i)`, and `SelectRecv.set_pos`
  with `SelectSend.set_pos` are `pos(v) -> @`. The old names are gone.
- **Breaking:** Effects in a `forbid` block and in a `#forbid` file attribute are separated
  by a space, not a comma: `forbid Net Fs Db { ... }`, `#forbid Net Fs`
  (D63 amendment). A comma in that list is now a compile error with a hint
  naming the replacement; code written as `forbid Net, Db { ... }` must be
  updated before it builds on 0.1.14.
- Large generated C is split into several translation units compiled in
  parallel by default (plan 209, plan 260 measure 8). `nova test` splits any
  unit over ~2 MB or ~200 top-level functions; `nova build` emits one C unit
  per logical module. `NOVA_MULTI_TU=0` restores the single-`.c` build of
  0.1.13. A unit whose top-level definitions collide is built unsplit, so
  what it reports does not change. Measured on Linux, 20 cores, clang 18.1.3,
  three runs per mode: the conformance mega-CU 22.3 s -> 17.9 s; the full
  `spec_tests` + `std` corpus 113 s -> 129 s; a warm `nova build` of the
  aggregator flagship 2.26 s -> 1.10 s (the per-module emission is cached
  like the single `.c`).
- Experimental per-module builds (plan 297, stage two) scope private C
  declarations to the units that use them and retain separate depfiles
  for each compilation profile. On the Canopus stand a private function
  edit rebuilt 2 of 91 objects instead of 91. Returning to either warm
  profile reused all 91 objects. Ownership checks share a constructor index.
- Atomic updates on `AtomicIntCell` and `AtomicBoolCell` no longer require a
  mutable receiver.
- Literal memory orders passed to `AtomicInt.load` and `AtomicInt.store`
  reuse the existing runtime ABI without allocating.

- The `std.concurrency.nvchan` channel buffer is a lap-numbered MPMC ring
  (Vyukov) with a mutex-free fast path: send and receive proceed without
  the channel mutex when no `select` arms are registered, wakeups go
  through one-shot wake tokens with direct fiber parking, and `select`
  arms force the slow path. Measured on the Selectel stand (paired
  interleaved 2x7 runs, 400,000 values through a 64-slot channel,
  4 producers x 4 consumers): nvchan ~121-125 ms against ~141-173 ms for
  the built-in `Channel` -- 15-30% faster (plan 244, step 3). Freezes
  are not gone: one class is fixed below, another stays open (registry
  221.1, fibers left in DISPATCHED: 3 of 300 runs under load).

### Fixed

- A type alias can use its target's constructors. An alias's own methods and
  constructors take precedence over target members of the same name.
- Explicit method type arguments no longer bypass effect checks. Receiving a
  function through a channel or matching it inside `Option` keeps its signature.
- A `select` with no enabled arms takes its default when present. A parked
  value-only select reports an error when all its channels close.
- Cancelling the first semaphore waiter can unblock queued callers without
  another release. A failed timer setup in `Condvar.wait_for` no longer
  tries to acquire a mutex the caller still owns.
- `nova test`, `nova test-build` and `nova build` keep their temporary files
  in a private directory of their own process, `<16 random hex>-nova_tests`
  under `TMPDIR` (`TEMP` on Windows, `/tmp` by default), mode `0700`. Until
  now it was `/tmp/nova_tests-<pid>`: a predictable name on a shared
  machine, and anything sweeping `/tmp/nova_tests-*` deleted the files of a
  run that was still going, which then failed with `failed to write ...: No
  such file or directory` (registry 221.1 No.2090).
- The temporary root of a run is removed when the command ends, whether it
  passed, failed, hit a test timeout or panicked. It used to stay behind on
  every run, and `--keep-artifacts` keeps it still: on 2026-12-09 938 such
  directories holding 95 GB filled the disk. `--keep-artifacts` now also
  prints the path it kept, `nova: artifacts kept in <root>`, and an ordinary
  `nova build` no longer leaves an empty root. The runner does not touch
  directories it did not create: roots left by earlier versions have to be
  deleted by hand. A process killed outright (`SIGKILL`) still leaves its
  root.
- `nova test` runs a file once per run when the input paths overlap
  (`nova test spec_tests spec_tests/conformance`). Both copies used to run
  in one shared directory, and under `--jobs N` the one that finished first
  removed the directory the other was still compiling into: 4 to 13 tests
  failed per run with `No such file or directory`, a different set each
  time.
- `NOVA_MULTI_TU=1` with `--toolchain=msvc` builds a single C unit instead
  of failing with "multi-TU compile+link is not implemented for the MSVC
  toolchain". The split is an optimisation and is skipped on a toolchain
  that cannot compile several units.
- A split build did not link a program that uses `TimeoutError` or a
  `Supervisor` handler: their `_impl` functions kept `static` in one part
  while `main` landed in another. Every top-level definition the splitter
  routes to a part now loses `static` there.
- A module-level `const` or `ro` read by bare name in the body of an effect
  handler (`with Ask = effect Ask { ask() -> int { k } }`), in a function or
  in a `test` block, is no longer taken for a capture. `nova check` accepted
  it and `nova build` failed in C with `use of undeclared identifier`. Every
  nested body now uses one rule for deciding what is a capture (closure,
  handler and protocol literals, trailing block, `spawn`, `detach`). A
  protocol method body also reads a local of its enclosing function again
  where a module value of the same name exists.
- An optimized runtime no longer pins nothing. `nova_gc_pin`, which keeps
  the lazily installed default effect handler alive (registry 221.1
  No.1420), stores the pointer into an uncollectable cell that nothing in
  the program reads back; `gc.h` declares the allocator with
  `GC_ATTR_MALLOC`, so the `-O2` build of the runtime dropped the store and
  the first collection swept the handler. A program that printed before
  its main fiber (from a module-level `ro` initializer) and printed again
  in `main` then crashed with SIGSEGV in release mode only; the dev build
  kept the store. The store is volatile now. The two `d184_module_ro_*`
  fixtures went from SIGSEGV in both release runs to 0 failures in 5 of 5
  runs, and a new fixture, `gc_pin_default_handler_survives_collect`,
  forces the collection and tells the two builds apart (SIGSEGV in
  release with the plain store, pass with the fix).
- The deferred park-unlock slot no longer loses a pending unlock when a
  fiber changes its OS thread. The slot is thread-local, and a predicate
  park kept its address in a register across its own yield; resumed on
  another worker, it zeroed the previous worker's slot, so a mutex parked
  there was never released and the scope never finished (the residual MPMC
  freeze). Every access now re-reads the address on the current thread, as
  the other fiber-scoped thread-local slots already do. An nvchan-only
  carrier froze 3 of 8 runs before and 0 of 40 after; a carrier on the
  built-in `Channel` alone never had the defect. The full carrier still
  freezes in 3 of 300 runs under load from a second, open defect.
- A sync primitive no longer returns from a wait on a bare wake while the
  fiber's cancel is masked. `Mutex`, `RwLock`, `ReentrantMutex`,
  `Semaphore`, `CountDownLatch`, `Barrier`, `WaitGroup` and `Once` now
  return only when the waiter was really handed off, and a cancelled
  waiter unlinks itself first, so no record of a finished call is left in
  the queue. Before the fix a `Condvar.wait` cancelled during its
  re-acquire returned a `Mutex` guard while still queued and the previous
  owner still held the lock; the next unlock then followed a dead record
  (a probe crashed 60 of 60 times). `fiber_park_until` no longer reports
  the predicate true when a masked cancel ended the park.
- The nvchan parker now waits for the waker to copy its token before
  releasing the hint slot for reuse. A Linux ThreadSanitizer job checks
  fiber parking, MPMC traffic, concurrent select and cancellation.
- An optimized build no longer serves a stale local after a `setjmp`
  landing (registry 221.1 No.691). C leaves a local changed between the
  `setjmp` and the `longjmp` indeterminate unless it is read back through a
  volatile access; at -O2 the value came back from a restored register or a
  cached load. The bookkeeping flags of `defer` and `consume` scopes are
  `volatile`, and every landing pad of the generated C -- defer and consume
  scopes, `with` handlers, the body guard and timeout frame of
  `supervised`, fiber entries -- re-reads each `mut` local still in scope.
  Before the fix a cancelled parked nvchan `select` stayed registered on all
  its arms and the following `recv()` hung (`nvchan_select_cancel` timed out
  in 100 of 100 release runs, now 0 of 100), and a cleanup read values from
  before the body had written them. A release-mode lane,
  `nova-release.yml`, runs the carrier fixtures.
- Fixed a build break the previous fix introduced (registry 221.1 No.691,
  returned through another form). The re-read names the `mut` locals of the C
  function it stands in, and the emitter told one C function from another by
  the indent of its header or by a brace at depth zero. The operations of an
  `effect` handler literal are written while the enclosing factory is still
  open, at the factory's depth, and the indent is reset once before the loop:
  when the first operation's body left the indent raised, every operation
  after it was not recognised as a function, and its landing pads named the
  factory's locals (`use of undeclared identifier 'map'`). Polaris failed to
  build at all: 0 of 50 tests, and the `05-auth` example. A function header
  is now recognised by its shape, whatever the indent and the depth. Polaris
  is 50 passed, 0 failed, 8 skipped without a workaround; the fixture
  `pTBD_nested_fn_landing_scope` carries the form.
- Fixed fiber park/wake synchronization and a worker-slot ownership race
  at fiber exit.
- Fixed nested option patterns losing the concrete generic sum type and
  payload access form.
- The nvchan wake protocol no longer loses wakeups under load: a woken
  parker's cleanup could destroy another parker's live registration (the
  hint slot is now freed only by its owner, with a sticky per-parker wake
  flag in the park predicate), and the wake path no longer takes the
  channel mutex around `notify`. Under an MPMC benchmark at capacity 64
  this froze deterministically before; 24 of 24 runs now complete.
- A `??` coalesce binding in a generic method no longer takes the
  left-hand `Option` type: the checker channel kept the unrecoverable
  type parameter, degenerating `Option[T]` to a bare `Option`.
- A fiber is no longer lost when the time-slice preemption lands inside
  its park commit. `nova_gopark` publishes WAIT and then re-checks the
  completion through the user's predicate, whose safepoints are
  preemption points; a fiber yielded there was retired as parked with
  its wake already consumed and its condition true, so nothing could
  dispatch it. The preemption now declines to yield a fiber in WAIT and
  yields at its next safepoint instead. `park_core_stale_slot_pointer`
  hung in 75 of 1000 release runs under load, now 0 of 1500 in either
  mode; the new `park_core_preempt_in_commit` pins the window
  deterministically.
- A `Once.call_once` body cut short by a cancel no longer re-throws an
  uninitialized message. The registry entry of the fix said the runner
  is not re-thrown, as the barrier action already did; `call_once`
  re-threw `_oc_msg`, which is only set on a panic. Dev passed on a zeroed
  stack slot, release exited with `nova: unhandled Fail:` and a garbage
  message (`once_call_once_body_cancelled`, 20 of 20 runs, now 20 of 20
  passing).

### Added

- Generic functions can propagate callback effects through `[E effects]`.
  Use `forbid Exclusive` on a callback type or `[E forbid Exclusive]` on a
  row parameter to require callbacks safe for execution in another fiber.

## [0.1.13] - 2026-12-06

### Changed

- Generating C no longer copies the full binding table at each scope.
  On Canopus `14061a6` (Selectel, Clang/lld 18.1.3, 14 workers, warm runtime),
  median C generation time fell from 35.71 s to 2.36 s. Total build time
  with an empty module cache fell from 79.16 s to 45.68 s.
  See the [measurement conditions](docs/dev/oracle-release-notes-v0.1.13.md#changed).
- A ready `nvchan` select can transfer a value without registering waiters.
  The selector uses one wake token and stores up to eight arms inline.

### Fixed

- Taking a local's address no longer changes how the compiler passes a
  same-named parameter in a later generic function, fixing native builds
  of code such as `Vec[u8].equal`.
- Separately compiled modules share command-line arguments, panic locations
  and idle diagnostic state. The runtime archive uses the same effect
  storage count as the generated modules.

### Added

- `NOVA_MULTI_TU=1` enables experimental per-module compilation with
  parallel builds and object reuse. Header contents participate in cache
  invalidation. Set `NOVA_MULTI_TU_JOBS` to limit parallelism and
  `NOVA_MULTI_TU_LTO` to choose release link-time optimization.
- `std.runtime.sync.AtomicPtrCell[T]` supports atomic pointer loads, stores,
  swaps and compare-and-exchange operations with explicit memory orders.
- `SelectArms` adds `arm_token` and `rewind`. The send and receive helpers
  add `fire_now` for transfers that can complete immediately.

## [0.1.12] - 2026-12-06

See [Upgrading](docs/dev/oracle-release-notes-v0.1.12.md#upgrading) for
the pointer migration table and diagnostic matching rules.

### Removed

- **Breaking:** Replace `RawMem` bulk functions with the pointer methods
  listed below. Allocation and release APIs remain available.
- **Breaking:** Replace pointer `dist` calls with `offset_from`. User-defined
  methods on other types are unaffected.
- **Breaking:** Built-in scalar `T.try_parse(text)` calls now fail before
  code generation. Use the corresponding string conversion method.

### Changed

- **Breaking:** Each `// nova:expect E_CODE -- reason` comment in the entry
  file must match a separate diagnostic on the following line. Additional
  errors fail the test. File-level markers without pins keep their previous
  matching behavior.
- A mutex guard that stays in its function can use stack storage. Early
  returns still release the lock.
- ASCII case conversion, string concatenation and lossy UTF-8 decoding
  write their result directly into a single owned byte buffer. ASCII case
  conversion still reuses the input when no byte needs changing.
- Unicode normalization avoids temporary scalar arrays for already composed
  starter sequences that can be verified without a buffer. When normalization
  needs a working array, it orders and composes scalars in place. Unicode
  casing creates its output builder only when a character changes (row 2170).
- `StringBuilder` appends strings, characters and repeated text without
  temporary byte views. Prefix and suffix checks compare existing bytes
  directly. These operations need no allocation when capacity is sufficient
  (row 2170).
- Oracle keeps the descriptor of the read-only byte view of a string
  (`s.bytes()`) in a stack slot of the caller when the view does not escape:
  as a direct argument of a call to a declaration that keeps no such
  parameter -- by position or by name -- as a read-only binding read in
  place, in `main`, and as the result of a function read where it does not
  escape. The bytes stay in the source string. A view that is stored, or
  handed to a callable value (a closure, a function parameter), is allocated
  as before (D488; row 2178).

### Fixed

- A channel carrying an `Option` payload now compiles when another type
  embeds the nested option by value.
- Functions without arguments can return records into caller-provided
  storage, including when used as named arguments.
- Oracle checks declared return types for records, tuples and containers.
  Chained calls preserve restrictions on mutation of read-only values.
- The fiber checker recognizes `compare_bytes` as a read, avoiding false
  mutation diagnostics in detached tasks.
- Typed panic propagation retains suppressed diagnostics.
- Raw pointer results from methods on specialized vectors now use the
  concrete element type in generated C, preserving read-only pointers and
  scaling offsets by the element size (row 2173).
- Field and pair literals work with transparent map aliases such as
  `JsonObject`. Field shorthand uses the variable names as string keys and
  preserves insertion order in `IndexMap`.
- The deadline of `supervised(timeout: ...)` or `supervised(deadline: ...)`
  is no longer lost when it fires while the owner runs between two waits of
  the same block, for example right after a mutex hand-off or a notify
  (row 2184). The block now keeps the fired deadline until it exits.
- A `return` from the body of `supervised(cancel: ...)` with an
  already-cancelled token no longer crashes with a segmentation fault: the
  block's exit now waits for the driver's cancel job before the frame goes
  away.
- A panic thrown as a typed value keeps its payload when it crosses a
  fiber, and the failure a `Supervisor` decided on is visible inside its
  `on_child_fail` callback (No.708).
- The checker rejects tuples and unit variants in record value positions,
  and reports one positional arity error per method call (No.2153).
- An unknown method on a primitive and an argument of the wrong type in a
  generic method call are each reported once, not twice.
- `nova check` now refuses `fill_bytes` and `compare_bytes` on an inferred
  pointer to a wider element, such as `mut p = v.ptr()` for a `Vec[int]`.
  Before, only the build refused it.

- The early-deadline timer of `supervised(timeout: ...)` /
  `supervised(deadline: ...)` no longer touches its libuv handle from a
  foreign worker thread: fibers migrate between workers, and the disarm
  issued `uv_timer_stop`/`uv_close` wherever the fiber happened to exit,
  corrupting the owning loop's timer heap (the Canopus hub SIGSEGV class,
  defect 376; the crash then surfaced in unrelated loop operations). The
  teardown is now routed to the owning loop, exactly one `uv_close` is
  issued by the CAS winner, and the libuv-facing half of the timer lives
  in an uncollectable block freed by its own close callback.
- Channel timers decide fire-versus-cancel with an atomic claim instead
  of a plain flag: the `nvchan_after` fire/cancel race could issue
  `uv_close` twice, and cancelling an already-fired timer read freed
  memory; the `Time.after` family had the same non-atomic claim, marked
  "MUST become atomic under M:N" before M:N became the default.
- The `TimerMetrics` counters are atomic under M:N and no longer lose
  increments; the longest-pending gauge uses a CAS max.

### Added

- The pointer signed-difference method is `p.offset_from(q)` (D216 amend
  2026-12-06): `p - q` in elements, order is the sign, and the name forms
  the inverse pair with `p.offset(n)`. The former name `dist` is retracted
  with a hard error on pointer receivers (`E_POINTER_DIST_RENAMED`);
  user-defined `@dist` methods on other types are unaffected.
- Unsafe pointer methods for bulk memory (plan 174.5, D216):
  `p.copy_from(src, n)` copies `n` elements from `src` into `p` (overlap is
  allowed); `copy_from_nonoverlapping` requires ranges that do not overlap.
  `p.copy_to(dst, n)` copies `n` elements from `p` into `dst`, with the same
  two forms. `p.zero_elements(n)` zeroes `n` elements, `p.fill_bytes(v, n)`
  fills `n` bytes with the byte `v`, and `p.compare_bytes(q, n)` compares
  `n` bytes in unsigned order and returns exactly `-1`, `0` or `1`. The
  checker requires an `unsafe` block (`E_UNSAFE_REQUIRED`), a writable
  pointee for the methods that write (`E_POINTER_RO_ASSIGN`), and types
  `fill_bytes` and `compare_bytes` by their pointee
  (`E_PTR_BULK_BYTE_METHOD`): their count is in bytes, so a pointer to a
  wider element is refused.
- Direct fiber parking for Nova code (plan 244, D93 amend 2026-12-06):
  `fiber_wake_token()` returns the current fiber's wake token,
  `fiber_wake(token)` wakes that fiber (a no-op if it is not parked; the
  scheduler latch keeps a wake that races the park), and
  `fiber_park_until(pred, timeout)` parks the fiber until `pred` holds,
  the optional `Duration` deadline passes, or the enclosing scope is
  cancelled. New reference cells `AtomicIntCell` and `AtomicBoolCell`
  keep atomic state inside copyable records: the cell is a handle, so the
  D447 no-copy rule for embedded atomics is not triggered.
- `select` over the Nova-level channels of `std.concurrency.nvchan`
  (`Chan`, `ChanTx`, `ChanRx`; plan 244, phase 2): the `select` statement
  arbitrates ready and blocking receive and send arms, timer channels and
  cancellation, with branch waiters and the arbiter pooled per fiber. All
  arms of one `select` must belong to one channel family: mixing `nvchan`
  channels and the built-in `Channel` is refused by the checker
  (`E_SELECT_CHANNEL_FAMILIES`), and `select` used as a value is refused
  by name (`E_SELECT_VALUE`). The built-in `Channel` keeps its previous
  runtime path.
- `ChanRx.close_after(d)` creates a one-shot timer channel. A losing timer
  arm stops its timer and closes the channel. See the [channel benchmarks
  and limitations](docs/dev/oracle-release-notes-v0.1.12.md#known-issues).

## [0.1.11] - 2026-12-02

Oracle 0.1.11 (alpha) lets network layers finish cleanup before cancellation
reaches the caller. It also fixes a process launch deadlock, rejects malformed
UTF-8 in buffered reads and speeds up rebuilds that check many type declarations.

### Changed

- The compiler indexes type declarations for `consume` checks. It keeps
  the first declaration in module order and rebuilds the index after edits.
  [Compiler comparisons](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/CHANGELOG.md#L35-L42) found matching diagnostics
  across 2,922 sources and byte-identical C output for 822 file pairs.
  On [Canopus](https://github.com/nv-lang/canopus) revision `c4aeb8a6` with
  [`nova-compress`](https://github.com/nv-lang/nova-compress) 0.2.2 on Selectel, median rebuild time over three runs
  per mode fell from 366.05 to 144.56 seconds in dev and from 434.00 to
  145.24 seconds in release. Host load varied.

  In a separate release-mode Clang comparison on [Canopus revision `7f23df4f`](https://github.com/nv-lang/canopus/commit/7f23df4f84065772533c9cfd97aab7205d9361ea),
  the median of three rebuilds after identical edits fell from 420.730 seconds
  with Oracle 0.1.10 to 129.174 seconds with the [0.1.11 candidate](https://github.com/nv-lang/nova/commit/3bd3c07b3ebe54354640962d4cd0c74aba0652dd).
  Clean builds took 462.365 and 130.601 seconds respectively. With no
  source edits, rebuilds took 66.777 and 69.202 seconds.

  On the final source commit, the [Canopus](https://github.com/nv-lang/canopus)
  Linux acceptance run passed front, relay and enrollment checks. All 13 hub
  requests returned HTTP 200. On Windows the isolated hub returned HTTP 200.
- [String operations](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/standalone/str_transform_reuse.nv)
  reuse the input buffer when the bytes stay the same. Examples include
  case conversion, normalization, `repeat(1)`, replacement without a match,
  joining a single string, normalizing an already normalized path and
  encoding a query that needs no escaping. Non-ASCII NFC and NFKC can
  still allocate temporary scalar arrays.
- The [CLI guide](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/guide/nova-cli.md#L466) clarifies the existing
  `nova test --filter` behavior. Match a substring of the path relative to
  the current directory without `.nv`. This applies to explicit files and
  directories. Matching a peer selects its whole folder module. An empty
  selection exits with an error.

### Fixed

- When cancellation interrupts a network wait or sleep, the intermediate
  function can [finish its work and release resources](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/standalone/r2146_layer_cleanup_before_delivery.nv).
  For example, a TLS wrapper can close its TCP stream. The owning
  `supervised`, `spawn` or `detach` body receives cancellation as soon as
  the call returns, before its next operation. Keep cleanup in the wrapper.
  See [D442](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec/decisions/06-concurrency.md#L8425-L8441).
- On POSIX, [launching a process](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2644) during a Boehm garbage collection
  could deadlock and abort the program. The runtime now detaches the
  calling thread from the collector during process runs, spawns and PTY
  launches and reattaches it afterwards.
- [Slice methods](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/slice_recv_method_lastwins/srl_entry.nv)
  resolve by receiver type regardless of import order. With `std.text`
  in scope, `words().join(", ")` on `[]str` works alongside `Path.join`.
  Calling `join` on `[]int` without a matching method produces
  [`E7320`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/neg/slice_join_no_registration_neg.nv).
- [`ReadBuffer.read_char` and `read_str(n)`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec_tests/conformance/read_char_str.nv)
  reject overlong UTF-8, surrogate encodings and values above U+10FFFF.
  Handle `UnexpectedEnd` for malformed or incomplete input. The cursor
  stays at the start of the read even if a valid prefix precedes the error.
  The count in `read_str(n)` is in Unicode code points. The shared validator
  preserves the two byte conversion policies. `to_str()` reports the first
  invalid byte offset and `to_str_lossy()` replaces each invalid byte with U+FFFD.
- [`Url.encode_query`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/std/src/encoding/url_test.nv) now escapes each
  UTF-8 byte. For example, `é` becomes `%C3%A9` and `😀` becomes
  `%F0%9F%98%80`. A space still becomes `+` and a literal plus becomes `%2B`.

### Added

- Set [`NOVA_WATCHDOG_DUMP_IDLE_SECS`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2630) to a positive integer to
  dump runtime state once when the number of live children in a supervised
  join stays unchanged for that many seconds. Children waiting on I/O count
  as live. The dump includes fiber return addresses on Linux x86-64.
  The option is off by default. Use an external timeout to stop a stalled run.

### Known issues

- [Channel cancellation](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2631) can still interrupt a helper before cleanup.
  A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L389) can outlast its scope deadline.
  No general workaround is known.
- On Linux, [early return from a supervised block](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2574) can leave the
  main thread waiting. Use an external timeout. In a separate nested-scope
  test, [the collector](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2573) aborted after failing to deliver a signal.
  No general workaround is known.
- The [driver loop](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2647) missed a wake-up in one of four 40-minute
  server runs under load on the 0.1.10 candidate. The run continued.
  No fix was verified for this release.
- [Thread pool startup](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L391) can delay the first file or DNS request on
  systems where thread creation is slow. Allow for startup time in deadlines.
- [MSVC process tests](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2611) can report `integer overflow: +` for
  `Command.run()` or supervised timeouts. Use Clang for affected builds.
- A literal `None` for [`on_timeout`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2643) can cause C compilation to
  fail. Pass a named function with the declared return type.
- All eight [`nova-compress` 0.2.2 test modules](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2632) failed in the
  recorded package run. Check cancellation, deadlines and decoding
  before deploying. No general workaround is known.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2634) can miss effects in typed closures
  with an empty or omitted effect row. Check their bodies directly.
- A [negative test](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2637) can pass when only one expected error appears.
  Keep one expected diagnostic per file and check its location separately.
  The [`p1857_*` test](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2648) can fail in long checkout paths. Use a
  checkout path shorter than 117 characters.
- A call used as a [record spread](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2638) can fail to compile. Bind the
  result to a local first. A [fixed array result](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2445) passed directly
  to a slice parameter can produce invalid C. Copy the elements into a slice.
- A cached build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2639). Set
  `NOVA_CACHE=0` when testing that flag.
- Oracle can miss [type narrowing inside `while x is T`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2564).
  Check the type with `if` inside the loop.
- Passing a [mutable handle to another fiber](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2663) with `consume`
  can leave both fibers able to access it. Pass an independent copy.
  Moving an owned resource between bindings can cause [duplicate cleanup](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2099).
  Consume it through the original binding.
- [Unhandled typed failures](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L1081) can display `<typed err>`. Inspect
  the payload before propagation.
- [`TcpStream.connect_timeout`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/spec/decisions/08-runtime.md#L9803)
  is specified but unavailable in this version. No equivalent per-call
  timeout is provided.

## [0.1.10] - 2026-12-01

Oracle 0.1.10 (alpha) catches type mismatches that could crash native
programs and keeps deadlines active through the final expression of a
supervised block. When upgrading from 0.1.9, review effect declarations,
array spreads and test filters.

### Upgrading

- Rebuild with the bundled standard library. Under `--strict-effects`,
  declare effects on the closure that uses them. Include effects of calls
  through function values and of implicit cleanup. Add `Net` for socket
  cleanup or `Proc` for process cleanup where needed.
- Match return values and `Ok`, `Err` and `Some` payloads to their declared
  types. For a generic constructor, give the binding a type, for example
  [`mut m HashMap[str, int] = HashMap.new()`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/p2055_generic_ctor_typed_forms.nv).
  Use `u64` for unsigned values above `int.MAX`. Call mutating methods
  through a writable field. Check imports if a path receiver is unknown.
- Move repeated side effects out of array spreads. Budget time for the
  final expression after child tasks finish. Handle timeouts even when
  all children have succeeded.
- Match `nova test --filter` against a substring of the relative path
  without `.nv`. A test's quoted title does not select its file.

### Changed

- **Breaking:** Under [`--strict-effects`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/strict_effects/pos_closure_row_is_its_signature.nv),
  a typed closure with a nonempty effect row is checked against its own
  declaration. Calls through function values, methods and protocol bounds
  contribute their declared effects. An empty row on a function **type**
  sets no minimum requirement on the supplied value. Assigning a compatible
  effectful function no longer produces `E_EFFECT_ERASED_IN_FN_TYPE`.
- **Breaking:** [Implicit cleanup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2626) now declares `Net` for
  `TcpListener`, `TcpStream`, both TCP halves and `UdpSocket`. It declares
  `Proc` for `Child`, its three standard streams and `PtyChild`. Strict
  checking can reject a caller that omits these effects.
- **Breaking:** [`forbid`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2310) checks calls through function values
  and rejects installing a handler for the forbidden effect. The
  [runtime check](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/r1916_forbid_runtime_barrier.nv) can panic when an
  indirect call performs an effect the compiler could not see. Move
  that operation outside the restricted block.
- **Breaking:** An empty [test filter selection](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/nova-cli/tests/test_filter_empty_selection.rs)
  with `--filter` or `--filter-from` now fails. A matching peer selects
  the whole folder module.
- The [example lockfile](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/examples/nova.lock.toml) pins `http` 0.3.3,
  `tls` 0.3.2, [`polaris`](https://github.com/nv-lang/nova-polaris) 0.2.7 and `compress` 0.2.2.

### Fixed

- **Breaking:** Oracle rejects mismatched [non-primitive returns](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2633)
  including records, arrays, sums and tuples. It checks
  [bare constructor payloads](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2632) in bindings, arguments,
  returns, tail expressions and nested constructors. A mismatch can now
  produce `E7301` before an invalid value reaches native code.
- **Breaking:** [Function compatibility](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/fn_type_protocol_alias_mut_neg.nv)
  checks protocol aliases and mutable parameters. Supply a function that
  accepts the parameter types and mutability promised by the callback.
  A mutating method reached through a [read-only field](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L396) now produces
  `E_READONLY_FIELD`.
- **Breaking:** An [untyped generic constructor](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2645) now reports
  `E_GENERIC_CTOR_UNTYPED`. An unknown [path receiver](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/path_call_unknown_receiver_neg.nv)
  reports `E_UNKNOWN_TYPE`. An integer literal too large for a signed
  parameter reports `E_LIT_OUT_OF_RANGE`. [Overload resolution](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/r2057_wide_int_literal_unsigned.nv)
  skips signed parameters that cannot represent the literal.
- **Breaking:** An [array spread](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/p2148_spread_source_once.nv) evaluates
  its source once, in source order. In `[item(1), ...src(), item(9)]`,
  returning two elements previously called `src()` five times.
- **Breaking:** [`supervised(timeout:)` and `supervised(deadline:)`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2639)
  cover the final expression evaluated after joining children. A blocking
  `recv()` there can now time out. A `Condvar` wait observes cancellation
  of the owning scope.
- **Breaking:** [Cancellation](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2650) can stop the body at an interrupted
  wait even inside a helper. Do not rely on code after that wait for cleanup.
  A request made before a direct wait registers is retained. An
  [early return](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2609) now disarms the scope timer and releases the
  cancellation binding. Timers recheck the [actual deadline](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2545)
  before interrupting a wait.
- [Typed failures](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/m2211_2065_typed_throw_lookup.nv) reach the nearest
  matching handler. A [rethrow](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/m2211_2065_rethrow_from_handler.nv)
  skips the active handler and unrelated error types.
- [Nested joins](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L405) can yield to an enclosing fiber and finish on a
  single worker. A [`consume` binding](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L404) in `spawn` or `detach` takes
  the current loop value. A detached closure that shares a [mutable local](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2648)
  uses the same storage as the parent from the declaration onward.
- [Network waits](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2615) initialize cancellation state before early exits
  from accept, connect, read, write and UDP receive. A [cancelled write](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/m2211_2054_cancel_stalled_write.nv)
  keeps its request alive until libuv finishes with it. The driver now
  checks overdue timers on a one-second tick even when otherwise idle.
- [Same-named types](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L1419) in different modules keep distinct generic
  definitions and variants. Generated signatures use the declaration's
  source file. A [local enum variant](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2638) can select between overloads
  of equal arity. Calls to inherited protocol methods retain their return type.
- A [nested binding](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/rebind_nested_self_init_reads_old_binding.nv)
  reads the previous binding in its initializer. A [`with` result](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/with_trail_let_shadows_stale_name.nv)
  uses the types of its own locals. [String literals](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/n1850_str_literal_for_bytes_param.nv)
  can supply a byte view to imported functions. Equality for
  [optional value records](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/n2061_option_value_record_structural_eq.nv)
  compiles after the record type is defined.
- [JSON serialization](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L406) escapes text in one pass and writes nested
  values and numbers into one buffer. On the recorded 229.7 MB workload,
  serialization time fell from 78.6 to 2.8 seconds with identical output.
- Dev and release builds disable implicit floating-point contraction.
  Use the explicit functions below for a single rounding.
- The manifest reader preserves [multiline arrays in `[ffi]`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/manifest_1055_multi/nova.toml).
  A missing closing bracket produces `W_FFI_ARRAY_UNTERMINATED`.
  [Dependency test files](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2643) no longer enter a consumer's build.
- On Windows, [`Command.run` and `Command.start`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2637) request hidden
  child windows. [MSVC](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2610) accepts file-scope numeric constants
  whose initializers refer to other constants.

### Added

- Import [`std.math.fma.{fma, fma32}`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/std/src/math/fma.nv) for
  fused multiply-add with one rounding on `f64` and `f32` respectively.
  [`StringBuilder.append(u64)`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/std/src/runtime/string_builder.nv)
  formats the full unsigned range, including `18446744073709551615`.
- [`W_LOCK_VERSION_DROPPED`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2605) reports the locked and selected
  versions when the resolver cannot keep a pin. Review the change before
  running `nova update`.
- On Linux, set [`NOVA_DEBUG_TIMEOUT_DUMP=1`](https://github.com/nv-lang/nova/commit/4cb030be3240e2f3f8c4417e3001207af922bd75)
  to include thread states, wait channels and available system call data
  before the runner kills a timed-out test.

### Known issues

- A [POSIX process launch](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2644) during garbage collection can abort
  the program. A [slice method](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2646) can resolve to an unrelated method
  such as `Path.join`. Upgrade to [0.1.11](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11)
  for both fixes and for [skipped TLS cleanup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2628) after cancellation.
- A [channel wait](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2631) can still interrupt cleanup. The
  [`compress` 0.2.2 tests](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2632) reported cancellation, deadline and
  decode failures. No general workaround is known.
- [`forbid`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2565) can miss a compile-time warning for transitive calls.
  The runtime check [covers all failure types](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2566) for `forbid Fail[E]`
  and [does not follow work into `blocking`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2567). Check those paths
  directly. Use a statement if a [`forbid` value inside `with`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2568)
  fails to compile.
- A failed [`nova update --precise`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2606) can leave a partial lockfile.
  Restore the previous file before retrying.
- A [`Some` binding](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2620) in a loop inside two nested `spawn` bodies
  can disappear from generated C. No general workaround is known.
- A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L389) can outlast its scope
  deadline. Use an external timeout if the process must finish on time.
- On Linux, [early return from a supervised block](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2574) can leave the
  main thread waiting. Use an external timeout. In a separate nested-scope
  test, [the collector](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2573) aborted after failing to deliver a signal.
  No general workaround is known.
- The [driver loop](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2647) missed a wake-up in one of four 40-minute
  server runs under load on the 0.1.10 candidate. The run continued.
  No fix was verified for this release.
- [Thread pool startup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L391) can delay the first file or DNS request on
  systems where thread creation is slow. Allow for startup time in deadlines.
- [MSVC process tests](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2611) can report `integer overflow: +` for
  `Command.run()` or supervised timeouts. Use Clang for affected builds.
- A literal `None` for [`on_timeout`](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2643) can cause C compilation to
  fail. Pass a named function with the declared return type.
- [Strict effect checking](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2631) can miss effects in typed closures
  with an empty or omitted effect row. Check their bodies directly.
- A [negative test](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2634) can pass when only one expected error appears.
  Keep one expected diagnostic per file and check its location separately.
- A call used as a [record spread](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2635) can fail to compile. Bind the
  result to a local first. A [fixed array result](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2445) passed directly
  to a slice parameter can produce invalid C. Copy the elements into a slice.
- A cached build can ignore [`--no-field-cache`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2636). Set
  `NOVA_CACHE=0` when testing that flag.
- Oracle can miss [type narrowing inside `while x is T`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2564).
  Check the type with `if` inside the loop.
- Passing a [mutable handle to another fiber](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2649) with `consume`
  can leave both fibers able to access it. Pass an independent copy.
  Moving an owned resource between bindings can cause [duplicate cleanup](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2099).
  Consume it through the original binding.
- [Unhandled typed failures](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L1081) can display `<typed err>`. Inspect
  the payload before propagation.
- [`TcpStream.connect_timeout`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec/decisions/08-runtime.md#L9803)
  is specified but unavailable in this version. No equivalent per-call
  timeout is provided.

## [0.1.9] - 2026-11-28

Oracle 0.1.9 (alpha) limits how long a program waits at shutdown when
detached fibers stop finishing. It also reports overdue sleep timers and
rebuilds stale garbage collector libraries on Windows.

### Upgrading

- If your process supervisor sees exit code 70, check stderr for
  `nova: pre-exit orphan drain` and save the following runtime dump.
  A test can finish its assertions and still fail during shutdown.
- Set `NOVA_ORPHAN_DRAIN_GIVEUP_SECS` to a positive number of seconds
  to adjust the wait. Set it to `0` to restore the previous unbounded
  wait. Changing `NOVA_ORPHAN_DRAIN_GRACE_SECS` or
  `NOVA_WATCHDOG_DUMP_SECS` alone does not disable the exit limit.

### Fixed

- **Breaking:** During [shutdown](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/fibers.h#L3287-L3315),
  once local work has finished, the runtime checks how many detached
  fibers remain on other workers. If that count stays nonzero and
  unchanged for 60 seconds by default, the runtime prints the count
  and a [state dump](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/runtime.c#L324-L339)
  to stderr and exits with code 70 (`EX_SOFTWARE`). A change in the count
  restarts the timer. The [shutdown tests](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/spec_tests/conformance/standalone/p2046_orphan_drain_giveup.nv)
  cover a blocked C call and [normal completion with the limit disabled](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/spec_tests/conformance/standalone/p2046_orphan_drain_giveup_disabled.nv). This limit applies only to detached fibers.
  Structured children of `main` retain their existing join behavior.
- After processing queued jobs on return from `uv_run`, the
  [driver](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/driver.c#L207-L220) signals its
  event loop so the next poll recalculates its timeout. A
  [follow-up investigation](https://github.com/nv-lang/nova/commit/e304057d2f42e0cfbfcfc9d2ddbc48ba90dfb0ed)
  traced the reported mid-run stall to slow JSON serialization. The
  original diagnosis of a lost wake-up came from comparing a paused
  process clock with a running clock. The [JSON optimization](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.10)
  shipped in 0.1.10.
- On Windows, the [local fallback build](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/nova-driver-support/src/native_runtime.rs#L911-L918)
  of the Boehm collector now includes `ALL_INTERIOR_POINTERS` and
  `NO_EXECUTE_PERMISSION`, matching the packaged collector for those
  settings. The compiler [checks the build options](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/nova-driver-support/src/native_runtime.rs#L513-L550)
  in `gc-build.defines` before reusing `gc.lib`. A missing or mismatched
  file triggers a rebuild, so the first local build after upgrading
  can take longer. The packaged library requires no manual changes.

### Added

- The [driver](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/compiler-codegen/nova_rt/driver.c#L291-L313) warns on
  stderr when the earliest armed sleep timer is more than five seconds
  overdue. The warning includes the deadline, current time, delay and
  timer count. It appears at most once every five seconds. The check runs
  on the driver thread between polls, so it cannot report a stall while
  that thread remains blocked in a poll.

### Known issues

- A [detached fiber waiting in a nested scope](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L404) can miss shutdown
  cancellation. Stop long-lived tasks explicitly before leaving `main`.
  A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L389) can also outlast a supervised
  deadline and leave later waits unbounded. Isolate it in a separate scope.
- On POSIX, starting a [child process during garbage collection](https://github.com/nv-lang/nova/blob/e8b54a7586b7ae6224b5a773ffd02ce6220e2c2e/docs/plans/221.1-bug-sweep.md#L2644)
  can abort the program. [Oracle 0.1.11](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.11)
  fixes this race.
- [`detach consume`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L403) with a mutable loop counter can leave the
  parent loop running indefinitely. Avoid moving the counter into a
  detached task. A [value-producing `parallel for`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv)
  at the end of `supervised` runs after children join. If a child runs
  forever, the loop never starts. Use a statement loop with explicit
  `spawn` calls to start the work before the join.
- A [mutating method](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/r2040_ro_field_mut_method_chain_neg.nv)
  can bypass a read-only field on a mutable receiver. Use a writable
  field when mutation is intended. Calling the same method directly on a
  read-only parameter already produces `E_PARAM_NOT_MUT`.
- Initializing a [`consume` field](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L399) with shorthand such as
  `Sess { g }` can leave cleanup active on the local binding and release
  the resource too early. Transfer it through a consuming parameter.
- A [fixed array](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2443) passed to a slice parameter can produce `E7301`.
  Copy the elements into a slice. A [shadowing initializer](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2540) such
  as `ro x = x + 1` can read zero instead of the outer value. Use a
  different name.
- In [`on_child_fail`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2660),
  reading `err.byte_len()` inside `while err is str` can return zero
  even when the child supplied a message. Narrow with `if err is str`
  before reading it.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L1442) can be ignored, causing missing
  symbols at link time. Keep each array on one line. A [type name](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L1417)
  such as `Slot` can conflict with a private standard library type.
  Rename the user type.
- [Callback checks](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2307) can miss incompatible protocol parameters.
  Match signatures explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2308) and
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2309) can miss effects of indirect calls.
  Review callback bodies directly. If [`Time.now()`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L2310) produces
  an unknown return type error, import `std.time.duration`.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L1427) can exit successfully with zero tests.
  Check the summary count. [Timing tests](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L384) can fail under heavy
  load. Repeat them on an idle host.
- The [Windows test report](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/CHANGELOG.md#L333-L347) lists twelve
  Clang failures observed on 0.1.7. They were not remeasured for 0.1.9.
  MSVC can reject `p1418_exit_process_immediate` with `C2099`. Use Clang
  for that test.

## [0.1.8] - 2026-11-27

Oracle 0.1.8 (alpha) fixes runaway heap growth on Windows and prevents
a cancelled process launch from terminating the caller's process group
on Linux. Rebuild applications with the 0.1.8 runtime to pick up both fixes.

### Fixed

- On Windows, the collector could retain unreachable objects when a
  worker switched from its native stack to a fiber stack. This affected
  both incremental and full collections. In one [0.1.7 incident](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L394),
  the heap reserved about 93 GB of virtual address space in roughly
  eight minutes before the program ran out of memory.
  The runtime now [registers native stacks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/fiber_arena_win.c#L705-L752)
  for workers and the event loop thread, including workers that have
  yet to create their first fiber. It [scans those ranges](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/fiber_arena_win.c#L263-L291)
  alongside the main stack and fiber arenas. This preserves roots on
  threads without fibers while avoiding an extra scan by
  `GC_push_all_stacks`. The Linux collector path is unchanged.

  In the [Windows Clang test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/repro/gc-2036-push-stacks/README.md#L18-L36)
  with 200 fibers and `NOVA_MAXPROCS=8`, the old incremental collector
  setup reached 42.8 GB in 80 seconds. With the fix, the heap stayed
  at about 45 MB over six minutes. A separate [stress test](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/repro/gc-2036-push-stacks/README.md#L37-L50)
  for premature collection completed all 320 runs with the fix.
- On Linux, cancellation could arrive during [`Command.run()`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L115-L125)
  before the operating system assigned a child PID. The runtime could
  then signal the caller's entire process group. It now [defers cancellation](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L243-L251)
  until launch succeeds and the child has a positive PID. A failed
  launch sends no signal to the caller's group.
- On POSIX, [process cleanup](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L655-L704)
  skips signals when the child ID is missing or invalid. If the child
  group has already disappeared, cleanup stops escalating. The
  [pseudoterminal exit handler](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/compiler-codegen/nova_rt/process.c#L1651-L1664)
  also skips `waitpid` until it has a valid PID, so it cannot collect
  another child's exit status by mistake.

### Known issues

- Shutdown can [wait indefinitely](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L404) for a detached fiber blocked
  inside a nested scope. Stop long-lived tasks before leaving `main`
  or set an external timeout. [Oracle 0.1.9](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.9)
  adds a limit for stalled shutdowns.
- A [blocking C call or file operation](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L389) can outlast a supervised
  deadline and leave later waits unbounded. A direct `extern "C"` call
  also occupies its worker. Keep these calls short or isolate them in
  a separate scope.
- On Windows, a [local collector build](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L393) can reuse an outdated
  `gc.lib` after build options change. Use the packaged library through
  `setup-env.ps1`. Oracle 0.1.9 checks the cached build options.
- [`detach consume`](https://github.com/nv-lang/nova/blob/75ece6731f9f438c9c2ec6de8648084d707fdce1/docs/plans/221.1-bug-sweep.md#L403) with a mutable loop counter can leave the
  parent loop running indefinitely. Avoid moving the counter into a
  detached task. A [value-producing `parallel for`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv)
  at the end of `supervised` runs after children join. If a child runs
  forever, the loop never starts. Use a statement loop with explicit
  `spawn` calls to start the work before the join.
- A [mutating method](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/spec_tests/conformance/neg/r2040_ro_field_mut_method_chain_neg.nv)
  can bypass a read-only field on a mutable receiver. Use a writable
  field when mutation is intended. Calling the same method directly on a
  read-only parameter already produces `E_PARAM_NOT_MUT`.
- Initializing a [`consume` field](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L399) with shorthand such as
  `Sess { g }` can leave cleanup active on the local binding and release
  the resource too early. Transfer it through a consuming parameter.
- A [fixed array](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2438) passed to a slice parameter can produce `E7301`.
  Copy the elements into a slice. A [shadowing initializer](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2535) such
  as `ro x = x + 1` can read zero instead of the outer value. Use a
  different name.
- In [`on_child_fail`](https://github.com/nv-lang/nova/blob/fd75b53e641ba805df03b049a347415101395dcf/docs/plans/221.1-bug-sweep.md#L2660),
  reading `err.byte_len()` inside `while err is str` can return zero
  even when the child supplied a message. Narrow with `if err is str`
  before reading it.
- A [multiline array in `[ffi]`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1437) can be ignored, causing missing
  symbols at link time. Keep each array on one line. A [type name](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1412)
  such as `Slot` can conflict with a private standard library type.
  Rename the user type.
- [Callback checks](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2302) can miss incompatible protocol parameters.
  Use concrete parameter types and match signatures explicitly. [`forbid`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2303) and
  [`--strict-effects`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2304) can miss effects of indirect calls.
  This version has no runtime barrier for forbidden effects.
  Review callback bodies directly. If [`Time.now()`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L2305) produces
  an unknown return type error, import `std.time.duration`.
- [`nova test --filter`](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L1422) can exit successfully with zero tests.
  Check the summary count. [Timing tests](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/docs/plans/221.1-bug-sweep.md#L384) can fail under heavy
  load. Repeat them on an idle host.
- The [Windows test report](https://github.com/nv-lang/nova/blob/dfea0dfd352c6a0e2a0d312606c9c553e8166425/CHANGELOG.md#L220-L234) lists twelve
  Clang failures observed on 0.1.7. They were not remeasured for 0.1.8.
  MSVC can reject `p1418_exit_process_immediate` with `C2099`. Use Clang
  for that test.

## [0.1.7] - 2026-11-26

Patch release over 0.1.6. It fixes lost wake-ups, premature garbage collection
and connection resets in the runtime, and closes the remaining holes in
function-type checking. Oracle compiles to C and then to a native binary; there
is no interpreter. This is an early alpha: the language surface and APIs may
change, and compatibility is not guaranteed.

This is the first release recorded in this file. Releases up to 0.1.6 are
described in their own notes, [0.1.6](docs/dev/oracle-release-notes-v0.1.6.md),
[0.1.5](docs/dev/oracle-release-notes-v0.1.5.md) and
[0.1.0](docs/dev/oracle-release-notes-v0.1.0.md), and on the release pages;
those entries are not rewritten.

### Removed

- The opt-in runtime diagnostic switches no longer exist, and setting them has
  no effect: `NOVA_DIAG_791`, `NOVA_DIAG_656`, `NOVA_DIAG_M456`,
  `NOVA_DIAG_P259`, `NOVA_DIAG_P259_DL`, `NOVA_DIAG_ITEM19_R3`,
  `NOVA_DIAG_DEADLINE_OVERRUN`, `NOVA_TRACE_BUSY_YIELD_SLEEP`,
  `NOVA_GC_PAUSE_DIAG`, `NOVA_GC_SLOT_PROBE`, `NOVA_TIMER_METRICS`,
  `NOVA_WATCHDOG_WORKER` and `NOVA_SPAWN_POOL_DIAG`. The hang detector stays:
  when a wait is too long, the runtime dumps its state once. The delay is set
  with `NOVA_WATCHDOG_DUMP_SECS` (`0` turns the dump off).

### Fixed

Runtime:

- A fiber waiting on a channel, a timer or `select` could sleep forever. This
  happened when the wake-up arrived at the moment the fiber was committing to
  park, and also when a `select` arm or a file operation completed at that
  moment. Wake-ups now survive the park, and completion is checked again before
  the fiber sleeps.
- One-shot relative timers of the runtime were counted from the event loop's
  cached clock, which is refreshed once per loop iteration, and so fired early
  by the age of the cache. For example, a `supervised(timeout:)` over a
  stalled write, entered after a sleep on the same thread, interrupted the
  write after 0–2 ms under a 200 ms timeout. Every such timer is now armed
  from the current time. In one conformance fixture the interruption came 8
  of 8 runs too early before the fix and 5 of 5 runs on time after it.
- The time limit of a `supervised(timeout:)` or `supervised(deadline:)` scope
  could miss its moment and never come again. The limit was checked once, and
  if at that moment the fiber was inside an operation that cannot be
  interrupted, the check was lost; every later wait of the same scope then ran
  without a limit. This happened when a name lookup (`resolve`) took longer
  than the limit, which is common under CPU load: a read or write that followed
  could hang forever or return long after the limit. A name lookup (`resolve`)
  can now be interrupted: when the limit fires while the fiber waits for a
  lookup, the lookup returns an error at once and the late answer is discarded.
  In one conformance fixture the lookup hung in 4 of 4 runs before the fix and
  finished in 6 of 6 runs after it. An operation that is already running in
  the thread pool — a file operation or a blocking C call — still cannot be
  interrupted and still outlasts the limit; see Known issues.
- On Windows, the garbage collector did not scan the native stack of a thread
  that has no fiber arena yet: the driver thread, and a worker before its first
  fiber. An object kept alive only by such a stack could be freed while still
  in use, which showed as a crash under load. Proved on a C harness that drives
  the collector directly: the finalizer of such an object ran early in 60 of 60
  runs before the fix and in 0 of 60 runs after it.
- A thread is now de-registered from the collector only after its own
  registration succeeded. Before, a thread that the collector had registered
  implicitly was de-registered anyway, which the collector's contract forbids.
  This could only occur for such an implicitly registered thread, and none of
  the runtime's threads are registered that way, so no released program reached
  it. On a second C harness that creates such a thread on purpose, the build
  without the check crashed in 10 of 10 runs.
- A program with nested `supervised` scopes could hang at exit: fibers parked
  in an inner scope were not cancelled on the way out.
- On Windows, closing a TCP stream while unread data was still arriving made
  the system reset the connection, and the peer lost the answer it was waiting
  for (`connection reset by peer`). Streams are now shut down and drained
  before they close. In one conformance fixture run 396 times, the reset
  happened 11 times before the fix and never after it.
- A fiber resumed while one of its sleeps was being closed could release state
  that the timer callback was still reading.
- The pipe of a closed child process, kept alive by a reference in the program,
  could hit a different child process on a late close, through a recycled
  handle address.

Compiler:

- A function value was accepted for a slot whose protocol-typed parameters or
  effect rows did not match, and the mismatch only showed at run time (for
  example a `fn(mut ActEnv, …)` value in a `fn(ReadEnv, …)` slot). Such
  mismatches are now refused: `E_FN_PROTO_METHOD_PARAM_MISMATCH`,
  `E_FN_PROTO_METHOD_RETURN_MISMATCH`, `E_FN_PROTO_METHOD_MUT_MISMATCH`,
  `E_FN_PROTO_SLOT_CONCRETE_DEMAND`, `E_FN_EFFECT_ROW_MISSING` and
  `E_FN_PROTO_METHOD_EFFECT_MISSING`
  ([specification, D497](spec/decisions/02-types.md#d497)). A program that
  compiled only because of this hole is now rejected.
- `(h.f)()` now calls the function when the field `f` has an alias or a newtype
  over a function type as its type. Before, the build failed in the generated C
  or the call went to a wrong address. This holds for heap records and for
  value records.
- An array literal used directly as the payload of a sum variant was read back
  as raw bytes when the element type differed: `Bytes([1, 2, 3])` of bytes came
  back as `1 0 0`. The elements are now converted one by one.
- `spawn(|| …)` built and exited with code 0 but never ran the body. A closure
  inside `spawn` that captured a variable broke the C build, and a captured
  mutable variable was copied instead of shared.
- A name re-bound inside a nested block (`if`, a loop or a `match` arm) to a
  value of another type broke the build after the block, where the outer
  binding is used again. The outer binding keeps its type again.

Tools:

- A test killed by a timeout in `nova test` now dies together with its child
  processes, and the wait after the kill is bounded. Before, the descendants
  survived and a run could hang.

### Known issues

Each item names the [defect registry](docs/plans/221.1-bug-sweep.md) row that
tracks it.

- A fixed array is not accepted where a slice is expected, also when a function
  returns `[N]T` and the result is passed straight to a `[]T` parameter. The
  compiler refuses with `E7301`. Copy the elements into a new slice (row 1983).
- Function types are still compared permissively in some places. A closure
  literal, a `never` tail, a generic type parameter or an erased `any` piece of
  a function type is not checked against the slot. For example, a closure whose
  parameter type differs from the slot's is not refused by the compiler, and
  the build fails later in the generated C
  ([specification, D497](spec/decisions/02-types.md#d497), item 7). Annotate
  such values with concrete types (row 1915).
- `forbid … { … }` does not stop a call through a function value and has no
  run-time barrier, so a forbidden effect can run inside the block
  (row 1916). Do not rely on `forbid` as an enforcement boundary.
- `--strict-effects` does not report a method call on a value when the method
  has effects that the caller does not declare, nor a function value with extra
  effects passed into a slot (row 1917).
- `Time.now()` without `import std.time.duration`: `nova check` passes, and
  `nova build` stops with an internal compiler error (`E_CODEGEN_TYPE_UNKNOWN`)
  that names the missing import. Add the import (row 1918).
- A user type whose name equals an internal type of the standard library (for
  example `Slot`) breaks the build of the standard library itself, and the
  errors point into its files. Rename the type (row 1030).
- A name re-bound inside a block by an initializer that reads the same name
  gets a zeroed value instead of the old one: with `ro x = 7` outside,
  `ro x = x + 1` inside the block gives 1, not 8. Use a new name (row 2018).
- The `on_child_fail` handler of a supervisor receives an empty failure
  message when a child fails. Do not read the message there (row 2019).
- A `libs` array in the `[ffi]` section of `nova.toml` is ignored when it is
  written on several lines. The build then fails with `undefined symbol` and
  does not mention the library. Write the array on one line (row 1055).
- A file operation or a blocking C call that is already running cannot be
  interrupted. If it outlasts the time limit of its `supervised` scope, the
  fiber waits for it to finish, and a later read or write in the same scope is
  then not interrupted by that limit either (row 2031). The same applies to a
  direct `extern "C"` call — one not marked `#blocking`, such as a blocking
  TLS handshake or record read/write: it runs synchronously on the scheduler
  worker and has no interrupt path at all; while it runs, its worker is
  occupied, and if it outlasts the limit, a later read or write in the same
  scope is unbounded too. Keep such calls shorter than the limit, or run them
  in their own scope.
- A one-line `match` arm whose body is an assignment is refused with
  `E_MATCH_ARM_SEP_MISSING`, even when the arms are on separate lines. Put
  braces around the body (row 1984).
- `nova test --filter <name>` that selects no test prints `PASS: 0 FAIL: 0` and
  exits with code 0. Check the count in the summary (row 1040).
- Twelve tests of the release source fail on Windows with the Clang toolchain:
  `spec_tests/p270/f2_display_baseline`,
  `spec_tests/soundness/assert_static_unverified_warn`,
  `spec_tests/soundness/assume_trust_introduced_warn`,
  `spec_tests/soundness/int_arith_no_overflow_positive`,
  `spec_tests/soundness/loop_compound_assign_w2402`,
  `spec_tests/soundness/loop_cond_assign_w2402`,
  `spec_tests/soundness/loop_in_let_w2402`,
  `spec_tests/soundness/ovf_unbounded_panic_neg`,
  `spec_tests/soundness/recursive_no_decreases_warn`,
  `spec_tests/conformance/standalone/carina_text_backtick_tag`,
  `std/src/encoding/serde/decode_errors_test` and
  `std/src/os/n1850_probe/env_bytes_str_literal_test`.
- With the MSVC toolchain, `p1418_exit_process_immediate` does not compile
  (`C2099: initializer is not a constant`). The Clang toolchain builds it.
- Tests that measure time can fail or time out when the machine is under load.
  `timeout_application_level2_t3_8` failed this way several times in runs of
  the merged conformance unit on one machine. An isolated repeat of the same
  form of failure shows nothing, and in 300 runs of the merged unit after the
  garbage collector fix it was not seen. Whether this is an early wake-up of
  a timer was not measured, and the timer fix above does not close the item
  (row 2026).

[Unreleased]: https://github.com/nv-lang/nova/compare/oracle-v0.1.19...HEAD
[0.1.19]: https://github.com/nv-lang/nova/compare/oracle-v0.1.18...oracle-v0.1.19
[0.1.18]: https://github.com/nv-lang/nova/compare/oracle-v0.1.17...oracle-v0.1.18
[0.1.17]: https://github.com/nv-lang/nova/compare/oracle-v0.1.16...oracle-v0.1.17
[0.1.16]: https://github.com/nv-lang/nova/compare/oracle-v0.1.15...oracle-v0.1.16
[0.1.15]: https://github.com/nv-lang/nova/compare/oracle-v0.1.14...oracle-v0.1.15
[0.1.14]: https://github.com/nv-lang/nova/compare/oracle-v0.1.13...oracle-v0.1.14
[0.1.13]: https://github.com/nv-lang/nova/compare/oracle-v0.1.12...oracle-v0.1.13
[0.1.12]: https://github.com/nv-lang/nova/compare/oracle-v0.1.11...oracle-v0.1.12
[0.1.11]: https://github.com/nv-lang/nova/compare/oracle-v0.1.10...oracle-v0.1.11
[0.1.10]: https://github.com/nv-lang/nova/compare/oracle-v0.1.9...oracle-v0.1.10
[0.1.9]: https://github.com/nv-lang/nova/compare/oracle-v0.1.8...oracle-v0.1.9
[0.1.8]: https://github.com/nv-lang/nova/compare/oracle-v0.1.7...oracle-v0.1.8
[0.1.7]: https://github.com/nv-lang/nova/compare/oracle-v0.1.6...oracle-v0.1.7
