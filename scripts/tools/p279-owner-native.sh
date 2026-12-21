#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Linux. Run through nova-heavy-slot --targeted. Mutate scratch copies only.
set -euo pipefail
ulimit -c 0
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -R compiler-codegen/nova_rt "$work/"
src="$work/owner.c"
export GC_MARKERS=2
for fault in none owner wait slot early rollback retry callback steal route; do
    echo "Testing $fault"
    cp compiler-codegen/nova_rt/runtime.c "$work/nova_rt/"
    cp spec_tests/conformance/standalone/p279_owner/owner.c "$work/owner.c"
    case $fault in
        owner) sed -i 's/if (slot->generation != ticket.generation) continue;/if (false) continue;/' "$work/nova_rt/runtime.c" ;;
        wait) sed -i 's/ticket.wait != wait->id/false/' "$work/nova_rt/runtime.c" ;;
        slot) sed -i 's/ticket.slot != (uintptr_t)slot/false/' "$work/nova_rt/runtime.c" ;;
        early) sed -i 's/if (!--pin->resources && !pin->borrowed)/if (true)/' "$work/nova_rt/runtime.c" ;;
        rollback) sed -i 's/_nova_fail_top->rollback_pin = nova_pin_cleaned;/return NULL;/' "$work/nova_rt/runtime.c" ;;
        retry) sed -i 's/if (p->key == key) NOVA_THROW/if (false) NOVA_THROW/' "$work/nova_rt/runtime.c" ;;
        callback) sed -i 's/return generation > 0 && generation == local_owner.generation;/return generation > 0;/' "$work/nova_rt/runtime.c" ;;
        steal) sed -i '/nova_runq_put(\&source/i\    nova_owner_publish_generation(\&free_ctx, INT32_MAX);' "$src" ;;
        route) sed -i 's/if (nova_wake_signal(slot->bell)) abort();/nova_runtime_signal_main();/' "$work/nova_rt/runtime.c" ;;
    esac
    clang -O1 -ffunction-sections -fdata-sections -Wl,--gc-sections -D_GNU_SOURCE \
        -DNOVA_USE_LIBUV=1 -DNOVA_GC_BOEHM -DGC_THREADS -I "$work" -I /usr/include/gc \
        "$src" "$work"/nova_rt/{alloc_boehm,effects,fibers,fiber_arena,fiber_arena_win,fiber_stats,runtime,driver,typeid,segv_diag,net,fs,process,eventloop}.c \
        -luv -lgc -pthread -ldl -lrt -lm -o "$work/test"
    for workers in 1 4; do
        rc=0
        NOVA_MAXPROCS=$workers timeout -k 2 6 "$work/test" || rc=$?
        echo "$fault/$workers: $rc"
        case "$fault/$rc" in
            none/0|owner/134|wait/134|slot/134|early/134|rollback/134|retry/134|callback/134|steal/134|route/124) ;;
            *) exit 1 ;;
        esac
    done
done
