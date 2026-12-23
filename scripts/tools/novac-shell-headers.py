#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""scripts/tools/novac-shell-headers.py -- the header-backed part of the novac
shell: a symbol is admitted only where a Nova declaration and a C prototype
of the runtime PROVE the same binary interface. Derived, never by hand.

WHY. novac/src/emit_c/shell.tpl.c is the oracle's emission of the probe and
the compile-time interop table is that text. A body the template only
INCLUDES is in every linked unit as well (`static inline` in nova_rt), and the
gate (check-novac-mangle-fixed-point.sh) counts those headers as the shell.
The shape of a C prototype alone is not enough (acceptance of i119: a C file
with a differing integer type compiled clean), so two sides must agree:

  the NOVA side  -- std/src/runtime/sync.nv: a `value priv { v <scalar> }`
                    record and its `extern "nova" fn` declarations (name,
                    mode, parameter names, types, return);
  the C side     -- the headers the template includes: the prototype, the
                    record's struct, every scalar down to its <stdint.h>
                    type.

A declaration is ADMITTED only when the C signature DERIVED from it is found
verbatim in the headers:
  symbol    `Nova_<T>_static_<m>`; a method `Nova_<T>_method_<m>`, plus `_<t>`
            for a method with one parameter, `t` the parameter's written type
            (the suffix read off the template: `store_int`, `fetch_add_int`);
  receiver  a method's is `NovaValue_<T>*`, `const` unless declared `mut`;
  types     int -> intptr_t, uint -> uintptr_t, bool -> bool, iN/uN -> the
            <stdint.h> type, all through the headers' own typedefs;
  return    the declared scalar, or `nova_unit` for none;
  record    `typedef struct { <C of v> v; } NovaValue_<T>;`, one field.

The second class is the opaque descriptor (D214, Plan 134 amend:
  `type X(*())` in spec/decisions/02-types.md; rejected.md has nothing
  against it), a type whose C-side layout Nova never names:

  NOVA side  -- `export type X(*())` and its `extern "nova" fn`
                declarations of the same three shapes;
  C side     -- the prototype ONLY: no struct is read (the outer shell is
                ro, the interior of the handle may change -- D214);
  symbol     the same names and suffixes as for a record;
  receiver   a method's is `Nova_X*`, `const` admitted for a method
                declared without `mut`, never for one declared `mut`
                (a mut method does not take a const pointer);
  return     `new(v scalar) -> Self` gives `Nova_X*`; a method gives the
                declared scalar or `nova_unit`;
  params     none or one scalar by value, `(void)` for none.

The third class is a LOCK AND ITS GUARD (M41): a take of a lock, the
release of what it handed back, and the scope-exit cleanup. They cross
TOGETHER or not at all -- a lone row of an incomplete group is never written:

  NOVA side  -- a descriptor X (`export type X(*())`) with a method
                `fn X [mut] @take() -> G`, no parameter;
                `export type G consume { ptr int }`, declared once;
                `export extern "nova" fn G consume @drop()`, no parameter,
                back `()` or nothing (drop: every such method, name free);
                `export extern "nova" fn G consume @cleanup(_ ScopeOutcome)
                -> ()` (cleanup: by protocol, the name fixed).
  C side     -- `static inline Nova_G* Nova_X_method_take(Nova_X* x)`,
                `struct Nova_G_s { nova_int ptr; }; typedef struct Nova_G_s
                Nova_G;` (as in sync_primitives.h), and
                `nova_unit Nova_G_consume_drop(Nova_G* g)`,
                `nova_unit Nova_G_consume_cleanup(Nova_G* g, void* outcome)`:
                the ScopeOutcome pointer is erased to `void*` HERE only.
Any mismatch on either side shuts the WHOLE group: a foreign receiver, a
wrong type, a missing `consume`, an extra parameter or field, a consume
method of G this tool does not read, a commented-out declaration.

The fourth class is a FREE RUNTIME FUNCTION (D282 `extern "nova" fn`, D29
module): no owner, its C twin by name --

  NOVA side  -- `module <m>` declared once in the source, and a free
                `[export] extern "nova" fn <name>([p <scalar>[, ...]])`
                `[-> <scalar> | ()]` on one line: private or exported alike;
  C side     -- exactly ONE declaration of `nova_fn_<name>` in the headers,
                the `static inline` prototype: `nova_unit` or the declared
                scalar back, the parameters by value in the declared order;
  row        `F <module> <name> <ret> [<param> ...]`, Nova type names, the
                return `()` when none or `-> ()` is written.
Closed: a method, a generic, `unsafe`, an attribute on a parameter, a
callback, a pointer, a default, a body, a trailing comment, a name declared
twice, a twin declared twice or under another form. A C parameter is read as
a scalar only when it is exactly `Type name` (an array parameter decays to a
pointer and is closed).

An integer-width proof is not needed for a pointer, and none is claimed:
what the two sides agree on is that a handle crosses as ONE pointer.
Closed for a descriptor as for a record: an ordered overload, `unsafe`,
a `consume`/guard, a parameter by pointer, a compound return of any other
shape (a `*()`, `Option[T]`, a generic).

The fifth class is a DESCRIPTOR METHOD WITH A NAMED TUPLE BACK (D425: the
CAS witness `type CasRawInt(ok bool, witness int)`; D214 descriptor). The
tuple crosses as the headers' own struct, so every field is proved too:

  NOVA side  -- `type G(f1 <scalar>, f2 <scalar>, ...)` (private or
                exported), declared once, at least two fields; and ONE
                `[export] extern "nova" fn X [mut] @m(p <scalar>, ...) -> G`,
                `X` a descriptor, `m` declared exactly once on it (no
                overload, ordered or not);
  C side     -- exactly ONE `typedef struct { ... } NovaTuple_G;` whose
                fields are the declared ones, in order, same names, same
                scalar and width; the prototype's return is that typedef;
  row        `P Nova_X_method_<m>[_<t>]` and `T NovaTuple_G`.
