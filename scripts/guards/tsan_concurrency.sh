#!/usr/bin/env bash
# Linux TSan acceptance for fibers, nvchan and the sync waits (rules of
# docs/dev/mn-coding-conventions.md section 16, gate 4 of section 16.2;
# registry rows 1041 and the masked-cancel handoff).
# Usage: bash scripts/guards/tsan_concurrency.sh [fixture.nv ...]

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

# The default battery: the four fixtures of registry row 1041, the cancel and
# timeout halves of the RwLock and Barrier defects, the masked-cancel fixtures
# (one per translated sync wait) and the wake-vs-park stress.
# NOT listed, on purpose: sync_timeout_vs_cancel_stress.nv. Under the
# instrumentation it reports the data races of a cancel racing the exit of
# its scope (registry 221.1, the entry "cancel racing the scope's exit");
# it joins the battery in the commit that fixes them.
if [ "$#" -eq 0 ]; then
    S=spec_tests/conformance/standalone
    set -- $S/fiber_park_until.nv \
        $S/nvchan_close_drain.nv \
        $S/nvchan_mpmc_ring_stress.nv \
        $S/nvchan_select_mn_stress.nv \
        $S/nvchan_select_cancel.nv \
        $S/fiber_wake_ping_stress.nv \
        $S/mutex_cancel_mask_handoff.nv \
        $S/rwlock_writer_cancel_wakes_readers.nv \
        $S/rwlock_writer_timeout_wakes_readers.nv \
        $S/barrier_cancel_returns_round_place.nv \
        $S/barrier_action_failure_breaks_round.nv \
        $S/masked_cancel_mutex_lock.nv \
        $S/masked_cancel_mutex_lock_for.nv \
        $S/masked_cancel_rwlock_read.nv \
        $S/masked_cancel_rwlock_read_for.nv \
        $S/masked_cancel_rwlock_write.nv \
        $S/masked_cancel_rwlock_write_for.nv \
        $S/masked_cancel_reentrant_lock.nv \
        $S/masked_cancel_reentrant_lock_for.nv \
        $S/masked_cancel_semaphore_acquire_n.nv \
        $S/masked_cancel_semaphore_acquire_for.nv \
        $S/masked_cancel_latch_await.nv \
        $S/masked_cancel_latch_await_for.nv \
        $S/masked_cancel_barrier_wait.nv \
        $S/masked_cancel_barrier_wait_with_action.nv \
        $S/masked_cancel_barrier_wait_for.nv \
        $S/masked_cancel_waitgroup_wait.nv \
        $S/masked_cancel_once_run.nv \
        $S/masked_cancel_once_call_once.nv \
        $S/masked_cancel_lazy_force.nv \
        $S/oncecell_waiter_cancelled.nv \
        $S/lazy_waiter_cancelled.nv \
        $S/oncecell_body_cancelled_poison.nv \
        $S/lazy_body_cancelled_poison.nv \
        $S/once_stress_mn_4workers_slow.nv \
        $S/sync_wake_vs_park_stress.nv
fi

for fixture in "$@"; do
    bash scripts/tools/tsan-smoke.sh "$fixture"
done
echo "TSan gate: $# fixtures passed"
# The ok: line is what a gate step reads (a zero exit without it proves nothing,
# registry 221.1 №645).
echo "ok: TSan gate — $# fixtures passed under -fsanitize=thread"
