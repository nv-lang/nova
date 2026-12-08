#!/usr/bin/env bash
# Проба «pump-sleep»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить N
# раз, печатая время каждого прогона. Выход 0 — дефект жив: хоть один прогон
# дольше 10 с или повис (код 124); 1 — все быстрые (тогда обе фикстуры
# зелёные, и это записывается в реестре).
# Дефект: насос вложенной области (nova_runtime_worker_pump_scope, шаг 5)
# при пустых очередях спал слепой миллисекундой, не слушая собственный
# wake_handle. Семь файберов, 4000 вложенных областей в каждом: ребёнок
# принимает из свежего канала, сосед отправляет. Дети на другом воркере
# завершаются за микросекунды, join всё равно платит миллисекунду за раунд:
# 28 000 раундов — 18 с на двух воркерах, 5 с на двадцати.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-6}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build "$(dirname "$0")/pump-sleep.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
slow=0; hangs=0
for i in $(seq 1 "$N"); do
    s="$(date +%s%N)"
    NOVA_MAXPROCS=2 timeout 30 "$BIN/probe" >/dev/null 2>&1; rc=$?
    ms=$(( ($(date +%s%N) - s) / 1000000 ))
    printf 'прогон %d: код %d, %d мс\n' "$i" "$rc" "$ms"
    case "$rc" in 124) hangs=$((hangs+1));; 0) [ "$ms" -gt 10000 ] && slow=$((slow+1));; esac
done
echo "проба: висов $hangs, медленных (более 10 с) $slow из $N (NOVA_MAXPROCS=2)"
[ "$hangs" -gt 0 ] || [ "$slow" -gt 0 ]
