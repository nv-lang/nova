import sys
# Sabotage of one place of the reworked runtime: replace exactly one code fragment.
p = sys.argv[1]
s = open(p).read()
a = """        w->outcome = NOVA_WAIT_TIMED_OUT;
        nova_goready(co);"""
b = """        /* sabotage: the timed-out waiter is woken without its outcome */
        nova_goready(co);"""
assert s.count(a) == 1, "place of the sabotage not found (found %d)" % s.count(a)
open(p, "w").write(s.replace(a, b))
