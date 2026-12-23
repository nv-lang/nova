#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""scripts/tools/novac-shell-headers-test.py -- the header generator
(scripts/tools/novac-shell-headers.py) judged on SYNTHETIC pairs: a miniature
Nova side (an `export type X(*())` opaque record, D214 after Plan 134, with
its `extern "nova" fn` declarations) and a miniature C side (typedefs, the
struct, static-inline prototypes). No name of the std, no file of the tree:
the pairs are written here, the generator's `resource` is called in memory.

The class under test is the opaque record (`type X(*())`, a handle):
  factory  `X.new(v int) -> Self`  <->  `Nova_X* Nova_X_static_new(nova_int v)`
  method   `X @load() -> int`      <->  `nova_int Nova_X_method_load(const Nova_X* c)`
a method with one scalar argument carries `_<type>`; a ro method also passes
on a plain `Nova_X*` receiver (the handle's internals may change).

Every negative is a control pair with ONE mutation, and counts only while its
control is admitted: a mutation seen because nothing is admitted proves
nothing. The value-record class (`value priv { v <scalar> }`) is checked in
the same pairs: its rules do not move.

Usage (from the repository root): python3 -IB scripts/tools/novac-shell-headers-test.py
Exit: 0 every pair judged as declared; 1 at least one is not.
Nothing is written.
"""
import os
import runpy
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
tool = runpy.run_path(os.path.join(ROOT, "scripts", "tools", "novac-shell-headers.py"))
resource = tool["resource"]

HEADER = "rt/synthetic.h"
# The scalars through the headers' own typedefs; `nova_i32` is the narrow twin of `nova_int`.
TYPEDEFS = (
    "typedef intptr_t  nova_int;\n"
    "typedef int32_t   nova_i32;\n"
)
# An opaque handle is a pointer to an incomplete-enough struct; a second one is the foreign owner.
GADGET = "typedef struct { void* v; } Nova_Gadget;\n"
WIDGET = "typedef struct { void* v; } Nova_Widget;\n"
PAIR = "typedef struct { long a; long b; } Nova_Pair;\n"
VALUE = "typedef struct { nova_int v; } NovaValue_Gizmo;\n"

OPAQUE = 'export type Gadget(*())\n'
FACTORY = 'export extern "nova" fn Gadget.new(v int) -> Self\n'
LOAD = 'export extern "nova" fn Gadget @load() -> int\n'
VALUE_RECORD = "export type Gizmo value priv { v int }\n"

NEW = "Nova_Gadget_static_new"
LOAD_C = "Nova_Gadget_method_load"


def proto(ret, name, params):
    """A static-inline prototype, the shape the runtime headers carry."""
    return "static inline %s %s(%s) { return (%s)0; }\n" % (ret, name, params, ret)


def head(*parts):
    return "".join((TYPEDEFS, GADGET, WIDGET, PAIR) + parts)


def run(sync, header):
    return resource([(HEADER, header)], sync)


def one(name, sync, header, rows, closed=(), control=None):
    """One pair: exactly `rows` admitted, every text of `closed` on a CLOSED line."""
    return (name, sync, header, set(rows), tuple(closed), control)


FACTORY_HEAD = head(proto("Nova_Gadget*", NEW, "nova_int v"))
LOAD_HEAD = head(proto("nova_int", LOAD_C, "const Nova_Gadget* c"))

CASES = [
    # -- the opaque class: positives -------------------------------------------------
    one("O1 factory: a scalar by value, the handle back as a pointer", OPAQUE + FACTORY, FACTORY_HEAD, ["S " + NEW]),
    one("O2 ro method: const receiver, a scalar back", OPAQUE + LOAD, LOAD_HEAD, ["P " + LOAD_C]),
    one("O3 mut method with a scalar argument carries the suffix",
        OPAQUE + 'export extern "nova" fn Gadget mut @poke(v int)\n',
        head(proto("nova_unit", "Nova_Gadget_method_poke_int", "Nova_Gadget* c, nova_int v")),
        ["P Nova_Gadget_method_poke_int"]),
    one("O4 ro method on a plain pointer receiver is admitted",
        OPAQUE + 'export extern "nova" fn Gadget @size() -> int\n',
        head(proto("nova_int", "Nova_Gadget_method_size", "Nova_Gadget* c")),
        ["P Nova_Gadget_method_size"]),
    # -- the opaque class: foreign owners ---------------------------------------------
    one("N1 no opaque record behind the declaration: the prototype is another's",
        FACTORY, FACTORY_HEAD, [], control=0),
    one("N2 the factory returns another owner's handle", OPAQUE + FACTORY,
        head(proto("Nova_Widget*", NEW, "nova_int v")), [], [NEW], control=0),
    one("N3 the method's receiver is another owner's handle", OPAQUE + LOAD,
        head(proto("nova_int", LOAD_C, "const Nova_Widget* c")), [], [LOAD_C], control=1),
    # -- the opaque class: the factory's result ---------------------------------------
    one("N4 the factory returns the handle by value", OPAQUE + FACTORY,
        head(proto("Nova_Gadget", NEW, "nova_int v")), [], [NEW], control=0),
    one("N5 the factory returns a scalar", OPAQUE + FACTORY,
        head(proto("nova_int", NEW, "nova_int v")), [], [NEW], control=0),
    one("N6 the factory returns a double pointer", OPAQUE + FACTORY,
        head(proto("Nova_Gadget**", NEW, "nova_int v")), [], [NEW], control=0),
    # -- the opaque class: the receiver and the argument -----------------------------
    one("N7 the receiver goes by value", OPAQUE + LOAD,
        head(proto("nova_int", LOAD_C, "Nova_Gadget c")), [], [LOAD_C], control=1),
    one("N8 the receiver is a double pointer", OPAQUE + LOAD,
        head(proto("nova_int", LOAD_C, "Nova_Gadget** c")), [], [LOAD_C], control=1),
    one("N9 the argument goes by pointer", OPAQUE + FACTORY,
        head(proto("Nova_Gadget*", NEW, "nova_int* v")), [], [NEW], control=0),
    # -- the opaque class: widths -----------------------------------------------------
    one("N10 the argument is 32-bit on the C side, int on the Nova side", OPAQUE + FACTORY,
        head(proto("Nova_Gadget*", NEW, "nova_i32 v")), [], [NEW], control=0),
    one("N11 the result is 32-bit on the C side, int on the Nova side", OPAQUE + LOAD,
        head(proto("nova_i32", LOAD_C, "const Nova_Gadget* c")), [], [LOAD_C], control=1),
    one("N12 the argument is i32 on the Nova side, int-width on the C side",
        OPAQUE + 'export extern "nova" fn Gadget.new(v i32) -> Self\n', FACTORY_HEAD, [], [NEW], control=0),
    # -- the opaque class: a composite result ----------------------------------------
    one("N13 a method returns a composite by value",
        OPAQUE + 'export extern "nova" fn Gadget @pair() -> Pair\n',
        head(proto("Nova_Pair", "Nova_Gadget_method_pair", "const Nova_Gadget* c")),
        [], ["Gadget @pair()"], control=1),
    # -- the opaque class: an overload with an extra parameter ------------------------
    one("N14 an overload with an extra parameter, no suffix",
        OPAQUE + 'export extern "nova" fn Gadget @load(w int) -> int\n',
        head(proto("nova_int", LOAD_C, "const Nova_Gadget* c, nova_int w")),
        [], [LOAD_C], control=1),
    one("N15 two parameters", OPAQUE + 'export extern "nova" fn Gadget @load(a int, b int) -> int\n',
        head(proto("nova_int", LOAD_C, "const Nova_Gadget* c, nova_int a, nova_int b")),
        [], ["Gadget @load:"], control=1),
    # -- the value-record class: the former check stands ------------------------------
    one("V1 value record: by-value handle in a one-field struct is admitted",
        VALUE_RECORD + 'export extern "nova" fn Gizmo.new(v int) -> Self\n',
        head(VALUE + proto("NovaValue_Gizmo", "Nova_Gizmo_static_new", "nova_int v")),
        ["S Nova_Gizmo_static_new"]),
    one("V2 value record: the struct field is not of the declared width",
        "export type Gizmo value priv { v i32 }\n" + 'export extern "nova" fn Gizmo.new(v int) -> Self\n',
        head(VALUE + proto("NovaValue_Gizmo", "Nova_Gizmo_static_new", "nova_int v")),
        [], ["Nova_Gizmo_static_new"]),
    one("V3 value record: the factory does not return a pointer",
        VALUE_RECORD + 'export extern "nova" fn Gizmo.new(v int) -> Self\n',
        head(VALUE + proto("NovaValue_Gizmo*", "Nova_Gizmo_static_new", "nova_int v")),
        [], ["Nova_Gizmo_static_new"]),
    one("V4 value record: a ro receiver must be const",
        VALUE_RECORD + 'export extern "nova" fn Gizmo @load() -> int\n',
        head(VALUE + proto("nova_int", "Nova_Gizmo_method_load", "NovaValue_Gizmo* c")),
        [], ["Nova_Gizmo_method_load"]),
    # -- both classes in one pair: each by its own rule --------------------------------
    one("M1 both classes side by side",
        OPAQUE + FACTORY + VALUE_RECORD + 'export extern "nova" fn Gizmo.new(v int) -> Self\n',
        head(VALUE + proto("Nova_Gadget*", NEW, "nova_int v")
             + proto("NovaValue_Gizmo", "Nova_Gizmo_static_new", "nova_int v")),
        ["S " + NEW, "S Nova_Gizmo_static_new"]),
]


def main():
    passed, failed = {}, []
    for name, sync, header, want, closed, control in CASES:
        rows, shut = run(sync, header)
        ok = sorted(rows) == sorted(want) and all(any(s in l for l in shut) for s in closed)
        if control is not None and not passed.get(CASES[control][0]):
            ok, why = False, "no control: %r is not admitted" % CASES[control][0]
        else:
            why = "rows %r, want %r" % (rows, sorted(want))
        passed[name] = ok
        print("%s %s" % ("ok  " if ok else "FAIL", name))
        if not ok:
            failed.append(name)
            print("     %s" % why)
            for line in shut:
                print("     %s" % line)
    if failed:
        print("novac-shell-headers-test FAIL: %d of %d pairs; %s" % (len(failed), len(CASES), ", ".join(failed)))
        return 1
    print("novac-shell-headers-test ok: %d pairs" % len(CASES))
    return 0


if __name__ == "__main__":
    sys.exit(main())
