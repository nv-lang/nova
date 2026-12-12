# Скретч-копия runtime.c с печатью на местах двух вызовов nova_gc_add_root
# (KRSITE …): требует правку KR в дереве. argv: src dst
import sys
s=open(sys.argv[1],encoding='utf-8').read()
a="    nova_gc_add_root(_workers,\n                     (char*)_workers + (size_t)n_workers * sizeof(NovaWorker));\n"
assert s.count(a)==1
s=s.replace(a,a+'    fprintf(stderr, "KRSITE workers n=%d lo=%p hi=%p\\n", n_workers, (void*)_workers, (void*)((char*)_workers + (size_t)n_workers * sizeof(NovaWorker)));\n')
a="        nova_gc_add_root(&_nova_orphan_scope,\n                         (char*)&_nova_orphan_scope + sizeof(_nova_orphan_scope));\n"
assert s.count(a)==1
s=s.replace(a,a+'        fprintf(stderr, "KRSITE orphan lo=%p hi=%p\\n", (void*)&_nova_orphan_scope, (void*)((char*)&_nova_orphan_scope + sizeof(_nova_orphan_scope)));\n')
open(sys.argv[2],'w',encoding='utf-8').write(s)
