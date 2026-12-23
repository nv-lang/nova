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

The fourth class is the free runtime function (D282 `extern "nova" fn` in a
D29 module), checked on its own pairs -- a PRIVATE declaration is the control:
  free   `extern "nova" fn wake(scope int, slot int) -> ()`
                              <->  `nova_unit nova_fn_wake(nova_int scope_p, nova_int slot)`
  row    `F runtime.sync wake () int int`
every other class of the pair (`S`, `P`) must stand unchanged while an F
mutation shuts only its row.

The fifth class is a DESCRIPTOR METHOD handing back a PRIVATE named tuple
(L104, D425): the tuple's layout and the method's interface are proved
together on both sides, or neither row is written. Built from two
vocabularies, the second sharing no name with the first.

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
blank = tool["blank_comments"]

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


# -- the lock triple (M41): take / drop / cleanup -------------------------------------
# A lock handle `Latch` (the opaque X) and its guard `LatchGuard` (G), names
# chosen to be no std name. The whole set is proved or nothing is:
#   take     `Latch @seize() -> LatchGuard`       <->  `Nova_LatchGuard* Nova_Latch_method_seize(Nova_Latch* x)`
#   drop     `LatchGuard consume @release() -> ()`<->  `nova_unit Nova_LatchGuard_consume_release(Nova_LatchGuard* g)`
#   cleanup  `LatchGuard consume @cleanup(_outcome ScopeOutcome) -> ()`
#                                                <->  `nova_unit Nova_LatchGuard_consume_cleanup(Nova_LatchGuard* g, void* outcome)`
# `void*` is the runtime's own spelling of the erased ScopeOutcome (sync_primitives.h);
# the structs are the runtime's form: `struct <T>_s { ... }; typedef struct <T>_s <T>;`,
# the guard's one field `nova_int ptr`.
# Every L-mutation changes exactly ONE fragment of the control `L0` (its text is
# derived from the control's by `once`, which refuses a fragment seen twice), and
# must close the WHOLE set: not one of the three rows.

LATCH = "Latch"
GUARD = "LatchGuard"
TAKE = "seize"
DROP = "release"
TAKE_C = "Nova_%s_method_%s" % (LATCH, TAKE)
DROP_C = "Nova_%s_consume_%s" % (GUARD, DROP)
CLEANUP_C = "Nova_%s_consume_cleanup" % GUARD
# Sorted, as `resource` returns them.
LOCK_ROWS = ["P " + CLEANUP_C, "P " + DROP_C, "P " + TAKE_C]

LOCK_TYPES = (
    "export type %s(*())\n" % LATCH
    + "export type %s consume { ptr int }\n" % GUARD
)
TAKE_NOVA = 'export extern "nova" fn %s @%s() -> %s\n' % (LATCH, TAKE, GUARD)
DROP_NOVA = 'export extern "nova" fn %s consume @%s() -> ()\n' % (GUARD, DROP)
CLEANUP_NOVA = 'export extern "nova" fn %s consume @cleanup(_outcome ScopeOutcome) -> ()\n' % GUARD
LOCK_NOVA = LOCK_TYPES + TAKE_NOVA + DROP_NOVA + CLEANUP_NOVA

LATCH_TYPEDEF = (
    "struct Nova_%s_s { void* inner; };\n" % LATCH
    + "typedef struct Nova_%s_s Nova_%s;\n" % (LATCH, LATCH)
)
GUARD_TYPEDEF = (
    "struct Nova_%s_s { nova_int ptr; };\n" % GUARD
    + "typedef struct Nova_%s_s Nova_%s;\n" % (GUARD, GUARD)
)
TAKE_PROTO = proto("Nova_%s*" % GUARD, TAKE_C, "Nova_%s* x" % LATCH)
DROP_PROTO = proto("nova_unit", DROP_C, "Nova_%s* g" % GUARD)
CLEANUP_PROTO = proto("nova_unit", CLEANUP_C, "Nova_%s* g, void* outcome" % GUARD)


def lock_header():
    """The control's C side, built anew (a mutation gets its own copy)."""
    return head(LATCH_TYPEDEF, GUARD_TYPEDEF, TAKE_PROTO, DROP_PROTO, CLEANUP_PROTO)


def once(text, old, new):
    """`text` with its ONE `old` replaced by `new`; a fragment seen twice is a fault of the test."""
    assert text.count(old) == 1, "the fragment is not unique: %r" % old
    return text.replace(old, new)


EXCLUSIVE = "#define NOVA_D446_EXCLUSIVE_%s 1\n" % TAKE_C
LOCK_MODULE = "module test.sync\n" + LOCK_NOVA
CASES += [
    one("D446 exclusive ABI", LOCK_MODULE, lock_header() + EXCLUSIVE,
        LOCK_ROWS + ["G test.sync %s %s" % (TAKE_C, GUARD)]),
    one("D446 no marker", LOCK_MODULE, lock_header(), LOCK_ROWS),
    one("D446 duplicate marker", LOCK_MODULE, lock_header() + EXCLUSIVE * 2, LOCK_ROWS),
    one("D446 wrong operation", LOCK_MODULE, lock_header() + EXCLUSIVE.replace(TAKE_C, DROP_C), LOCK_ROWS),
    one("D446 missing cleanup", LOCK_MODULE, once(lock_header(), CLEANUP_PROTO, "") + EXCLUSIVE, []),
]


