#!/usr/bin/env bash
# Проба «dispatch-under-lock»: оба носителя (Mutex и Semaphore) из дерева
# $NOVA_REPO_ROOT. Выход 0 — оба зелёные; 1 — нарушение.
# RED показывается саботажем: sabotage-dispatch-now.patch рядом с этим файлом
# (диспетчеризация в момент выигрыша пробуждения, ПОД замком примитива —
# порядок базы до перепридания). Применить на дереве с исправлением:
#   git apply docs/dev/hunts/vela/probes/2026-12-09-cx4-deferred-dispatch/dispatch-under-lock/sabotage-dispatch-now.patch
#   NOVA_REPO_ROOT=<корень> bash .../dispatch-under-lock/cmd.sh      # RED 16 из 16
#   git apply -R .../sabotage-dispatch-now.patch                       # GREEN
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
rc=0
for name in mutex semaphore; do
    "$ROOT/nova-cli/target/release/nova" build \
        "$ROOT/spec_tests/conformance/standalone/${name}_wake_deferred_dispatch.nv" \
        -o "$BIN/$name" >/dev/null 2>&1 || { echo "проба: сборка $name не удалась"; exit 1; }
    for i in 1 2 3 4 5; do
        out="$(cd "$BIN" && NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL=0 timeout 20 "./$name" 2>&1)"; r=$?
        [ "$r" -eq 0 ] || { echo "проба $name: код $r (124 = висение)"; rc=1; break; }
        printf '%s' "$out" | grep -qx "${name} deferred dispatch ok" || { echo "проба $name, запуск $i: $out"; rc=1; }
    done
done
[ "$rc" -eq 0 ] && echo "проба ok"
exit $rc
