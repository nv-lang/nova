#!/usr/bin/env bash
# Проба «unlock-two-word» (CX4, п. 2 задачи: цена освобождения парковочного
# мьютекса без ожидающих). Микробенч: неконкурирующий захват + освобождение,
# три варианта освобождения (unlock_variants.c.txt):
#   exchange  — дерево: обмен словом (sync.h, nova_park_mutex_unlock), стоек;
#   store     — только release-store: теряет позднего спящего
#               (парк-дверь точка 7, park_mutex_unlock_late_sleeper, CX8);
#   twoword   — release-store, затем seq_cst-чтение СВОЕГО слова спящих
#               (спящий: счётчик++ seq_cst, затем обмен словом замка).
# Показывает только ЦЕНУ. Вариант twoword в дерево не принят: носителя
# «ожидающий появился между записью и чтением — пробуждение не потеряно»
# построить нельзя (разбор — в отчёте CX4), обмен остаётся.
# Аргумент — число раундов на вариант (по умолчанию 200), минимум берётся по
# 5 повторам в раунде; таблица — min и медиана по раундам, нс на захват+освобождение.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
cp "$HERE/unlock_variants.c.txt" "$WORK/unlock_variants.c"
gcc -O2 -o "$WORK/ub" "$WORK/unlock_variants.c" || { echo "проба: сборка не удалась"; exit 2; }
"$WORK/ub" "${ROUNDS:-200}"
