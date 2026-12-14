<!-- SPDX-License-Identifier: CC-BY-4.0 -->
<!-- DRAFT ONLY. Review against the final tagged commit, release gates, and all
     active Known issues before copying this text to a GitHub Release. The
     artifacts, workflow run IDs, and final tag SHA do not exist yet. -->
# Nova Oracle 0.1.15 (alpha)

Oracle 0.1.15 adds checked isolation for shared state protected by a `ro Mutex`
and changes how a timed `supervised` body completes. This is an alpha release;
language and standard library APIs can still change.

## Upgrading

- Declare a stable lock field as `ro Mutex`. Add `#guarded_by(lock_field)` to a
  protected field when the lock cannot be inferred uniquely on the same
  receiver. Keep references to protected state inside the guard, return an
  independent copy, or use a checked `#borrow`, `#transfer`, or `#isolated`
  contract where the ownership proof permits it. Abstract calls need a
  verified interface contract.
- Audit `supervised` bodies that rely on the final expression running after
  child joins or on statements after a cancelled wait. The body now completes
  before joins under [D414](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/06-concurrency.md#current-d414) §4, and cancellation stops the continuation of
  that wait under [D442](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/06-concurrency.md#current-d442).
- Remove calls that rely on `runtime.shutdown()` stopping workers before
  `main` returns. It now reports a no-op; process exit stops the pool.
- If code calls the exported `std.concurrency.nvchan` select support methods
  directly, migrate from `SelectRecv`/`SelectSend` probe and leave methods to
  the typed `ChanRx`/`ChanTx` `fire`, `probe` and `leave_select` methods.
  Ordinary `select` expressions need no syntax change. Each arm uses a channel
  endpoint from the same family. The checker resolves the endpoint declaration
  before the C backend chooses how to wait ([D94](https://github.com/nv-lang/nova/blob/5196cacf48824e5b9eb8d509e2fd298c11bcea0e/spec/decisions/06-concurrency.md#current-d94)).
- Change a function returning `s.bytes()` as mutable `[]u8` to return
  `ro []u8`, or return `s.bytes().clone()` when an independent mutable buffer
  is required.

## Changed

- **Breaking:** The compiler checks lock identity, guard lifetime and
  ownership across functions, generic calls, protocol slots and modules for
  `ro Mutex` protected state ([D446](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/06-concurrency.md#current-d446)). A copied wrapper that still aliases
  mutable state cannot make a protected view safe by replacing one field.
- **Breaking:** A `supervised` body's final expression runs before its children
  join ([D414](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/06-concurrency.md#current-d414) §4, amendment of 2026-12-11). An interrupted wait does not
  continue the body ([D442](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/06-concurrency.md#current-d442)).
- **Breaking:** A readonly view from `str.bytes()` cannot be returned as a
  mutable `[]u8` ([D246](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/02-types.md#current-d246)).
- **Breaking:** `runtime.shutdown()` no longer stops and restarts the worker
  pool while the program runs. Shutdown occurs when `main` exits.
- **Breaking for direct users of the select support API:** the old
  `SelectRecv`/`SelectSend` probe and leave methods and the `select_value`,
  `select_closed`, `select_any` and `select_send` entry points are replaced
  by typed select-frame methods on `ChanRx` and `ChanTx`.

## Added

- A native test marked `EXPECT_DETACHED_FINISH` fails if the runner receives
  a shutdown grace report for unfinished detached tasks, even when the
  test process returns exit code zero.
- `nova bench run --maxprocs N` chooses the measured process's worker count;
  the default is one worker.

## Fixed

- Value-sum equality uses a resolved user `@equal` or `@compare` method where
  present, including for `!=`, instead of always using structural equality.
- A cancelled `OnceCell` or `Lazy` initializer no longer leaves other waiters
  waiting on a cell that cannot finish. Completed I/O and process results
  retain READY priority over later cancellation.
- Eligible consume parameters, typed closure parameters and consume-scope
  results with a non-container type and effect-free `@cleanup` now receive
  automatic cleanup on unconsumed block-body exits ([D432](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/02-types.md#current-d432) rev-2). Effectful
  cleanup and types without `@cleanup` remain linear; consume receivers are
  outside this rule. A child join retains the kind of a scoped typed `Fail`.
- Imported function type aliases preserve their declaration identity in
  type checking. Qualified generic `Option.None` emits the contextual
  payload type, and inline protocol arguments to value-receiver methods
  receive the correct boxing for native C compilation.
- A failed process spawn closes its native handle. Parked select results and
  worker state remain rooted across garbage collection.
- `std.concurrency.nvchan` select transfers linked waiter ownership under
  the channel lock and publishes through a typed result frame. Registration
  cleanup covers cancellation, timer and channel close boundaries.
- The native build cache key includes runtime C and nested headers, so a
  runtime update does not reuse an entry built for a different revision.
- Windows builds no longer reference POSIX `nanosleep` through dormant
  synchronization diagnostic doors.
- The join idle diagnostic keeps its wait state with the coroutine across
  nested resumes and migration. A join that never resumes still has no
  per-join diagnostic tick.
- A deadline that fires between two waits of one `supervised` body now reaches
  the later wait, including through nested timed scopes. A ready result that
  wins before cancellation retains its existing priority ([D408](https://github.com/nv-lang/nova/blob/e8ac61992b056978d24a503ce83efd193d215cf0/spec/decisions/06-concurrency.md#current-d408), V6).

## Known issues

Concurrent shutdown and nvchan progress investigations remain open; there is
no validated general workaround. Strict-effect closure checking and some
cleanup obligations also retain documented limitations. The
[readable candidate limitation reference](https://github.com/nv-lang/nova/blob/573cf9185720cf906534735dda7dc9463ca1126e/docs/releases/oracle-0.1.15-known-issues.md)
lists the conditions, symptoms, available workarounds and outstanding scope
decisions. This draft does not waive those release gates.

## Artifacts

- Expected from the tag's two packaging workflows:
  `nova-oracle-0.1.15-linux-x86_64.tar.gz`,
  `nova-oracle-0.1.15-windows-x86_64.zip`,
  `nova-oracle-0.1.15-src.tar.gz`, and one `SHA256SUMS` for all three archives.
  After publication, verify with `sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.14...oracle-v0.1.15)

<!-- PREPUBLICATION EDITORIAL GATES, NOT SHIPPED KNOWN-ISSUE CLAIMS:
     - Check final head and platform runs; insert exact commit and workflow IDs.
     - Review this finite net-diff inventory against the final tagged commit;
       update examples, migration advice and measured claims as needed.
     - Re-evaluate the active registry, including #2191, #2227, #2228,
       #2229 and historical downstream incident #427. Do not blanket-close any from
       earlier targeted runs. List each still-shipped limitation in Known
       issues with condition, symptom, workaround and tag-stable registry link.
     - Verify both archive names, source archive, SHA256SUMS, draft guard,
       prerelease flag, mirrored tag refs and live links before publication. -->
