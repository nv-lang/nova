# Registry #2138 — codegen drops a `Some(x)` match binding inside `while` in a doubly-nested `spawn` (CC-FAIL)

## Summary
A `match` binding (`Some(host)`) introduced inside a `while` loop, in a
`spawn` closure that is itself inside another `spawn` (inside `supervised`),
is emitted by the C backend as a capture/reference in a scope where the
identifier does not exist — the generated C fails to compile with
`use of undeclared identifier 'host'`. `nova check` (incl. --strict-effects)
passes; only the C compile step (CC-FAIL) fails.

## Files
- `2138_nested_spawn_some_binding.nv.txt` — the exact failing source
  (nova-tls `src/stream_leak_live_test_slow.nv`, pre-fix revision; stored as
  .txt so it never enters any test set). The failing construct: lines
  ~199–232 — `supervised { spawn { ... for _w in 0..N { spawn { mut draining
  = true; while draining { match jobs.rx.recv() { None => ..., Some(host) =>
  ... leak_live_one(host) ... } } } } } }` where `leak_live_one` internally
  uses `supervised(timeout:)` (the timeout scope emits an internal spawn —
  the generated `NovaSpawnCtx_nova_spawn_46` captures `host` at a point where
  `host` is not a declared C local).

## Verbatim CC-FAIL output (nova test)
```
CC-FAIL        src/cancellation_test  # C:\Users\B7E3~1\AppData\Local\Temp\nova_tests-75980\tls-win031c_src_cancellation_test.c:30327:44: error: use of undeclared identifier 'host' | 1 error generated.
```
Generated C at the failure point (line 30327):
```c
NovaSpawnCtx_nova_spawn_46* _nova_spawn_46_ctx = (...);
_nova_spawn_46_ctx->host = host;   // <-- 'host' undeclared in this function
```

## Command
```
nova test src --full -v --timeout 600
```
(module CU compile; any test invocation that compiles the module CU fails
the same way)

## Platform / toolchain
- Canonical Oracle 0.1.9 Windows x86_64 (release zip, sha256 60b97b56…7522),
  `nova 0.1.9`, backend toolchain: clang (Windows 11, Git Bash host).
- nova-tls tree: v0.3.1 + the pre-fix revision of the file above
  (tarball sha256 of the deployed source snapshot available on request).

## Workaround (applied in nova-tls a037438)
Move the worker body into a NAMED function
(`fn leak_live_worker(jobs ChanPair[str], results ChanPair[int], pool_started int)`)
so the `spawn` closure captures nothing but plain `ro` parameters, and avoid
an if-EXPRESSION with an effectful call (`ro code = if f(x) {2} else {1}`)
in the closure body — use an if-statement instead. With both changes the
same module CU compiles and passes (54/54 on Windows and Linux).

## Notes
- Which of the two changes is load-bearing was not bisected (both were
  applied together); the doubly-nested spawn + while + match-binding shape
  is the suspect per the generated-C evidence.