An exported tuple keeps its `T` on its own (the rule above); a PRIVATE one
is opened by its `T` only through a method proved here, never alone.
Closed: any of the above not met -- a tuple declared twice or not at all,
a struct defined twice or differing in a field, a parameter or return that
is not a plain scalar by value (`MemOrdering`, a pointer, an array, a
`mut` parameter, anything after the return), a receiver or a return type
the prototype spells otherwise.

WIDTHS are a table for the two proven integer targets (linux-x86_64,
windows-x86_64, MSVC ABI: integers in registers, a one-field integer struct
back in the register): every type the chain ends in must carry the table's
width on BOTH. Whatever is not derived is CLOSED -- no verdict from a
prototype's shape, from a name, or from a list: the ordered overloads
(MemOrdering crosses by pointer; the template holds no such call to read),
`cmpxchg` (ordered, a tuple through `MemOrdering` parameters), a method
with a `mut` parameter, a differing integer type (`AtomicI64.new(v i64)`
against `nova_int`).

The compiler reads no host file: the result is written to a committed
resource it embeds (novac/src/emit_c/shell_headers.txt).

Usage: novac-shell-headers.py --template TPL --include-root DIR --sync SYNC.nv --out FILE
       novac-shell-headers.py --template TPL --include-root DIR --sync SYNC.nv --check FILE
       novac-shell-headers.py --report     (prints every closed declaration and why)
