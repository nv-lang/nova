/* nova_rt/test_park_door.h — test door of the park core (Vela W1).
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 *
 * Fixtures only: nothing in the runtime waits on the door, and it is inert
 * unless a fixture armed it (the state is zero: `armed == 0`). It exists so
 * that a fixture can stop its OWN fiber at a point of nova_gopark /
 * nova_sched_park_until that has no runtime event to order steps by, and
 * play there the other side of the interleaving (see the hook
 * `_nova_test_park_door` in nova_sched.h; the state itself is
 * `_nova_test_park_door_state`)
 *
 * The state is one global, not thread-local: a fixture arms it from the
 * fiber that will park, and the hook fires for that fiber's (scope, slot)
 * only. One fiber arms at a time. The definition lives in fibers.c — the
 * list of runtime .c files is fixed (test_runner.rs rt_sources). */

#ifndef NOVA_RT_TEST_PARK_DOOR_H
#define NOVA_RT_TEST_PARK_DOOR_H

typedef struct NovaTestParkDoor {
    /* The point the arming fiber's next park stops at; 0 = off. One of
     * NOVA_TEST_PARK_DOOR_*. Cleared by the hook when it fires. */
    int   armed;
    /* The arming fiber's (scope, slot): the hook compares them with the
     * parking fiber's pair. `scope` is void* — this header is included
     * from fibers.c, which does not see NovaFiberQueue. */
    void* scope;
    int   slot;
    /* NOVA_TEST_PARK_DOOR_OBS_* bits of what the hook saw; read (and
     * zeroed) by the fixture through park_door_take(). */
    int   observations;
    /* Point 1 holds the parking fiber's thread after the latch until the
     * fixture releases it (park_door_release bumps `releases`). `held` is
     * set by the hook before it waits, so a release never lands before
     * the hold it is meant for. */
    int   held;
    int   releases;
} NovaTestParkDoor;

extern NovaTestParkDoor _nova_test_park_door_state;

/* Point 5 is named here, not in nova_sched.h: its hook is called from
 * nova_cancel_token_cancel_reason (fibers.h), which is compiled before
 * nova_sched.h. The hook itself is _nova_test_park_door there. */
#define NOVA_TEST_PARK_DOOR_TOKEN_CANCEL 5
/* Observations of point 5: 1 -- it fired (stays after the hold), 16 --
 * the canceller's thread is held right now (cleared before the hook
 * returns). */
#define NOVA_TEST_PARK_DOOR_OBS_HELD 16

/* Point 7 is named here for the same reason: its hook is called from
 * nova_park_mutex_unlock (sync.h), which is included before
 * nova_sched.h. The arming fiber's thread stops right before the write
 * of a park mutex's release, and is let go once a contender has spent
 * its spin attempts on that word and published "somebody sleeps on it"
 * (`*v == 2`) -- the sleeper that appeared after the releaser's last
 * read. `scope` names the arming fiber (its mco_coro*). Bounded: 5 s
 * without such a sleeper, then the door gives up and reports only that
 * it fired (the fixture then fails on its deadline). */
#define NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK 7

/* nova_scope_free_slot: a fiber gave its slot back. Inert unless a fixture
 * armed point 3. Any queue: a fiber's slot lives in its home worker's
 * queue, which the fixture cannot name in advance. `scope` is void* for
 * the same reason as the field above. */
static inline void _nova_test_park_door_slot_freed(void* scope) {
    (void)scope;
    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_ACQUIRE) != 3) return;
    __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&_nova_test_park_door_state.observations, 1 | 4, __ATOMIC_RELEASE);
}

#endif /* NOVA_RT_TEST_PARK_DOOR_H */
