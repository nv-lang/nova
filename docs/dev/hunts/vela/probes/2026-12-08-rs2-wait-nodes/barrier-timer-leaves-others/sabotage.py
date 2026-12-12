import sys
# Sabotage of one place of the reworked runtime: replace exactly one code fragment.
p = sys.argv[1]
s = open(p).read()
a = """        nova_goready(co);
        _nova_barrier_release_gen(b, gen, NOVA_WAIT_BROKEN);"""
b = """        nova_goready(co);
        /* sabotage: the other parties of the round are left parked */"""
assert s.count(a) == 1, "place of the sabotage not found (found %d)" % s.count(a)
open(p, "w").write(s.replace(a, b))