Exit: 0 written / fresh; 1 stale (check); 2 bad call; 3 a header is missing.
Every declaration pattern is anchored to the END of its return type: a
compound one (`-> *()`, `-> Option[T]`, a tuple) is read WHOLE and then
closed, never matched by the prefix of a longer type.
Selftest: scripts/tools/selftest/test_novac_shell_headers.py
"""
import os
import re
import sys

# Bits of each <stdint.h>/bool type on the two proven integer targets.
WIDTHS = {
    "intptr_t": (64, 64), "uintptr_t": (64, 64), "bool": (8, 8),
    "int8_t": (8, 8), "int16_t": (16, 16), "int32_t": (32, 32), "int64_t": (64, 64),
    "uint8_t": (8, 8), "uint16_t": (16, 16), "uint32_t": (32, 32), "uint64_t": (64, 64),
}
# A scalar of the Nova declaration -> the C type the runtime promises it to be.
NOVA_SCALAR = {
    "int": "intptr_t", "uint": "uintptr_t", "bool": "bool",
    "i8": "int8_t", "i16": "int16_t", "i32": "int32_t", "i64": "int64_t",
    "u8": "uint8_t", "u16": "uint16_t", "u32": "uint32_t", "u64": "uint64_t",
}
UNIT = "nova_unit"
# The width a Nova scalar PROMISES on the same two targets (bits).
NOVA_WIDTH = {
    "int": (64, 64), "uint": (64, 64), "bool": (8, 8),
    "i8": (8, 8), "i16": (16, 16), "i32": (32, 32), "i64": (64, 64),
    "u8": (8, 8), "u16": (16, 16), "u32": (32, 32), "u64": (64, 64),
}


def same_scalar(c_ty, nova_ty, c):
    """Is the C type the scalar the declaration names -- the same <stdint.h>
    type AND the same width on both targets? Anything else is not proved."""
    under = underlying(c_ty, c)
    return under is not None and under == NOVA_SCALAR[nova_ty] and WIDTHS[under] == NOVA_WIDTH[nova_ty]
# Up to the closing parenthesis: the body may stand on the same line.
PROTOTYPE = re.compile(r"^static inline\s+([^;{}\n]+?)(?:\s+|(?<=\*))([A-Za-z_][A-Za-z0-9_]*)\s*\(([^();{}\n]*)\)")
TYPEDEF = re.compile(r"^typedef\s+([A-Za-z_][A-Za-z0-9_ ]*?)\s+([A-Za-z_][A-Za-z0-9_]*)\s*;", re.M)
ONE_FIELD = re.compile(r"typedef struct\s*\{\s*([A-Za-z_][A-Za-z0-9_]*)\s+([A-Za-z_][A-Za-z0-9_]*)\s*;\s*\}\s*([A-Za-z_][A-Za-z0-9_]*)\s*;", re.S)
NOVA_RECORD = re.compile(r'^export type (\w+) value priv \{ v (\w+) \}', re.M)
# An opaque descriptor: a newtype over `*()`, not generic (a `X[T](*())` is left unread).
NOVA_HANDLE = re.compile(r'^export type (\w+)\(\*\(\)\)', re.M)
# The return type runs to the end of the line (or the body's `{`): whatever
# stands there is taken whole, so a compound type is never read by its prefix.
# Both start a line: a commented-out copy, a line with one more modifier
# (`unsafe`, an attribute) is not a declaration this tool reads.
NOVA_STATIC = re.compile(r'^(?:export )?extern "nova" fn (\w+)\.(new\w*)\(([^)]*)\)[ \t]*->[ \t]*Self[ \t]*$', re.M)
NOVA_METHOD = re.compile(r'^(?:export )?extern "nova" fn (\w+) (mut )?@(\w+)\(([^)]*)\)(?:[ \t]*->([^\n{]*?))?[ \t]*(?=\n|\{|$)', re.M)
# Any `extern "nova" fn` line at all, read or not: what the two above leave is reported.
NOVA_EXTERN = re.compile(r'^(?:export )?extern "nova" (?:fn (\w+)|(\w+))', re.M)
# A free runtime function (the fourth class): the whole line is the
# declaration -- the name runs straight into `(` (a `Owner @m(`, `Owner.m(`
# is a method), the parameters hold no parenthesis of their own (a callback
# does), the return is read whole to the end of the line.
NOVA_FREE = re.compile(r'^(?:export )?extern "nova" fn (\w+)\(([^()]*)\)(?:[ \t]*->[ \t]*([^\n]*?))?[ \t]*$', re.M)
# Any free `extern "nova" fn` line at all, read or not.
NOVA_FREE_ANY = re.compile(r'^(?:export )?extern "nova" fn (\w+)\(', re.M)
# The same text anywhere on a line: what stands before `extern` (`unsafe`,
# an attribute) keeps the line from being read, and is said.
NOVA_FREE_OFF = re.compile(r'extern "nova" fn (\w+)\(')
# A free function's C parameter is exactly `Type name`: two plain words. An
# array (`nova_int p[]`, `p[2]`, `p [static 2]`) crosses as a POINTER, not by
# value; a qualifier or a second type word is not the declared scalar.
C_WORD = re.compile(r"[A-Za-z_]\w*")
# What the line BEFORE a name at column 0 may end in when that name is an
# argument of a call broken over lines; anything else there -- a type, `;`,
# `{`, `}`, nothing -- leaves a declaration `extern nova_unit\n nova_fn_x(..)`
# counted.
C_OPEN_LINE = re.compile(r"[(,+/ %<>=&|^?:!.]$")
# The module the source declares (D29).
NOVA_MODULE = re.compile(r"^module (\S+)[ \t]*$", re.M)
# A C token: a word, a `*`, or any one other character. A declaration of
# `nova_fn_<name>` is read token by token (linear in the line, never a
# nested quantifier): the name followed by `(`, and before it, on the same
# line, storage classes, qualifiers, a type or `*` only -- one token at least,
# and none of the words a CALL is introduced by (`return nova_fn_x();`).
C_TOKEN = re.compile(r"[A-Za-z_]\w*|\*|\S")
CALL_WORDS = frozenset(("return", "else", "case", "goto", "do", "sizeof"))

# A lock and its guard (the third class). The guard: an exported consume
# record of exactly one field `ptr int` (anything else does not match, and is
# then reported as such). The outcome type of a cleanup, by protocol.
NOVA_GUARD = re.compile(r'^export type (\w+) consume \{ ptr int \}', re.M)
NOVA_TYPE_DECL = re.compile(r'^(?:export )?type (\w+)', re.M)
NOVA_TAKE = re.compile(r'^export extern "nova" fn (\w+) (mut )?@(\w+)\(\)[ \t]*->[ \t]*(\w+)[ \t]*$', re.M)
# A consume method of a type: `(mut )?` is not a form read here, nor is a
# method that is not `@name(...)`; both are reported as unread.
NOVA_CONSUME = re.compile(r'^(export )?extern "nova" fn (\w+) consume @(\w+)\(([^)]*)\)(?:[ \t]*->[ \t]*([^\n{]*?))?[ \t]*(?=\n|\{|$)', re.M)
NOVA_CONSUME_ANY = re.compile(r'^(?:export )?extern "nova" fn (\w+) consume', re.M)
# The guard's C layout, spelled as sync_primitives.h does: a tagged struct of
# one field, then its typedef.
C_GUARD_STRUCT = re.compile(
    r"struct\s+(\w+)\s*\{\s*(\w+)\s+(\w+)\s*;\s*\}\s*;\s*typedef\s+struct\s+(\w+)\s+(\w+)\s*;")
# A tagged struct's body, whatever its typedef says.
C_TAGGED = re.compile(r"struct\s+(Nova_\w+_s)\s*\{[^{}]*\}\s*;")
# A definition of a C name: an anonymous typedef's close, or a tagged one.
C_DEFINED = re.compile(r"\}\s*(Nova_\w+)\s*;|struct\s+(\w+)\s*\{[^{}]*\}\s*;\s*typedef\s+struct\s+\w+\s+(Nova_\w+)\s*;")
# A named tuple: its declaration (one line, no nesting), and the anonymous
# header typedef that carries it.
NOVA_TUPLE = re.compile(r"^(export )?type (\w+)\(([^()\n]+)\)[ \t]*$", re.M)
C_TUPLE = re.compile(r"^typedef\s+struct\s*\{([^{}]*)\}\s*NovaTuple_(\w+)\s*;", re.M)
# Any method of a type, read or not, a leading modifier included: how many
# times a name is declared on its owner (an overload is declared twice).
NOVA_METHOD_ANY = re.compile(r'extern "nova" fn (\w+) (?:mut )?@(\w+)\(')


def blank_comments(text):
    """Block comments become spaces (a multi-line one included)."""
    return re.sub(r"/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)


def quoted_includes(text):
    out, in_comment = [], False
    for line in text.split("\n"):
        rest = line
        while rest:
            if in_comment:
                c = rest.find("*/")
                if c < 0:
                    break
                in_comment, rest = False, rest[c + 2:]
                continue
            inc, op = rest.find('#include "'), rest.find("/*")
            if op >= 0 and (inc < 0 or op < inc):
                in_comment, rest = True, rest[op + 2:]
                continue
            if inc >= 0:
                after = rest[inc + 10:]
                c = after.find('"')
                if c < 0:
                    break
                if c > 0:
                    out.append(after[:c])
                rest = after[c + 1:]
                continue
            break
    return out


def walk(template, root):
    """[(relative path, text with comments blanked)] of the includes closure."""
    seen, order, pending = set(), [], quoted_includes(open(template, encoding="utf-8", errors="replace").read())
    missing = []
    while pending:
        rel = pending.pop(0)
        if rel in seen:
            continue
        seen.add(rel)
        full = os.path.normpath(os.path.join(root, rel))
        if not os.path.isfile(full):
            missing.append(rel)
            continue
        text = blank_comments(open(full, encoding="utf-8", errors="replace").read())
        order.append((rel, text))
        for inc in quoted_includes(text):
            pending.append(os.path.normpath(os.path.join(os.path.dirname(rel), inc)).replace("\\", "/"))
    return order, missing


def c_side(order):
    """The runtime's facts: typedefs, one-field structs, and static-inline prototypes."""
    typedefs, structs, protos = {}, {}, {}
    conflicts = set()
    for _, text in order:
        for m in TYPEDEF.finditer(text):
            typedefs.setdefault(m.group(2), m.group(1).strip())
        for m in ONE_FIELD.finditer(text):
            structs.setdefault(m.group(3), (m.group(1), m.group(2)))
        for line in text.split("\n"):
            m = PROTOTYPE.match(line.strip())
            if m:
                name = m.group(2)
                signature = (m.group(1).strip(), m.group(3).strip())
                if protos.setdefault(name, signature) != signature:
                    conflicts.add(name)
    for name in conflicts:
        del protos[name]
    return typedefs, structs, protos


