# Scratch copy of the alloc_boehm.c of the base (GC_add_roots intercepted
# through dlsym) for the RED side of X4: the intercept removed, nova_gc_add_root
# writes the registry and forwards to libgc by itself, a print of every
# registry entry (KRROOT). The old calls of runtime.c (GC_add_roots straight to
# libgc, made by cmd.sh) then bypass the registry.
# argv: src(base alloc_boehm.c) dst
import sys
s=open(sys.argv[1],encoding='utf-8').read()
a=s.index("void GC_add_roots(void* low_address, void* high_address_incl);")
b=s.index("/* Called from _nova_gc_push_other_roots")
s=s[:a]+s[b:]
old="""void nova_gc_add_root(void* lo, void* hi) {
    GC_add_roots((char*)lo, (char*)hi);
}"""
assert s.count(old)==1
s=s.replace(old,"""void nova_gc_add_root(void* lo, void* hi) {
    if ((uintptr_t)hi <= (uintptr_t)lo) return;
    _nova_gc_roots_add((char*)lo, (char*)hi);
    GC_add_roots((char*)lo, (char*)hi - 1);
}""")
a="    _nova_gc_roots->n++;\n"
assert s.count(a)==1
s=s.replace(a,a+'    fprintf(stderr, "KRROOT lo=%p hi=%p n=%zu\\n", (void*)lo, (void*)hi, _nova_gc_roots->n);\n')
open(sys.argv[2],'w',encoding='utf-8').write(s)
