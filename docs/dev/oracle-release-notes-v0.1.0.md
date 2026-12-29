<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.0 (alpha)

Oracle 0.1.0 is the first public alpha of Nova's Rust-based compiler.
It translates Nova to C and uses a system C compiler to build native
programs. Both x86_64 binary archives include the compiler and language
server. Syntax, library APIs and command-line options may change.

## Added

- **Types and modules.** Nova supports generic records, sum types,
  pattern matching and protocols declared through `#impl`. Peer files
  in a directory can share a module. The compiler detects import cycles.
  The [language tour](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/language-tour.md) includes runnable
  examples. Numeric match arms must agree on a type when there is no
  expected result type. An in-range integer literal can adopt the
  other arm's type.
- **Effects.** Exported functions declare direct effects such as `Net`,
  `Time` and `Fail`. Private functions can infer direct effects.
  A `with` block can replace a handler for a test. Handlers declare
  operation signatures, and `#default_handler` supplies a default
  implementation for effects that opt in. Files can prohibit capabilities
  with `#forbid`.
- **Contracts.** The compiler attempts to prove preconditions,
  postconditions and record invariants. Unproven conditions remain
  runtime checks even in release builds. The default solver handles
  simple expressions. For [Z3 verification](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/z3-setup.md),
  build with `--features z3-backend` and set `NOVA_SMT_BACKEND=z3`.
- **Resource management.** Boehm GC manages memory by default.
  `defer` blocks run in reverse order on scope exit. A live, named
  `consume x = ...` binding with `@cleanup` gets automatic cleanup,
  including for files, buffered writers, sockets and semaphore permits.
  Other binding forms and types without this method still require
  explicit consumption. Cleanup effects enter the enclosing function’s signature.
- **Concurrency.** [Structured concurrency](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/structured-concurrency.md)
  includes `spawn`, supervised scopes with deadlines, `parallel for`,
  channels and `select`. Fibers share a pool of worker threads with
  work stealing and per-worker libuv event loops.
  `Semaphore.try_acquire_permit()` returns an optional permit without
  blocking. The runtime also includes fixes for detached fibers accessing
  a parent stack after return and for listener lifetime when a cancelled
  `accept()` is retried.
