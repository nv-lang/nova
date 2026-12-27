<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.19 (alpha)

Upgrading from Oracle 0.1.18 requires changes to some programs. The removed
thread and owner spellings are rejected: effect rows state `SameThread`,
extern bindings use `#thread(create, ...)` and `#thread(use, ...)`, and
`#cfg` predicates must use the dotted notation. Synchronization attempts
return guards instead of booleans, and SIGINT no longer cancels main by
default. Oracle 0.1.19 also adds value-returning loops, task placement on
OS threads, the NovaUI builder syntax and macOS packages for Apple Silicon
and Intel. Check your `with` blocks before rebuilding. Oracle now rejects
a function stored in a variable as a handler.

## Upgrading

- Update the compiler, the standard library and the native runtime together
  and rebuild native programs. Pin the exact Oracle version and the matching
  standard library. Native dependencies need a rebuild against the new
  runtime headers.
- For a `with` block, write the lambda directly at the installation site.
  To reuse a handler, define a handler literal and pass an `Effect[E]` or
  `Effect[E, IRT]` value. A saved function or function parameter now
  produces `E_HANDLER_VALUE_TYPE`. Move `interrupt` out of helper functions
  and into the handler operation. Have the helper return the value instead.
  Check the effect name and type arguments yourself (see Known issues).
- Import synchronization types where you use them, for example
  `import std.runtime.sync.{AtomicInt}`. Include the types used in
  signatures as well as constructors.
- Migrate the removed spellings. The compiler rejects the old forms with
  `E_THREAD_REPLACED` or `E_THREAD_AFFINE_REMOVED` and names the replacement.
  Replace `#thread_affine` with `SameThread` in the effect row, as in
  `fn read(x i32) SameThread -> i32`. Propagate the requirement through
  wrappers and callback types. Use `MainThread` for an explicit main-thread
  requirement. Replace `#os_thread` with `#thread(new)` and `#blocking`
  with `#thread(pool)`.
