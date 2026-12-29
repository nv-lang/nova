<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Nova Oracle 0.1.3 (alpha)

> **Not recommended for installation.** The Linux archive lacks the compiler.
> On Windows, `nova.exe` runs Carina and `nova-compat.exe` runs Oracle.
> [Oracle 0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4)
> ships Oracle as the default compiler on both platforms.

Oracle 0.1.3 routes compiled output through the `Io` effect, adds
line-by-line input and fixes how the compiler resolves ambiguous names
in programs that import multiple modules.

## Upgrading

- With `--strict-effects`, add `Io` to functions that call `print` or
  `println` and propagate the effect to callers until it is handled.
  The default handler writes to standard output. Tests can install
  [`mock_io`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/io/d322_io_mock_test.nv) to capture output.
- Give custom types an `@display` implementation or convert them to
  strings before printing. Missing display support now produces
  `E_INTERP_NO_DISPLAY`.
- If you downloaded an earlier build of 0.1.3, verify it against the
  current `SHA256SUMS`. The archives were replaced twice, first to
  correct binaries reporting 0.1.0 and then to fix a build failure
  in `nova-postgres`.

## Changed

- **Breaking:** [`print` and `println`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/prelude/runtime.nv#L80-L95)
  now declare `Io`. Each [compiled call](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/print_io_lowering.nv)
  formats all arguments using string interpolation rules and sends
  one write to `Io.write_out`. Characters print as UTF-8.
- [`@` and `@field` outside methods](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/neg/at_shorthand_outside_method_neg.nv)
  now produce `E_SELF_OUTSIDE_METHOD` during type checking. Use an
  explicit receiver when accessing a field outside a method.

## Fixed

- An [`if` expression with a bare `None` branch](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/if_none_option_str_infer.nv)
  inherits the other branch's `Option` type. An unannotated binding
  with `Some("agent-1")` now compiles as `Option[str]`.
- A bare variant name prefers a unique local definition. When
  [two sums in one file](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/variant_owner_same_file_tie.nv) declare
  the same variant, the expected type decides which one to construct.
  This fixes inserting `Complete` events into a typed list in `nova-postgres`.
- Pattern matching and `is` use the operand's declared sum, including
  imported sums and nested `Option` and `Result` payloads. Import order
  could previously make TOML errors match the wrong `UnexpectedEof` tag.
- A [`fail(e)` handler](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/docs/plans/221.1-bug-sweep.md#L2412) receives the error type declared
  by `Fail[E]`. Handlers can now inspect structured errors that the
  generated C previously read as strings.
- The C backend keeps calls to concrete functions distinct from
  same-named generics in other modules. It also emits missing record
  definitions for values used through `Option`, `Result` and generic
  method stubs, and supplies types for saved `@field` values.
- Importing [`std.io`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/io/error.nv#L117-L128) through the
  prelude no longer hides a user function named `base`.
- Generated C uses local variables for `consume` bindings, avoiding
  accidental macro substitution in unrelated code.

## Added

- [`io.read_line`](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/std/src/io/core.nv#L186) reads from any `Read`
  implementation. It consumes the first `\n`, omits it from the result
  and returns a final unterminated line at EOF. Both a blank line and
  EOF with no input yield `Ok("")`. Interrupted reads retry automatically.
  Invalid UTF-8 returns `ErrorKind.InvalidData`.
- The [Carina compiler](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/carina_text_backtick_tag.nv) now accepts
  text-only backtick literals and tagged text with a correctly typed
  empty argument list.
- New regression tests cover [chained updates to value records](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/fluent_assign_back.nv),
  [output over 4 KiB](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/standalone/output_over_4k_drain.nv) and
  [two-level module imports](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/spec_tests/conformance/nested_module_two_levels/driver.nv).
  Release checks now cover [binary versions](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/scripts/guards/check-binary-version.sh)
  and [satellite packages](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/scripts/guards/check-packages-sweep.sh).
  The [Carina workflow](https://github.com/nv-lang/nova/blob/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee/.github/workflows/carina-gate.yml)
  checks examples and tracks differences from the bootstrap compiler.

## Known issues

- Same-named value records such as `Output` in different modules can
  still collide in generated C. Give the records distinct names or
  upgrade to [0.1.4](https://github.com/nv-lang/nova/releases/tag/oracle-v0.1.4).
- A rare missed wake-up can leave the main fiber waiting on a pipe.
  Use an external timeout for pipe tests.

## Artifacts

The source archive identifies [64f82b6db](https://github.com/nv-lang/nova/commit/64f82b6db6fa4501aec4cb488b97ac1cf0ebe3ee "2026-11-09 — checker: a same-file tie of variant owners stays ambiguous -- the expected-type context decides (nova-postgres regression of the 0.1.3 keystone)")
as the final tagged commit. The current archives were uploaded on
2026-11-09.

| Archive | Contents |
|---|---|
| `nova-oracle-0.1.3-linux-x86_64.tar.gz` | Standard library and runtime sources only |
| `nova-oracle-0.1.3-windows-x86_64.zip` | Carina, Oracle (`nova-compat.exe`) and `nova-lsp.exe` |
| `nova-oracle-0.1.3-src.tar.gz` | Tagged source tree |

Download all three archives and `SHA256SUMS` to one directory and run
`sha256sum -c SHA256SUMS`.

[Full changelog](https://github.com/nv-lang/nova/compare/oracle-v0.1.2...oracle-v0.1.3)
