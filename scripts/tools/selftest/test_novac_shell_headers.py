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
import re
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
    # C10 -- the substance, not the word. A descriptor (D214, Plan 134:
    # `type X(*())`) is ONE pointer across the boundary: its constructor and
    # its scalar methods are proved like a record's; what stays shut is a
    # descriptor that is not one pointer: a guard without cleanup, a CAS
    # witness, a descriptor by value or back from a method.
    H, HU = "S Nova_Mutex_static_new", "S Nova_Mutex_static_new_unfair"
    LOCK, ISA, PAI, TLR = ("P Nova_Mutex_method_lock", "P Nova_Mutex_method_is_locked",
                           "P Nova_Mutex_method_ptr_as_int", "P Nova_Mutex_method_try_lock_raw")
    RLOCK = "P Nova_ReentrantMutex_method_lock"

    results.append(("C10a a descriptor's constructor and scalar methods are admitted",
                    {H, ISA, PAI, TLR, RLOCK} <= base))
    locked = mod.resource(order, sync)
    # A consuming return needs both ways of releasing it. Lose any proof
    # and remove precisely that family, leaving unrelated locks unchanged.
    groups = [
        (LOCK, "MutexGuard", "unlock"),
        ("P Nova_RwLock_method_read", "ReadGuard", "unlock"),
        ("P Nova_RwLock_method_write", "WriteGuard", "unlock"),
        ("P Nova_Semaphore_method_acquire", "Permit", "release"),
    ]
    expected = set()
    for acquire, owner, release in groups:
        trio = {acquire, f"P Nova_{owner}_consume_{release}", f"P Nova_{owner}_consume_cleanup"}
        expected.update(trio)
        for method in (release, "cleanup"):
            decl = f'export extern "nova" fn {owner} consume @{method}('
            assert sync.count(decl) == 1
            changed = sync.replace(decl, "// " + decl)
            rows = set(mod.resource(order, changed)[0])
            results.append((f"C10b missing {owner}.{method} closes its entire group",
                            trio <= base and rows == base - trio and RLOCK in rows))
    results.append(("C10b no unproved guard operation",
                    {r for r in base if "Guard" in r} == {r for r in expected if "Guard" in r}))
    results.append(("C10c no CAS witness admitted", not any("cmpxchg" in r for r in base)))
    guard = sync.replace("export type Mutex(*())",
                         "export type MutexGuard(*())\nexport type DoorGuard(*())\n"
                         'export extern "nova" fn DoorGuard.new() -> Self\n'
                         "export type Mutex(*())", 1)
    results.append(("C10d a Guard declared a descriptor is not admitted on the Nova side alone",
                    set(mod.resource(order, guard)[0]) == base - {
                        LOCK, "P Nova_MutexGuard_consume_unlock", "P Nova_MutexGuard_consume_cleanup"}))
    declared = sync.replace('export extern "nova" fn Mutex @lock() -> MutexGuard',
                            'export extern "nova" fn Mutex @lock() -> int', 1)
    results.append(("C10e lock declared -> int, C still returns the guard: stays shut and is seen",
                    LOCK not in mod.resource(order, declared)[0]
                    and mod.resource(order, declared)[1] != locked[1]))
    nova("C10g a method does not hand a descriptor back: -> Mutex",
         'export extern "nova" fn Mutex @is_locked() -> bool',
         'export extern "nova" fn Mutex @is_locked() -> Mutex', ISA)
    nova("C10h a descriptor does not cross by value: Mutex.new(m Mutex)",
         'export extern "nova" fn Mutex.new() -> Self',
         'export extern "nova" fn Mutex.new(m Mutex) -> Self', H)
    nova("C10i a constructor of a descriptor takes ONE scalar",
         'export extern "nova" fn Mutex.new_unfair() -> Self',
         'export extern "nova" fn Mutex.new_unfair(a int, b bool) -> Self', HU)

    c("C11 a constructor returns a foreign descriptor's pointer", P,
      "static inline Nova_Mutex* Nova_Mutex_static_new(void)",
      "static inline Nova_ReentrantMutex* Nova_Mutex_static_new(void)", H)
    c("C12 a constructor returns a number, not the descriptor", P,
      "static inline Nova_Mutex* Nova_Mutex_static_new(void)",
      "static inline nova_int Nova_Mutex_static_new(void)", H)
    c("C13 a method returns the wrong scalar", P,
      "static inline nova_int Nova_Mutex_method_ptr_as_int(Nova_Mutex* obj)",
      "static inline nova_bool Nova_Mutex_method_ptr_as_int(Nova_Mutex* obj)", PAI)
    c("C14 the receiver is a foreign descriptor's pointer", P,
      "static inline nova_bool Nova_Mutex_method_is_locked(const Nova_Mutex* m)",
      "static inline nova_bool Nova_Mutex_method_is_locked(const Nova_ReentrantMutex* m)", ISA)
    c("C15 a reader's pointer is taken away", P,
      "static inline nova_bool Nova_Mutex_method_is_locked(const Nova_Mutex* m)",
      "static inline nova_bool Nova_Mutex_method_is_locked(void)", ISA)
    c("C16 a mut method takes a const pointer", P,
      "static inline nova_unit Nova_ReentrantMutex_method_lock(Nova_ReentrantMutex* rm)",
      "static inline nova_unit Nova_ReentrantMutex_method_lock(const Nova_ReentrantMutex* rm)", RLOCK)
    c("C17 a mut method's pointer is foreign", P,
      "static inline nova_unit Nova_ReentrantMutex_method_lock(Nova_ReentrantMutex* rm)",
      "static inline nova_unit Nova_ReentrantMutex_method_lock(Nova_Mutex* rm)", RLOCK)
    plain = list(order)
    hit = [i for i, (r, _) in enumerate(order) if r == P
           and "static inline nova_bool Nova_Mutex_method_is_locked(const Nova_Mutex* m)" in order[i][1]]
    plain[hit[0]] = (P, order[hit[0]][1].replace(
        "static inline nova_bool Nova_Mutex_method_is_locked(const Nova_Mutex* m)",
        "static inline nova_bool Nova_Mutex_method_is_locked(Nova_Mutex* m)", 1))
    results.append(("C18 a reader takes a plain pointer too: the resource is the same",
                    mod.resource(plain, sync)[0] == sorted(base)))

    # The old prohibition, kept on its own ground: a tree that declares NO
    # descriptor (`export type X(*())` commented out) admits no Mutex at all.
    bare = re.sub(r"^export type (\w+)\(\*\(\)\)", r"// export type \1(*())", sync, flags=re.M)
    assert bare != sync
    flat = mod.resource(order, bare)[0]
    results.append(("C19 with no declared X(*()) nothing of a descriptor is admitted",
                    flat != sorted(base) and not any(
                        k in r for r in flat for k in ("Mutex", "Guard", "cmpxchg", "Condvar", "Semaphore"))))

    with open(os.path.join(root, "novac/src/emit_c/shell_headers.txt"), encoding="utf-8") as resource:
        fresh = [line.rstrip("\n") for line in resource if line.strip() and not line.startswith("//")]
    results.append(("C20 the resource carries exactly what the judge admits", fresh == sorted(base)))

    wake = "F runtime.sync fiber_wake_raw () int int"
    results.append(("F1 the declared private wake has one matching prototype", wake in base))
    nova("F2 different slot width", "fiber_wake_raw(scope int, slot int)",
         "fiber_wake_raw(scope int, slot i32)", wake)
    c("F3 different result", P, "static inline nova_unit nova_fn_fiber_wake_raw(",
      "static inline nova_int nova_fn_fiber_wake_raw(", wake)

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
