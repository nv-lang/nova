#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""scripts/tools/selftest/test_novac_shell_headers.py -- the generator admits a
symbol only where BOTH sides prove it: every mutation of the Nova declaration,
of the C header, or of the width table must change the resource.

Runs on the live tree, mutates only in memory. Nothing is written.
Usage: test_novac_shell_headers.py <repository root>
Exit: 0 all mutations seen; 1 a mutation changed nothing (the judge is blind to it).
"""
import importlib.util
import os
import sys


def load(root):
    tool = os.path.join(root, "scripts/tools/novac-shell-headers.py")
    spec = importlib.util.spec_from_file_location("nsh", tool)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def main(root):
    mod = load(root)
    order, missing = mod.walk(os.path.join(root, "novac/src/emit_c/shell.tpl.c"), os.path.join(root, "compiler-codegen"))
    assert not missing, missing
    sync = open(os.path.join(root, "std/src/runtime/sync.nv"), encoding="utf-8").read()
    base = set(mod.resource(order, sync)[0])
    results = []

    def check(name, rows, gone):
        """The rule: the resource is not what it was, and `gone` left it."""
        results.append((name, rows != sorted(base) and gone not in rows))

    def nova(name, old, new, gone):
        """A mutation of the NOVA side; the C side stays as it is."""
        assert old in sync, "the declaration the mutation rewrites is gone: %s" % old
        check(name, mod.resource(order, sync.replace(old, new, 1))[0], gone)

    def c(name, rel, old, new, gone):
        """A mutation of the C side; the Nova side stays as it is."""
        hit = [i for i, (r, _) in enumerate(order) if r == rel and old in order[i][1]]
        assert hit, "the C text the mutation rewrites is gone: %s" % old
        copy = list(order)
        copy[hit[0]] = (rel, order[hit[0]][1].replace(old, new, 1))
        check(name, mod.resource(copy, sync)[0], gone)

    T = "S Nova_AtomicBool_static_new"
    L = "P Nova_AtomicBool_method_load"
    S = "P Nova_AtomicBool_method_store_bool"
    P = "nova_rt/sync_primitives.h"

    nova("V1 record field bool -> int", "export type AtomicBool value priv { v bool }",
         "export type AtomicBool value priv { v int }", T)
    nova("V2 constructor parameter bool -> int", "fn AtomicBool.new(v bool) -> Self",
         "fn AtomicBool.new(v int) -> Self", T)
    nova("V3 constructor width int -> i32, C unchanged", "fn AtomicInt.new(v int) -> Self",
         "fn AtomicInt.new(v i32) -> Self", "S Nova_AtomicInt_static_new")
    nova("V4 mode: mut store -> ro store", "fn AtomicBool mut @store(v bool)",
         "fn AtomicBool @store(v bool)", S)
    nova("V5 method name load -> loda", "fn AtomicBool @load() -> bool",
         "fn AtomicBool @loda() -> bool", L)
    nova("V6 return bool -> int", "fn AtomicBool @load() -> bool",
         "fn AtomicBool @load() -> int", L)
    nova("V7 store parameter bool -> int", "fn AtomicBool mut @store(v bool)",
         "fn AtomicBool mut @store(v int)", S)

    load_head = "static inline nova_bool Nova_AtomicBool_method_load"
    c("Pointer result cannot be read as a scalar", P, load_head,
      load_head.replace("nova_bool ", "nova_bool* "), L)
    alt = "static inline int Nova_AtomicBool_method_load(const NovaValue_AtomicBool* a) { return 1; }"
    check("Conflicting return types are ambiguous in either order",
          mod.resource(order + [("other.h", alt)], sync)[0], L)
    check("Reversed conflict also fails", mod.resource([("other.h", alt)] + order, sync)[0], L)

    # The scalars are typedef'd in nova_rt.h, with the spacing of that file.
    R = "nova_rt/nova_rt.h"
    c("C1 bool becomes int, Nova unchanged", R, "typedef bool     nova_bool;",
      "typedef int      nova_bool;", T)
    c("C2 nova_int becomes 32-bit, Nova unchanged", R, "typedef intptr_t  nova_int;",
      "typedef int32_t   nova_int;", "S Nova_AtomicInt_static_new")
    c("C3 store receiver becomes const", P,
      "static inline nova_unit Nova_AtomicBool_method_store_bool(NovaValue_AtomicBool* a",
      "static inline nova_unit Nova_AtomicBool_method_store_bool(const NovaValue_AtomicBool* a", S)
    c("C4 symbol renamed", P, "Nova_AtomicBool_method_load(const",
      "Nova_AtomicBool_method_loxd(const", L)
    c("C5 record field renamed v -> w", P, "    nova_atomic_bool v;",
      "    nova_atomic_bool w;", L)
    c("C6 load returns int", P, "static inline nova_bool Nova_AtomicBool_method_load(const",
      "static inline int Nova_AtomicBool_method_load(const", L)

    saved = dict(mod.WIDTHS)
    mod.WIDTHS["bool"] = (8, 16)
    results.append(("T1 width table: bool 8/16", mod.resource(order, sync)[0] != sorted(base)))
    mod.WIDTHS.clear()
    mod.WIDTHS.update(saved)

    shut = mod.resource(order, sync)[1]
    for must in ("Nova_AtomicI64_static_new", "Nova_AtomicUint_static_new", "Nova_AtomicInt_method_cmpxchg"):
        results.append(("C7 closed by the tree itself: %s" % must,
                        any(must.rsplit("_", 1)[1] in l and "cmpxchg" in l or must in l for l in shut)
                        and not any(must in r for r in base)))
    results.append(("C8 ordered overloads closed",
                    any("MemOrdering" in l for l in shut) and not any("MemOrdering" in r for r in base)))
    results.append(("C9 the forms of interest are admitted",
                    {"S Nova_AtomicBool_static_new", "P Nova_AtomicBool_method_load", S,
                     "S Nova_AtomicInt_static_new", "P Nova_AtomicInt_method_load"} <= base))
    results.append(("C10 a lock, a guard, a tuple: nothing admitted",
                    not any(k in r for r in base for k in ("Mutex", "Guard", "cmpxchg"))))

    bad = [n for n, ok in results if not ok]
    for n, ok in results:
        print("%s %s" % ("ok  " if ok else "FAIL", n))
    if bad:
        print("selftest FAIL: mutations the judge did not see: %s" % ", ".join(bad))
        return 1
    print("selftest ok: %d checks; %d symbols in the resource" % (len(results), len(base)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
