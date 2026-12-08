#!/usr/bin/env bash
# Проба «nested-empty-child-ordered»: два упорядоченных варианта носителя
# «cancel-vs-scope-exit», собрать из дерева $NOVA_REPO_ROOT и запустить каждый
# N раз с NOVA_MAXPROCS=2. Отмена здесь НЕ гонится с выходом области:
#   после_выхода  — отменяющий ждёт сигнала о выходе вложенной области;
#   после_входа   — отменяющий ждёт сигнала из тела вложенной области до
#                   порождения ребёнка.
# Выход 0 — хотя бы один прогон висит (код 124): потеря ребёнка вложенной
# областью жива; 1 — все прогоны чисты. Вис есть и без доставки отмены, и на
# дереве без исправления гонки (на этой машине 19 из 30 и 7 из 30 без него).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
# `nova build` ищет nova.toml от текущего каталога: собираем из корня.
cd "$ROOT"
N="${N:-30}"
HERE="$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/nested-empty-child-ordered"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
NOVA="$(cd "$ROOT/nova-cli/target/release" 2>/dev/null && pwd)/nova"
[ -x "$NOVA" ] || NOVA="$ROOT/nova-cli/target/release/nova"
total=0
for v in scope_exit_ordered_after scope_exit_ordered_bound; do
    "$NOVA" build "$HERE/$v.nv" -o "$BIN/$v" >/dev/null 2>&1 || { echo "проба: сборка $v не удалась"; exit 1; }
    hang=0; ok=0; bad=0
    for i in $(seq 1 "$N"); do
        NOVA_MAXPROCS=2 timeout 20 "$BIN/$v" >/dev/null 2>&1; rc=$?
        case "$rc" in 0) ok=$((ok+1));; 124) hang=$((hang+1));; *) bad=$((bad+1));; esac
    done
    echo "проба: $v — висит $hang, падает $bad, чисто $ok из $N (NOVA_MAXPROCS=2)"
    total=$((total+hang))
done
[ "$total" -gt 0 ]