- For native bindings, check the library's thread contract under
  [D493](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/04-effects.md#current-d493).
  The old `#owner_create(main)`, `#owner_create(current)` and `#owner_use(handle)`
  annotations are rejected. Write `#thread(create, main)`,
  `#thread(create, same)` and `#thread(use, handle)` on the `extern`
  declaration, using the actual parameter name. These declarations carry
  `SameThread`. Keep creation, use and cleanup on the owning thread. Pass
  independent data across threads. Check indirect calls, captured handlers
  and blocking pool work too.
- For an `Exclusive` native operation, list the protected parameters on the
  `extern` declaration with `#exclusive_use(conn)`. Use `#exclusive_fresh()`
  only for a constructor that returns an independent resource and accesses
  no protected inputs. The binding author is responsible for these guarantees.
  Two wrappers around one connection still share that connection. Wait for
  the child to join before using it again, or give each child a separate
  connection with proven independent origin. Joining does not restore a
  moved value.
- Place tasks explicitly when a thread matters. Under
  [D517](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/06-concurrency.md#current-d517),
  `spawn` and `detach` without an attribute allow migration and do not
  inherit a binding. Use `#thread(main)`, `#thread(same)`, `#thread(new)`
  or `#thread(pool)` on the launch. A type can declare `#thread(main)` or
  `#thread(same)` to pin its instances' owner.
- Rename the contiguous-buffer protocol in generic signatures. `AsSlice[T]`
  is removed without an alias. Write `[S Contiguous[T]]` and call `@ptr()`
  instead of `@as_ptr()`. `[]T` satisfies the protocol through its `#impl`.
  A fixed array `[N]T` satisfies it through the synthesized `@ptr()` and
  `@len()`, with its own element type only.
- Declare module storage. Under
  [D518](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/08-runtime.md#current-d518),
  a module variable needs `#thread(main)`, `#thread(local)` or
  `#thread(same)` when access requires an owner. A plain shared mutable
  module slot is rejected. A local slot's address does not survive a thread
  change or slot destruction.
- Migrate SIGINT handling. Previously Nova requested cancellation of main.
  Now SIGINT and SIGTERM retain their OS dispositions, including inherited
  ignore settings. With normal OS defaults either signal can terminate the
  process before cleanup runs. In the default Linux runtime with Boehm GC,
  the first successful `AppEvents.shutdown_token()?` installs both handlers
  for the process lifetime. A library can activate delivery by calling this
  operation. Imports cannot. Dropping or cancelling all tokens does not
  deactivate delivery. During installation each signal switches separately.
  If installation fails, Nova restores the old handlers and replays a
  captured INT without preserving signal metadata. Do not change handlers
  concurrently. Set `shutdown = "managed"` in the root manifest's
  `[runtime]` section to start delivery before main on Linux. Announce
  readiness only after activation. Call `AppEvents.wait_shutdown_request()`
  or poll with `AppEvents.shutdown_reason()`. All observers receive the
  first reason. Before activation waiting returns `Unsupported`. Cancelling
  one wait leaves the others active. Repeated signals do not escalate.
  Unsupported targets reject managed shutdown before entering main. Test
  SIGINT and SIGTERM in separate runs after readiness and verify that
  cleanup finishes before exit.
- Custom `Fs` handlers now implement
  `open_checked(path []u8, regular bool, no_follow_final bool) -> Result[File, IoError]`.
  Import `File` from `std.fs`. Providers without OS file input return
  `Err` with `ErrorKind.Unsupported`.
- Custom `Proc` handlers now implement `accepts_file_input() -> bool` and
  `launch_ports(cmd Command, ports Ports) -> Result[Child, IoError]`.
  Return false and an unsupported error if the backend cannot launch with
  these descriptors. Existing callers of `Command.start()` need no changes.
- The following operations in `std.runtime.sync` used to return a boolean.
  Match the option and consume the successful result exactly once.

  | Operation | Result |
  |---|---|
  | `Mutex.try_lock()`, `Mutex.lock_for(d)` | `Option[MutexGuard]` |
  | `RwLock.try_read()`, `RwLock.read_for(d)` | `Option[ReadGuard]` |
  | `RwLock.try_write()`, `RwLock.write_for(d)` | `Option[WriteGuard]` |
  | `Semaphore.acquire_for(d)` | `Option[Permit]` |

  Replace `mu.unlock()`, `rw.read_unlock()` and `rw.write_unlock()` with
  `unlock()` on the corresponding guard. Replace `sem.release()` with
  `permit.release()` for an acquired permit. Use `sem.release_n(1)` to add
  one independently. `try_acquire()` already returns an optional permit.
  Recursive `ReentrantMutex` attempts still return a boolean and each
  success requires an `unlock()`. Replace `Once.run()` and `Once.done()`
  with `call_once(body)` or match `start()`. On `Some(consume guard)`, call
  `guard.commit()` after successful initialization or `guard.abort()` when
  it failed; `abort()` poisons the `Once`, and later callers panic. See
  [2501](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3023).
- An empty consuming method can now fail with `D133-not-consumed`. If the
  method deliberately disarms cleanup, make that decision explicit.

  ```nova
  fn Fuse672 consume @defuse() -> () { consume @ }
  ```

  Only a consuming method in the type's defining module can use
  `consume @`. First transfer or consume every owned `consume` field. If
  the resource needs closing, perform that operation before ending
  ownership. Check early returns as well as the final path. See
  [D133](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d133)
  and [D432](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d432).
- Oracle rejects the old key-value `#cfg` syntax under
  [D99](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/07-modules.md#current-d99),
  including attributes that mix old and dotted predicates. Convert
  application and dependency sources, including tests. From the Nova
  checkout, substitute your source directory below and review the preview
  before writing.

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

  Run `nova update` in your package and review the resolved commits. The
  examples pin [compress](https://github.com/nv-lang/nova-compress) 0.3.0,
  [tls](https://github.com/nv-lang/nova-tls) 0.4.0,
  [http](https://github.com/nv-lang/nova-http) 0.4.1,
  [Polaris](https://github.com/nv-lang/nova-polaris) 0.3.2 and
  [socks](https://github.com/nv-lang/nova-socks) 0.1.3.
  Check stacked `#cfg` attributes together. All must hold. Check that
  folder peers declare the same module and that imports remain available
  when `_module.nv` disables a folder. Run `nova check` for each feature
  set and target you ship. The migration script only rewrites predicates.
- When a module contains both `fn main` and test blocks, `nova test` now
  runs the tests even if they live in a separate file in the same module.
  Previously a successful `main` could hide failing tests. If a fixture
  also specifies program output, exit status or a runtime panic, the runner
  starts `main` in a separate process after the tests pass.
- `nova test` rejects `--include-slow` and `--slow-only`. Use `--slow` to
  include slow tests in the selected categories. Use `--full` for all
  categories including slow tests. To run only slow tests, narrow the
  input paths to the intended slow files and enable their categories with
  `--full`.
- Stricter source checks can reject programs accepted by 0.1.18.

  - Calls that used private methods or protocol implementations across
    modules can fail. Export the intended public declarations or use a
    public wrapper. Remove file visibility from receiver-qualified methods.
    Check receiver mutability and parameter and result types against each
    required protocol.
  - A mutable record can still have a field whose contents are read-only.
    Copy the contents before modifying them.
  - Check the actual receiver type when a method is missing, including when
    a function returns a fixed array. A method on another type with the
    same name cannot satisfy the call. For raw pointers to primitives or
    `()`, use `==` to compare with a null pointer instead of calling
    `.is_null()`.
  - Use at most one `..` in an array pattern.
  - Pass mandatory arguments positionally and each named argument once.
    Defaults may refer only to earlier parameters. Move generic defaults
    after the parameters they reference. Pass compile-time values to
    `const` parameters even when other arguments are evaluated at runtime.
  - Supply a result on every reachable path of a value-returning function
    or callback. Attach trailing closures only to callable final parameters.
    Match `Option` and `Result` before reading payload fields.
  - Bind and consume resource temporaries even in statement position.
    Check loop paths for reuse after a move, and copy read-only data
    before mutating it.
  - When a chained method returns a resource through `?`, bind the owner
    with `consume`. For example, change `mut file = options.open(path)?` to
    `consume file = options.open(path)?`.
  - Check explicit method type arguments against their parameters. If a
    type occurs only in the result and the surrounding expression provides
    no type, specify the type argument or annotate the result.
  - For `Vec.extend`, the source supplies an iterator and the iterator
    supplies elements. Existing calls can let the compiler infer both types.

## Removed

- **Breaking:** `nova test` no longer accepts `--include-slow` or
  `--slow-only`. Use `--slow` or restrict the paths passed to `--full`
  as described in Upgrading.
- **Breaking:** `Contiguous[T]` replaces `AsSlice[T]`. Update custom buffer
  implementations to provide `@ptr()` and `@len()` for `Vec.append`.

## Changed

- **Breaking:** Under [D523](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/04-effects.md#current-d523),
  `with` accepts an inline lambda, a handler literal or an effect value.
  Oracle also checks mutable captures when a function installs an
  `Effect[E]` parameter across a fiber boundary. An unshared mutable
  capture can now trigger `E_FIBER_UNSAFE_CALL` ([2651](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3109)).
- **Breaking:** Synchronization types require explicit imports from
  `std.runtime.sync` ([2506](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3028)). Checking and native builds now agree.
- **Breaking:** Mutable module storage needs an explicit thread policy.
  Choose the owner or thread-local storage as described in Upgrading.
- **Breaking:** SIGINT no longer cancels main automatically under
  [D92](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/06-concurrency.md#current-d92).
  Linux applications opt into managed shutdown. Custom file and process
  handlers need the additional operations in Upgrading. A cancellation
  request bound before a `supervised(cancel: token)` scope starts skips the
  entire body, including synchronous effects and child launches.
- **Breaking:** The `#thread_affine` attribute is removed without a
  transition period under
  [D441](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/06-concurrency.md#current-d441)
  and [D493](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/04-effects.md#current-d493).
  Ownership requirements travel as the `SameThread` marker in effect rows
  and follow values through captures, fields, containers, arguments and
  returns. A boundary without a proven owner rejects a `SameThread` call.
  Between different owners only unbound data may cross. Placement does not
  grant exclusive access; `Exclusive` is checked per concrete resource
  instance, including calls through sequential wrappers
  ([2548](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3070)).
- **Breaking:** Concurrent access through wrappers of the same exclusive
  resource requires proof of isolation or a join. Independent connections
  can still run in parallel.
- **Breaking:** The synchronization attempts in `std.runtime.sync` return
  owned guards, and the bare `unlock` and `release` methods are retired.
  See the table in Upgrading.
- **Breaking:** [D99](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/07-modules.md#current-d99)
  accepts only dotted `#cfg` predicates. Old and mixed notations are
  rejected. All item configuration predicates must hold together.
- **Breaking:** Consuming methods must discharge receiver ownership under
  [D133](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d133)
  and [D432](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d432).
  Transfer owned fields before ending ownership explicitly with `consume @`.
  Nested field obligations are checked across replacement, branches and
  loop edges.
- **Breaking:** Function types at protocol boundaries are compared by full
  method signature under
  [D497](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d497).
  Parameter contravariance, receiver mutability, concrete slot demands and
  effect rows are checked. New diagnostics include
  `E_FN_PROTO_METHOD_PARAM_MISMATCH`, `E_FN_PROTO_METHOD_RETURN_MISMATCH`,
  `E_FN_PROTO_METHOD_MUT_MISMATCH` and `E_FN_EFFECT_ROW_MISSING`. Erased
  and generic cases stay permissive.
- Oracle evaluates compile-time calls during checking and specializes
  functions that combine constant and runtime parameters.
- Method overloads and results on a pointer resolve on the pointee
  declaration, while the pointer's own operations keep priority
  ([2610](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3127)).
  Methods on pointers to primitive types and `()` are rejected.
- Documentation diagnostics flag misplaced and redundant comments.
  Trailing documentation ends at the physical line boundary. Adjacent
  inner and outer documentation stays separate.
- Suppressed errors in text and JSON failure reports appear in the order
  the handlers failed. `MultiError.fmt_chain()` now includes each suppressed
  message after the primary error. A lone error keeps its original text.
- The standard library exports reflection implementations for primitives
  and containers and serialization support for decimal wrappers.

## Fixed

- Installing a saved function as a handler could corrupt memory and crash
  Oracle 0.1.18 programs. The checker now rejects that form. Installing
  the same `Effect[Fail]` value in two fibers gives each installation its
  own table, so one fiber no longer overwrites the other's handler ([2622](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3102)).
- Oracle reports `E_INTERRUPT_OUTSIDE_HANDLER` at the Nova source location
  when `interrupt` appears outside a handler operation. Previously the
  generated C could fail to compile ([2650](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3108)).
- Replacing the compiler with a different binary of the same size and
  modification time no longer reuses stale generated C.
- Derived serialization handles nested vectors such as `[][]str`.
- When a callback forwards a value between compatible protocols, it uses
  the target protocol's method order. Calls reach the intended method.

- A child that sleeps inside a parallel loop launched by a detached task
  wakes on its worker even when only one worker is available. Fresh fibers
  bind to the dispatching worker before nested joins allocate their home
  slot. The scheduler bounds consecutive priority handoffs so queued
  children can run.
- POSIX fiber stacks stay mapped until both the allocator and the live
  slots release them
  ([2640](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3084)).
  Previously a stack could be unmapped while a detached task still ran on
  it after its creating thread exited. A regression fixture covers the
  detached delivery.
- Addresses stored across local binding lifetimes are preserved under
  [D216](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d216)
  ([2486](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3008)).
  An inferred scalar local whose address escapes is promoted at its
  declaration, and the promotion is scoped to each emitted body.
- A closure's parameter signature is inferred at its first typeable call
  and shared with aliases
  ([2621](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3116),
  [p2621_first_use](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec_tests/conformance/standalone/p2621_first_use.nv)).
  A shadowed local restores the C calling convention of the outer name.
  An explicit return joins the closure's reachable returns in lexical
  scope
  ([2612](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3125)).
- In a module with `main` and test blocks, `nova test` no longer exits
  successfully while skipping every assertion
  ([2627](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3097)).
  An empty `main` no longer hides an `assert(false)` failure.
- Panic messages for a `forbid` violation retain the effect name after
  unwinding. On MSVC the name could appear corrupted
  ([2628](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3096)).
- Nested `Result` constructors and patterns use the type of each payload.
  Returning a resource through `Err(Ok(resource))` transfers ownership to
  the caller without running cleanup at the return site. Typed `Result`
  destinations survive conditional and `match` expressions, and proven
  payload types persist across inferred branches.
- A `match` or `if let` with one diverging branch infers the resource type
  from the branch that returns a value. The owner still needs `consume`.
  Consuming bindings are inferred from returning branches, and prior moves
  are preserved when computing loop consumption.
- Record literals and field reads on parameters use the declaration
  selected by the import alias when two modules define records with the
  same name
  ([2630](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3094)).
  A local record and a same-named imported alias no longer mix in C.
  Independent [D511](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d511)
  builders keep their declarations and static symbols in their owning
  modules
  ([2634](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3090)).
- Overloaded results survive in items blocks and defaulted calls. A
  factory chain in a [D511](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d511)
  block keeps the methods of the returned type
  ([2637](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3087)),
  and an overloaded method with defaulted trailing parameters infers its
  return type
  ([2638](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3086)).
  Fluent value records passed to positional variant constructors infer the
  stored type
  ([p2636_fluent_variant_value](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec_tests/conformance/standalone/p2636_fluent_variant_value.nv)).
- Shielded `Fail` frames unwind before the jump to the outer handler
  ([680](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L1069)).
  Inherited effect-handler capture ownership is checked in handler bodies,
  and function-valued record fields keep their signatures after
  destructuring.
- Parsing an indexed receiver scopes its value parameters, so a module
  qualification in an element type is no longer read as a type argument
  ([676](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L1065)).
  The rejected form `[]widgets.View.new(cap)` is diagnosed before code
  generation; use `Vec[widgets.View].new(cap: cap)`
  ([2629](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3095)).
- Missing methods on declared sums are diagnosed before chained calls are
  lowered. Trailing callbacks validate the final callable slot on imported
  and local calls under
  [D43](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d43)
  and [D102](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d102).
  Reference aliases keep their pointer depth in method signatures, and
  multiline backtick text normalizes CRLF
  ([2617](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3120),
  [2618](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3119)).
- `select` registration is protected from cancellation, and both branch
  tails are typed
  ([2619](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3118)).
  A closed-only arm no longer receives a channel value
  ([2499](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3021)).
- A `contains` call on an array literal selects the correct method for
  value records, including records with custom equality. Eligible constant
  literals use static data, and mixed literals evaluate each element once
  from left to right. Supported representations use a stack buffer within
  the function's 1 KiB budget; other cases keep the usual `Vec`
  allocation. Unsupported methods on a returned fixed array are rejected
  instead of emitting invalid C.
- Generic methods that accept a sum type now wrap eligible arguments in
  the selected variant. For example, inserting a string into a map of JSON
  values stores a JSON string. Fixed array
  repetition, spread checks and generic variadic calls preserve element
  types. A vector annotation can supply the element type for `Vec.new()`.
- A single violation of an `Exclusive` requirement at a fiber boundary
  produces one diagnostic. An independent thread ownership violation at
  the same call still gets its own diagnostic.
- If the native compiler writes a warning to standard error and the build
  failure to standard output, the CLI now shows both messages.
- If the runtime cannot queue an asynchronous file close, it closes the
  descriptor synchronously. This also covers file input handed to a child
  process. A close already accepted by the queue is never retried.
- Types with the same name in different modules can declare the same
  instance method. Calls use the receiver's declaration, including calls
  directly on a variant of a type imported under an alias. A selectively
  imported function keeps its identity when a local type has the same
  original name.
- Mutable captures follow lexical bindings even when a name is reused.
  Qualified unit variants are typed so `match` exhaustiveness sees them,
  and the visible owner of a bare unit variant is preserved in generated
  code. Ownership checking follows resource results extracted from
  temporaries.
- A same-named variant of another sum no longer replaces a record type in
  `Option` payload inference
  ([2514](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3036)).
  Blanket method results resolve from argument types, and each emitted
  `spawn` entry is declared before its first use.
- Native builds retain implicit `exit_timeout_ms()` calls and their
  callees, and a failed timer start is published only after libuv closes
  the sleep handle.
- Named callback arguments match their declared safety contracts.
- With `CallerLoc`, long `requires` and `assert` messages keep the caller
  and the check location. Truncation respects UTF-8 character boundaries.

## Added

- Use [`CancelToken.wait()`](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/std/src/prelude/concurrency.nv)
  to wait for a cancellation request without binding a scope. It returns
  immediately if cancellation was already requested. Read `reason()` for
  the cause. Join tasks separately to wait for cleanup.

- Use a fixed array as a slice under
  [D500](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#L21478).
  A named or returned array of type `[N]T` binds to a `[]T` parameter when
  the callee is verified as a reader that does not let the argument escape.
  `ro v []T = a` creates a read-only view over a named array `a`. Both borrow
  the array and allocate nothing. `mut arr []T = a` copies the elements into
  an owned slice. The element types must match. A `mut` or `consume`
  parameter, a callee that returns or forwards the argument, returning or
  reassigning a view, passing a view as a method argument and a different
  element type are rejected with `E7301`. Build an owned `[]T` for those
  cases. A fixed array has no `clone`.
- Select conditional compilation features with
  `nova check --features tls src/main.nv`. The command-line list replaces
  `NOVA_FEATURES` for this invocation. Pass `--features=` to disable
  inherited features.
- On Linux, pass a regular file to a child process. Use
  `OpenOptions.new().read(true).regular(true).no_follow_final(true).open(path)`
  for child input and trust the parent directories. Without either flag
  the previous open behavior is unchanged. `regular(true)` alone follows
  final symlinks. `no_follow_final(true)` alone permits directory metadata
  but rejects special files. Checked opens never wait for a
  FIFO writer. Only the combination is eligible for stdin.
  `ports.stdin(file)` rejects writable, unprotected and virtual handles.
  On `Err(consume rejected)`, inspect `rejected.error` and call
  `rejected.into_file()` to retrieve the file for closing under its
  original provider. Success transfers the file at its logical position.
  Pass the ports once to `Command.start_with` and open a fresh file for
  another launch. Leave the command's stdin mode at its default. See
  [D492](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/04-effects.md#current-d492).
- A `loop` can produce a value under
  [D485](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d485),
  for example `ro answer = loop { break 6 * 7 }`. Keep the operand on the
  same line as `break`. Exits from the same loop must agree on a result
  type. A bare `break` yields `()`, and a loop without an exit has type
  `never`. Only the nearest loop receives the result. A resource moves to the
  recipient before the remaining scope cleanup runs. Use bare exits in
  `for` and `while`.
- Declare generic inputs and receivers with `gen[T]` or a protocol bound
  under [D514](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d514).
  A result such as `-> gen[View]` hides one concrete type per
  specialization under
  [D515](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/02-types.md#current-d515).
  Use `fn []gen[T]` in place of the old `fn [T] []T`
  receiver prefix.
- Collect block items with
  [#from_items](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d511),
  including an explicit builder on a protocol requirement. Collecting into
  the marked type needs `new(cap:)` and `mut @push`; the builder form
  needs the same on the builder plus `consume @finish() -> R`. Eligible
  calls can omit empty parentheses
  before a trailing block under
  [D512](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d512)
  when `{` follows the name on the same line and the block starts with a
  recognized child. Record literals keep priority. Embed JavaScript source
  with
  [js! { ... }](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/03-syntax.md#current-d513).
  The result is a string; backticks, `${...}`, regexes and backslashes
  pass through unchanged.
- Use `MainThread` and `SameThread` to state execution requirements under
  [D493](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/04-effects.md#current-d493).
  Place tasks with `#thread(main)`, `#thread(same)`, `#thread(new)` or
  `#thread(pool)` under
  [D517](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/06-concurrency.md#current-d517).
  Module variables support `#thread(local)` for OS thread storage and
  `#thread(main)` for main-thread access under
  [D518](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/spec/decisions/08-runtime.md#current-d518).
- Mark a function with `#thread(new)` to run each invocation on a
  dedicated OS thread. The caller joins the invocation after cleanup. A
  dedicated thread can own its own resources but cannot take over a
  main-thread handle. Cancellation is delivered to the child computation,
  and the result, error or cancellation becomes observable only after the
  thread joins.

## Known issues

If GitHub cannot display a linked entry, search the
[raw registry](https://raw.githubusercontent.com/nv-lang/nova/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md)
by number.

### Effect handlers

- Oracle can accept a handler for the wrong effect, type arguments or
  operation arity. Invoking it can call an unrelated operation or crash
  the program. Match the handler signature to the `with` header exactly
  ([2653](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3114)).
- In a generic handler literal such as `effect Fail[int]`, Oracle can
  lose the operation parameter type. Reading the payload can produce
  `E_INTERRUPT_WITH_TYPE`, a native build error or a wrong result.
  Prefer an inline lambda with a matching parameter type and test the
  returned value ([2649](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3107), [2652](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3110)).
- The capture check can miss a handler stored in a field or array or
  forwarded through another call. Avoid sharing mutable captures across
  fibers through these paths ([2651](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3109)).

### Named tuple defaults

A call in a field default can disappear at link time ([2643](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3111)), bypass
effect checking ([2644](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3112)) or lose an implicit argument ([2645](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3113)). Evaluate
the call in the constructing function and pass the field explicitly.

### Reported and not reproduced (2635)

[2635](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3089)
is a reported crash in NovaUI on Linux Clang at commit 2ede233, with a
matching report on Windows Clang. It was not reproduced on RC11. Windows
MSVC, Linux Clang and Windows Clang builds produced identical output with
and without the reported trigger. On Linux Clang 18.1.3 the reported
program passed 100 of 100 series with the trigger, 31 of 31 series in the
duplicate-view mode and 2000 direct board runs with stable output. A
regression for same-named components in different modules is part of the
release. The cause of the original failure is not established. The
browser stages, GCC, release mode and the original Oracle build were not
re-run. The defect stays open and does not block the tag.

### Manual runtime mode (2641)

[2641](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3103):
with `NOVA_AUTOARM=0`, the shared test process aborts after about 486
passing tests with "Threads explicit registering is not previously
enabled". The mode is not part of the 0.1.19 supply; the abort was found
once, reproducibility is not verified. The fix is scheduled as a separate
runtime task outside this release.

### Timing (2343)

[2343](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2865)
is open and does not block the tag. The late mutex contender test
intermittently missed its 1.5-second deadline in Linux CI. The contender
now runs off the blocked owner thread through `#thread(new)`. A later CI
failure was reproduced as an event ordering pattern in which no lost
wakeup was proven. The cause of the original failures is not established,
and an intentional wakeup loss still fails the test.

### A function passes where a value is expected (2659)

Under `--strict-effects`, a function value is accepted as an argument of a
non-function parameter. In

```nova
fn meta() -> int => 73
fn take(x int) -> int => x
fn caller() -> int => take(meta)
```

the checker passes `meta` where `take` expects an `int`: no implicit call is
made, the build succeeds, and the program prints a numeric form of the
closure's address instead of a result. The same holds for a function literal,
for a named argument, for a bound call and for a call with an explicit type
argument. The positional, named, bound and generic paths are affected; the
trailing form is refused. Write `take(meta())` to pass the result, or declare
the parameter as a function type. A local with an explicit annotation, as in
`ro y int = meta;`, is refused as it should be. Whether the wrong value can
corrupt memory was not investigated. The registry row 2659 was filed after
this tag, so it is not in the tagged registry; the fix is scheduled for
0.1.20.

### A closure after positional arguments is accepted without a signature check (2665)

In

```nova
fn make(seed int, body fn() -> fn(int) -> int) -> int => body()(seed)
fn main() -> () {
    assert(make(2) { |x| x + 1 } == 3)
}
```

`nova check` on this tag accepts this call: the braced closure is passed as
the last positional argument, and its signature is never compared with the
slot, which expects a function that returns a function. The control is the
other way round: with a slot that expects the closure itself
(`body fn(int) -> int`) the same call is refused, with
`E_TRAILING_BLOCK_ARITY`. Whether the built program fails at run time on
this tag was not established. The registry row 2665 was filed after this
tag, so it is not in the tagged registry; the rule and the diagnostic
`E_TRAILING_CLOSURE_SIGNATURE` are scheduled for 0.1.20.

### Checking and diagnostics

- `nova test` can pass a strict-effects fixture that fails under
  `nova --strict-effects check`. Run the latter directly on the file
  before relying on the result ([2646](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3104)).
- A nested constructor can infer the wrong generic record argument
  ([2589](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3148)). Specify the type explicitly. When calling a generic free
  function, construct the sum variant explicitly to avoid an unwrapped
  argument in generated C ([2588](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3149)).
- Two overloads can both match after conversion to a sum without an
  ambiguity diagnostic. Construct the intended variant before the call
  ([2584](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3153)). For aliases of same-shaped records from different modules,
  check the source type explicitly. Oracle can accept the wrong record
  ([2585](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3152)).
- Extracting an exclusive resource from `Option` can lose proof of
  independence ([2587](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3150)). Wrapping a buffer factory or updating another
  field can also make a later mutation fail isolation checks ([2639](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L3085)).
  Keep construction and use together in the child where possible.

- When a function takes a mutable protocol parameter, storing the function
  in a local variable can hide that requirement from the callback checker.
  This can allow a callback to modify a read-only value. Pass the function
  directly so the compiler can check the parameter mode.
- [Numeric loop bindings (2318)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2840).
  Oracle can accept a narrowing loop variable for an existing integer
  array. Keep the element type and check the range before converting
  explicitly.
- [ORM example (2409)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2931).
  Native compilation of `orm_demo` can fail on an unknown iterator type.
- [Idle diagnostics (2155)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2630).
  The watchdog dumps state only for fibers it reads as stuck; a join whose
  children stay parked reads as healthy idle and stays silent. Use an
  external timeout to bound the wait.

### Platform scope

[Managed shutdown and protected file input](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/std/src/os/proc.nv)
for child processes are Linux features. On Windows and macOS, use
platform-specific shutdown handling and keep using the existing child
stream APIs. The `no_follow_final` option protects only the final path
component against symlinks. Use trusted parent directories.

### Historical failures

The following historical failures have no verified general workaround.

- [Concurrent nvchan progress](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L5797).
  A four-producer, four-consumer workload stalled with `wake_guard`. The
  stall did not recur in the recorded runs after its removal. The cause
  remains unknown.
- [Detached shutdown (2191)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2704).
  A program can stall or exit with code 70 after its tests finish. The
  nested join fix does not explain the original exit.
- [Scheduler crashes (2200)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2712).
  Historical crashes involving sleep frames remain unexplained despite
  successful stress runs.
- [Main-thread timers (2092)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2574).
  Early exit or cancellation of a timed scope has left the main thread
  waiting until the test deadline.
- [Collector signals (2091)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2573).
  A nested Linux workload aborted when Boehm GC could not deliver a
  stop-the-world signal.

Separately,
[incremental collection (2257)](https://github.com/nv-lang/nova/blob/5813ace76bb7456ee203e0bb4b5b99a5b2e4a046/docs/plans/221.1-bug-sweep.md#L2770)
has been associated with a Linux crash. Leave it disabled at the Linux
default. Short runs in both modes did not establish the cause.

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
