#!/usr/bin/env bash
# Проба «overflow-lane-hang»: та же фикстура без проверок счётчика —
# потерянный notify показан висением (код 124). Выход 0 —
# ожидаемый исход; 1 — нарушение (101 = паника assert: счётчик после ожидания
# читается не нулём). Дерево «дефект жив» — откат коммита baa62c380 правкой
# std/src/concurrency/nvchan.nv с сохранением дверей наблюдения
# (parked_recv_count / parked_send_count). Носитель — рядом, nvchan_overflow_hang_witness.nv.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build "$(dirname "${BASH_SOURCE[0]}")/nvchan_overflow_hang_witness.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ $rc -eq 0 ] || { echo "проба: код $rc (101 = паника assert)"; printf '%s\n' "$out" | tail -1; exit 1; }
printf '%s' "$out" | grep -qx 'nvchan overflow lane count ok' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
