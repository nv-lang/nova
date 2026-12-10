#!/usr/bin/env bash
# Пробы отчёта 2026-12-09-tl-park-unlock-tls-slot: носители на дереве БЕЗ правки.
#
#   cmd.sh [прогонов на клетку, по умолчанию 40]
#
# Две фикстуры (nvchan_park_unlock_tls_slot_stress — копия из коммита 396af6cc6,
# nvchan_mpmc_ring_stress — корпус) в трёх клетках числа воркеров: NOVA_MAXPROCS=2,
# =4 и без лимита. Обе собираются clang -O2 (release) на текущем дереве и гоняются
# прямыми запусками по одной, с NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 и с вооружённым
# watchdog-дампом (2 с). Зависший запуск = код 124 от `timeout 120`, его вывод
# сохраняется как HANG.*. Итог — строки RESULT; скрипт кладёт их в run_cells.log (игнорируется по `*.log`), cmd.sh копирует в run_cells-results.txt.
# Перед каждой клеткой скрипт ждёт минутной нагрузки ниже 24 (не дольше 15 минут).
# Выход 0 — все прогоны закончились (каким угодно кодом); 3 — нет бинарника.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
NOVA="${NOVA_REPO_ROOT:-$ROOT}/nova-cli/target/release/nova"
N="${1:-40}"
WORK="$(mktemp -d)"
MARK="$(mktemp)"
cleanup() { rm -rf "$WORK" "$MARK"; }
trap cleanup EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0

build() {  # <fixture name> <source> <relative binary path>
  local name="$1" src="$2" dst="$3" fx="$ROOT/spec_tests/conformance/standalone/$1.nv" bin
  cp "$src" "$fx"
  touch "$MARK"
  "$NOVA" test spec_tests --filter "$name" --mode release --keep-artifacts --timeout 60 2>&1 \
    | grep -a '^PASS: \|^FAIL ' | cut -c1-160
  rm -f "$fx"
  bin="$(find /tmp -maxdepth 3 -name "$name" -type f -newer "$MARK" 2>/dev/null | head -1)"
  [ -n "$bin" ] || { echo "cmd.sh: бинарник $name не найден"; return 3; }
  mkdir -p "$WORK/$(dirname "$dst")" && cp "$bin" "$WORK/$dst"
}

build nvchan_park_unlock_tls_slot_stress "$HERE/../gopark-yield-asm/nvchan_park_unlock_tls_slot_stress.nv.txt" cell-release-clang/bin || exit 3
build nvchan_mpmc_ring_stress "$ROOT/spec_tests/conformance/standalone/nvchan_mpmc_ring_stress.nv" ring-release-clang || exit 3
echo "built $(date +%T); load1=$(cut -d' ' -f1 /proc/loadavg); cores=$(nproc)"
bash "$HERE/run_cells.sh" "$WORK" "$N"
rc=$?
cp "$WORK/run_cells.log" "$HERE/run_cells-results.txt"
for f in "$WORK"/HANG.* "$WORK"/FAIL.*; do [ -e "$f" ] && cp "$f" "$HERE/"; done
echo "log: $HERE/run_cells-results.txt"
exit "$rc"
