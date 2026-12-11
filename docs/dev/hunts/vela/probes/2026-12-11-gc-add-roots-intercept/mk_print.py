# Scratch copy of alloc_boehm.c with a print of every registry entry (KRROOT).
# argv: src dst
import sys
s=open(sys.argv[1],encoding='utf-8').read()
a="    _nova_gc_roots->n++;\n"
assert s.count(a)==1
s=s.replace(a,a+'    fprintf(stderr, "KRROOT lo=%p hi=%p n=%zu\\n", (void*)lo, (void*)hi, _nova_gc_roots->n);\n')
open(sys.argv[2],'w',encoding='utf-8').write(s)