def underlying(ty, c):
    """A C type down to its <stdint.h>/bool type, or None when the chain leaves the table."""
    seen = set()
    while ty in c[0] and ty not in seen:
        seen.add(ty)
        ty = c[0][ty]
    return ty if ty in WIDTHS else None


def params_of(text):
    """`name Type` pairs, or None when a parameter is not a plain by-value one."""
    text = text.strip()
    if text == "":
        return []
    out = []
    for p in text.split(","):
        parts = p.split()
        if len(parts) != 2:
            return None
        out.append((parts[0], parts[1]))
    return out


def c_params(text):
    """The C types of a prototype's parameters (`Type name` each), or None when not plain.
    `(void)` is C's spelling of no parameter."""
    text = text.strip()
    if text in ("", "void"):
        return []
    out = []
    for p in text.split(","):
        parts = p.split()
        if len(parts) < 2:
            return None
        out.append(" ".join(parts[:-1]))
    return out


def free_c_params(text):
    """The C types of a free function's prototype, or None unless EVERY
    parameter is exactly `Type name` -- two plain words, the name a word.
    `(void)` is C's spelling of no parameter."""
    text = text.strip()
    if text in ("", "void"):
        return []
    out = []
    for p in text.split(","):
        parts = p.split()
        if len(parts) != 2 or not all(C_WORD.fullmatch(t) for t in parts):
            return None
        out.append(parts[0])
    return out


def nova_side(sync, taken=frozenset()):
    """(owners, fields, derived, closed): `owners` names each type of the two
    classes (`value priv` record, opaque descriptor), `fields` a record's
    scalar; `derived` is
    [(kind, symbol, receiver const, [param types], return, owner)] of the declarations
    that may be proved; `closed` the ones the shape rules shut."""
    fields = dict(NOVA_RECORD.findall(sync))
    handles = NOVA_HANDLE.findall(sync)
    owners = dict((t, "record") for t in fields)
    owners.update((t, "handle") for t in handles)
    derived, closed = [], []
    for owner, name, args in NOVA_STATIC.findall(sync):
        kind = owners.get(owner)
        if kind is None:
            continue
        ps = params_of(args)
        if ps is None or any(t not in NOVA_SCALAR for _, t in ps):
            closed.append("%s.%s(%s): a parameter is not a scalar by value" % (owner, name, args.strip()))
            continue
        if kind == "handle" and len(ps) > 1:
            closed.append("%s.%s: more than one parameter" % (owner, name))
            continue
        derived.append(("Nova_%s_static_%s" % (owner, name), None, [t for _, t in ps], "Self", owner, kind))
    for owner, mut, name, args, ret in NOVA_METHOD.findall(sync):
        kind = owners.get(owner)
        if kind is None or (owner, name) in taken:
            continue
        ps = params_of(args)
        if ps is None or any(t not in NOVA_SCALAR for _, t in ps) or (ret and ret.strip() not in NOVA_SCALAR):
            closed.append("%s @%s(%s): a parameter or the return is not a scalar by value" % (owner, name, args.strip()))
            continue
        if len(ps) > 1:
            closed.append("%s @%s: more than one parameter" % (owner, name))
            continue
        suffix = "" if not ps else "_" + ps[0][1]
        derived.append(("Nova_%s_method_%s%s" % (owner, name, suffix), not mut, [t for _, t in ps], ret.strip() or UNIT, owner, kind))
    # An `extern "nova" fn` of a known type that neither shape read whole: a
    # modifier this tool does not open (`unsafe`, ...). Said, not skipped.
    read = set(sync.count("\n", 0, m.start()) + 1 for r in (NOVA_STATIC, NOVA_METHOD) for m in r.finditer(sync))
    for m in NOVA_EXTERN.finditer(sync):
        owner, modifier = m.group(1), m.group(2)
        line = sync.count("\n", 0, m.start()) + 1
        if (modifier or owner in owners) and line not in read:
            closed.append("line %d (%s): a form this tool does not read" % (line, owner or "modifier `%s`" % modifier))
    return owners, fields, derived, closed


def judge(owners, fields, derived, c):
    """The admitted symbols, and the declarations the runtime does not prove."""
    typedefs, structs, protos = c
    admitted, closed = [], []
    for sym, ro, params, ret, owner, kind in derived:
        if sym not in protos:
            closed.append("%s: no such prototype in the headers" % sym)
            continue
        if kind == "record":
            struct = "NovaValue_%s" % owner
            body = structs.get(struct)
            if body is None or body[1] != "v" or not same_scalar(body[0], fields[owner], c):
                closed.append("%s: %s is not a one-field struct `v` of the declared type" % (sym, struct))
                continue
            receiver = ["const NovaValue_%s*" % owner] if ro else ["NovaValue_%s*" % owner]
            self_ty = "NovaValue_%s" % owner
        else:
            # An opaque descriptor: the pointer IS the value. No struct is
            # read; a reader may be handed a const pointer, a mut method not.
            # `receiver` lists every spelling of that ONE receiver slot.
            receiver = ["const Nova_%s*" % owner, "Nova_%s*" % owner] if ro else ["Nova_%s*" % owner]
            self_ty = "Nova_%s*" % owner
        cret, cparams = protos[sym]
        got_types = c_params(cparams)
        if got_types is None:
            closed.append("%s: the prototype's parameters are not plain ones" % sym)
            continue
        # A method's receiver slot (`receiver[0]` written in the report, every
        # spelling admitted by membership), none for a static, + the parameters.
        want = (receiver[:1] if ro is not None else []) + list(params)
        same = len(got_types) == len(want)
        if same:
            for g, w in zip(got_types, want):
                if "*" in w:
                    same = same and g in receiver
                else:
                    same = same and same_scalar(g, w, c)
        if not same:
            closed.append("%s: prototype `(%s)` differs from the declaration `(%s)`" % (sym, ", ".join(got_types), ", ".join(want)))
            continue
        cret = " ".join(cret.split())
        if ret == UNIT:
            ok = cret == UNIT
        elif ret == "Self":
            ok = cret == self_ty
        else:
            ok = "*" not in cret and same_scalar(cret, ret, c)
        if not ok:
            closed.append("%s: return `%s` differs from the declaration" % (sym, cret))
            continue
        admitted.append(sym)
    return admitted, closed


