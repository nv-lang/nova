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

An integer-width proof is not needed for a pointer, and none is claimed:
what the two sides agree on is that a handle crosses as ONE pointer.
Closed for a descriptor as for a record: an ordered overload, `unsafe`,
a `consume`/guard, a parameter by pointer, a compound return.

WIDTHS are a table for the two proven integer targets (linux-x86_64,
windows-x86_64, MSVC ABI: integers in registers, a one-field integer struct
back in the register): every type the chain ends in must carry the table's
width on BOTH. Whatever is not derived is CLOSED -- no verdict from a
prototype's shape, from a name, or from a list: the ordered overloads
(MemOrdering crosses by pointer; the template holds no such call to read),
`cmpxchg` (a tuple), a method with a `mut` parameter, a differing integer
type (`AtomicI64.new(v i64)` against `nova_int`).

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


def nova_side(sync):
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
        if kind is None:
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


def resource(order, sync_text):
    """(rows, report lines): the admitted symbols and every closed declaration."""
    owners, fields, derived, closed = nova_side(sync_text)
    c = c_side(order)
    admitted, shut = judge(owners, fields, derived, c)
    rows = ["S %s" % s for s in admitted if "_static_" in s] + ["P %s" % s for s in admitted if "_static_" not in s]
    return sorted(rows), ["CLOSED %s" % l for l in closed + shut]


def render(rows):
    head = [
        "// Generated by scripts/tools/novac-shell-headers.py from shell.tpl.c, the headers it",
        "// includes and std/src/runtime/sync.nv. Do not edit: run the tool. Read by novac",
        "// src/emit_c/shell.nv at build time. A symbol stands here only where the Nova",
        "// declaration and the C prototype prove the same interface on linux-x86_64 and",
        "// windows-x86_64 (integers, a receiver by pointer, a scalar back).",
        "// S <symbol>: a static, no receiver. P <symbol>: pointer receiver.",
    ]
    return "\n".join(head + rows) + "\n"


def n_rows(text):
    """The symbol rows of a rendered file (its comment lines left out)."""
    return [l for l in text.split("\n") if l[:2] in ("S ", "P ")]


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
