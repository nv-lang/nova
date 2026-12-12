import sys
# Sabotage of one place of the reworked runtime: replace exactly one code fragment.
p = sys.argv[1]
s = open(p).read()
a = """        w->outcome = NOVA_WAIT_READY;
        /* Nullify tlf_handle->waiter so timer_cb becomes no-op on timeout race. */"""
b = """        /* sabotage: the permit is transferred without the outcome */
        /* Nullify tlf_handle->waiter so timer_cb becomes no-op on timeout race. */"""
assert s.count(a) == 1, "place of the sabotage not found (found %d)" % s.count(a)
open(p, "w").write(s.replace(a, b))
