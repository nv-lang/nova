#!/usr/bin/env bash
# Проба «gc-static-root-last-page»: последняя страница невыровненного корня
# не читается частичной сборкой инкрементального коллектора bdw-gc 8.2.6.
#
# Часть 1 (всегда): автономная программа libgc-static-root-last-page.c против
# складской libgc машины, инкрементальный режим включён явно. Три режима:
#   last-page  — 16 ячеек в последней странице невыровненного диапазона;
#   first-page — контроль: тот же диапазон, ячейки в первой странице;
#   none       — контроль: те же ячейки, диапазон никем не зарегистрирован.
# Объект публикуется сразу после завершившейся сборки; публикация перед
# частичной сборкой теряется. Выход 0 — дефект жив: в last-page есть потери,
# в first-page их нет; 1 — иначе (ядро или libgc без soft-dirty, починенная
# libgc).
#
# Часть 2 (если задан GC_CARRIER_BIN): носитель уровня рантайма — собранный
# бинарник стресса cancel-vs-handoff-segv из дерева, где дефект жив (дерево
# без реестра корней: база 1049a2faa с отчётом 2026-12-08-gc-incremental-roots),
# N прогонов, NOVA_MAXPROCS=2, NOVA_GC_INCREMENTAL=1, NOVA_GC_MARK_PINS=0.
# Печатает ok / SIGSEGV / вис. На базе переделки (276f2de1a) тот же стресс
# чист и без правки — носителем не является.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
gcc -O1 "$HERE/libgc-static-root-last-page.c" -o "$BIN/lslp" -lgc || { echo "проба: сборка не удалась (нужны gcc и libgc-dev)"; exit 1; }
rc=1
for m in none last-page first-page; do
    out="$("$BIN/lslp" $m)"; code=$?
    echo "проба: $out (код $code)"
    case "$m" in last-page) lp="$code";; first-page) fp="$code";; esac
done
# last-page: 0 = есть потери; first-page: 1 = потерь нет.
[ "${lp:-1}" -eq 0 ] && [ "${fp:-0}" -eq 1 ] && rc=0
if [ -n "${GC_CARRIER_BIN:-}" ]; then
    segv=0; hang=0; ok=0
    for i in $(seq 1 "${N:-30}"); do
        out="$(NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL=1 NOVA_GC_MARK_PINS=0 timeout 20 "$GC_CARRIER_BIN" 2>/dev/null)"; code=$?
        case "$code" in
            139) segv=$((segv+1));;
            0) if printf '%s' "$out" | grep -q finished; then ok=$((ok+1)); else hang=$((hang+1)); fi;;
            *) hang=$((hang+1));;
        esac
    done
    echo "носитель: ok=$ok SIGSEGV=$segv вис=$hang из ${N:-30} (NOVA_MAXPROCS=2, NOVA_GC_INCREMENTAL=1)"
    [ "$segv" -gt 0 ] || [ "$hang" -gt 0 ] || rc=1
fi
exit $rc