SHUT = ["CLOSED"]  # the report names what it closed
LOCK = len(CASES)
CASES += [
    one("L0 lock triple: a full set with names of its own is admitted", LOCK_NOVA, lock_header(), LOCK_ROWS),
    # -- the C side: the receiver and the types --------------------------------------
    one("L1 take's receiver is another owner's handle", LOCK_NOVA,
        once(lock_header(), "Nova_%s* x" % LATCH, "Nova_Widget* x"), [], SHUT, control=LOCK),
    one("L2 drop's receiver is the lock, not the guard", LOCK_NOVA,
        once(lock_header(), DROP_PROTO, proto("nova_unit", DROP_C, "Nova_%s* g" % LATCH)), [], SHUT, control=LOCK),
    one("L3 take returns another owner's handle", LOCK_NOVA,
        once(lock_header(), TAKE_PROTO, proto("Nova_Widget*", TAKE_C, "Nova_%s* x" % LATCH)), [], SHUT, control=LOCK),
    one("L4 take returns the guard by value (a compound return)", LOCK_NOVA,
        once(lock_header(), TAKE_PROTO, proto("Nova_%s" % GUARD, TAKE_C, "Nova_%s* x" % LATCH)), [], SHUT, control=LOCK),
    one("L5 the guard struct's field is a pointer, not nova_int", LOCK_NOVA,
        once(lock_header(), "{ nova_int ptr; }", "{ void* ptr; }"), [], SHUT, control=LOCK),
    one("L6 the guard struct's field is int64_t, not the headers' nova_int", LOCK_NOVA,
        once(lock_header(), "{ nova_int ptr; }", "{ int64_t ptr; }"), [], SHUT, control=LOCK),
    one("L7 the guard struct carries an extra field", LOCK_NOVA,
        once(lock_header(), "{ nova_int ptr; }", "{ nova_int ptr; nova_int tag; }"), [], SHUT, control=LOCK),
    one("L8 the guard struct is not in the header at all", LOCK_NOVA,
        once(lock_header(), GUARD_TYPEDEF, ""), [], SHUT, control=LOCK),
    one("L9 the lock's typedef is not in the header at all", LOCK_NOVA,
        once(lock_header(), LATCH_TYPEDEF, ""), [], SHUT, control=LOCK),
    # -- the C side: the parameters and the set --------------------------------------
    one("L10 drop takes an extra parameter", LOCK_NOVA,
        once(lock_header(), DROP_PROTO, proto("nova_unit", DROP_C, "Nova_%s* g, void* extra" % GUARD)), [], SHUT, control=LOCK),
    one("L11 cleanup has no outcome parameter", LOCK_NOVA,
        once(lock_header(), CLEANUP_PROTO, proto("nova_unit", CLEANUP_C, "Nova_%s* g" % GUARD)), [], SHUT, control=LOCK),
    one("L12 take's prototype is missing", LOCK_NOVA,
        once(lock_header(), TAKE_PROTO, ""), [], SHUT, control=LOCK),
    one("L13 drop's prototype is missing", LOCK_NOVA,
        once(lock_header(), DROP_PROTO, ""), [], SHUT, control=LOCK),
    one("L14 cleanup's prototype is missing", LOCK_NOVA,
        once(lock_header(), CLEANUP_PROTO, ""), [], SHUT, control=LOCK),
    one("L15 take's prototype is commented out", LOCK_NOVA,
        once(lock_header(), TAKE_PROTO, "/* " + TAKE_PROTO.strip() + " */\n"), [], SHUT, control=LOCK),
    one("L16 drop's prototype is commented out", LOCK_NOVA,
        once(lock_header(), DROP_PROTO, "/* " + DROP_PROTO.strip() + " */\n"), [], SHUT, control=LOCK),
    # -- the Nova side: the consume and the protocol ----------------------------------
    one("L17 drop is not consume", once(LOCK_NOVA, DROP_NOVA, DROP_NOVA.replace(" consume", "")),
        lock_header(), [], SHUT, control=LOCK),
    one("L18 the guard is a plain record, not consume",
        once(LOCK_NOVA, "export type %s consume { ptr int }" % GUARD,
             "export type %s value priv { ptr int }" % GUARD), lock_header(), [], SHUT, control=LOCK),
    one("L19 take is not declared", once(LOCK_NOVA, TAKE_NOVA, ""), lock_header(), [], control=LOCK),
    one("L20 drop is not declared", once(LOCK_NOVA, DROP_NOVA, ""), lock_header(), [], control=LOCK),
    one("L21 cleanup is not declared", once(LOCK_NOVA, CLEANUP_NOVA, ""), lock_header(), [], control=LOCK),
    one("L22 cleanup has no outcome parameter", once(LOCK_NOVA, "@cleanup(_outcome ScopeOutcome)", "@cleanup()"),
        lock_header(), [], SHUT, control=LOCK),
    one("L23 cleanup's outcome is an int, not ScopeOutcome", once(LOCK_NOVA, "_outcome ScopeOutcome", "_outcome int"),
        lock_header(), [], SHUT, control=LOCK),
    one("L24 the lock is not an opaque handle", once(LOCK_NOVA, "export type %s(*())" % LATCH,
        "export type %s value priv { v int }" % LATCH), lock_header(), [], SHUT, control=LOCK),
    # A form nobody has to name: no CLOSED is asked, only the whole set gone.
    one("L25 the owner's declaration stands inside a block comment", once(LOCK_NOVA, "export type %s(*())\n" % LATCH,
        "/* the handle\nexport type %s(*())\n*/\n" % LATCH), lock_header(), [], control=LOCK),
    one("L26 the owner's declaration is written twice", once(LOCK_NOVA, "export type %s(*())\n" % LATCH,
        "export type %s(*())\n" % LATCH * 2), lock_header(), [], control=LOCK),
    one("L27 take is not exported", once(LOCK_NOVA, TAKE_NOVA, TAKE_NOVA.replace("export ", "")),
        lock_header(), [], control=LOCK),
]


