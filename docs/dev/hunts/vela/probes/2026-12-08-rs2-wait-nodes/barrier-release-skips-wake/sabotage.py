import sys
# Sabotage of one place of the reworked runtime: replace exactly one code fragment.
p = sys.argv[1]
s = open(p).read()
a = """            mco_coro* co = cur->co;
            _nova_barrier_dequeue(b, cur);
            cur->outcome = outcome;
            if (cur->tlf_handle) cur->tlf_handle->waiter = NULL;
            nova_goready(co);"""
b = """            static int woke; /* sabotage */
            mco_coro* co = cur->co;
            _nova_barrier_dequeue(b, cur);
            cur->outcome = outcome;
            if (cur->tlf_handle) cur->tlf_handle->waiter = NULL;
            if (woke++ == 0) nova_goready(co); /* sabotage: one waiter of the round is woken */"""
assert s.count(a) == 1, "place of the sabotage not found (found %d)" % s.count(a)
open(p, "w").write(s.replace(a, b))
