# Nova Oracle 0.1.18 (alpha)

Oracle 0.1.18 writes large JSON integers as exact decimal numbers and
preserves read-only method results. Check how your readers handle large
numbers and how your programs clean up after cancelled process waits.
This release also adds compact method closures and lets you serialize
existing JSON values inside records.

## Upgrading

- If a reader parses numbers as binary64, call
  `json_encode(dto, safe_integers: true)` to retain the previous
  `SerLossyInteger` error outside ±9,007,199,254,740,991. This check also
  applies to nested arrays and records. For identifiers that must travel
  as strings, agree on the wire format with the reader and mark the field
  with `#serde(as_string)`.
- Method results retain their `ro` qualifier. Prefer a read-only parameter
  for readers. When an API requires mutable bytes, pass `text.bytes().clone()`.
  For a pointer into a read-only fixed array, keep the pointer read-only or
  copy the data to mutable storage before taking the pointer.
- Move essential cleanup out of statements following `Child.wait()` or
  `PtyChild.wait()`. If the scope cancels the wait, those statements do
  not run. Inside cleanup, handle `Err(Interrupted)` and finish releasing
  resources before cancellation resumes.
- Replace an anonymous protocol used as a value parameter with a named
  protocol. Structural bounds on type parameters remain available.
  Use only one spread in a record literal and set other fields explicitly.
  If a bare variant belongs to several visible sums, qualify it.
- For handlers that interrupt with a value, declare the result type in
  `Effect[E, IRT]`. `Effect[E]` promises never to interrupt. Remove code
  after `return` or `interrupt` in the same branch.
- Check every OS name in `#cfg`, including negated conditions and branches
  skipped by short-circuit evaluation. Choose an entry file enabled for
  your target. Both `#cfg(target_os = "linux")` and `#cfg(os.linux)` work
  in this version.
- Both `people.filter(|p| p.active)` and `people.filter{|p| p.active}`
  are accepted. For a predicate with one parameter, omit the empty
  parentheses before the block. Keep `make() { |x| x }` when the block
  should return a function. Move a trailing full function inside the call,
  for example `apply(7, fn(x int) => x * 3)`. The old trailing `fn` form
  still works in this release.

  To preview edits from the 0.1.18 source checkout, run

  ```sh
  cargo run --locked --manifest-path nova-cli/Cargo.toml --bin migrate_d43 -- --check src/main.nv
  ```

  `--check` shows the first replacement per affected file and exits with
  code 1 when edits are pending. Replace it with `--write` to apply them.
  Add `--trailing-fn-only` to leave short closures alone. Review the diff
  and test with Oracle 0.1.18 or later. Older compilers can lose the
  inferred result of an inline function ([2392](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2914)).

## Changed

- **Breaking:** JSON encoding writes the full range of `int` and `u64`
  as decimal numbers by default. Readers that convert numbers to binary64
  can silently round large values. See Upgrading for the opt-in check.
- **Breaking:** Method results preserve read-only types through calls.
  A mutable pointer annotation cannot override the source array's
  read-only status, even through an alias ([2402](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2924)).
- **Breaking:** Process and PTY waits propagate scope cancellation. When
  cancellation wins, Nova terminates the child and unwinds the wait.
  An exit already published before cancellation still supplies its status.
  See the [process guide](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/guide/process-streams.md).
- **Breaking:** Oracle rejects anonymous protocol value parameters
  ([2362](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2884)), duplicate record spreads ([2398](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2920)) and incompatible handler
  interrupt types ([2357](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2879)). Previously these could produce an incorrect
  result or silently ignore a field source.
- **Breaking:** Oracle validates every OS name before evaluating `#cfg`
  ([2355](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2877)) and rejects a disabled entry file instead of running it ([2381](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2903)).

## Fixed

- A resource returned through the last expression of a block stays alive
  for the caller. Only the selected branch transfers ownership ([2382](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2904)).
  Discarding a tuple still cleans up its owned elements ([2383](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2905)).
- The compiler skips the bodies of disabled files in imported modules.
  Syntax in an inactive implementation no longer breaks the active build
  ([2380](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2902)).
- Calls made only in pattern guards survive linking ([2386](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2908)). Escape
  analysis follows addresses passed through guards ([2385](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2907)), and
  `W_FFI_CANCEL_UNSAFE` now covers guarded patterns and their bodies ([2387](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2909)).
- Tuple patterns work with arrays of tuple literals and restore the types
  of shadowed names after the loop ([2389](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2911), [2410](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2932)).
- Generic calls distinguish default methods from different protocols
  ([2364](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2886)). A method returning a generic payload now wraps it in the
  selected sum variant ([2368](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2890)). Selective imports resolve bare variants
  to the visible sum type.
- Runtime postconditions read `old(arg)` from the function entry snapshot.
  Oracle reports unreachable statements after `interrupt` or `return`
  in a handler operation ([2358](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2880)).
- The compiler checks the number of parameters in a trailing method block
  ([2390](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2912)). Moving a full function into an argument list preserves its
  inferred result, including calls inside interpolated strings.
- A process wait entered after cancellation skips subsequent statements
  ([2361](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2883)). A masked cancellation during cleanup no longer leaks into a
  later scope ([2393](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2915)).
- Timer statistics share one owner across separately compiled modules.
  Resuming a parked child no longer counts another first run.
- Native builds include FFI dependencies from transitive packages.
  AArch64 release builds target ARMv8-A instead of passing an x86 flag
  to Clang ([2411](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2933)). Darwin builds use Apple's linker options and public
  SDK interfaces for runtime waits.

## Added

