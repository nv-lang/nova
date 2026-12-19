#!/usr/bin/env bash
set -eu
f=spec/decisions/06-concurrency.md
grep -nF 'export external fn Mutex mut @lock_for(timeout Duration) -> bool' "$f"
grep -nF 'Для Mutex методы try_lock и lock_for возвращают `Option[MutexGuard]`.' "$f"
if sed -n '/^## D169\./,/^## D170\./p' "$f" | grep -nE 'D174|№2501'; then
    echo 'Recheck the D169 cross-reference.' >&2
    exit 1
fi
