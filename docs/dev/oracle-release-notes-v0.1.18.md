# Nova Oracle 0.1.18 (alpha)

This prerelease changes JSON encoding and tightens type checking. Review
the migration steps before upgrading from 0.1.17, even within the 0.1 series.

## Upgrading

- If a reader parses numbers as binary64, call
  `json_encode(dto, safe_integers: true)` to retain the previous
  `SerLossyInteger` error outside ±9,007,199,254,740,991. For identifiers
  that must travel as strings, agree on the wire format with the reader
  and mark the field with `#serde(as_string)`.
- Method results retain their `ro` qualifier. Prefer a read-only parameter
  for readers. When an API requires mutable bytes, pass `text.bytes().clone()`.
  The [Alula 0.34.0 migration](https://github.com/nv-lang/nova/blob/77b94e3f2f1b8f5a323e022faac38f551873716d/docs/plans/295-oracle-release-v0-1.md#L72-L82) needed this change in two places.
- A cancelled process or PTY wait can now leave the scope immediately.
  Move essential cleanup out of statements following the wait and into
  the scope's cleanup path.
- Both method forms are accepted during migration. To preview changes
  such as `people.filter(|p| p.active)` to `people.filter{|p| p.active}`,
  run the following command from a source checkout. Exit code 1 indicates
  pending edits. Insert `--write` after `--` to apply them.

  ```sh
  cargo run --locked --manifest-path nova-cli/Cargo.toml --bin migrate_d43 -- src/main.nv
  ```

  Review the diff and run the project's tests. Keep `make() { |x| x }`
  when the block should return a function.

## Added

- Single-argument method closures support the compact trailing form.
- `#serde(as_string)` supports `int` and `u64` fields. Use `IntString` and
  `U64String` for standalone values and collection elements.
- `json_canonical(dto)` produces bytes for the Nova v1 digest profile
  after UTF-8 encoding. It sorts object keys, preserves array order and
  rejects floats. Record the profile version with the digest. See the
  [JSON guide](https://github.com/nv-lang/nova/blob/77b94e3f2f1b8f5a323e022faac38f551873716d/docs/guide/json-integers.md).

## Changed

- JSON encoding writes the full range of signed and unsigned 64-bit
  integers as exact decimal numbers by default.
- Process and PTY waits propagate scope cancellation. An exit already
  published before cancellation still supplies its exit status.

## Fixed

- A read-only fixed array cannot supply a mutable pointer through an
  explicit type annotation. Tuple patterns in loops restore outer types.
- Generic calls distinguish default methods from different protocols.
  Selective imports resolve bare variants to the visible sum type.
- Runtime postconditions read `old(arg)` from the function entry snapshot.
  Handler checks catch incompatible interrupt values and unreachable code.
- Timer statistics share one owner across separately compiled modules.
  Resuming a parked child no longer counts another first run.
- Native builds include FFI dependencies from transitive packages.

## Known issues

The following historical failures have no verified general workaround.

- [Concurrent nvchan progress](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L5519-L5556). A four-producer,
  four-consumer workload stalled with `wake_guard`. The stall did not recur
  in the recorded runs after its removal. The cause remains unknown.
- [Detached shutdown (2191)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2704). A program can stall or exit with code 70
  after its tests finish. The nested join fix does not explain the original exit.
- [Scheduler crashes (2200)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2712). Historical crashes involving sleep frames
  remain unexplained despite successful stress runs.
- [Main-thread timers (2092)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2574). Early exit or cancellation of a timed
  scope has left the main thread waiting until the test deadline.
- [Collector signals (2091)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2573). A nested Linux workload aborted when
  Boehm GC could not deliver a stop-the-world signal.

Separately, [incremental collection (2257)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2770) has been associated with
a Linux crash. Leave it disabled at the Linux default. Short runs in both
modes did not establish the cause.

### Checking and diagnostics

- [Numeric loop bindings (2318)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2840). Oracle can accept a narrowing
  loop variable for an existing integer array. Keep the element type and
  check the range before converting explicitly.
- [Cleanup scope (672)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L1061). [D432](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/spec/decisions/02-types.md#current-d432)
  covers eligible non-container consume parameters, typed closure parameters
  and consume-scope results in block bodies with effect-free `@cleanup`.
  A consume receiver still needs explicit consumption. Consume each
  `while` pattern binding on
  every path through the iteration. Untyped closure parameters fall outside
  this rule.
- [Idle diagnostics (2155)](https://github.com/nv-lang/nova/blob/cf2724e11e44eeb6d70de45460737150e7417b7f/docs/plans/221.1-bug-sweep.md#L2630). The join check runs when a coroutine
  resumes. A permanently suspended join can remain silent. Use an external
  timeout to bound the wait.

- [Generic constraints and inference](https://github.com/nv-lang/nova/blob/77b94e3f2f1b8f5a323e022faac38f551873716d/docs/plans/221.1-bug-sweep.md#L2934-L2935).
  An unconstrained generic function can accept a linear value. For a
  vector with an annotated slice type, use `Vec[int].new()` explicitly.
- [ORM example](https://github.com/nv-lang/nova/blob/77b94e3f2f1b8f5a323e022faac38f551873716d/docs/plans/221.1-bug-sweep.md#L2931).
  Native compilation of `orm_demo` can fail on an unknown iterator type.
- macOS ARM64 testing is experimental. This release offers binary
  downloads for Linux and Windows only.

## Artifacts

Download `nova-oracle-0.1.18-linux-x86_64.tar.gz` for Linux or
`nova-oracle-0.1.18-windows-x86_64.zip` for Windows. The Windows ZIP
also includes the language server. The source archive
`nova-oracle-0.1.18-src.tar.gz` includes the pinned submodules.

Compare the SHA-256 digest of each download with its entry in `SHA256SUMS`.
With all three archives and the checksum file in one directory, run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.17...oracle-v0.1.18)
