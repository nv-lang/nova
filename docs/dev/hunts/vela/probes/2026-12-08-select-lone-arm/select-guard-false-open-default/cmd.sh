#!/usr/bin/env bash
# Проба «select-guard-false-open-default»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить 10 раз; печатает исходы.
# Файл пробы лежит рядом. Выход 0 — проба прогналась (исход читай в строках «rc=»); 1 — сборка не удалась.
# Никакого ожидаемого исхода не несёт: поведение охранителя ждёт нормы.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
cd "$ROOT" || exit 9
"$ROOT/nova-cli/target/release/nova" build "$HERE/x.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
for i in 1 2 3 4 5 6 7 8 9 10; do
    out="$(NOVA_MAXPROCS=4 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
    printf 'rc=%s %s\n' "$rc" "$(printf '%s' "$out" | tr '\n' '|')"
done | sort | uniq -c