- Single-argument method closures support the compact trailing form.
  The [migration tool](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/nova-cli/src/bin/migrate_d43.rs) can update
  several files in one run.
- Conditional compilation accepts dotted OS and feature predicates,
  including quoted feature names such as `#cfg(feature."http-2")`.
- `JsonValue` implements `Serialize`. A record can contain an existing
  JSON object, a `[]JsonValue` array or a `HashMap[str, JsonValue]` without
  converting nested values to strings.
- `#serde(as_string)` supports `int` and `u64` fields. Use `IntString` and
  `U64String` for standalone values and collection elements. Decoding
  rejects leading zeros, a plus sign, negative zero and overflow.
- `json_canonical(dto)` returns a string for the Nova v1 digest profile.
  Hash its UTF-8 bytes and record the profile version. It sorts object
  keys recursively, preserves array order and rejects floats. This profile
  differs from RFC 8785. See the [JSON guide](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/guide/json-integers.md).

## Known issues

### Handlers and cleanup

- A saved function installed as a `with` handler can corrupt memory and
  crash the program. Write the lambda directly at the installation site.
  Avoid installing the same `Effect[Fail]` value in multiple fibers.
  This issue was confirmed after release and fixed in
  [Oracle 0.1.19](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.19).
- Oracle can accept `supervised` inside `@cleanup` despite the restriction
  on structured concurrency. Keep cleanup sequential ([2419](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2941)).
- `MultiError.fmt_chain()` can show only the primary error. Inspect the
  suppressed errors separately when diagnosing a failure ([2417](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2939)).

### Historical failures

The following historical failures have no verified general workaround.

- [Concurrent nvchan progress](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L5571-L5579). A four-producer,
  four-consumer workload stalled with `wake_guard`. The stall did not recur
  in the recorded runs after its removal. The cause remains unknown.
- [Detached shutdown (2191)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2704). A program can stall or exit with code 70
  after its tests finish. The nested join fix does not explain the original exit.
- [Scheduler crashes (2200)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2712). Historical crashes involving sleep frames
  remain unexplained despite successful stress runs.
- [Main-thread timers (2092)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2574). Early exit or cancellation of a timed
  scope has left the main thread waiting until the test deadline.
- [Collector signals (2091)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2573). A nested Linux workload aborted when
  Boehm GC could not deliver a stop-the-world signal.

Separately, [incremental collection (2257)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2770) has been associated with
a Linux crash. Leave it disabled at the Linux default. Short runs in both
modes did not establish the cause.

### Checking and diagnostics

- Oracle can accept an implementation whose method result differs from the
  protocol requirement. Check result types explicitly ([2363](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2885)).
- A bare variant can resolve to a prelude constructor even in a typed
  binding. Qualify the variant with its sum type ([2373](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2895)).
- Returning a map literal directly can stop code generation with an
  internal error. Try binding the map before returning it ([2370](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2892)).
- A spread from a value record can fail during code generation ([2399](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2921)).
  Spreading a fixed array into a slice can fail in the C compiler ([2400](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2922)).
  Write the fields explicitly or copy array elements in a loop.
- Array repetition can fail to parse ([2397](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2919)). An assignment from a dynamic
  array to a fixed array can pass checking but fail to build ([2401](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2923)).
  Initialize fixed arrays with explicit elements.
- A second `#cfg` on one declaration can fail to parse. Combine conditions
  with `&&` in one attribute ([2353](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2875)).
- A trailing `fn` can fail to parse without a parameter type. Supply the
  type or use the compact closure form ([2388](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2910)).
- Decoding a floating-point JSON value of exactly ±2⁵³ as an integer can
  fail. Encode integer inputs as integer tokens without a decimal point
  or exponent ([2374](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2896)).
- A parameter named `abort` can hide the C runtime function and break a
  Windows Clang build. Rename the parameter ([2414](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2936)).
- The checker may accept a string annotation for `encode_utf8()` that
  fails in the native build. Destructure the bytes and length ([2418](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2940)).
- [Numeric loop bindings (2318)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2840). Oracle can accept a narrowing
  loop variable for an existing integer array. Keep the element type and
  check the range before converting explicitly.
- [Cleanup scope (672)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L1061). [D432](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/spec/decisions/02-types.md#current-d432)
  covers eligible non-container consume parameters, typed closure parameters
  and consume-scope results in block bodies with effect-free `@cleanup`.
  A consume receiver still needs explicit consumption. Consume each
  `while` pattern binding on
  every path through the iteration. Untyped closure parameters fall outside
  this rule.
- [Idle diagnostics (2155)](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2630). The join check runs when a coroutine
  resumes. A permanently suspended join can remain silent. Use an external
  timeout to bound the wait.

- [Generic constraints and inference](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2934-L2935).
  An unconstrained generic function can accept a linear value. For a
  vector with an annotated slice type, use `Vec[int].new()` explicitly.
- [ORM example](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/docs/plans/221.1-bug-sweep.md#L2931).
  Native compilation of `orm_demo` can fail on an unknown iterator type.
- macOS ARM64 testing is experimental. This release offers binary
  downloads for Linux and Windows only.

## Artifacts

Download `nova-oracle-0.1.18-linux-x86_64.tar.gz` for Linux or
`nova-oracle-0.1.18-windows-x86_64.zip` for Windows. The Windows ZIP
also includes the language server and `migrate_d43.exe`. The source archive
`nova-oracle-0.1.18-src.tar.gz` includes the pinned submodules.

Compare the SHA-256 digest of each download with its entry in `SHA256SUMS`.
With all three archives and the checksum file in one directory, run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.17...oracle-v0.1.18)