def blank_nova(text):
    """Block comments blanked, and a line that BEGINS with `//` (a commented-out
    declaration) with it: what stands in a comment is not declared."""
    return "\n".join("" if l.strip().startswith("//") else l
                     for l in blank_comments(text).split("\n"))


def c_defined_once(names, bodies, name, tagged):
    """Is the C name defined exactly once -- a lock as one anonymous typedef
    or one tagged pair, a guard as one tagged pair only -- and its tagged
    body `name_s` seen exactly as many times as that spelling has."""
    kinds = [k for k, _ in names.get(name, [])]
    body = bodies.get(name + "_s", 0)
    if tagged:
        return kinds == ["struct"] and body == 1
    return (kinds == ["anon"] and body == 0) or (kinds == ["struct"] and body == 1)


def lock_groups(order, sync, owners, c):
    """(rows, closed, taken) of the locks and their guards. `taken` is the set of
    (owner, method) read HERE and so not reported by the scalar path; a group
    that is not proved whole yields no row at all."""
    typedefs, structs, protos = c
    text = blank_nova(sync)
    guards = set(NOVA_GUARD.findall(text))
    decls = {}
    for t in NOVA_TYPE_DECL.findall(text):
        decls[t] = decls.get(t, 0) + 1
    # How many times a C name is DEFINED in the headers: an anonymous
    # `typedef struct { ... } NAME;` (a lock: its interior is not read) or
    # the runtime's tagged spelling of a guard. A name defined twice, under
    # two spellings included, is not proved. Both spellings are read with
    # the struct and its typedef on one line or on two.
    # Two counters, never one list: a tagged struct's BODY under its tag,
    # and a NAME's definition (an anonymous typedef's close, or a tagged
    # `struct T_s {...}; typedef struct T_s NAME;` pair).
    bodies, names = {}, {}
    for _, ctext in order:
        for m in C_TAGGED.finditer(ctext):
            bodies[m.group(1)] = bodies.get(m.group(1), 0) + 1
        for m in C_DEFINED.finditer(ctext):
            names.setdefault(m.group(1) or m.group(3), []).append(("struct" if m.group(2) else "anon", m.group(0)))
    consumes, read = {}, set()
    for m in NOVA_CONSUME.finditer(text):
        owner, name, args, ret = m.group(2), m.group(3), m.group(4), (m.group(5) or "").strip()
        read.add(text.count("\n", 0, m.start()) + 1)
        # An unread parameter list (a pointer, a default) is kept as None: the
        # guard is then reported, never iterated.
        consumes.setdefault(owner, []).append((bool(m.group(1)), name, params_of(args), ret))
    unread = {}
    for m in NOVA_CONSUME_ANY.finditer(text):
        if text.count("\n", 0, m.start()) + 1 not in read:
            unread.setdefault(m.group(1), []).append(m.group(0))
    rows, closed, taken, seen = [], [], set(), set()
    # D446 is a semantic contract of the runtime, never inferred from a
    # consume return alone. Require a single marker and the complete ABI group.
    exclusive = [symbol for _, header in order for symbol in
                 re.findall(r"^#define NOVA_D446_EXCLUSIVE_(\w+)[ \t]+1[ \t]*$", header, re.M)]
    modules = NOVA_MODULE.findall(blank_comments(sync))
    for owner, mut, name, guard in NOVA_TAKE.findall(text):
        if owners.get(owner) != "handle" or guard not in guards:
            continue
        # An ordered overload of the take, or a take written twice, is not read.
        if sum(1 for o, _, n, _, _ in NOVA_METHOD.findall(sync) if o == owner and n == name) != 1 \
                or (owner, name) in seen:
            continue
        seen.add((owner, name))
        taken.add((owner, name))
        take = "Nova_%s_method_%s" % (owner, name)
        own = consumes.get(guard, [])
        drops = sorted("Nova_%s_consume_%s" % (guard, n) for ex, n, _, _ in own if n != "cleanup")
        cleanup = "Nova_%s_consume_cleanup" % guard
        whole = ", ".join([take] + drops + [cleanup])
        gptr = "Nova_%s*" % guard
        if decls.get(owner) != 1:
            why = "`%s` is declared %s, not once" % (owner, "not" if owner not in decls else "more than once")
        elif decls.get(guard) != 1:
            why = "`%s` is declared %s, not once" % (guard, "not" if guard not in decls else "more than once")
        elif not c_defined_once(names, bodies, "Nova_%s" % guard, True):
            why = "Nova_%s is not defined once in the headers" % guard
        elif not c_defined_once(names, bodies, "Nova_%s" % owner, False):
            why = "Nova_%s is not defined once in the headers" % owner
        elif "Nova_%s" % guard in structs or typedefs.get("Nova_%s" % guard) not in (None, "struct Nova_%s_s" % guard):
            why = "Nova_%s is also defined in another spelling" % guard
        else:
            m = C_GUARD_STRUCT.fullmatch(names["Nova_%s" % guard][0][1])
            tag, fty, fname, ttag, tname = m.groups() if m else (None,) * 5
            same = tag == ttag == "Nova_%s_s" % guard and tname == "Nova_%s" % guard
            if not same or fname != "ptr" or not same_scalar(fty, "int", c):
                why = "Nova_%s is not `struct Nova_%s_s { nova_int ptr; }; typedef struct Nova_%s_s Nova_%s`" \
                      % ((guard,) * 4)
            elif not [1 for ex, n, _, _ in own if n != "cleanup"]:
                why = "%s declares no consume drop" % guard
            elif not [1 for ex, n, _, _ in own if n == "cleanup"]:
                why = "%s declares no consume `cleanup`" % guard
            elif unread.get(guard):
                why = "%s: a consume method this tool does not read: `%s`" % (guard, unread[guard][0])
            elif len(set(n for _, n, _, _ in own)) != len(own):
                why = "%s: a consume method is declared twice" % guard
            else:
                why = None
                # Every consume method of the guard is a drop or the cleanup,
                # each exported and back `()`, the outcome erased in the C alone.
                for ex, n, ps, ret in own:
                    if not ex or ps is None or ret not in ("", "()"):
                        why = "%s @%s: a consume method that is neither a drop nor the cleanup" % (guard, n)
                    elif n == "cleanup" and [t for _, t in ps] != ["ScopeOutcome"]:
                        why = "%s @cleanup is not `consume @cleanup(_ ScopeOutcome) -> ()`" % guard
                    elif n != "cleanup" and ps != []:
                        why = "%s @%s: a drop with a parameter" % (guard, n)
                    if why:
                        break
        if why is None:
            # A reader's pointer may be const, a mut take's not; a guard is
            # handed over by a plain pointer (it is consumed), never a const one.
            receiver = [["const Nova_%s*" % owner], ["Nova_%s*" % owner]] if not mut else [["Nova_%s*" % owner]]
            want = [(take, gptr, receiver)] + [(d, UNIT, [[gptr]]) for d in drops] + [(cleanup, UNIT, [[gptr, "void*"]])]
            for sym, cret_want, params_want in want:
                if sym not in protos:
                    why = "%s: no such prototype in the headers" % sym
                    break
                cret, cparams = protos[sym]
                got = c_params(cparams)
                if got is None or " ".join(cret.split()) != cret_want or got not in params_want:
                    why = "%s: prototype `(%s) -> %s` differs from the declaration" % (
                        sym, cparams.strip(), " ".join(cret.split()))
                    break
        if why is None:
            rows += ["P %s" % s for s in [take] + drops + [cleanup]]
            if len(modules) == 1 and exclusive.count(take) == 1:
                rows.append("G %s %s %s" % (modules[0], take, guard))
        else:
            closed.append("%s @%s() -> %s: %s; the WHOLE group is shut (%s)" % (owner, name, guard, why, whole))
    return rows, closed, taken


