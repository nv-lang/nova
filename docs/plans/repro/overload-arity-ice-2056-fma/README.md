# Carriers of the `№TBD` rows: same-name free-fn overloads of arity >= 2 with different return types; `str.from_utf8`

Both are legal Nova and both pass `nova check`; the first one is then
rejected by codegen with an INTERNAL-PANIC, the second has no such function
in `std` at all. Found by the thread that added `fma` to `std.math` (D498
amendment, 2026-11-29), Oracle 0.1.9 built from main a4d937e2e, Linux,
clang and gcc alike; Windows was not run.

Build with `nova build <file>.nv` in a package of its own (one `nova.toml`
with a `[package]` name per directory); `ovl.nv` / `ovl2.nv` are the callee
modules of the same package.

| file | check | build |
|---|---|---|
| `arity1_ok.nv` | PASS | built, prints `1077936128` (bits of `2.5` as f32) |
| `arity2_ice.nv` | PASS | `[INTERNAL-PANIC] [E_CODEGEN_TYPE_UNKNOWN] call `k2`: 2 same-name free fns of arity 2 differ in return type and the checker resolved none; the result type is not guessed by name (#1390)` |
| `arity3_ice.nv` | PASS | the same diagnostic for arity 3 |
| `str_from_utf8_ice.nv` | PASS | `[INTERNAL-PANIC] [E_CODEGEN_TYPE_UNKNOWN] Path call return type unknown for method=from_utf8` |

## Why

- Overloads: `nv-coding-style.md` §22 asks for one name per same-task
  family (`g(f64)` / `g(f32)`), and the checker accepts it. Codegen then
  looks for the return type among the same-name candidates and refuses to
  choose when they differ and the checker has not annotated the call. With
  one parameter the call is annotated; with two or three it is not. Measured
  for `(f64, f64)` vs `(f32, f32)` and for `(f64, f64, f64)` vs `(int, int,
  int)`, so the parameter types do not matter, the arity does.
- `str.from_utf8`: a path call to a method the type does not have is not
  diagnosed at check; codegen reports the missing annotation instead of an
  unknown name.

Consequence for `fma`: the f32 entry point is named `fma32` until the
overload form works. The D498 amendment names `fma` for both widths.

## What closes the class

- Overloads: the checker resolves the call to one candidate and annotates
  its return type for every arity; codegen never guesses. Acceptance is a
  positive fixture with two three-argument overloads differing in the
  return type, plus a negative one for a genuinely ambiguous call.
- `str.from_utf8`: `nova check` reports an unknown method with the type and
  the method name, with a line-pinned `nova:expect` marker.
