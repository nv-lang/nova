# Scratch copy of alloc_boehm.c: the GC_add_roots intercept removed; nova_gc_add_root
# writes the registry and forwards to libgc itself. argv: src dst [print]
import sys
s=open(sys.argv[1],encoding='utf-8').read()
old_start=s.index("void GC_add_roots(void* low_address, void* high_address_incl);")
old_end=s.index("/* Called from _nova_gc_push_other_roots")
s=s[:old_start]+s[old_end:]
a="""void nova_gc_add_root(void* lo, void* hi) {
    GC_add_roots((char*)lo, (char*)hi);
}"""
assert s.count(a)==1
b="""void nova_gc_add_root(void* lo, void* hi) {
    if ((uintptr_t)hi <= (uintptr_t)lo) return;
    _nova_gc_roots_add((char*)lo, (char*)hi);
    if (!_nova_gc_real_add_roots) _nova_gc_real_add_roots_init();
    _nova_gc_real_add_roots(lo, (char*)hi - 1);
}"""
s=s.replace(a,b)
if len(sys.argv)>3 and sys.argv[3]=='print':
    a="    _nova_gc_roots->n++;\n"
    assert s.count(a)==1
    s=s.replace(a,a+'    fprintf(stderr, "KRROOT lo=%p hi=%p n=%zu\\n", (void*)lo, (void*)hi, _nova_gc_roots->n);\n')
open(sys.argv[2],'w',encoding='utf-8').write(s)