def free_functions(order, sync_text, c):
    """(rows, closed) of the free runtime functions: an `F` row only where the
    declaration and its one `nova_fn_<name>` twin prove the same interface."""
    text = blank_nova(sync_text)
    modules = NOVA_MODULE.findall(blank_comments(sync_text))
    # How many times each `nova_fn_*` is DECLARED in the headers, wherever. A
    # name at column 0 is one too unless the line before it leaves a call
    # open (an argument of a call broken over lines): a twin declared under
    # another form, its type on the line before, is counted, not excused.
    declared = {}
    for _, ctext in order:
        before = ""
        for line in ctext.split("\n"):
            tokens = list(C_TOKEN.finditer(line))
            for i, m in enumerate(tokens):
                if not m.group(0).startswith("nova_fn_") or not line[m.end():].lstrip(" \t").startswith("("):
                    continue
                if i > 0:
                    if CALL_WORDS.intersection(t.group(0) for t in tokens[:i]):
                        continue
                elif C_OPEN_LINE.search(before):
                    continue
                declared[m.group(0)] = declared.get(m.group(0), 0) + 1
            before = line.rstrip()
    names = NOVA_FREE_ANY.findall(text)
    rows, closed, read = [], [], set()
    for m in NOVA_FREE.finditer(text):
        name, args, ret = m.group(1), m.group(2), (m.group(3) or "").strip()
        read.add(text.count("\n", 0, m.start()) + 1)
        ps = params_of(args)
        if ps is None or any(t not in NOVA_SCALAR for _, t in ps) or (ret and ret not in NOVA_SCALAR and ret != "()"):
            closed.append("free function %s(%s)%s: a parameter or the return is not a scalar by value" % (
                name, args.strip(), " -> " + ret if ret else ""))
            continue
        why = None
        if len(modules) != 1:
            why = "the source declares `module` %s, not once" % ("more than once" if modules else "not")
        elif names.count(name) != 1:
            why = "`%s` is declared more than once" % name
        else:
            sym = "nova_fn_" + name
            unit = ret in ("", "()")
            want = [t for _, t in ps]
            if sym not in c[2]:
                why = "%s: no such prototype in the headers" % sym
            elif declared.get(sym) != 1:
                why = "%s is declared %s, not once" % (sym, "not at the start of a line" if sym not in declared else "more than once")
            else:
                cret, cparams = c[2][sym]
                got = free_c_params(cparams)
                if got is None:
                    why = "%s: the prototype's parameters are not plain `Type name` by value" % sym
                elif len(got) != len(want) or not all(same_scalar(g, w, c) for g, w in zip(got, want)):
                    why = "%s: prototype `(%s)` differs from the declaration `(%s)`" % (
                        sym, ", ".join(got), ", ".join(want))
                else:
                    cret = " ".join(cret.split())
                    if unit:
                        if cret != UNIT:
                            why = "%s: return `%s` differs from the declaration `()`" % (sym, cret)
                    elif "*" in cret or not same_scalar(cret, ret, c):
                        why = "%s: return `%s` differs from the declaration `%s`" % (sym, cret, ret)
            if why is None:
                rows.append("F %s %s %s" % (modules[0], name, " ".join(["()" if unit else ret] + want)))
        if why:
            closed.append("free function %s(%s)%s: %s" % (
                name, args.strip(), " -> " + ret if ret else "", why))
    # Said, not skipped: a free declaration this tool did not read, at column 0
    # or behind a modifier (`unsafe`, an attribute), once per line.
    said = set()
    for r in (NOVA_FREE_ANY, NOVA_FREE_OFF):
        for m in r.finditer(text):
            line = text.count("\n", 0, m.start()) + 1
            if line not in read and line not in said:
                said.add(line)
                closed.append("line %d (%s): a free function this tool does not read" % (line, m.group(1)))
    return rows, closed


