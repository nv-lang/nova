<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# How to author a Nova module

**English** | [Русский](authoring-a-module.ru.md)

Create a package with two modules. The `greet.words` module exports
a function. The root module, `greet`, imports it and prints its result.
The commands require `nova` on your path.
[Install Nova](quickstart.md)

## Your first package

In a new `greet` directory, create `nova.toml`:

```toml
[package]
name = "greet"
version = "0.1.0"

[lib]
src = "src"
```

Create `src/words.nv`:

```nova
module greet.words

export fn hello() -> str => "Hello, Nova!"
```

Create `src/greet.nv`:

```nova
module greet

import greet.words.{hello}

fn main() Io -> () => println(hello())

test "greeting comes from the words module" {
    assert(hello() == "Hello, Nova!")
}
```

From the package directory, build and run the program. On Linux:

```sh
nova build src/greet.nv -o greet
./greet
```

In PowerShell:

```powershell
nova build src/greet.nv -o greet.exe
.\greet.exe
```

The program prints `Hello, Nova!`. Run `nova test src` to test
the import. The summary shows `PASS: 1  FAIL: 0`.

## 1. Package layout

A package is a directory with `nova.toml` at its root. The **source root** —
the directory `module` paths are resolved against — is set by `[lib] src`
in the manifest: for a new package that is **`src/`**, while the flat
layout (`src = "."`, the default when the key is absent) stays legal but is
not recommended. The canon and the reason live in the Plan 195 amendment to
[D78](../../spec/decisions/07-modules.md#d78-package-tooling-novatoml-novalock-registry-chain-workspace)
(2026-07-10), which retracted the earlier "no separate `src/`" decision this
page used to quote. Modules live in subdirectories of the source root:

```
nova-greet/                 repository: nova-<package> (§8)
├── nova.toml               manifest (required; [lib] src = "src")
├── LICENSE
├── README.md
└── src/                    source root (§1)
    ├── greet.nv            module greet          (the package's root module)
    ├── greet_test.nv       tests alongside the module
    └── format/
        ├── ascii.nv        module format.ascii
        └── ascii_test.nv   tests alongside
```

Service directories (`target/`, `.git/`, hidden `.`-prefixed ones) are
skipped by the resolver. Non-`.nv` directories (`assets/`, `docs/`) are not
treated as modules.

## 2. `nova.toml` — the manifest

The minimum is `[package] name`; `version` is desirable. The full schema —
[D78](../../spec/decisions/07-modules.md#d78-package-tooling-novatoml-novalock-registry-chain-workspace).

```toml
[package]
name = "greet"                     # snake_case (D30); the package name = the modules' prefix
version = "0.1.0"                  # semver
nova-version = "0.5"               # minimum Nova version
description = "Greetings in different languages"
license = "MIT OR Apache-2.0"      # SPDX
repository = "https://github.com/you/nova-greet"

[lib]
src = "src"                        # source root: the canon for new packages (§1)

[[bin]]                            # optional: a binary entry point
name = "greet"
path = "src/greet.nv"

[dependencies]                     # optional: external packages
some-lib = "1.2"                                        # from the registry
internal = { path = "../internal" }                     # local
remote   = { git = "https://github.com/…", tag = "v1" } # git (Plan 03.1/03.2)
```

A package **is a library by default**: its `export` declarations are
importable by other packages even with no `[lib]` section at all — that
section carries the layout and the stability switch, not the library-ness.
`[[bin]]` adds binary entry points (a package can be both a library and a
set of binaries).

## 3. Module path = file path (D78)

The compiler **always** checks the `module …` declaration against the file
path; a mismatch gives `E_D78_MODULE_PATH_MISMATCH` with a hint. The rule
(rev-3):

| File (from package `greet`'s source root) | Declaration | Import |
|---|---|---|
| `greet.nv` | `module greet` | `import greet.{hello}` |
| `format/ascii.nv` | `module format.ascii` | `import format.ascii.{…}` |
| `format/ascii/upper.nv` (a folder peer) | `module format.ascii` | — |

A folder = ONE module made of co-equal files (peer files share one
`parent.folder` declaration). A file and a folder of the same name in one
directory are forbidden.

## 4. Public surface and stability

- `export` — what's visible outside the module/package; without `export` an
  item is module-private. Cross-package import goes only through `export`
  (D216-ecosystem).
- `#stable(since = "X")` on every public item — a semver contract. For
  libraries this can be made **mandatory**: `[lib] enforce-stability = true`
  turns a missing marker into an `nova doc --check` error (D127).
- An immature API — `#unstable` / `#experimental` instead of `#stable`.

```nova
module greet

#stable(since = "0.1")
export fn hello(name str) -> str => "Hello, ${name}!"
```

## 5. Tests alongside the module

Tests live **alongside** the module — in `*_test.nv` files (excluded from
the release graph) or as `test "…" { }` blocks inside the module itself.
Don't put tests in a separate tree. Pos/neg classification goes by the
`EXPECT_*` marker, not by directory ([test-conventions](../dev/test-conventions.md)).

```nova
module greet

test "hello inserts the name" {
    assert(hello("Ada") == "Hello, Ada!")
}
```

For effect modules (§6) a **mock-handler test** is mandatory — determinism
without a real resource.

## 6. Module design (brief; the full picture — module-conventions)

For I/O, OS, and resource subsystems, Nova's canon is **effect plumbing + a
type-level facade** ([module-conventions](../dev/module-conventions.md)):

- **The effect** is the internal dispatch point (`type Fs effect { … }`); the
  user doesn't call it directly → mockability (`with Fs = mem_fs() { … }`).
- **The user API** — methods on types + free functions (`File.open(path)`),
  the effect is visible in the signature's effect row, not in an op's name.
- Small values — `value` records; resources — must-consume `@close() -> Result`.
- Errors — one structural `XError { kind, … }` + an OPEN `ErrorKind`.
- byte-first: raw I/O is `[]u8`; `str` only via `from_utf8 -> Result`.

Pure algorithmics (parsing, encodings, calendar) — ordinary `.nv` functions
with no effect.

## 7. Native-backed module (a special case)

A module can sit on top of a C library or a Rust crate. The thin FFI layer
(`extern "C" fn`, handle types, `CStr`, pointers, ABI) is covered entirely in
[ffi-cookbook](ffi-cookbook.md); here — only **how to wire artifacts into the
build** so that `import`ing the module pulls them in automatically.

A native dependency is declared in `nova.toml` through a single section:

### 7.1. Prebuilt `.c` shims and system `.lib`s — `[ffi]`

```toml
[ffi]
c_shims      = ["native/sqlite3_shim.c"]   # compiled and linked
include_dirs = ["native/", "third_party/sqlite3/"]  # clang -I
libs         = ["sqlite3"]                 # system: clang -lsqlite3 / sqlite3.lib
```

If a system `.lib` isn't on the standard search path (a vcpkg triplet, a
vendored copy) — the link is resolved and wired directly into the build
pipeline (`test_runner.rs::build_command`), the same used-if-referenced D337
pattern as brotli/`net.c`. A native module never requires **building** a
native artifact (`cargo build`, `make`) as part of its own build — only
linking a prebuilt one; the reference pattern is `std/tls` in the monorepo
(`nova_rt/tls_c_shim.c` + vcpkg mbedTLS, mbedTLS installed AHEAD OF TIME via
`vcpkg install`, with no manifest declaration whatsoever). Full mechanics —
[ffi-cookbook §Build pipeline](ffi-cookbook.md#build-pipeline--ffi-manifest).

## 8. Naming and publishing (an external package)

The convention for external (including native-backed) packages —
[D78 amendment, Plan 195](../../spec/decisions/07-modules.md#именование-внешних-пакетов-репозиториев-амендмент-plan-192-2026-07-10):

| Entity | Convention | Example |
|---|---|---|
| Repository | `nova-<package>` | `nova-tls` |
| Package name (`[package] name`) | `<package>` | `tls` |
| Module root | `<package>.*` | `import tls.{TlsStream}` |
| Native artifacts | `native/` | `native/tls_shim/` |

Publishing: commit the package into the `nova-<package>` repository; a
consumer wires it in as a git dependency —
`[dependencies] tls = { git = "https://…/nova-tls", tag = "v0.1.0" }`. The
registry (named `<package> = "1.2"`) is Plan 03.3, separately.

## 9. New-module checklist

1. `nova.toml` with `[package] name` at the root; `[lib] src = "src"` and
   the `.nv` files in `src/` (§1).
2. `.nv` files: `module path = file path`; a folder = one module.
3. Public surface — `export` + `#stable(since)`; for a library —
   `enforce-stability = true`.
4. Tests alongside (`*_test.nv` / `test` blocks); an effect module → a mock
   test.
5. Design per module-conventions (effect plumbing + facade; value/must-consume;
   one `XError`).
6. Native — `[ffi]` (prebuilt `.c` shims + a prebuilt `.lib`/`.a`); no
   Rust/cargo build step as part of the module's own build.
7. An external package — repo `nova-<package>`, native in `native/`, a git
   dependency.