TOKEN = "export type Handle(region int, offset i32)\n"
BODY = "typedef struct { nova_int region; nova_i32 offset; } NovaTuple_Handle;\n"
CASES += [
    one("tuple layout", TOKEN, head(BODY), ["T NovaTuple_Handle"]),
    one("tuple width", TOKEN, head(BODY.replace("nova_i32", "nova_int")), []),
    one("tuple order", TOKEN, head(BODY.replace("nova_int region; nova_i32 offset;",
                                               "nova_i32 offset; nova_int region;")), []),
    one("tuple private", TOKEN.replace("export ", ""), head(BODY), []),
    one("tuple extra", TOKEN, head(BODY.replace("}", "nova_int extra; }")), []),
    one("tuple duplicate", TOKEN, head(BODY, BODY), []),
    one("tuple duplicate declaration", TOKEN * 2, head(BODY), []),
    one("tuple comment", TOKEN, head("/* " + BODY + " */"), []),
]


# -- the free runtime function (L104): a private declaration is the control --------
# `wake` crosses by two ints (a permutation of them is invisible on the C side
# alone, so `mark` -- i32 then int -- carries the order), `peek` returns a
# scalar, `release` writes no return at all.
MODULE = "module runtime.sync\n"
FREE_WAKE = 'extern "nova" fn wake(scope int, slot int) -> ()\n'
FREE_PEEK = 'export extern "nova" fn peek() -> int\n'
FREE_RELEASE = 'export extern "nova" fn release()\n'
FREE_MARK = 'export extern "nova" fn mark(kind i32, point int) -> ()\n'
FREE_ROW = "F runtime.sync wake () int int"
FREE_SHUT = ["free function"]
FREE_UNREAD = ["line ", "a free function this tool does not read"]
WAKE_PROTO = proto("nova_unit", "nova_fn_wake", "nova_int scope_p, nova_int slot")
MARK_PROTO = proto("nova_unit", "nova_fn_mark", "nova_i32 kind, nova_int point")

FREE_ALL = MODULE + FREE_WAKE + FREE_PEEK + FREE_RELEASE + FREE_MARK
FREE_HEAD = head(WAKE_PROTO, proto("nova_int", "nova_fn_peek", "void"),
                 proto("nova_unit", "nova_fn_release", "void"), MARK_PROTO)
FREE_ROWS = [FREE_ROW, "F runtime.sync peek int", "F runtime.sync release ()",
             "F runtime.sync mark () i32 int"]

