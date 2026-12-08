#!/usr/bin/env bash
# Проба «spawn-after-stop» — вопрос владельцу, не носитель: что значит spawn
# после ЗАВЕРШЁННОЙ runtime.shutdown()? Кодоген по nova_runtime_is_initialized()
# уходит в кооперативный запасной путь, файбер исполняется на главном потоке.
# Выход 0 — дерево держит поведение корпуса (так делает CU spec_tests/conformance);
# 1 — spawn после остановки отказывает: CU в дорожке --full станет красным.
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-rr-runtime-c/spawn-after-stop/spawn-after-stop.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(env NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc, вывод: $out"; exit 1; }
printf '%s\n' "$out" | grep -q 'never ran' || { echo "проба: файбер после остановки не исполнился: $out"; exit 1; }
echo "проба ok: spawn после остановки идёт кооперативно (поведение корпуса)"