def c_defined(order, name):
    """How many times the headers DEFINE the C name: an anonymous typedef's
    close (`} NAME;`) or a tagged one's typedef (`typedef struct T NAME;`)."""
    n = 0
    for _, text in order:
        n += len(re.findall(r"(?:\}\s*|\bstruct\s+\w+\s+)" + re.escape(name) + r"\s*;", text))
    return n


def c_declared(order, name):
    """How many lines of the headers open a prototype of the C name: the
    name as a whole word, then `(`. A line with the name and no parenthesis
    (a call, a variable) is not a declaration; a second spelling is counted."""
    n = 0
    for _, text in order:
        n += len(re.findall(r"(?<!\w)" + re.escape(name) + r"\s*\(", text))
    return n


def plain_c_params(text, receiver=None):
    """The C types of a prototype's parameters, or None unless EVERY one is
    exactly `Type name`: two words, the name an identifier, the type one
    too or exactly `word*` (a pointer is returned as written, so the caller
    shuts it unless the slot is the receiver's); an array (`T a[2]`,
    `T a[]`), a qualifier (`T* const x`), two stars or a default is not
    plain. `(void)` is C's spelling of no parameter. The FIRST parameter is
    the receiver's slot when `receiver` names its type (`Nova_X`): there,
    and there only, a leading `const` is read (`const Nova_X* c`); the type
    goes back normalised, `const Nova_X*` or `Nova_X*`."""
    text = text.strip()
    if text in ("", "void"):
        return []
    out = []
    for p in text.split(","):
        parts = p.split()
        if receiver is not None and not out and len(parts) == 3 and parts[0] == "const":
            parts = parts[1:]
            const = True
        else:
            const = False
        if len(parts) != 2 or not C_WORD.fullmatch(parts[1]):
            return None
        ty = parts[0][:-1] if parts[0].endswith("*") else parts[0]
        if not C_WORD.fullmatch(ty):
            return None
        out.append(("const " if const else "") + parts[0])
    return out


def nova_tuples(order, sync, c):
    """{name: (exported, [(field, Nova type), ...] or None)} of every named
    tuple the source declares ONCE. The list is what ONE header typedef
    `NovaTuple_<name>` carries -- the declared fields, in order, same names,
    same scalar and width, two at least; None when the headers do not prove
    that (no such typedef, one defined twice or in another spelling, a field
    differing)."""
    bodies = {}
    for _, text in order:
        for fields, name in C_TUPLE.findall(blank_comments(text)):
            bodies.setdefault(name, []).append(fields)
    source = blank_nova(sync)
    names = re.findall(r"^(?:export )?type (\w+)\b", source, re.M)
    out = {}
    for exported, name, params in NOVA_TUPLE.findall(source):
        if names.count(name) != 1:
            continue
        actual = bodies.get(name, [])
        expected = [p.split() for p in params.split(",")]
        fields = None
        if len(actual) == 1 and actual[0].strip().endswith(";") and c_defined(order, "NovaTuple_" + name) == 1:
            got = [f.split() for f in actual[0].strip()[:-1].split(";")]
            if len(got) == len(expected) and len(got) >= 2 and all(
                    len(a) == len(e) == 2 and a[1] == e[0] and e[1] in NOVA_SCALAR
                    and all(C_WORD.fullmatch(w) for w in a) and same_scalar(a[0], e[1], c)
                    for a, e in zip(got, expected)):
                fields = True
        out[name] = (bool(exported), fields)
    return out


