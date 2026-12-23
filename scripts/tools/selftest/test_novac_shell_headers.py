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

    # L104 -- a descriptor method handing back a PRIVATE named tuple (D425):
    # `AtomicIntCell @cmpxchg_sc(expected int, desired int, weak bool) ->
    # CasRawInt`, the SeqCst door (sync.nv), and `NovaTuple_CasRawInt` of
    # sync_primitives.h. Both sides prove the pair or nothing is written.
    # Every mutation is ONE change of the tree in memory, and must take
    # EXACTLY the two rows (the rest of the resource stands as it was).
    L104_DECL = ('extern "nova" fn AtomicIntCell @cmpxchg_sc(expected int, desired int, weak bool) -> CasRawInt\n')
    L104_BODY = "typedef struct { nova_bool ok; nova_int witness; } NovaTuple_CasRawInt;\n"
    L104_HEAD = ("static inline NovaTuple_CasRawInt Nova_AtomicIntCell_method_cmpxchg_sc("
                 "Nova_AtomicIntCell* c, nova_int e, nova_int d, nova_bool weak) {")
    L104_ROW = "P Nova_AtomicIntCell_method_cmpxchg_sc"
    L104_TUP = "T NovaTuple_CasRawInt"
    PAIR = {L104_ROW, L104_TUP}
    # The one header that carries the tuple's typedef (and the prototype).
    hit = [i for i, (r, _) in enumerate(order) if r == P and L104_BODY in order[i][1]]
    assert len(hit) == 1, hit
    for text, where in ((L104_DECL, sync), (L104_BODY, order[hit[0]][1])):
        assert where.count(text) == 1, text
    assert sum(t.count(L104_HEAD) for r, t in order if r == P) == 1
    # The prototype whole (its head, two lines of body, the closing brace): its
    # parameter fragments (`nova_int e`) are not unique in the header, so they
    # are rewritten in the prototype alone.
    text = order[hit[0]][1]
    end = text.index("}\n", text.index(L104_HEAD)) + 2
    L104_WHOLE = text[text.index(L104_HEAD):end]
    assert L104_WHOLE.count("\n") == 4 and L104_WHOLE.endswith("}\n"), L104_WHOLE

    # C10c, on its own ground: WITHOUT a proved tuple (its typedef taken out
    # of the headers) no CAS door is admitted, witness or none -- the SeqCst
    # one of the cell included. The real resource is judged exactly below (L0).
    notuple = list(order)
    notuple[hit[0]] = (P, order[hit[0]][1].replace(L104_BODY, "", 1))
    results.append(("C10c no CAS witness admitted without a proved tuple",
                    not any("cmpxchg" in r or "CasRaw" in r for r in mod.resource(notuple, sync)[0])
                    and mod.resource(notuple, sync)[0] == sorted(base - {L104_ROW, L104_TUP})))
    cas = sorted(r for r in base if "cmpxchg" in r)
    results.append(("L0 the real resource admits exactly one cmpxchg: the SeqCst door of the cell, by its full list",
                    cas == [L104_ROW]))
    results.append(("L1 the real resource admits exactly one CasRaw tuple layout: the Int witness",
                    sorted(r for r in base if "CasRaw" in r and r.startswith("T ")) == [L104_TUP]))
    proved = PAIR <= base

    def l104(name, changed_sync=None, changed_order=None, rows_wanted=None):
        """A mutation judged on the real tree: exactly the two rows leave."""
        rows = mod.resource(changed_order or order, changed_sync or sync)[0]
        want = sorted(base - PAIR) if rows_wanted is None else rows_wanted
        results.append((name, rows == want if proved else None))

    def l104_nova(name, old, new, rows_wanted=None):
        """A mutation of the declaration on the real tree."""
        assert old == "" or L104_DECL.count(old) == 1, old
        l104(name, changed_sync=sync.replace(L104_DECL, L104_DECL.replace(old, new, 1), 1), rows_wanted=rows_wanted)

    def l104_c(name, old, new):
        """A mutation of the header: of the prototype's own text when `old`
        is a fragment of it, else (the tuple's typedef) of the file."""
        if old in L104_WHOLE:
            assert L104_WHOLE.count(old) == 1, old
            old, new = L104_WHOLE, L104_WHOLE.replace(old, new, 1)
        assert order[hit[0]][1].count(old) == 1, old
        copy = list(order)
        copy[hit[0]] = (P, order[hit[0]][1].replace(old, new, 1))
        l104(name, changed_order=copy)

    l104("L2 an exported declaration stands admitted",
         changed_sync=sync.replace(L104_DECL, "export " + L104_DECL, 1), rows_wanted=sorted(base))
    l104_nova("L3 a mut declaration stands admitted on the plain receiver", "Cell @cmpxchg_sc", "Cell mut @cmpxchg_sc",
              rows_wanted=sorted(base))
    # -- the tuple on the Nova side: fields, order, types, existence, repetition ------
    tup = "type CasRawInt(ok bool, witness int)\n"
    assert sync.count(tup) == 1
    for name, new in (("L4 the tuple is not declared", ""),
                      ("L5 the tuple's field is of another type", "type CasRawInt(ok bool, witness i32)\n"),
                      ("L6 the tuple's fields stand in another order", "type CasRawInt(witness int, ok bool)\n"),
                      ("L7 the tuple carries an extra field", "type CasRawInt(ok bool, witness int, more int)\n"),
                      ("L8 the tuple is declared twice", tup * 2),
                      ("L9 the tuple is commented out", "// " + tup),
                      ("L10 the tuple's field is a composite", "type CasRawInt(ok bool, witness Mutex)\n")):
        l104(name, changed_sync=sync.replace(tup, new, 1))
    # -- the method on the Nova side: return, parameters, existence ----------------------
    for name, old, new in (
            ("L11 the method returns a scalar", "-> CasRawInt", "-> int"),
            ("L12 the method returns nothing", "-> CasRawInt", "-> ()"),
            ("L13 the method returns another tuple of the same shape", "-> CasRawInt", "-> CasRawI64"),
            ("L14 the method's parameter is of another width", "expected int", "expected i32"),
            ("L15 the method's weak is an int", "weak bool", "weak int"),
            ("L16 the method takes an extra parameter", "weak bool)", "weak bool, more int)"),
            ("L17 the method lacks a parameter", ", weak bool", ""),
            ("L18 the method takes a parameter by pointer", "expected int", "expected *()"),
            ("L19 the method's parameter has a default", "weak bool)", "weak bool = false)"),
            ("L20 the method has an ordered parameter", "weak bool)", "weak bool, ord MemOrdering)"),
            ("L21 the method is commented out", "", "// "),
            ("L22 the method is declared twice", L104_DECL, L104_DECL * 2)):
        l104_nova(name, old, new)
    l104("L23 the method is not declared", changed_sync=sync.replace(L104_DECL, "", 1))
    # -- the tuple in the header: fields, order, types, existence, repetition -----------
    for name, new in (("L24 the tuple's typedef is not in the header", ""),
                      ("L25 the tuple's field is of another width",
                       "typedef struct { nova_bool ok; int64_t witness; } NovaTuple_CasRawInt;\n"),
                      ("L26 the tuple's ok is an int",
                       "typedef struct { nova_int ok; nova_int witness; } NovaTuple_CasRawInt;\n"),
                      ("L27 the tuple's fields stand in another order",
                       "typedef struct { nova_int witness; nova_bool ok; } NovaTuple_CasRawInt;\n"),
                      ("L28 the tuple carries an extra field",
                       "typedef struct { nova_bool ok; nova_int witness; nova_int more; } NovaTuple_CasRawInt;\n"),
                      ("L29 the tuple's field is renamed",
                       "typedef struct { nova_bool ok; nova_int seen; } NovaTuple_CasRawInt;\n"),
                      ("L30 the tuple's typedef is written twice", L104_BODY * 2),
                      ("L31 the tuple's typedef is commented out", "/* " + L104_BODY.strip() + " */\n")):
        l104_c(name, L104_BODY, new)
    # -- the prototype in the header: return ----------------------------------------------
    for name, new in (("L32 the C side returns another tuple of the same shape", "NovaTuple_CasRawI64"),
                      ("L33 the C side returns the tuple by pointer", "NovaTuple_CasRawInt*"),
                      ("L34 the C side returns a scalar", "nova_int"),
                      ("L35 the C side returns nova_unit", "nova_unit")):
        l104_c(name, L104_HEAD, L104_HEAD.replace("NovaTuple_CasRawInt Nova_AtomicIntCell", new + " Nova_AtomicIntCell", 1))
    # -- the prototype in the header: parameters and receiver ----------------------------
    for name, old, new in (
            ("L36 the C parameter is 32-bit", "nova_int e", "nova_i32 e"),
            ("L37 the C weak is an int", "nova_bool weak", "nova_int weak"),
            ("L38 the C side swaps two parameters of different types", "nova_int d, nova_bool weak", "nova_bool d, nova_int weak"),
            ("L39 the C side takes an extra parameter", "nova_bool weak", "nova_bool weak, nova_int more"),
            ("L40 the C side lacks a parameter", ", nova_bool weak", ""),
            ("L41 the C side takes a parameter by pointer", "nova_int e", "nova_int* e"),
            ("L42 the C parameter is an unsized array", "nova_int e", "nova_int e[]"),
            ("L43 the C parameter is a sized array", "nova_int e", "nova_int e[2]"),
            ("L44 the C parameter is qualified", "nova_int e", "const nova_int e"),
            ("L45 the C parameter has no name", "nova_int e, ", ""),
            ("L46 the receiver is a foreign descriptor's pointer", "Nova_AtomicIntCell* c", "Nova_AtomicBoolCell* c"),
            ("L47 the method has no receiver", "Nova_AtomicIntCell* c, ", ""),
            ("L48 the receiver goes by value", "Nova_AtomicIntCell* c", "Nova_AtomicIntCell c"),
            ("L49 the receiver is a double pointer", "Nova_AtomicIntCell* c", "Nova_AtomicIntCell** c"),
            ("L50 the C prototype is not static inline", "static inline NovaTuple_CasRawInt", "NovaTuple_CasRawInt")):
        l104_c(name, old, new)
    copy = list(order)
    copy[hit[0]] = (P, order[hit[0]][1].replace(L104_WHOLE, L104_WHOLE.replace(
        "Nova_AtomicIntCell* c", "const Nova_AtomicIntCell* c", 1), 1))
    l104("L51 a const receiver stands admitted", changed_order=copy, rows_wanted=sorted(base))
    l104("L51a the receiver is const while the declaration is mut", changed_order=copy,
         changed_sync=sync.replace("Cell @cmpxchg_sc", "Cell mut @cmpxchg_sc", 1))
    for name, new in (("L52 the C prototype is commented out", "/* " + L104_WHOLE.strip() + " */\n"),
                      ("L53 the C prototype is duplicated", L104_WHOLE * 2),
                      ("L54 the C name is declared twice: the prototype and an extern",
                       L104_WHOLE + "extern NovaTuple_CasRawInt Nova_AtomicIntCell_method_cmpxchg_sc(nova_int a, nova_int b, nova_int c, nova_int d);\n"),
                      ("L55 the C name is declared twice, the second time on two lines",
                       L104_WHOLE + "extern NovaTuple_CasRawInt\n    Nova_AtomicIntCell_method_cmpxchg_sc(nova_int a, nova_int b, nova_int c, nova_int d);\n")):
        l104_c(name, L104_WHOLE, new)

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

    # None: a mutation whose control (the admitted pair) is not in this
    # resource; it is not a pass, and it is judged once the pair is admitted.
    bad = [n for n, ok in results if ok is False]
    for n, ok in results:
        print("%s %s" % ("ok  " if ok else "pend" if ok is None else "FAIL", n))
    if bad:
        print("selftest FAIL: %d of %d checks: %s" % (len(bad), len(results), ", ".join(bad)))
        return 1
    print("selftest %s: %d checks (%d without a control); %d symbols in the resource"
          % ("ok" if all(ok for _, ok in results) else "PENDING", len(results),
             sum(ok is None for _, ok in results), len(base)))
    return 0 if all(ok for _, ok in results) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
