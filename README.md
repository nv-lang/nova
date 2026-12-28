<div align="center">
  <img src="img/nova-logo.png" alt="Nova" width="120" />

  <h1>Nova</h1>

  <p><strong>A programming language for the AI era</strong></p>

  <p>
    <a href="https://nv-lang.org">Website</a> |
    <a href="docs/guide/quickstart.md">Quickstart</a> |
    <a href="spec/nova-spec.md">Language specification</a> |
    <a href="CONTRIBUTING.md">Contributing</a>
  </p>

  <p><strong>English</strong> | <a href="README.ru.md">Русский</a></p>

  <img src="img/og-image.png" alt="Nova — A language for the AI era" />
</div>

---

Nova is a statically typed programming language. The Nova compiler
translates programs to C, then a C compiler produces a native executable.

A function signature shows which effects the function declares. For
example, `Db` means database access, `Net` means network operations,
`Time` means clock access, and `Fail` means the function may raise an error.

```nova
fn process_order(o Order) Db Net Time Fail -> Receipt
```

The compiler checks effect use. A handler implements an effect's
operations. Use `with` to run the same function against a database in an
application and against in-memory data in a test.

Nova supports structured concurrency with `spawn`, `parallel for`, and
`supervised`. The Boehm garbage collector reclaims memory by default.
Use `consume` for resources that need cleanup at the end of a scope.