- **Standard library.** The [library](https://github.com/nv-lang/nova/tree/eee6eae882a46861d70e5eae48648d8a643c8901/std/src) covers collections,
  iterators, Unicode text, files, processes, networking, clocks, JSON,
  checksums and test handlers. JSON record attributes support renaming,
  aliases, defaults and conditional omission. Unknown fields are
  rejected unless the record opts in with `#serde(allow_unknown)`.
- **Diagnostics.** Uncaught errors report the throw site and up to
  16 propagation sites reached through `?`. Set `NOVA_PANIC_FORMAT=json`
  for machine-readable diagnostics.
- **Development tools.** The [CLI](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/nova-cli.md) provides
  `nova check`, `nova lint`, `nova build`, `nova test` and `nova bench`.
  Tests support filtering, retries and JSON or JUnit reports.
  `nova doc` generates Markdown or JSON, checks links and runs documentation
  examples. `nova doc-query` searches the JSON output. `nova-lsp` provides
  diagnostics, hover information and symbol lookup.
- **Packages.** `nova add` and `nova update` manage dependencies and
  the lockfile. `nova info` reports effects exposed by a package's public
  API. The [examples lockfile](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/examples/nova.lock.toml) pins the
  following separately released packages. They are outside the bundled
  standard library and have their own compatibility limits.

| Package | Scope at the pinned revision |
|---|---|
| [http 0.2.1](https://github.com/nv-lang/nova-http/tree/5505f31c4ef814ac9f9fdb111878a67aa170c5df) | HTTP/1.1 client, URL validation, cookies and typed JSON bodies |
| [tls 0.2.1](https://github.com/nv-lang/nova-tls/tree/01d323b6423d69fd5c54216667134313033f8644) | mbedTLS client and server streams, including mutual TLS. Trust-store support varies by platform. |
| [compress 0.1.3](https://github.com/nv-lang/nova-compress/tree/c4c387fdf145280b7253ede7bf992fe6fbb35359) | Deflate, gzip and zlib encoding and decoding, plus Brotli decoding |
| [socks 0.1.3](https://github.com/nv-lang/nova-socks/tree/9d44e5d5353e3d4094b17a29eb242f3fea7aef1d) | SOCKS5 CONNECT client for IPv4 and domain names. Set an external handshake timeout. |
| [Polaris 0.2.4](https://github.com/nv-lang/nova-polaris/tree/24f9d1757868e0d682217606c7c8fdf0e5037881) | HTTP server framework, routing, middleware, authentication and WebSocket support. Typed extractor coverage remains incomplete. |

## Known issues

- By default, undeclared transitive capability effects can pass without
  a warning. Experimental `--strict-effects` rejects them with
  `E_UNDECLARED_TRANSITIVE_EFFECT`. Errors through `Fail` have stricter
  checks. In this version [`print` and `println`](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/std/src/prelude/runtime.nv)
  bypass `Io` handlers. [Oracle 0.1.3](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.3)
  routes them through `Io`.
- Garbage collection pauses all workers. The compiler checks mutable
  captures in fibers and handlers, but can miss closures stored in
  collections or records and calls through multiple named functions.
  Use atomics, mutexes or channels for shared mutable state.
- A vector literal such as `[7, 8]` has length 2 and capacity 8.
  The [type specification](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/spec/decisions/02-types.md) calls for
  capacity 2. Use the length to determine how many elements are present.
- JSON derive does not synthesize `flatten`. Record field attributes
  have limited support inside sum variants.
- Under load, child-process pipes can hang. Keep an external timeout.
  [0.1.1](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.1)
  fixes a callback race and [0.1.2](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.2)
  improves cancellation during shutdown.
- [Oracle 0.1.1](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.1)
  also fixes incorrect payloads in nested generic patterns, collisions
  between record and variant names, and missing parent directories
  in the mock filesystem.

## Artifacts

| Archive | Contents |
|---|---|
| `nova-oracle-0.1.0-linux-x86_64.tar.gz` | `bin/nova`, `bin/nova-lsp`, standard library, runtime and `setup-env.sh` |
| `nova-oracle-0.1.0-windows-x86_64.zip` | `nova.exe`, `nova-lsp.exe`, standard library, runtime, Boehm GC headers and libraries, and `setup-env.ps1` |
| `nova-oracle-0.1.0-src.tar.gz` | [Release sources](https://github.com/nv-lang/nova/commit/eee6eae882a46861d70e5eae48648d8a643c8901 "2026-10-11 — docs(bugs): complete registry row 1878 contract") including libuv |

Download all three archives and `SHA256SUMS` to one directory and run
`sha256sum -c SHA256SUMS`.

- **Linux.** On Debian or Ubuntu, install `clang cmake make libgc-dev build-essential`.
  From the extracted directory run `source ./setup-env.sh`.
  See the [Linux build guide](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/linux-build.md) for a source build.
- **Windows.** Install a C toolchain such as Visual Studio Build Tools.
  From the extracted directory run `. .\setup-env.ps1` in PowerShell.
  The [Windows packaging script](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/scripts/package-release.ps1)
  checks for the required Boehm GC files before staging the ZIP.
- Run `nova --version` to check the installation. Use the
  [quickstart](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docs/guide/quickstart.md) for the sample `nova.toml`
  and `hello.nv`. Run `nova build hello.nv` from the project directory
  and execute the resulting binary. This release does not support `nova run`.
- A [Docker build recipe](https://github.com/nv-lang/nova/blob/eee6eae882a46861d70e5eae48648d8a643c8901/docker/release/README.md) is available
  in the source tree. The release includes neither a published container
  image nor a packaged VS Code extension.

[Full changelog](https://github.com/nv-lang/nova/tree/oracle-v0.1.0)
