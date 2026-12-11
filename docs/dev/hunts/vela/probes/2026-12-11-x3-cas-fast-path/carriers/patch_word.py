#!/usr/bin/env python3
"""Sabotage the word protocol of the runtime headers, in place.

usage: patch_word.py FILE SABOTAGE

  pm_store      sync.h: the park mutex release is a bare store (no wake).
  pm_loadstore  sync.h: "read the word; nobody sleeps; store 0", the door
                between the read and the write.
  mu_store      sync_primitives.h: Mutex.unlock() is a store of a free word
                and returns -- it consults nothing and hands over to nobody.
  mu_no_look    sync_primitives.h: a waiter publishes WAITING and parks
                without looking at the word again.
  mu_barge      sync_primitives.h: the look after the publish takes a free word
                with a waiter queued.
  sem_one_shot  sync_semaphore.h: try_acquire() returns false when its CAS
                loses to a concurrent release.

The caller restores the file (cmd.sh keeps a copy and puts it back on exit).
"""
import sys

path, kind = sys.argv[1], sys.argv[2]


def swap(text, old, new):
    if text.count(old) != 1:
        sys.exit(f'patch_word: {kind}: anchor found {text.count(old)} times')
    return text.replace(old, new)


src = open(path, encoding='utf-8').read()
if kind == 'pm_store':
    src = swap(src,
               '    int32_t cur = __atomic_exchange_n(&m->v, 0, __ATOMIC_RELEASE);\n'
               '    if (cur > 1) _nova_os_wake(&m->v);\n',
               '    __atomic_store_n(&m->v, 0, __ATOMIC_RELEASE);\n')
elif kind == 'pm_loadstore':
    # The read goes FIRST, the door (right below it in the function) then
    # holds the thread between that read and the store.
    src = swap(src,
               '    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==\n'
               '            NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {\n',
               '    int32_t cur = __atomic_load_n(&m->v, __ATOMIC_RELAXED);\n'
               '    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==\n'
               '            NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {\n')
    src = swap(src,
               '    int32_t cur = __atomic_exchange_n(&m->v, 0, __ATOMIC_RELEASE);\n',
               '    __atomic_store_n(&m->v, 0, __ATOMIC_RELEASE);\n')
elif kind == 'mu_store':
    src = swap(src,
               '    int32_t old = __atomic_fetch_add(&m->st, -(int32_t)NOVA_MUTEX_LOCKED, __ATOMIC_ACQ_REL);\n',
               '    int32_t old = __atomic_load_n(&m->st, __ATOMIC_SEQ_CST) | NOVA_MUTEX_LOCKED;\n'
               '    __atomic_store_n(&m->st, 0, __ATOMIC_RELEASE);\n')
    src = swap(src,
               '    if (!(old & NOVA_MUTEX_WAITING)) return NOVA_UNIT;\n',
               '    (void)old;\n    return NOVA_UNIT;\n')
elif kind == 'mu_barge':
    # The look after the publish takes a free word with a waiter queued:
    # the queue check is dropped (the defect of registry 221.1, "Mutex.unlock()
    # called on an unlocked mutex").
    src = swap(src,
               '        if (m->head == NULL &&\n'
               "            !(__atomic_load_n(&m->st, __ATOMIC_SEQ_CST) & NOVA_MUTEX_LOCKED)) {\n",
               "        if (!(__atomic_load_n(&m->st, __ATOMIC_SEQ_CST) & NOVA_MUTEX_LOCKED)) {\n")
elif kind == 'sem_one_shot':
    # The take returns false when its CAS loses to a concurrent release:
    # the read-again loop is undone (the defect of registry 221.1,
    # "Semaphore.try_acquire() refuses a permit that is there").
    src = swap(src,
               '        if (__atomic_compare_exchange_n(&s->st, &expected, old - n, false,\n'
               '                                        __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))\n'
               '            return true;\n',
               '        return __atomic_compare_exchange_n(&s->st, &expected, old - n, false,\n'
               '                                        __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);\n')
elif kind == 'mu_no_look':
    src = swap(src,
               "            !(__atomic_load_n(&m->st, __ATOMIC_SEQ_CST) & NOVA_MUTEX_LOCKED)) {\n",
               '            0) {\n')
else:
    sys.exit(f'patch_word: unknown sabotage {kind}')
open(path, 'w', encoding='utf-8').write(src)
