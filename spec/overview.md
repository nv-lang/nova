---
source_rev: d5199ce7d
source_date: 2026-08-03
---

> **Informative translation; the Russian text is normative.**
>
> Russian original (normative): [overview.ru.md](overview.ru.md)

[D517](decisions/06-concurrency.md#current-d517) specifies task placement and type affinity. [D518](decisions/08-runtime.md#current-d518) specifies module storage.

# Nova — overview

[Specification contents](nova-spec.md)

Nova is a compiled language for systems programming. The Nova compiler
translates a program into C, then a C compiler produces an executable.
A garbage collector manages memory by default. For resources that need
to be released at a specific point, Nova supports ownership transfer
and automatic cleanup.

## How to read the specification

Start with [your first program](syntax.md#your-first-program). It prints
a greeting in the console. Then learn how to name values and
[pass a number to a function](syntax.md#passing-a-number-to-a-function).

1. [Language basics and syntax](syntax.md). Read the first program, then follow how expressions, names and control flow fit together.
2. [Type system](types.md). Start with annotations and declarations, then construct values, arrays and collections.
3. [Functions and closures](functions.md). Follow a call from its arguments to its result. For access to the caller’s data, see [Ownership and borrowing](ownership.md).
4. [Ownership and borrowing](ownership.md). Choose how a function receives a value and whether it can change or keep it. See [Runtime semantics](runtime.md) for cleanup on scope exit.
5. [Protocols and generics](protocols.md). Use a protocol to describe the operations a type provides. Use bounds to restrict the types a generic declaration accepts.
6. [Contracts](contracts.md). Use preconditions and postconditions to state what the caller and the function each guarantee.
7. [Type conversions](conversions.md). Learn when you can pass a value
   as it is and when you need an explicit conversion.
8. [Modules](modules.md). Divide a program into modules and choose
   which names other modules can import.
9. [Effects](effects.md). Trace the operations a function performs
   and see how the caller selects a handler.
10. [Runtime semantics](runtime.md). Identify who owns a resource and
   the order in which cleanup actions run on scope exit.
11. [Concurrency](concurrency.md). Learn how to start fibers, exchange
   data over channels and cancel work in a group.

## Central idea

In the first program, `main` prints a greeting. Its declaration includes
`Io`, the name for console input and output. Nova calls a group of
operations like these an **effect**. A **handler** determines how to
perform the operations.

In the later example, `double(21)` computes `42` without using the
console. Only `main` prints the result, so only `main` needs `Io`.

If an exported function calls an effect operation directly, declare
the effect in its signature. For a private function, the compiler can
infer direct effects from the body. See [Effects](effects.md) for the
rules governing calls to other functions and failures of type `Fail[E]`.
Use `mut` for a writable parameter. This requires no separate `Mut` effect.

### `effect` vs `protocol`

If the caller chooses an implementation through `with`, declare an effect
using `type X effect { ... }`. For example, a test handler can read data
from memory instead of a database.

If the operations describe what a value can do, declare a protocol using
`type X protocol { ... }`. For example, the `Hash` protocol specifies a
hashing operation whose implementation depends on the type of the value.

See the [design rationale](revolutionary.md) for more background.

## Killer use-case

**AI-first programming.** When an LLM writes 50–80% of the code, the language
needs:
- side effects visible in the signature (effects)
- compile-time guarantees instead of runtime checks (contracts, capabilities)
- context locality (one function understandable without reading 10 files)
- compiler errors as a learning signal for the LLM
- syntax stability (LLMs learn from old data)

All existing languages were designed before the AI era. Nova is the first
language explicitly optimized for the pair "LLM writes, human reviews".

## Supporting decisions

1. **Compiled ONLY through a C backend (AOT), like Go/Rust.** The early
   idea of "one source, three execution modes" (AOT/JIT/interpreter) is
   **not implemented**: `nova run file.nv` (tree-walking interpreter) is
   retracted — the command remains in the CLI only as a stub that clearly
   reports this and points to `nova build`/`nova test` (see
   [`docs/dev/read-project.md`](../docs/dev/read-project.md)).
   Code is tested and shipped only through C-codegen too — there is no
   separate "interpreted" path with different semantics.
   Platform implementations are selected at compile time through `#cfg`
   and OS filename suffixes ([D99](decisions/07-modules.md#d99-conditional-compilation-filename-suffix--cfg)).
   In Carina, `novac emit --target-os <windows|linux|macos>` selects the
   emission OS; when the flag is absent, `NOVA_TARGET_OS` is used, then the
   host OS. The explicit flag takes precedence over the environment variable.
    Empty, unsupported, or repeated values are errors with a nonzero exit;
    selection does not fall back to the next source. This selection controls
    source inclusion only and does not select or invoke a C toolchain; `--target`
    is reserved for a separate C-toolchain integration. A condition is
   written from atoms `os.<name>` and `feature.<name>`; the `key = "value"`
   notation is invalid. The feature set comes from an explicit
   `--features`, then from `NOVA_FEATURES`, and is empty when neither is
   given; an explicit `--features` replaces the environment variable
   instead of adding to it. Every atom is checked before the condition is
   evaluated, so an unknown OS name is an error under `!` as well.
    For function items, target applicability precedes duplicate checks and
    resolution ([D495](decisions/07-modules.md#current-d495)): inactive functions retain
    their AST identity but their bodies are not semantically checked. This is not
    a new overload axis and does not change the `Type`/`Const` or module/peer rules.
2. **Memory: managed by default (current: Boehm conservative GC; v1.0+:
   concurrent GC), regions opt-in for real-time.** The programmer writes code
   without memory prefixes — allocations are freed automatically. **Current
   state of the bootstrap runtime** ([Plan 27](../docs/plans/27-gc-switch.md),
   default since 2026-05-11): Boehm GC, measured pauses (see
   `nova_tests/concurrency/gc_pause_bench.nv`) on x86_64-v3 Windows debug-build:
   - 10k objects × 20 rounds: max < 16ms, p99 ≈ avg ≈ 0ms (within the tick
     of GetTickCount64 — Windows timer gran 15.6ms).
   - 100k objects × 10 rounds: max < 16ms.
   - 1M objects × 3 rounds: max < 16ms.

   These are **upper bounds via a low-res timer**; real pauses are most
   likely smaller. Hi-res measurement (uv_hrtime) is a separate task after
   bootstrap.

   **Design goal for v1.0+:** concurrent GC, p99 < 1ms on typical workloads
   ([D6](decisions/05-memory.md#current-d6),
   [Plan 25 G3b](../docs/plans/25-production-readiness-roadmap.md#g3-memory-management--главное-упрощение-runtimeа)).

   Escape analysis keeps everything that does not escape on the stack
   (no GC overhead). For real-time zones (audio, trading, embedded) there is
   the `#realtime nogc fn` attribute
   ([D172 §7](decisions/06-concurrency.md#current-d172);
   historically the `realtime nogc { }` block, [D64](decisions/04-effects.md#L4155),
   retracted in Plan 113), combinable with `region { }` for arena allocations
   (⚠ `region` is not implemented in the current compiler).

   **Introspection API** ([Plan 32](../docs/plans/32-gc-introspection.md)):
   `gc.heap_size()`, `gc.collect()`, `gc.live_count()` available without import.
3. **Structural typing + type inference everywhere.**
4. **Protocols + data instead of classes.** No inheritance. Structural
   contracts via `protocol` (see [D1](decisions/01-philosophy.md#d1-парадигма-protocols--data-без-классов), [D42](decisions/02-types.md#current-d42)).
   At fn-type protocol boundaries, the expected slot must provide every method
   required by the found callee; method parameter/return types and receiver
   mutability/consume match exactly, while effect rows use inclusion
   ([D497](decisions/02-types.md#current-d497)). Plain value assignments and unresolved
   generic/Any cases are outside this tightening.
5. **Contracts in the signature.** `requires`/`ensures`/`invariant` —
   optional, but statically checked where possible.
6. **Structured concurrency on top of an M:N scheduler (runtime codename —
   Vela).** `spawn`/`supervised`/`detach`/cancel tokens — the same fibers
   (mco-coroutines) that carry the async/await infrastructure from the
   section above. **`main()` itself runs as a fiber** ([D92](decisions/06-concurrency.md#current-d92),
   retraction of Rule 6, 2026-07-25) — blocking park/wake operations
   (`Time.sleep`, `TcpListener.accept()`, `Channel.recv()`) are legal
   **directly in `main()`**, without wrapping them in `supervised { spawn { … } }`.
   The same holds **directly in the body of `supervised { … }`** without an
   intermediate `spawn` ([D439](decisions/06-concurrency.md#current-d439),
   2026-07-30) — but such a direct blocking operation is NOT protected by the
   `timeout:`/`cancel:` of that scope (enforcement lives only in the join
   loop, which starts after the body's statements); to be protected by a
   deadline/token you need `spawn { … }`.
   Channel selection and asynchronous filesystem waits recheck readiness
   when committing to park ([D93](decisions/06-concurrency.md#d93-parkwake--нормативный-runtime-primitive-для-блокирующих-операций)).
   The scope owner delivers an escalated child error to the outer `Fail`
   handler once, after joining the children, selecting the primary error
   and completing cleanup. [D414](decisions/06-concurrency.md#current-d414)
   Failure supervision is an ordinary `Supervisor` effect
   ([D416](decisions/06-concurrency.md#current-d416)): ready-made policies
   `escalate()`/`stop()`, custom ones — a handler literal
   `on_child_fail(idx, err) -> Decision`. Note: the `on_child_fail`
   serialization documented in D416§2 on the runtime's drive fiber is NOT yet
   guaranteed (disproved by measurement on 2026-07-31, registry №173) —
   mut-captures in such a handler are checked by the D441 enforcer like in
   any other, no exception. Naming conventions for this layer —
   [`docs/dev/mn-coding-conventions.md`](../docs/dev/mn-coding-conventions.md).
   **Memory model between fibers** ([D415](decisions/06-concurrency.md#d415-data-race-freedom--share-атрибут-capture-check-consume-в-spawn-plan-1733),
   [D441](decisions/06-concurrency.md#current-d441), 2026-07-31): a `mut`-capture is a
   linear resource of a single fiber; it can cross the boundary
   (`spawn`/`detach`/`parallel for`/channel/`with`-handler around a
   fiber-containing body) only via an explicit move (`consume`), a `ro`-view,
   or a value from the whitelist of synchronized types (`Atomic*`,
   `Mutex`, channel ends, `#share`-types) — checked transitively, including
   when a closure crosses the boundary as DATA (as a parameter/via a channel),
   not only on a direct syntactic capture. The same covers a precomputed
   handler (`ro h = |..| {..}` then `with X = h { … }`) and the transitive
   installation of a handler by parameter (A-V10, D441 §5, 2026-07-31).
   An explicit move into the child (`spawn`/`detach consume a, b { … }`, D415 §4)
   hands ownership to the child's body as a whole: the auto-`@cleanup` fires on exit
   from the child's body — and if the body consumed the binding EXPLICITLY
   (`a.close()`, passing into a `consume` parameter) it does not fire at all
   (amendment #456, 2026-08-08: the same disarm points and runtime drop flag as
   [D432](decisions/02-types.md#current-d432) §4/§5; a second cleanup of a consumed value
   would break exactly-once D131/D133). A
   **Returning a TUPLE consumes too** (amendment to
   [D133](decisions/02-types.md#current-d133) of 2026-09-14, registry 221.1 #1092):
   `fn f(consume a T, consume b T) -> (T, T) => (a, b)` hands the caller both
   obligations, the way `return a` hands over one. Before the amendment the list
   of consume sites did not mention tuples, so such a function was rejected as
   "not consumed before scope-exit" — while its body IS its whole result; std
   worked around it for two months by marking the result `ro`, which is a lie
   about ownership in the signature (`split_pair`, `net/tcp.nv`).
   The independent marker `SameThread` requires the same OS thread.
   The compiler infers the owner and preserves it across transfers
   ([D493](decisions/04-effects.md#current-d493)).

   Each `#thread(new)` call creates and joins a fresh OS thread (D441).

A method taking one short closure can be written as `people.filter{|p| p.active}.map{|p| p.name}`. The parameter list inside the braces distinguishes it from a block after `()` ([D43](decisions/03-syntax.md#current-d43)). Pass full closures inside the call parentheses. A block after `)` fills the final parameter in the declaration. It must accept a function. This rule also applies to a trailing `fn` during migration. A function whose only parameter is a parameterless block can also drop the call parentheses: `Column { Text("Hello") }` is `Column() { Text("Hello") }` when the brace stays on the line of the name and the block starts with a child call, `for`, `if`, `match` or a local binding; a record reading such as `Column { x: 1 }` always wins ([D512](decisions/03-syntax.md#current-d512)).
[D526](decisions/03-syntax.md#current-d526) preserves the literal text of [D513](decisions/03-syntax.md#current-d513). The forms `js!`, `css!` and `html!` produce `JsCode`, `CssCode` and `HtmlCode` respectively. Use `.source()` to obtain a string. Casting a string to a code type with `as` reports `E_CODE_LITERAL_CAST`. Version 0.1.19 has only the JavaScript block returning `str`.

In 0.1.19 `js!` returns `str`. Under D526 use `ro code = js! { run() }` and pass `code.source()` where a string is required. `JsCode`, `CssCode` and `HtmlCode` are declared in `std.prelude.core` and exported by `std.prelude` (D26, D366, D371). From 0.1.20 the three literals return these types; there is no transition period and no separate release for compatibility (the owner's decision of 2026-12-25). Without the prelude (`#no_prelude`) the three types are not declared: a code literal is refused with `E_UNKNOWN_TYPE` and never resolves to a local type of the same name.

For a result type marked with [`#from_items`](decisions/03-syntax.md#current-d511), a block collects items in order. An expression body after `=>` returns a value directly. In the development branch, Oracle supports collected slots. Carina supports local record builders and trailing blocks for local free functions whose last parameter is `fn() -> T`.

For a result type marked with [`#from_items`](decisions/03-syntax.md#current-d511), a block collects items in order. An expression body after `=>` returns a value directly. In the development branch, Oracle supports collected slots. Carina supports local record builders and trailing blocks for local free functions whose last parameter is `fn() -> T`.

Under [D516](decisions/03-syntax.md#current-d516), a protocol method requirement can specify `#from_items(Builder)`. The implementing block inherits the builder. Its `finish()` yields the concrete result even for an empty block. The protocol itself cannot carry this attribute.

## What it borrows from whom

| Feature | Source |
|------|----------|
| Algebraic effects + handlers | Koka, Effekt, Eff |
| Compilation speed, simple syntax | Go |
| Performance, traits, monomorphization | Rust |
| Concurrent GC, memory simplicity for backends | Go, Java ZGC |
| Pattern matching, ADT, sum types | OCaml/Rust |
| Memory regions | Zig, Odin |
| Structured concurrency, supervision | Erlang/OTP, Swift |
| Contracts, refinement types | Eiffel, Dafny, F* |
| Capability security | E, Pony |

## Tooling out of the box

**Today** — implemented in the `nova` CLI ([nova-cli/](../nova-cli/)):

- `nova build file.nv` — a static binary via the C backend (the only
  execution path, see "Supporting decisions" item 1)
- `nova check [paths]` — typecheck + lint without building (`--strict-effects` —
  Plan 197, transitive effects as hard errors; `--lint` — the same
  convention rules as `nova lint`)
- `nova test [filter]` — discovery + parallel run of `.nv` tests
  (C-codegen pipeline; structured errors with EXPECT markers for
  negative tests, D89). In Oracle 0.1.20, `EXPECT_TIMEOUT_MS` sets the
  program's runtime limit. Build commands retain the CLI timeout (D304).
- `nova lint` — a registry of conventional `W_*` rules (Plan 185),
  info mode by default, `--deny` — a CI gate
- `nova doc file.nv [--format markdown|json|html]` — documentation generator:
  doc-tests (`--test`), coverage (`--coverage[-threshold]`), watch mode,
  mutation-testing for contracts (`--mutate-contracts`) — Plan 45, CLOSED
- `nova bench file.nv` — running benchmarks (release mode, samples,
  regression gate) — Plan 57
- `nova add`/`nova update`/`nova info` — dependency management
  (git/path dependencies + `nova.lock.toml`; `nova info --diff` —
  the effect-surface diff of a package's public API as a supply-chain gate) —
  Plan 03.1-03.4. Download proxy (`NOVA_PKG_PROXY` /
  `nova.override.toml` `[net] proxy` / `~/.nova/config.toml`) — Plan 233
- `nova regen-runtime [--check]` — regeneration of `std/runtime/*.nv`
  stubs from `runtime_registry.rs` (Plan 13)
- `nova daemon start/stop/status` — a resident build daemon (only a
  latency optimization for repeated `nova build`, behavior byte-identical
  without it) — Plan 219
- **LSP** (`nova-lsp/`) — completion/hover/diagnostics/goto/rename,
  fully implemented (Plan 104.10, "V2 production", CLOSED 2026-07-04);
  development conventions — [`docs/dev/lsp-conventions.md`](../docs/dev/lsp-conventions.md)
- `nova run file.nv` — **NOT supported**: the command remains in the CLI
  only as a clear error ("use `nova build`/`nova test`"),
  the interpreter itself (treewalk) is not maintained

**Roadmap** (not implemented):

- `nova fmt`
- `nova check --fragment '...'` — typechecking a single function without a project
- A content-addressed package manager (like Deno + Nix) — today's
  `nova add`/`update` is simpler (git/path dependencies + lockfile),
  no content-addressed storage has been built
- Hot reload in dev mode
- AI-friendly patches in diagnostics (for LLMs)
     interpreter that was retracted; the current form of this idea
     (if it is still alive) is not described in any known plan as of this
     revision — I am not inventing a new command. -->

### C translation units by module

With `NOVA_MULTI_TU=1`, `nova build` emits one C translation unit per
logical Nova module, including a single shared header with types and
cross-module declarations. Each consumer module defines the generic
function and method instances it uses with C internal linkage (`static`).
Identical inputs and emission settings produce byte-identical C files and
header under the same names. The build reuses an object when the generated
source, compiler inputs, flags, and toolchain version match.
[D506](decisions/09-tooling.md#current-d506)

## Ecosystem (separate repositories)

The language core (this repository) is deliberately narrow; application
layers live as separate packages/repositories on top of it:

- **`nova-http`** — a byte-oriented HTTP transport (client/server on top of `std/net`).
- **Polaris** (`nova-polaris`) — a web framework on top of `nova-http`,
  Axum/FastAPI model (Router/Handler/Middleware/extractors); in development,
  full EN+RU documentation — a separate plan (229).
- **`nova-tls`** — TLS on top of `std/net`, vendored C + `.nv` facade, no Rust
  in the runtime path.

<!-- TODO(232): the exact public status/maturity of Polaris (what is already
     stable for an external user, and not just for development) is outside
     this repository; verify with nova-polaris at the next revision. -->

## What is thrown out of ordinary languages

- **Header files, namespaces, modules-vs-packages** — one file = one module
- **Null** — only `Option[T]`
- **Exceptions as invisible control flow** — only the `Fail[E]` effect
- **`async`/`await` keywords** — suspension is ambient runtime
  ([D62](decisions/04-effects.md#current-d62)), effects in types: `Net`, `Io`, `Db`
- **Operator overloading on arbitrary types**
- **Macros as a preprocessor** — only typed comptime (like Zig)
- **Global mutable state** — `mut` fields/parameters
  (locally) or specialized state effects (Counter, Cache)
- **DI via reflection** — dependencies in effects or parameters
- **Mock libraries** — handlers from the language
- **Hidden imports** — every identifier is visible from everywhere

## Reserved identifiers

Besides the grammar keywords (`fn`, `type`, `effect`, `handler`, `let`,
`if`, `match`, `return`, ... — about 38 words), Nova has
**identifiers with reserved semantics**. They are parsed like ordinary names,
but the compiler knows their special meaning in certain contexts.

| Identifier | Category | Where valid | See |
|---|---|---|---|
| `gen` (short for *generic*) | Contextual keyword | For a `gen[View]` input or receiver the caller selects the type. For `-> gen[View]` the implementation selects one hidden type per specialization. In both cases the type must satisfy `View`. Declare receiver parameters in the type itself, as in `[]gen[T]` or `(gen[T], T)`. | [D514](decisions/02-types.md#current-d514) · [D515](decisions/02-types.md#current-d515) |
| `Self` | referential type | in any type context — refers to the receiver type of a method / the type satisfying a protocol | [D66](decisions/02-types.md#current-d66) |
| `any` | top type | everywhere; runtime type-tag for downcasts | [D54](decisions/03-syntax.md#current-d54) |
| `never` | bottom type | return type of non-returning functions (`throw`, `panic`, `loop`) | [D26](decisions/08-runtime.md#current-d26) |
| `Option[T]`, `Some`, `None` | sum type in the prelude | everywhere | [D26](decisions/08-runtime.md#current-d26) |
| `Result[T, E]`, `Ok`, `Err` | sum type in the prelude | everywhere | [D26](decisions/08-runtime.md#current-d26) |
| `Error` | record type in the prelude | for `throw err` | [D26](decisions/08-runtime.md#current-d26) |
| `Clone` | protocol for independent deep copies | call `x.clone()` when the type implements `Clone` | [D26](decisions/08-runtime.md#current-d26) |
| `RuntimeError` | sum type in the prelude | bottom-level runtime errors | [D26](decisions/08-runtime.md#current-d26) |
| `RuntimeNoneError` | unit type in the prelude | thrown via `expr!!` on `Option` | [D85](decisions/04-effects.md#current-d85) |
| `Effect[E, IRT]` | first-class type of a handler for effect `E` with interrupt-VAL type `IRT` (default `never` via D88); sugar `Effect[E]` ≡ `Effect[E, never]` | everywhere | [D61](decisions/04-effects.md#current-d61), [D87](decisions/04-effects.md#d87-effecte-irt--параметризация-handler-типом-interruptа), [D88](decisions/03-syntax.md#d88-default-значения-generic-параметров) |
| `Fail[E]`, `Fail` | standard effect | in effect-row signatures | [D25](decisions/04-effects.md#d25-throw-и-параметризация-faile), [D65](decisions/04-effects.md#d65-полная-семантика-fail-гибрид-faile--fail-lookup-prelude-runtimeerror-и-error) |
| `Io`, `Net`, `Db`, `Fs`, `Time`, `Random`, `Log`, `Trace`, `Ask[T]`, `Alloc[R]`, `Detach`, `Blocking` | standard effects | in effect-row signatures | [D2 (REVISED)](decisions/04-effects.md#d2-эффекты-вместо-ключевых-слов-asyncthrowsunsafe), [D50](decisions/06-concurrency.md#current-d50) |
| `int`, `i8`-`i64`, `u8`-`u64`, `f32`, `f64`, `str`, `bool`, `byte` | primitive types | everywhere | [D44](decisions/03-syntax.md#current-d44), [D27](decisions/03-syntax.md#current-d27) |

These identifiers can be **locally overridden** (for example, a `Net` type
from a user library), but that is an anti-pattern. The linter will emit
a warning.

## What a release freezes

A tag freezes exactly what carries `#stable(since: "...")` — nothing
more ([D460](decisions/01-philosophy.md#d460-тег-замораживает-только-помеченное-stable)).

| the interface | the promise |
|---|---|
| marked `#stable(since: "0.1")` | shape and observable behaviour are fixed; a change needs a new major release and a spec entry |
| not marked | works, but is not frozen — it may change in the next version without migration |

The rule applies the same way to `std`, to packages, and to compiler
flags: the promise comes from the mark, not from the fact that something
exists and appears to work.

This does not license shipping broken things. Anything unfrozen must be
either working, or named as not working in the release notes. Silently
wrong behaviour stays a release blocker whether or not the mark is
there — precisely because it deceives the reader who was not counting on
stability in the first place.

## Main trade-offs

1. **Algebraic effects are hard to implement** — this is the cutting edge of PL,
   Koka has been around for 10+ years and is still academic.
2. **Understanding effects is a threshold** — solved **only** by the quality
   of compiler messages. If they are academically precise and humanly
   incomprehensible — the language is dead.
3. **The performance of effects** requires aggressive optimization (static
   handler resolution, inlining).
4. **Betting on AI coding** as the dominant trend is statistically likely,
   but not guaranteed.
5. **9 out of 10 such projects fail.** That is the normal risk
   of a revolutionary attempt. The alternative — a guaranteed "yet another Nim".
