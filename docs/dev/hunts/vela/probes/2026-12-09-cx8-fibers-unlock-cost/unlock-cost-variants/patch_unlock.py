#!/usr/bin/env python3
"""Rewrite nova_park_mutex_unlock / the sleep side of nova_park_mutex_lock in
sync.h into one of the three variants the hunt measured. Usage:
    patch_unlock.py <sync.h> <xchg|store|loadstore|store_fence>
The tree's own release is `xchg`. `store` and `loadstore` LOSE A WAKE (the
fixture park_mutex_unlock_late_sleeper is red on them); `store_fence` is
sound and dearer than `xchg`. The test door (point 7) stays where each
variant needs it. For the two variants that decide from a read -- after
the read, before the write; for the two that only write -- before the write
(bare store) or between the write and the fence (store_fence: the sleeper
must appear after the write and before the count is read). Without the door
the carrier fails for its own reason and proves nothing."""
import sys

RELEASE_XCHG = '''    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==
            NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {
        _nova_test_park_mutex_unlock_door(&m->v);
    }
    int32_t cur = __atomic_exchange_n(&m->v, 0, __ATOMIC_RELEASE);
    if (cur > 1) _nova_os_wake(&m->v);
}'''

RELEASE_STORE = '''    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==
            NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {
        _nova_test_park_mutex_unlock_door(&m->v);
    }
    __atomic_store_n(&m->v, 0, __ATOMIC_RELEASE);
}'''

RELEASE_LOADSTORE = '''    int32_t cur = __atomic_load_n(&m->v, __ATOMIC_ACQUIRE);
    if (cur == 1) {
        if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==
                NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {
            _nova_test_park_mutex_unlock_door(&m->v);
        }
        __atomic_store_n(&m->v, 0, __ATOMIC_RELEASE);
        return;
    }
    __atomic_exchange_n(&m->v, 0, __ATOMIC_RELEASE);
    if (cur > 1) _nova_os_wake(&m->v);
}'''

RELEASE_STORE_FENCE = '''    __atomic_store_n(&m->v, 0, __ATOMIC_RELEASE);
    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==
            NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {
        _nova_test_park_mutex_unlock_door(&m->v);
    }
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    if (__atomic_load_n(&m->waiters, __ATOMIC_SEQ_CST) != 0) _nova_os_wake(&m->v);
}'''

SLEEP_OLD = '''    int32_t cur = __atomic_exchange_n(&m->v, 2, __ATOMIC_ACQUIRE);
    while (cur != 0) {
        _nova_os_wait(&m->v, 2, NULL);
        cur = __atomic_exchange_n(&m->v, 2, __ATOMIC_ACQUIRE);
    }'''

SLEEP_FENCE = '''    __atomic_add_fetch(&m->waiters, 1, __ATOMIC_SEQ_CST);
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    int32_t cur = __atomic_exchange_n(&m->v, 2, __ATOMIC_ACQUIRE);
    while (cur != 0) {
        _nova_os_wait(&m->v, 2, NULL);
        cur = __atomic_exchange_n(&m->v, 2, __ATOMIC_ACQUIRE);
    }
    __atomic_fetch_sub(&m->waiters, 1, __ATOMIC_SEQ_CST);'''


def swap(text, old, new):
    if text.count(old) != 1:
        sys.exit(f'patch_unlock: expected exactly one copy of the fragment: {old[:50]!r}')
    return text.replace(old, new)


def main():
    path, variant = sys.argv[1], sys.argv[2]
    text = open(path).read()
    if variant == 'xchg':
        return
    if variant == 'store_fence':
        text = swap(text, RELEASE_XCHG, RELEASE_STORE_FENCE)
        text = swap(text, 'typedef struct { int32_t v; } nova_park_mutex_t;',
                    'typedef struct { int32_t v; int32_t waiters; } nova_park_mutex_t;')
        text = swap(text, '''    __atomic_store_n(&m->v, 0, __ATOMIC_RELAXED);
}''', '''    __atomic_store_n(&m->v, 0, __ATOMIC_RELAXED);
    __atomic_store_n(&m->waiters, 0, __ATOMIC_RELAXED);
}''')
        text = swap(text, SLEEP_OLD, SLEEP_FENCE)
    else:
        text = swap(text, RELEASE_XCHG, {'store': RELEASE_STORE, 'loadstore': RELEASE_LOADSTORE}[variant])
    open(path, 'w').write(text)


if __name__ == '__main__':
    main()
