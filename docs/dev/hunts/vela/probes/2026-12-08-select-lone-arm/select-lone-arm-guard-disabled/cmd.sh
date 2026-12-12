#!/usr/bin/env bash
# Проба «select-lone-arm-guard-disabled»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить. Файл пробы лежит рядом.
# Выход 0 — проба прогналась и дерево ведёт себя как до правки (значение взято, охрани́тель спрошен после, выход без ветви);
# 2 — дерево ведёт себя иначе (норма записана — перенеси пробу в фикстуру); 1 — прочее.
# Это НЕ норма: поведение единственной ветви с ложным охрани́телем ждёт слова владельца.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
cd "$ROOT" || exit 9
"$ROOT/nova-cli/target/release/nova" build "$HERE/guard_disabled.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(NOVA_MAXPROCS=1 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -ne 124 ] || { echo "проба: висение"; exit 1; }
printf '%s' "$out" | grep -qF 'fell through' && printf '%s' "$out" | grep -qF 'left None' && { echo "проба: прежнее поведение (значение потеряно) — ждёт нормы"; exit 0; }
echo "проба: иное поведение, rc=$rc: $out"
exit 2