FREE = len(CASES)
CASES += [
    one("F0 free private: two ints by value, nothing back", MODULE + FREE_WAKE, head(WAKE_PROTO), [FREE_ROW]),
    one("F1 free all four, private and exported, `()` written or not", FREE_ALL, FREE_HEAD, FREE_ROWS),
    one("F2 free beside the opened classes: every row by its own rule",
        OPAQUE + FACTORY + VALUE_RECORD + 'export extern "nova" fn Gizmo.new(v int) -> Self\n' + FREE_ALL,
        head(VALUE, proto("Nova_Gadget*", NEW, "nova_int v"),
             proto("NovaValue_Gizmo", "Nova_Gizmo_static_new", "nova_int v")) + FREE_HEAD[len(head()):],
        ["S " + NEW, "S Nova_Gizmo_static_new"] + FREE_ROWS),
    one("F3 an empty list: a module with no free function, no row and nothing closed",
        MODULE + OPAQUE.replace("\n", ""), head(), []),
    # -- the C side: types, order, arity, return ------------------------------------
    one("F4 the C side's first parameter is 32-bit", MODULE + FREE_WAKE,
        once(head(WAKE_PROTO), "nova_int scope_p", "nova_i32 scope_p"), [], FREE_SHUT, control=FREE),
    one("F5 the C side's second parameter is 32-bit", MODULE + FREE_WAKE,
        once(head(WAKE_PROTO), "nova_int slot", "uint64_t slot"), [], FREE_SHUT, control=FREE),
    one("F6 the C side returns a scalar for `()`", MODULE + FREE_WAKE,
        head(proto("nova_int", "nova_fn_wake", "nova_int scope_p, nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F7 the C side returns plain void, not nova_unit", MODULE + FREE_PEEK,
        head(proto("void", "nova_fn_peek", "void")), [], FREE_SHUT, control=FREE),
    one("F8 the C side returns nova_unit for a scalar", MODULE + FREE_PEEK,
        head(proto("nova_unit", "nova_fn_peek", "void")), [], FREE_SHUT, control=FREE),
    one("F9 the C side returns 32-bit for int", MODULE + FREE_PEEK,
        head(proto("nova_i32", "nova_fn_peek", "void")), [], FREE_SHUT, control=FREE),
    one("F10 the C side returns a pointer", MODULE + FREE_PEEK,
        head(proto("nova_int*", "nova_fn_peek", "void")), [], FREE_SHUT, control=FREE),
    one("F11 the C side takes a parameter by pointer", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int* scope_p, nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F12 the C side takes an extra parameter", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int scope_p, nova_int slot, nova_int extra")), [], FREE_SHUT, control=FREE),
    one("F13 the C side lacks a parameter", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int scope_p")), [], FREE_SHUT, control=FREE),
    one("F14 the C side takes nothing for a parameter", MODULE + FREE_PEEK,
        head(proto("nova_int", "nova_fn_peek", "nova_int v")), [], FREE_SHUT, control=FREE),
    one("F15 the C side swaps two parameters of different widths", MODULE + FREE_MARK,
        head(proto("nova_unit", "nova_fn_mark", "nova_int point, nova_i32 kind")), [], FREE_SHUT, control=FREE),
    one("F16 the C side has no prototype of the name", MODULE + FREE_WAKE, head(), [], FREE_SHUT, control=FREE),
    # The commented-out texts stand at column 0 INSIDE a block comment: what
    # shuts them is the blanking, not a `//` or `/*` before the text. `walk`
    # blanks a header BEFORE `resource` sees it; `run` hands a raw text, so
    # the pair does by hand what the walk does.
    one("F17 the C prototype is commented out", MODULE + FREE_WAKE,
        head(blank("/*\n" + WAKE_PROTO + "*/\n")), [], FREE_SHUT, control=FREE),
    one("F18 the C prototype is duplicated", MODULE + FREE_WAKE, head(WAKE_PROTO, WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F19 the C prototype is not static inline", MODULE + FREE_WAKE,
        head(once(WAKE_PROTO, "static inline ", "")), [], FREE_SHUT, control=FREE),
    one("F20 the C name is declared twice: the prototype and an extern", MODULE + FREE_WAKE,
        head(WAKE_PROTO, "extern nova_unit nova_fn_wake(nova_int a, nova_int b);\n"), [], FREE_SHUT, control=FREE),
    one("F21 the C name has a second definition", MODULE + FREE_WAKE,
        head(WAKE_PROTO, "static nova_unit nova_fn_wake(nova_int a) { return (nova_unit){0}; }\n"), [], FREE_SHUT, control=FREE),
    one("F22 the C name is the prototype's, the declaration's another", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake_other", "nova_int scope_p, nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F23 a CALL of the C name is not a second declaration", MODULE + FREE_WAKE,
        head(WAKE_PROTO, "static inline nova_int nova_fn_caller(void) { return nova_fn_wake(0, 0), 0; }\n"),
        [FREE_ROW]),
    # -- the Nova side: types, order, arity, return ---------------------------------
    one("F24 the declaration's parameter is i32, the C side int-width", once(FREE_WAKE, "scope int", "scope i32"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F25 the declaration returns int, the C side nova_unit", once(FREE_WAKE, "-> ()", "-> int"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F26 the declaration takes an extra parameter", once(FREE_WAKE, "slot int", "slot int, more int"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F27 the declaration lacks a parameter", once(FREE_WAKE, "scope int, slot int", "scope int"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F28 the declaration swaps two parameters of different widths", once(FREE_MARK, "kind i32, point int", "point int, kind i32"),
        head(MARK_PROTO), [], FREE_SHUT, control=FREE),
    one("F29 the declaration takes a pointer", once(FREE_WAKE, "scope int", "scope *()"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F30 the declaration takes a callback", once(FREE_WAKE, "slot int", "slot fn() -> bool"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F31 the declaration has a default", once(FREE_WAKE, "slot int", "slot int = 0"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F32 the declaration has a parameter attribute", once(FREE_WAKE, "slot int", "#realtime slot int"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    # Said, not skipped: a modifier before `extern` keeps the line from being read,
    # and the report names that line -- a row alone missing would be silence.
    one("F33 `unsafe` stands after the linkage", once(FREE_WAKE, "fn wake", "unsafe fn wake"),
        head(WAKE_PROTO), [], ["modifier `unsafe`"], control=FREE),
    one("F33a `unsafe` stands before `extern`", "unsafe " + FREE_WAKE,
        head(WAKE_PROTO), [], FREE_UNREAD, control=FREE),
    one("F33b an attribute stands before the declaration", "#realtime " + FREE_WAKE,
        head(WAKE_PROTO), [], FREE_UNREAD, control=FREE),
    one("F34 the declaration is generic", once(FREE_WAKE, "fn wake(", "fn wake[T]("),
        head(WAKE_PROTO), [], control=FREE),
    one("F35 the declaration returns a composite", once(FREE_WAKE, "-> ()", "-> Option[int]"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F36 the declaration has a body", once(FREE_WAKE, "-> ()\n", "-> () { }\n"),
        head(WAKE_PROTO), [], control=FREE),
    one("F37 the declaration carries a trailing comment", once(FREE_WAKE, "-> ()\n", "-> () // two ints\n"),
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    # (`//`: a line that BEGINS with it is blanked; the anchor alone would not shut it
    # were the text at column 0 after a line break -- F39 is that control.)
    one("F38 the declaration is commented out with //", MODULE + "// " + FREE_WAKE,
        head(WAKE_PROTO), [], control=FREE),
    one("F39 the declaration is commented out in a block", MODULE + "/*\n" + FREE_WAKE + "*/\n",
        head(WAKE_PROTO), [], control=FREE),
    one("F40 the declaration is written twice", MODULE + FREE_WAKE * 2, head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F41 the name is declared twice with different types",
        MODULE + FREE_WAKE + 'extern "nova" fn wake(scope i32, slot int) -> ()\n',
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F42 the source declares no module", FREE_WAKE, head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F43 the source declares two modules", MODULE + "module runtime.other\n" + FREE_WAKE,
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    one("F44 the row carries the source's module", "module my.doors\n" + FREE_WAKE, head(WAKE_PROTO),
        ["F my.doors wake () int int"]),
    one("F45 a method is not a free function", once(FREE_WAKE, "fn wake(", "fn Door @wake("),
        head(WAKE_PROTO), [], control=FREE),
    one("F46 a static is not a free function", once(FREE_WAKE, "fn wake(", "fn Door.wake("),
        head(WAKE_PROTO), [], control=FREE),
    one("F47 an extern C function is not a free runtime function", once(FREE_WAKE, '"nova"', '"C"'),
        head(WAKE_PROTO), [], control=FREE),
    one("F48 a plain fn is not a free runtime function", once(FREE_WAKE, 'extern "nova" ', ""),
        head(WAKE_PROTO), [], control=FREE),
    one("F49 the module line is commented out", "/* module runtime.sync */\n" + FREE_WAKE,
        head(WAKE_PROTO), [], FREE_SHUT, control=FREE),
    # An F mutation beside the opened classes: their rows stand, only F goes.
    one("F50 a wrong C width beside the opened classes shuts only the F row",
        OPAQUE + FACTORY + FREE_ALL, FACTORY_HEAD + FREE_HEAD[len(head()):].replace("nova_i32 kind", "nova_int kind"),
        ["S " + NEW] + [r for r in FREE_ROWS if " mark " not in r], FREE_SHUT, control=FREE + 2),
    # A long name and a long line are read in linear time (no nested quantifier).
    one("F51 a long name and a long prototype line",
        MODULE + 'extern "nova" fn %s() -> int\n' % ("w" * 5000),
        head(proto("nova_int", "nova_fn_" + "w" * 5000, "void")), ["F runtime.sync %s int" % ("w" * 5000)]),
    one("F52 a call broken over lines, the name at column 0, is not a declaration",
        MODULE + FREE_WAKE, head(WAKE_PROTO, "    return nova_int_lt(0,\n                     nova_fn_wake(0, 0)), 0; }\n"), [FREE_ROW]),
    one("F53 the C parameter has no name", MODULE + FREE_PEEK,
        head(proto("nova_int", "nova_fn_peek", "nova_int")), [], FREE_SHUT, control=FREE + 2),
    # -- the C side: a parameter or a return that only LOOKS scalar ------------------
    # An array parameter crosses as a pointer (C decays it): its last token reads
    # as the name and the rest as `nova_int` unless the tokens are judged whole.
    one("F54 the C parameter is an unsized array", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int scope_p[], nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F55 the C parameter is a sized array", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int scope_p[2], nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F56 the C parameter is a static array, spaced off from the name", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int scope_p [static 2], nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F57 the C parameter is qualified", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "const nova_int scope_p, nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F57b the qualifier stands after the type", MODULE + FREE_WAKE,
        head(proto("nova_unit", "nova_fn_wake", "nova_int const scope_p, nova_int slot")), [], FREE_SHUT, control=FREE),
    one("F58 the C return is an array", MODULE + FREE_PEEK,
        head(proto("nova_int[2]", "nova_fn_peek", "void")), [], FREE_SHUT, control=FREE + 2),
    # A twin declared under another form, its type on the line before: the name
    # stands at column 0, which is no proof that it is not a declaration.
    one("F59 the C name is declared twice, the second time on two lines", MODULE + FREE_WAKE,
        head(WAKE_PROTO, "extern nova_unit\n    nova_fn_wake(nova_int a, nova_int b);\n"), [], FREE_SHUT, control=FREE),
    # A mention of the name in a `//` comment shuts as well (conservative: too
    # closed, never too open).
    one("F60 the C name is mentioned in a // comment", MODULE + FREE_WAKE,
        head(WAKE_PROTO, "// nova_unit nova_fn_wake(nova_int a, nova_int b);\n"), [], FREE_SHUT, control=FREE),
]


# -- a descriptor method that hands back a PRIVATE named tuple (L104) ---------
# D425: a CAS returns the witness of a lost election as a named tuple
# `CasRawInt(ok bool, witness int)`; the descriptor `AtomicIntCell(*())` (D214)
# carries it through `@cmpxchg_sc(expected int, desired int, weak bool)`, the
# SeqCst door without enum arguments (sync_primitives.h). Both sides are
# proved or nothing is:
#   tuple   `type Deal(ok bool, witness int)`
#        <->  `typedef struct { nova_bool ok; nova_int witness; } NovaTuple_Deal;`
#   method  `extern "nova" fn Cell @trade_in(expected int, desired int, weak bool) -> Deal`
#        <->  `NovaTuple_Deal Nova_Cell_method_trade_in(Nova_Cell* c, nova_int expected, nova_int desired, nova_bool weak)`
#   rows    `P Nova_Cell_method_trade_in`, `T NovaTuple_Deal`
# The tuple is PRIVATE (no `export`) and read only whole: the same fields, the
# same types, the same order, once on each side. The method is a descriptor's:
# scalar parameters by value in the declared order, the tuple back by value.
# The pair is ONE proof: a mutation of EITHER side takes BOTH rows (a tuple
# nobody hands back proves no layout, a method with no proved tuple hands
# back nothing). Every case is the control `K0` with ONE mutation (`once`
# refuses a fragment seen twice), and counts only while `K0` is admitted.
# The whole class is built twice, from two vocabularies that share no name,
# no arity and no field types (`cas_vocab`): a rule keyed on `AtomicIntCell`,
# `cmpxchg` or `CasRawInt` closes the second set.

BOOL_TYPEDEF = "typedef bool     nova_bool;\n"
ORDER_TYPEDEF = "typedef struct { void* v; } Nova_MemOrdering;\n"


def other_width(c_ty):
    """A C scalar of the same kind but another width, through the headers' typedefs."""
    return {"nova_int": "nova_i32", "nova_i32": "nova_int", "nova_bool": "nova_int"}[c_ty]


def cas_vocab(control, tag, cell, method, tuple_, fields, params):
    """The L104 cases in one vocabulary. `fields` and `params` are
    [(name, Nova type, C type)]; the control's texts are built here and every
    mutation is a rewrite of them."""
    tdecl = "type %s(%s)\n" % (tuple_, ", ".join("%s %s" % (n, t) for n, t, _ in fields))
    cbody = "typedef struct { %s } NovaTuple_%s;\n" % (
        " ".join("%s %s;" % (c, n) for n, _, c in fields), tuple_)
    tstruct = "NovaTuple_" + tuple_
    symbol = "Nova_%s_method_%s" % (cell, method)
    crow, trow = "P " + symbol, "T " + tstruct
    cargs = ["%s %s" % (c, n) for n, _, c in params]
    twin = tuple_ + "Twin"
    twin_decl = "type %s(%s)\n" % (twin, ", ".join("%s %s" % (n, t) for n, t, _ in fields))

    def nova(owner=None, exported=False, mut=""):
        owner = owner or cell
        return '%sextern "nova" fn %s %s@%s(%s) -> %s\n' % (
            "export " if exported else "", owner, mut + " " if mut else "", method,
            ", ".join("%s %s" % (n, t) for n, t, _ in params), tuple_)

    def cproto(ps=None, ret=None, owner=None, name=None):
        return proto(ret or tstruct, "Nova_%s_method_%s" % (owner or cell, name or method),
                     ", ".join(ps if ps is not None else ["Nova_%s* c" % cell] + cargs))

    receiver = "Nova_%s* c" % cell
    SYNC = "export type %s(*())\n" % cell + tdecl + nova()
    HEAD = head(BOOL_TYPEDEF, cbody, cproto())
    PROTO = cproto()
    BOTH = [crow, trow]
    first, last = params[0][0], params[-1][0]
    tail = ", %s %s)" % (params[-1][0], params[-1][1])
    field = " %s %s;" % (fields[-1][2], fields[-1][0])
    extern = "extern %s %s(%s);\n" % (tstruct, symbol, ", ".join("nova_int a%d" % i for i in range(len(cargs) + 1)))

    def k(no, text, sync=SYNC, header=HEAD, rows=(), closed=SHUT, own=False):
        """A K case: `rows` exactly; a negative (no rows) must also say CLOSED on
        a report line. The control K0 names no control (it IS one)."""
        return one("%sK%d %s" % (tag, no, text), sync, header, list(rows),
                   closed if not rows else (), None if own else control)

    # Two descriptors handing back one tuple; the second's prototype stands in `HEAD2`.
    other = cell + "Twin"
    SYNC2 = SYNC + "export type %s(*())\n" % other + nova(other)
    HEAD2 = head(BOOL_TYPEDEF, cbody, PROTO, cproto(["Nova_%s* c" % other] + cargs, owner=other))
    crow2 = "P Nova_%s_method_%s" % (other, method)

    return [
        k(0, "%s @%s() -> %s: a private tuple whole on both sides, both rows" % (cell, method, tuple_), rows=BOTH, own=True),
        k(1, "the method is exported, the tuple stays private",
          once(SYNC, nova(), nova(exported=True)), rows=BOTH),
        k(2, "a ro method takes a const receiver too", header=once(HEAD, receiver, "const " + receiver), rows=BOTH),
        k(3, "a mut method takes a plain receiver", once(SYNC, nova(), nova(mut="mut")), rows=BOTH),
        k(4, "a mut method does not take a const receiver", once(SYNC, nova(), nova(mut="mut")),
          once(HEAD, receiver, "const " + receiver)),
        k(5, "the receiver is another owner's handle", header=once(HEAD, receiver, "Nova_Widget* c")),
        k(6, "the method has no receiver", header=once(HEAD, PROTO, cproto(cargs))),
        k(7, "the receiver goes by value", header=once(HEAD, receiver, "Nova_%s c" % cell)),
        k(8, "the receiver is a double pointer", header=once(HEAD, receiver, "Nova_%s** c" % cell)),
        # -- the C side: the return -------------------------------------------------------
        k(9, "the C side returns a struct of another name", header=once(HEAD, PROTO, cproto(ret="Nova_Pair"))),
        k(10, "the C side returns the tuple by pointer", header=once(HEAD, PROTO, cproto(ret=tstruct + "*"))),
        k(11, "the C side returns a double pointer", header=once(HEAD, PROTO, cproto(ret=tstruct + "**"))),
        k(12, "the C side returns a scalar", header=once(HEAD, PROTO, cproto(ret="nova_int"))),
        k(13, "the C side returns nova_unit", header=once(HEAD, PROTO, cproto(ret="nova_unit"))),
        # -- the C side: the parameters ----------------------------------------------------
        k(14, "the C side's first parameter is of another width",
          header=once(HEAD, cargs[0], cargs[0].replace(params[0][2], other_width(params[0][2]), 1))),
        k(15, "the C side swaps two parameters of different types",
          header=once(HEAD, "%s, %s" % tuple(cargs[-2:]), "%s, %s" % tuple(reversed(cargs[-2:])))),
        k(16, "the C side takes an extra parameter", header=once(HEAD, PROTO, cproto([receiver] + cargs + ["nova_int extra"]))),
        k(17, "the C side lacks a parameter", header=once(HEAD, PROTO, cproto([receiver] + cargs[:-1]))),
        k(18, "the C side takes a parameter by pointer",
          header=once(HEAD, cargs[0], cargs[0].replace(" " + first, "* " + first))),
        k(19, "the C parameter is an unsized array", header=once(HEAD, cargs[0], cargs[0] + "[]")),
        k(20, "the C parameter is a sized array", header=once(HEAD, cargs[0], cargs[0] + "[2]")),
        k(21, "the C parameter is a static array, spaced off from the name",
          header=once(HEAD, cargs[0], cargs[0] + " [static 2]")),
        k(22, "the C parameter is qualified", header=once(HEAD, cargs[0], "const " + cargs[0])),
        k(23, "the C parameter has no name", header=once(HEAD, ", " + cargs[0], ", " + params[0][2])),
        k(24, "the C prototype is missing", header=once(HEAD, PROTO, "")),
        # Blanked before `resource` sees it, as `walk` does (F17).
        k(25, "the C prototype is commented out", header=head(BOOL_TYPEDEF, cbody, blank("/*\n" + PROTO + "*/\n"))),
        k(26, "the C prototype is duplicated", header=once(HEAD, PROTO, PROTO * 2)),
        k(27, "the C name is declared twice: the prototype and an extern", header=once(HEAD, PROTO, PROTO + extern)),
        k(28, "the C prototype is not static inline",
          header=once(HEAD, "static inline " + tstruct + " " + symbol, tstruct + " " + symbol)),
        # The twin under another form, its type on the line before (F59).
        k(29, "the C name is declared twice, the second time on two lines",
          header=once(HEAD, PROTO, PROTO + "extern %s\n    %s(%s);\n" % (
              tstruct, symbol, ", ".join("nova_int a%d" % i for i in range(len(cargs) + 1))))),
        # -- the C side: the tuple ---------------------------------------------------------
        k(30, "the tuple's typedef is not in the header at all", header=once(HEAD, cbody, "")),
        k(31, "the tuple's fields stand in another order",
          header=once(HEAD, cbody, "typedef struct { %s } %s;\n" % (
              " ".join("%s %s;" % (c, n) for n, _, c in reversed(fields)), tstruct))),
        k(32, "the tuple carries an extra field",
          header=once(HEAD, cbody, cbody.replace(" } " + tstruct, "; nova_int extra; } " + tstruct))),
        k(33, "the tuple lacks a field", header=once(HEAD, cbody, cbody.replace(field, "", 1))),
        k(34, "the tuple's field is of another width",
          header=once(HEAD, cbody, cbody.replace(field, " %s %s;" % (other_width(fields[-1][2]), fields[-1][0]), 1))),
        k(35, "the tuple's field is of another type",
          header=once(HEAD, cbody, cbody.replace(" %s %s;" % (fields[0][2], fields[0][0]), " nova_int %s;" % fields[0][0], 1))),
        k(36, "the tuple's field is renamed",
          header=once(HEAD, cbody, cbody.replace(field, " %s renamed;" % fields[-1][2], 1))),
        k(37, "the tuple's typedef is written twice, the same", header=once(HEAD, cbody, cbody * 2)),
        k(38, "the tuple's typedef is written twice, the second with another body",
          header=once(HEAD, cbody, cbody + cbody.replace(" } " + tstruct, "; nova_int extra; } " + tstruct))),
        k(39, "the tuple's typedef is commented out",
          header=head(BOOL_TYPEDEF, blank("/*\n" + cbody + "*/\n"), PROTO)),
        k(40, "the tuple is spelled as a tagged struct, not an anonymous typedef",
          header=once(HEAD, cbody, "struct %s_s { %s};\ntypedef struct %s_s %s;\n" % (
              tstruct, " ".join("%s %s; " % (c, n) for n, _, c in fields), tstruct, tstruct))),
        k(41, "the tuple's typedef is under another name", header=once(HEAD, cbody, cbody.replace(tstruct, "NovaTuple_Other"))),
        # -- the Nova side: the tuple ------------------------------------------------------
        k(42, "the tuple is not declared", once(SYNC, tdecl, "")),
        k(43, "the tuple is declared twice", once(SYNC, tdecl, tdecl * 2)),
        k(44, "the tuple's fields stand in another order on the Nova side",
          once(SYNC, tdecl, "type %s(%s)\n" % (tuple_, ", ".join("%s %s" % (n, t) for n, t, _ in reversed(fields))))),
        k(45, "the tuple's field is of another type on the Nova side",
          once(SYNC, " %s %s" % (fields[-1][0], fields[-1][1]), " %s i32" % fields[-1][0]) if fields[-1][1] != "i32"
          else once(SYNC, " %s %s" % (fields[-1][0], fields[-1][1]), " %s int" % fields[-1][0])),
        k(46, "the tuple carries an extra field on the Nova side", once(SYNC, tdecl, tdecl.rstrip()[:-1] + ", extra int)\n")),
        k(47, "the tuple is generic", once(SYNC, "type %s(" % tuple_, "type %s[T](" % tuple_)),
        k(48, "the tuple's field is a composite",
          once(SYNC, " %s %s" % (fields[-1][0], fields[-1][1]), " %s Pair" % fields[-1][0])),
        k(49, "the tuple's field is a pointer",
          once(SYNC, " %s %s" % (fields[-1][0], fields[-1][1]), " %s *()" % fields[-1][0])),
        k(50, "the tuple is commented out", once(SYNC, tdecl, "/* " + tdecl.strip() + " */\n")),
        k(51, "the tuple is declared a value record",
          once(SYNC, tdecl, "type %s value priv { %s %s }\n" % (tuple_, fields[0][0], fields[0][1]))),
        k(52, "the method returns another declared tuple of the same fields, both in the headers",
          once(SYNC, tdecl, tdecl + twin_decl).replace("-> %s\n" % tuple_, "-> %s\n" % twin, 1),
          once(HEAD, cbody, cbody + cbody.replace(tstruct, "NovaTuple_" + twin))),
        # -- the Nova side: the method -----------------------------------------------------
        # Said by nobody: nothing declared is nothing to report (only the rows are asked).
        k(53, "the method is not declared", once(SYNC, nova(), ""), closed=()),
        k(54, "the method is declared twice", once(SYNC, nova(), nova() * 2)),
        k(55, "the method returns a scalar", once(SYNC, "-> %s\n" % tuple_, "-> int\n")),
        k(56, "the method returns nothing", once(SYNC, "-> %s\n" % tuple_, "-> ()\n")),
        k(57, "the method returns a pointer", once(SYNC, "-> %s\n" % tuple_, "-> *()\n")),
        k(58, "the method returns a tuple the C side does not hand back",
          once(SYNC, tdecl, tdecl + twin_decl).replace("-> %s\n" % tuple_, "-> %s\n" % twin, 1)),
        k(59, "the method's parameter is of another type",
          once(SYNC, "(%s %s" % (first, params[0][1]), "(%s %s" % (first, "int" if params[0][1] != "int" else "i32"))),
        k(60, "the method takes an extra parameter", once(SYNC, tail, tail[:-1] + ", extra int)")),
        k(61, "the method lacks a parameter", once(SYNC, tail, ")")),
        k(62, "the method takes a parameter by pointer", once(SYNC, "(%s %s" % (first, params[0][1]), "(%s *()" % first)),
        k(63, "the method's parameter has a default", once(SYNC, tail, tail[:-1] + " = 0)")),
        k(64, "the method's parameter carries an attribute", once(SYNC, "(%s %s" % (first, params[0][1]), "(#realtime %s %s" % (first, params[0][1]))),
        k(65, "the method is commented out", once(SYNC, nova(), "/* " + nova().strip() + " */\n"), closed=()),
        # An enum crosses by pointer: the ordered overload stays shut.
        k(66, "the method has an ordered parameter", once(SYNC, tail, tail[:-1] + ", ord MemOrdering)"),
          once(HEAD, PROTO, ORDER_TYPEDEF + cproto([receiver] + cargs + ["const Nova_MemOrdering* ord"]))),
        # -- the Nova side: the owner ------------------------------------------------------
        k(67, "the owner is a value record, not a descriptor",
          once(SYNC, "export type %s(*())\n" % cell, "export type %s value priv { v int }\n" % cell)),
        k(68, "the owner is not declared", once(SYNC, "export type %s(*())\n" % cell, ""), closed=()),
        k(69, "the owner is declared twice", once(SYNC, "export type %s(*())\n" % cell, "export type %s(*())\n" % cell * 2)),
        k(75, "missing final field terminator", header=once(HEAD, field, field[:-1])),
        k(70, "the owner is not exported", once(SYNC, "export type %s(*())" % cell, "type %s(*())" % cell), closed=()),
        # -- two on one tuple: each by its own proof -----------------------------------------
        k(71, "two descriptors hand back one tuple: both methods, the tuple once", SYNC2, HEAD2, BOTH + [crow2]),
        k(72, "a shut method beside an admitted one: only its own row goes", SYNC2,
          head(BOOL_TYPEDEF, cbody, PROTO, cproto(["Nova_%s* c" % other] + cargs, ret=tstruct + "*", owner=other)),
          BOTH),
        # -- the shape of the parameter list --------------------------------------------------
        k(73, "one scalar parameter: the symbol carries the suffix",
          SYNC + 'extern "nova" fn %s @peek(%s %s) -> %s\n' % (cell, first, params[0][1], tuple_),
          HEAD + proto(tstruct, "Nova_%s_method_peek_%s" % (cell, params[0][1]), "%s, %s" % (receiver, cargs[0])),
          BOTH + ["P Nova_%s_method_peek_%s" % (cell, params[0][1])]),
        k(74, "no parameter at all: the receiver alone",
          SYNC + 'extern "nova" fn %s @glance() -> %s\n' % (cell, tuple_),
          HEAD + proto(tstruct, "Nova_%s_method_glance" % cell, receiver),
          BOTH + ["P Nova_%s_method_glance" % cell]),
    ]


CASES += cas_vocab(len(CASES), "", "Cell", "trade_in", "Deal",
                   [("ok", "bool", "nova_bool"), ("witness", "int", "nova_int")],
                   [("expected", "int", "nova_int"), ("desired", "int", "nova_int"), ("weak", "bool", "nova_bool")])
# The same class under other names, another arity, another field count: the
# rule reads the proof, not a name.
CASES += cas_vocab(len(CASES), "renamed: ", "Tally9", "trade", "Ballot",
                   [("hit", "bool", "nova_bool"), ("seen", "i32", "nova_i32"), ("tag", "int", "nova_int")],
                   [("asked", "i32", "nova_i32"), ("mark", "bool", "nova_bool")])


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
