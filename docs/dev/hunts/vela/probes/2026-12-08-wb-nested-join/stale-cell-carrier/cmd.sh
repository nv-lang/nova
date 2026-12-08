#!/usr/bin/env bash
# Проба «stale-cell-carrier»: собрать пробу из дерева $NOVA_REPO_ROOT и
# запустить N раз с NOVA_MAXPROCS=2. Выход 0 — дефект жив хотя бы в одном
# прогоне (вис дольше таймаута); 1 — ни в одном (тогда проба обязана стать
# фикстурой корпуса — она и стала: fiber_stale_cell_carrier.nv).
# Дефект: устаревший носитель слота. Файбер A уходит из fiber_park_until по
# пути «предикат истинен после публикации» — флаг слота снимается, носитель
# (parked_co[slot]) остаётся именовать A. Намёк по старой клетке резолвит
# мёртвую корутину, чей блок контекста уже унаследовал другой файбер: того
# переводят в DISPATCHED и не ставят ни в одну очередь, его собственное
# пробуждение находит пустую клетку. Одна попытка = A, область с тремя
# короткими файберами (переработка контекстов), 300 устаревших намёков,
# затем настоящее пробуждение жертвы. 20 попыток.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-3}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build "$(dirname "$0")/stale-cell-carrier.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
hangs=0; lost=0; clean=0
for i in $(seq 1 "$N"); do
    out="$(NOVA_MAXPROCS=2 timeout 15 "$BIN/probe" 2>/dev/null)"; rc=$?
    case "$rc" in
        124) hangs=$((hangs+1));;
        0)   if [ "$out" = "stale carrier lost=0 of 20" ]; then clean=$((clean+1)); else lost=$((lost+1)); fi;;
        *)   echo "проба: прогон $i: код $rc";;
    esac
done
echo "проба: висов $hangs, прогонов с потерями $lost, чистых $clean из $N (NOVA_MAXPROCS=2)"
[ "$hangs" -gt 0 ] || [ "$lost" -gt 0 ]
