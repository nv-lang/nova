import sys
# The rule of the rework put back to the base behaviour: a wake that carried
# nothing returns from the wait (the record is taken off the queue) instead
# of parking again. Exactly one code fragment.
p = sys.argv[1]
s = open(p).read()
a = """        /* Still linked, nothing to observe: wait on. The park releases
         * cv->mu. */
    }"""
b = """        nova_park_mutex_unlock(&cv->mu);
        return NOVA_WAIT_INTERRUPTED; /* sabotage: the empty wake returns */
    }"""
assert s.count(a) == 1, "place of the sabotage not found (found %d)" % s.count(a)
open(p, "w").write(s.replace(a, b))