def tuple_methods(order, sync, owners, c, taken, tuples):
    """(rows, closed, taken) of the descriptor methods with a named tuple
    back: a `P` row only where the declaration and its one prototype prove
    the same interface, the tuple's own struct included. `taken` is the set
    of (owner, method) judged HERE; `opened` the tuples a proved row hands
    back (a private one gets its `T` only so)."""
    text = blank_nova(sync)
    declared = {}
    for key in NOVA_METHOD_ANY.findall(text):
        declared[key] = declared.get(key, 0) + 1
    # How many times each type is declared: a descriptor written twice
    # (`export type Cell(*())` repeated) is not ONE owner of its methods.
    types = NOVA_TYPE_DECL.findall(text)
    rows, closed, used, seen = [], [], set(), set()
    for owner, mut, name, args, ret in NOVA_METHOD.findall(text):
        ret = ret.strip()
        key = (owner, name)
        if owners.get(owner) != "handle" or key in taken or not ret or ret in NOVA_SCALAR:
            continue
        ps = params_of(args)
        # The suffix of a one-parameter method, as for a scalar method.
        suffix = "_" + ps[0][1] if ps and len(ps) == 1 else ""
        sym = "Nova_%s_method_%s%s" % (owner, name, suffix)
        if key in seen:
            continue
        seen.add(key)
        # A reader's pointer may be const, a mut method's not.
        receiver = ["const Nova_%s*" % owner, "Nova_%s*" % owner] if not mut else ["Nova_%s*" % owner]
        why = None
        if not C_WORD.fullmatch(ret):
            why = "the return `%s` is neither a scalar nor a named tuple" % ret
        elif ps is None or any(t not in NOVA_SCALAR for _, t in ps):
            why = "a parameter is not a scalar by value"
        elif types.count(owner) != 1:
            why = "`%s` is declared %d times, not once" % (owner, types.count(owner))
        elif declared.get(key) != 1:
            why = "`@%s` is declared %d times on `%s`, not once" % (name, declared.get(key, 0), owner)
        elif ret not in tuples:
            why = "`%s` is not a named tuple declared once" % ret
        elif tuples[ret][1] is None:
            why = "NovaTuple_%s is not one typedef of the declared fields, in order" % ret
        elif sym not in c[2]:
            why = "%s: no such prototype in the headers" % sym
        elif c_declared(order, sym) != 1:
            why = "%s is declared %d times in the headers, not once" % (sym, c_declared(order, sym))
        else:
            cret, cparams = c[2][sym]
            got = plain_c_params(cparams, owner)
            want = [t for _, t in ps]
            if got is None:
                why = "%s: the prototype's parameters are not plain ones" % sym
            elif len(got) != len(want) + 1 or got[0] not in receiver or not all(
                    same_scalar(g, w, c) for g, w in zip(got[1:], want)):
                why = "%s: prototype `(%s)` differs from the declaration `(%s)`" % (
                    sym, ", ".join(got), ", ".join(receiver + want))
            elif " ".join(cret.split()) != "NovaTuple_" + ret:
                why = "%s: return `%s` is not `NovaTuple_%s`" % (sym, " ".join(cret.split()), ret)
        if why:
            closed.append("%s @%s(%s) -> %s: %s" % (owner, name, args.strip(), ret, why))
        else:
            rows.append("P %s" % sym)
            used.add(ret)
    return rows, closed, seen, used


def resource(order, sync_text):
    """(rows, report lines): the admitted symbols and every closed declaration."""
    c = c_side(order)
    # The handles are read off the comment-free text: a `type X(*())` that
    # stands in a comment declares nothing.
    handles = NOVA_HANDLE.findall(blank_nova(sync_text))
    handle_owners = dict((t, "handle") for t in handles)
    locked, lock_shut, taken = lock_groups(order, sync_text, handle_owners, c)
    tuples = nova_tuples(order, sync_text, c)
    tupled, tuple_shut, tuple_taken, opened = tuple_methods(order, sync_text, handle_owners, c, taken, tuples)
    owners, fields, derived, closed = nova_side(sync_text, taken | tuple_taken)
    admitted, shut = judge(owners, fields, derived, c)
    rows = ["S %s" % s for s in admitted if "_static_" in s] + ["P %s" % s for s in admitted if "_static_" not in s]
    free, free_shut = free_functions(order, sync_text, c)
    # An exported tuple stands on its own; a private one only behind a
    # method proved to hand it back.
    layouts = ["T NovaTuple_%s" % n for n, (exported, proved) in tuples.items() if exported and proved is not None]
    layouts += ["T NovaTuple_%s" % n for n in opened if not tuples[n][0]]
    return sorted(rows + locked + tupled + free + layouts), \
        ["CLOSED %s" % l for l in closed + shut + lock_shut + tuple_shut + free_shut]


def render(rows):
    head = [
        "// Generated by scripts/tools/novac-shell-headers.py from shell.tpl.c, the headers it",
        "// includes and std/src/runtime/sync.nv. Do not edit: run the tool. Read by novac",
        "// src/emit_c/shell.nv at build time. A symbol stands here only where the Nova",
        "// declaration and the C prototype prove the same interface on linux-x86_64 and",
        "// windows-x86_64 (integers, a receiver by pointer, a scalar back).",
        "// S <symbol>: a static, no receiver. P <symbol>: pointer receiver.",
        "// T <type>: a complete named tuple layout supplied by the headers. A private",
        "// tuple stands here only behind a P method proved to hand it back.",
        "// F <module> <name> <ret> [<param> ...]: a free runtime function, Nova type names, its",
        "// one static inline nova_fn_<name> twin in the headers (private or exported alike).",
        "// G <module> <symbol> <guard>: D446 exclusive acquisition with a complete ABI group.",
        "// A lock's take, its guard's drops and cleanup stand together or not at all.",
    ]
    return "\n".join(head + rows) + "\n"


def n_rows(text):
    """The symbol rows of a rendered file (its comment lines left out)."""
    return [l for l in text.split("\n") if l[:2] in ("S ", "P ", "T ", "F ", "G ")]


def main(argv):
    a = argv[1:]
    report = "--report" in a
    a = [x for x in a if x != "--report"]
    if len(a) != 8 or a[0] != "--template" or a[2] != "--include-root" or a[4] != "--sync" or a[6] not in ("--out", "--check"):
        print("usage: novac-shell-headers.py --template TPL --include-root DIR --sync SYNC.nv (--out FILE | --check FILE) [--report]", file=sys.stderr)
        return 2
    order, missing = walk(a[1], a[3])
    if missing:
        print("novac-shell-headers: missing headers: %s" % ", ".join(missing), file=sys.stderr)
        return 3
    rows, shut = resource(order, open(a[5], encoding="utf-8", errors="replace").read())
    if report:
        print("\n".join(shut))
    want = render(rows)
    if a[6] == "--out":
        with open(a[7], "w", encoding="utf-8", newline="\n") as f:
            f.write(want)
        print("novac-shell-headers: wrote %d symbols from %d headers; %d declarations closed" % (len(rows), len(order), len(shut)))
        return 0
    have = open(a[7], encoding="utf-8").read() if os.path.isfile(a[7]) else ""
    if have != want:
        print("novac-shell-headers: %s is stale; run the tool" % a[7], file=sys.stderr)
        return 1
    print("novac-shell-headers ok: %d symbols from %d headers; %d declarations closed" % (len(rows), len(order), len(shut)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
