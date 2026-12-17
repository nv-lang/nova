#!/usr/bin/env bash
# Проба охоты 2026-12-17 по счётчикам стража дисциплины ожидания: раздел А
# (храповик) на ленивом обработчике сигналов eventloop.c. Ожидание: база
# дерева не менялась, страж печатает рост spin_yields и worker_wake_sends на
# lazy_quiesce (eventloop.c, sched_yield без предела) и lazy_capture
# (uv_async_send мимо одной двери пробуждения). Вывод дословно — в
# expected.txt этого каталога.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
cd "$ROOT"
echo "sites in compiler-codegen/nova_rt/eventloop.c:"
grep -nE '_nova_cpu_yield\(\)|sched_yield\(|uv_async_send\(' compiler-codegen/nova_rt/eventloop.c
echo "--- guard (section A, --runtime-only):"
bash scripts/guards/check-vela-wait-discipline.sh "$ROOT" --runtime-only 2>&1
echo "guard exit: $?"
