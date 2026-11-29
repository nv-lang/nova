# Carriers of the erased generic (rows 2055, 2062, 2063)

Three programs, each under fifteen lines. On Oracle 0.1.9 and on main
(Linux) `nova check` passes all three. Found by the stand that investigated
#2055 (2026-11-29). Build with `nova build <file>.nv --toolchain clang` in
a package of its own.

| file | row | what happens |
|---|---|---|
| `erased_map_crashes_2055.nv` | 2055 (the open part: no annotation) | `HashMap.new()` with no type arguments gets no type at all; the map behaves as empty, `JsonValue.Object` accepts it without a diagnostic and the program dies with SIGSEGV in `IndexMapIter.next` (`m = 0x0`) |
| `binding_from_call_erased_2062.nv` | 2062 | a call declared to return `HashMap[str, int]` (explicit turbofish inside) binds an erased map: prints `0` twice instead of `1` and `1` |
| `user_generic_turbofish_ccfail_2063.nv` | 2063 | a user generic record with an explicit turbofish, `Box[str].new("x")`, fails in C: `unknown type name 'Nova_Box'` |

The annotated form of the first carrier (`mut m HashMap[str, int] =
HashMap.new()`) is fixed by the #2055 landing (D72: the type arguments come
from the annotation); the fixture that guards it is
`spec_tests/conformance/standalone/generic_ctor_type_args_from_annotation.nv`.