To build your first program, start with [Installation](#installation).
The [language specification](spec/nova-spec.md) is maintained in English
and Russian; every normative rule traces to a numbered decision in
[spec/decisions/](spec/decisions/).

## Code examples

### 1. Effect → handler → tests without mocks

```nova
// Declare an effect — a contract of operations, no fields
type Db effect {
    query(q Sql) -> []Row
    exec(q Sql)  -> ()
}

// Business logic: Db effect in the signature, implementation unknown
fn transfer(from u64, to u64, amount money) Db Fail -> () {
    ro src = Db.query(sql`SELECT * FROM accounts WHERE id = ${from}`)
    if src[0].balance < amount { throw InsufficientFunds }
    Db.exec(sql`UPDATE accounts SET balance = balance - ${amount} WHERE id = ${from}`)
    Db.exec(sql`UPDATE accounts SET balance = balance + ${amount} WHERE id = ${to}`)
}

// Production: real handler
fn main() Io Fail -> () =>
    with Db = postgres("postgres://...") {
        transfer(1, 2, 100)
    }

// Test: same code, in-memory handler, no mocks at all
test "transfer moves money" {
    ro mem = in_memory_db([
        Account { id: 1, balance: 500 },
        Account { id: 2, balance: 0 },
    ])
    with Db = mem {
        transfer(1, 2, 100)
        assert(mem.get(1).balance == 400)
        assert(mem.get(2).balance == 100)
    }
}
```

The same `transfer` runs in production and in tests — because the
`Db` implementation is supplied via `with`, not hard-wired in the
code. No DI framework, no mocking library.

### 2. Concurrency without `async`/`await`

```nova
fn check_all(urls []str) Net Fail -> []HealthStatus =>
    parallel for url in urls {
        ro resp = Http.get(url)!!
        HealthStatus { url, code: resp.status, latency: resp.elapsed }
    }
```

The return type is `[]HealthStatus`, not `Future<[]HealthStatus>`.
**Function colour does not exist** — `Http.get` is not declared
async/sync, it declares the `Net Fail` effect in its signature, and
that's enough.

`parallel for` is structured concurrency: all requests run in
parallel, the scope waits for all of them, the tail is cancelled on
error and `throw` propagates to the caller via the `Fail` effect —
the same error-handling mechanism as in synchronous code. The same
`Http.get` works in a regular loop and in `parallel for` — without
changing the signature.

Here is that pattern live — the flagship demo
([examples/flagship/aggregator](examples/flagship/aggregator)): a
fan-out over 6 sources under one shared deadline; latecomers are
genuinely **cancelled**, not abandoned, and the server reports
`fibers_spawned/closed: 12/12` — zero leaks as a checkable fact:

![Nova flagship aggregator — parallel fan-out with real cancellation](docs/assets/aggregator-demo.gif)

Run it yourself: `docker run --rm -p 8187:8187` (image — see the
[demo README](examples/flagship/aggregator/README.md)), or a 30-line
distilled version: [examples/mini_aggregator.nv](examples/mini_aggregator.nv).

### 3. Deterministic random in tests

```nova
fn pick_winner(participants []str) Random -> str =>
    participants[Random.range(0, participants.len())]

test "winner is deterministic with seed" {
    ro people = ["alice", "bob", "carol", "dave"]
    with Random = seed(42) {
        assert(pick_winner(people) == "carol")
        assert(pick_winner(people) == "alice")
    }
}
```

`Random` is an ordinary effect. In production — a real generator;
in tests — a fixed seed, and the result is **reproducible**. No
`MockRandom`, no patches. The same `pick_winner` works in both
cases.

### 4. Contracts — a gradient from Go to F\*

```nova
fn withdraw(mut acc Account, amount money) Fail -> ()
    requires amount > 0
    requires acc.balance >= amount
    ensures  acc.balance == old(acc.balance) - amount
=>
    acc.balance -= amount
```

Contracts are **optional**. Without them the code runs as in Go.
With them, the compiler tries to prove invariants statically (like
F\* / Dafny); what it can't prove is turned into a runtime check in
debug mode and stripped in release.

The same language covers a spectrum from a script to
correctness-critical code — write as many contracts as you need.

## What follows from a single idea

| Feature | How it falls out of effect+handler |
|---|---|
| Tests without mocks | Handler substitution via `with` |
| Transactions | A `Db` handler buffers operations, commits at scope exit |
| Capability security | `forbid Net, Fs { ... }` blocks an effect — compile error |
| Time-travel debugging | Record handler calls → replay |
| Erlang-style supervision | `supervised { spawn ... }` + handler restart strategy |
| LLM-safe code | Side effects are visible in the function signature |

## Memory: managed by default, real-time opt-in

**The programmer writes, the GC works.** No memory prefixes in
regular code. Cycles are reclaimed automatically. Boehm GC runs by default — conservative, with stop-the-world
pauses under 16ms measured in practice. Concurrent incremental GC
is on the v1.0 roadmap (Plan 25).

For real-time zones (audio, trading, embedded) — a `realtime { ... }`
block. Inside it the compiler guarantees no suspension and no GC
pauses; violation is a compile-time error:

```nova
fn map_audio(samples []f32, gain f32) -> []f32 =>
    realtime {
        samples.map(|x| x * gain)      // no GC, no suspension
    }
```

For perf-critical code the compiler uses **escape analysis** —
non-escaping values stay on the stack with no allocations. The
programmer writes nothing special.

## What's removed from typical languages

- **Header files, `package`/`module` dualism** — a single module concept:
  a module is a file **or** a folder of peer files sharing one namespace
  (Go-style), declared with `module parent.name` ([spec/decisions/07-modules.md](spec/decisions/07-modules.md), D29).
- **`null`** — only `Option[T]`.
- **Invisible exceptions** — only the `Fail[E]` effect, visible in the signature.
- **No `async`/`await` keywords** — suspension is ambient runtime, effects in types: `Net`, `Io`, `Db`.
- **Operator overloading on arbitrary types** — only standard ones via `@plus`, `@times`, ...
- **Macros** — none at all; compile-time computation is `const` / `const fn`
  (typed, checked like ordinary code — D199).
- **Global mutable state** — `mut` fields/parameters locally, or named state effects (`Counter`, `Cache`).
- **DI through reflection** — dependencies in effects or parameters.
- **Mocking libraries** — handlers from the language itself.

## Contents

- [Language specification](spec/nova-spec.md) — consolidated chapters in English and Russian
- [spec/README.md](spec/README.md) — specification editions and how to read them
- [spec/overview.md](spec/overview.md) — main ideas, what is borrowed from where, tooling
- [spec/revolutionary.md](spec/revolutionary.md) — **flagship features**: effects + handlers, AI-first design, contracts
- [spec/syntax.md](spec/syntax.md), [spec/effects.md](spec/effects.md), [spec/concurrency.md](spec/concurrency.md), [spec/modules.md](spec/modules.md), [spec/runtime.md](spec/runtime.md), [spec/conversions.md](spec/conversions.md) — the chapters
- [spec/decisions/](spec/decisions/) — the decision log: every normative rule with its rationale
- [docs/guide/typed-pointers.md](docs/guide/typed-pointers.md) — `*T` family canonical syntax (V2/V3 right-binding rule, `safe` keyword, modifier composition rules)
- [compiler-codegen/](compiler-codegen/) — Oracle, the reference compiler (Rust): parser, type checker, C backend, native runtime
- [novac/](novac/) — Carina, the self-hosted compiler written in Nova

## Ecosystem

The compilers, the standard library, and the specification live in this
repository. Libraries and tools that can ship independently live in separate
repositories; Nova packages are resolved and pinned via `nova.lock.toml`.
Some packages include native C components alongside Nova code.

### Compilers

| Compiler | What it is | Version |
|---|---|---|
| Oracle | The reference compiler (Rust) and the `nova` CLI. Use it for everyday work: `nova check`, `nova build`, `nova test`. | 0.1.20 candidate |
| [Carina](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4) | The self-hosted compiler written in Nova, in [`novac/`](novac/). Alpha: language and package support are still limited. | [0.2.4 alpha](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4) |

### Packages

The table lists package releases. Before upgrading to the Oracle
candidate, check your lockfile for compatible dependency revisions.
See the [migration notes](docs/dev/oracle-release-notes-v0.1.20.md#upgrading).

| Package | What it is | Released |
|---|---|---|
| [nova-polaris](https://github.com/nv-lang/nova-polaris) | Polaris ⭐ — web framework: router, extractors, middleware, auth, websockets | [v0.3.2](https://github.com/nv-lang/nova-polaris/tree/v0.3.2) |
| [nova-http](https://github.com/nv-lang/nova-http) | HTTP/1.1 client and protocol core; the server framework is in Polaris | [v0.4.1](https://github.com/nv-lang/nova-http/tree/v0.4.1) |
| [nova-tls](https://github.com/nv-lang/nova-tls) | TLS client/server over mbedTLS | [v0.4.0](https://github.com/nv-lang/nova-tls/tree/v0.4.0) |
| [nova-compress](https://github.com/nv-lang/nova-compress) | `deflate` / `gzip` / `zlib` / Brotli codecs | [v0.3.0](https://github.com/nv-lang/nova-compress/tree/v0.3.0) |
| [nova-socks](https://github.com/nv-lang/nova-socks) | SOCKS5 client (RFC 1928/1929): CONNECT, username/password auth, IPv4 and domain addresses | [v0.1.3](https://github.com/nv-lang/nova-socks/tree/v0.1.3) |
| [nova-bignum](https://github.com/nv-lang/nova-bignum) | Arbitrary-precision numbers in pure Nova, without C dependencies | [v0.1.0](https://github.com/nv-lang/nova-bignum/tree/v0.1.0) |
| [nova-duckdb](https://github.com/nv-lang/nova-duckdb) | DuckDB binding for Nova, with native libraries | [v0.2.2](https://github.com/nv-lang/nova-duckdb/tree/v0.2.2) |
| [nova-postgres](https://github.com/nv-lang/nova-postgres) | PostgreSQL wire-protocol core and plaintext `std.net` adapter; work in progress, TLS composed by consumers | [v0.1.1](https://github.com/nv-lang/nova-postgres/tree/v0.1.1) |
| [nova-alula](https://github.com/nv-lang/nova-alula) | Alula — the state-machine language core written in Nova | [v0.36.0](https://github.com/nv-lang/nova-alula/tree/v0.36.0) |

### Tools and infrastructure

| Project | What it is | Released |
|---|---|---|
| [nova-lsp](nova-lsp/) | Language server with a VS Code extension. Only the Windows Oracle archive includes the server binary. | follows Oracle |
| [tree-sitter-nova](https://github.com/nv-lang/tree-sitter-nova) | Tree-sitter grammar for Nova | [v0.1.0](https://github.com/nv-lang/tree-sitter-nova/tree/v0.1.0) |
| [editors/](editors/) | Syntax highlighting plugins for several editors | follows this repository |
| [nova-ui](https://github.com/nv-lang/nova-ui) | NovaUI — components and tools for interactive interfaces in Nova | in development, no tagged release |
| [www](https://github.com/nv-lang/www) | Source of [nv-lang.org](https://nv-lang.org) | — |

### Built with Nova

| Project | What it is |
|---|---|
| [Canopus](https://github.com/nv-lang/canopus) | Coordinates ACP coding agents: local and remote daemons, a web UI, a CLI. Built with Nova and Alula. |
| Carina | The self-hosted compiler in this repository. |

## Status

The Oracle candidate targets Windows and Linux on x86-64 and macOS on Apple Silicon (ARM64) and Intel (x86-64).
Carina prereleases are available for Windows and Linux.
Language features and APIs can change between versions.

| Compiler | Use | Version and downloads |
|---|---|---|
| Oracle | The primary Nova toolchain. Use `nova check`, `nova build`, and `nova test`. | [Oracle 0.1.20](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.20) — [release notes](docs/dev/oracle-release-notes-v0.1.20.md) |
| Carina | The self-hosted compiler in [`novac/`](novac/). Its language and package coverage is limited. | [Carina 0.2.4 alpha](https://github.com/nv-lang/nova/releases/tag/carina-v0.2.4) — [release notes](docs/dev/carina-release-notes-v0.2.4.md) |

Oracle is written in Rust. The parser, type checker, C code generator,
and runtime are in [`compiler-codegen/`](compiler-codegen/).
The `nova` command is in [`nova-cli/`](nova-cli/).

### Language and runtime features

- Cross-file imports (`import X.Y.Z`, selective `import X.{A, B}`,
  `export import X`, prelude auto-import) with DFS cycle detection.
- **Folder-modules** (D29 rev-3 / Plan 42): module = single-file `X.nv`
  OR folder `X/` with peer files (Go-style). All peers declare same
  `module parent.X` and share namespace. Internal helpers without
  `export`. Test isolation via `_test.nv` suffix. `internal/` directory
  for library boundaries. File-level `#forbid Net, Fs` capability
  attribute (Nova-unique).
- Effects + handlers (D61/D87): `effect`/`handler` keywords,
  `with X = h { body }`, `interrupt v`, `Effect[E, IRT]` first-class
  type. `forbid`, `realtime` capability blocks.
- Structured concurrency (D71/D75/D92): `spawn`, `supervised`,
  `supervised(cancel: tok)`, `parallel for`, `channels`, `select`.
- **M:N runtime** (Plans 44.1–44.7): work-stealing scheduler,
  per-worker libuv event loop, preemption (D103), GC_THREADS.
- Contracts (D24): `requires`/`ensures`/`old`/`result`/`invariant`/
  `reads`/`modifies`/`decreases`/`ghost let`/`assume`/`assert_static`.
  Bootstrap SMT via TrivialBackend (reflexive ensures); Z3 — milestone.
- `defer` + consume-scope cleanup (D90/D188): `defer { ... }` runs on
  every scope exit — including `throw` and `panic` (unlike Rust `Drop`
  under `panic=abort`). A resource bound with `consume x = acquire() { ... }`
  runs its `Consumable.on_exit(outcome)` at scope end, receiving a
  `ScopeOutcome` (`Success` / `Failure` / `Panic`) for outcome-aware
  cleanup. (The earlier `errdefer` / `okdefer` / `defer |result|` forms
  were retracted — D189.)
- Boehm GC default with introspection API (`heap_size`, `live_count`,
  `collect`).

## Installation

The Oracle 0.1.20 download link is for the planned release. Until the
archives are available, use an existing release or build from source.

1. Once available, download and extract the archive for Windows x86-64,
   Linux x86-64 or macOS (ARM64 or x86-64).
   [Release downloads](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.20)
2. Open the extracted directory. On Windows, run `. .\setup-env.ps1`
   in PowerShell. On Linux and macOS, run `source ./setup-env.sh` in Bash.
3. Run `nova --version`. The command should print `nova 0.1.20`.
4. Install a C compiler to build programs. Follow the
   [quickstart](docs/guide/quickstart.md) to create your first program.

## Building from source

```sh
git clone --recursive https://github.com/nv-lang/nova.git && cd nova
cd nova-cli && cargo build --release && cd ..
# → nova-cli/target/release/nova
```

Manual pipeline, dependencies, platform notes:
[docs/guide/building-from-source.md](docs/guide/building-from-source.md).

## Getting started

Once `nova` is built, run the guided tour program — one self-contained
file that compiles, runs, and tests with no setup:

```sh
# build it to a native binary, then run it (prints the cart totals)
nova-cli/target/release/nova build examples/getting_started.nv -o getting_started
./getting_started

# run its in-file tests (handler-swapped, no mocks)
nova-cli/target/release/nova test examples/getting_started.nv
```

[`examples/getting_started.nv`](examples/getting_started.nv) walks
through the core 0.1 standard library in ~150 commented lines:

- `fn main` + `println` — the hello baseline;
- a **record** type with named-field access;
- a **sum type** + exhaustive `match`;
- a `for`-loop accumulating a result over a range;
- an **algebraic effect** supplied by a `with`-block handler in
  `main`, then **swapped for a different in-memory handler** inside a
  `test {}` — the same business logic verified without any mocks.

That last point is Nova's headline: handlers are the test seam, so
tests need no mocking framework.

## Running tests

From the repository root, run `nova test spec_tests std` to check the
language corpus and the standard library. To run one suite, supply its
path. To select tests by name, add `--filter <substring>`.

See the [test guide](docs/guide/running-tests.md) for commands and options,
and the [Linux build guide](docs/guide/linux-build.md) for known failures.

## Documentation (`nova doc`)

Generate documentation from `///` and `//!` doc-comments with
doc-tests, intra-doc-links, stability/deprecation, JSON Schema 2020-12
output:

```sh
nova doc src/api.nv                # Markdown to stdout
nova doc src/api.nv --format json  # JSON (D107 schema v1)
nova doc src/api.nv --test         # run doc-tests
nova doc src/api.nv --check        # validate (broken links, missing summaries)
```

Full user guide: [nova doc](docs/guide/nova-cli.md#nova-doc).

## SMT verification + Z3 setup

Nova includes a static contract verifier (`requires`/`ensures`/`invariant`).
Without any extra setup it uses **TrivialBackend** (reflexive tautologies,
constant folding — no external dependencies); full verification needs
**Z3**. Setup, the `z3-backend` build feature, and `vcpkg` steps:
[docs/guide/z3-setup.md](docs/guide/z3-setup.md).

## Editor support

Syntax highlighting plugins for several editors are in
[editors/](editors/) — see [editors/README.md](editors/README.md) for
the full list, install commands per editor, and roadmap (LSP,
tree-sitter, JetBrains).

## Mirrors

**GitHub is the source of truth.** Issues and pull requests are accepted
there and nowhere else. The other two hosts are mirrors, kept in sync by
pushing to all three — a change made directly on a mirror will be
overwritten by the next push, so please do not send patches to them.

| Host | Organization | Role |
|---|---|---|
| GitHub | [github.com/nv-lang](https://github.com/nv-lang) | **source of truth** — issues, pull requests, releases |
| GitVerse | [gitverse.ru/nv-lang](https://gitverse.ru/nv-lang) | mirror |
| SourceCraft | [sourcecraft.dev/nv-lang](https://sourcecraft.dev/nv-lang/repos) | mirror |

The mirror table above describes the Nova repository; package repositories
listed under [Ecosystem](#ecosystem) are linked to their GitHub sources.

## Security

Report vulnerabilities privately as described in the [security policy](SECURITY.md).

## License

Nova is dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.

`SPDX-License-Identifier: MIT OR Apache-2.0`

Documentation and the language specification are licensed under
[CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/).

### Contributions

Any contribution intentionally submitted for inclusion in the project
is dual-licensed as `MIT OR Apache-2.0`, without any additional terms
or conditions — per Section 5 of the Apache License 2.0.

See [CONTRIBUTING.md](CONTRIBUTING.md) for details. In short: commits
must be DCO-signed (`git commit -s`); this is enforced by CI.
