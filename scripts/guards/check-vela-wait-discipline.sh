#!/usr/bin/env bash
# scripts/guards/check-vela-wait-discipline.sh — дисциплина ожидания в Vela:
# восемь правил ожидания (docs/dev/mn-coding-conventions.md §16, стандарт
# индустрии, согласовано владельцем 2026-12-08) держатся машиной, а не памятью.
#
# ЗАЧЕМ. Аудит Vela (нить thr_nkd2kf9yfa, 2026-12-08) нашёл 16 нарушений с
# чередованиями; почти все — одно и то же: правило, которое держалось
# соглашением на N сайтах. Пробуждение «по слоту вслепую» стояло на ~70 сайтах,
# проверка тождества — на одном; веер отмены расширялся шесть раз, каждый раз
# новым адресатом; спин без предела и без safepoint оказался в точке
# наблюдаемого зависания nvchan (Condvar.wait, повторный захват cv->mu).
#
# ЧТО ПРОВЕРЯЕТ. Два рода правил.
#
# А. ХРАПОВИК (только вниз или равно) по пяти счётчикам sites-ов в
#    `compiler-codegen/nova_rt/*.{c,h}` (без minicoro.h, libuv/, test_*.c):
#      wake_by_slot        — вызовов nova_sched_wake(          [правило 2]
#      spin_yields         — вызовов _nova_cpu_yield() и sched_yield(  [правило 4]
#      cancel_fanout_calls — вызовов nova_scope_deliver_cancel( [правило 5]
#      worker_wake_sends   — вызовов uv_async_send(            [правило 7]
#      resume_sites        — вызовов mco_yield( вне nova_gopark  [правило 3]
#    Новый сайт любого рода — красный гейт. Снижение — обнови базу вниз тем же
#    коммитом (причина строкой-комментарием рядом, check-ratchet-moves.sh).
#
# Б. ЖЁСТКОЕ ПРАВИЛО (базы нет, нарушение = красный):
#      deferred_unlock: запись в _nova_park_unlock_fn / _nova_park_unlock_arg
#      разрешена ТОЛЬКО в nova_sched.h::nova_gopark — замок отпирает тот, кто
#      запер, и сразу (правило 3); «воркер отпирает потом» из второго места —
#      это тот класс, на котором держится остаток D442.
#
# НЕ ПРОВЕРЯЕТ: качество самих сайтов (ratchet судит число, не смысл — норму
#    судит приёмка); правило 1 (одно слово состояния — его держит §0.5 и
#    check-single-mco-resume); правило 6 и 8 — их держат фикстуры.
#
# ИСПОЛЬЗОВАНИЕ:
#   scripts/guards/check-vela-wait-discipline.sh [корень-репы]
# Выход: 0 — все счётчики ≤ базы и жёсткое правило цело; 1 — рост или
# нарушение жёсткого правила (печатает какой счётчик и на сколько).
# План: docs/plans/278-defect-hunter-agent.md (трек vela — приёмка разработок
#   Vela охотой по клеткам «модуль × правило»). Реестр 221.1: записи №TBD
#   «RwLock: писатель, ушедший из очереди отменой…», «Barrier: отменённый
#   ожидающий не возвращал место в раунде».
# Селфтест: scripts/guards/selftest/test-check-vela-wait-discipline.sh
# Реестр храповиков: scripts/guards/RATCHETS.md

set -uo pipefail
export LC_ALL=C

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
REPO_ROOT="${1:-$(cd "$SCRIPT_DIR/../.." && pwd)}"
BASE_FILE="$SCRIPT_DIR/vela-wait-discipline.baseline"
RT="$REPO_ROOT/compiler-codegen/nova_rt"

[ -d "$RT" ] || { echo "check-vela-wait-discipline: нет каталога $RT" >&2; exit 1; }
[ -f "$BASE_FILE" ] || { echo "check-vela-wait-discipline: нет файла базы $BASE_FILE" >&2; exit 1; }

# Файлы рантайма, которые судит страж: код Vela без третьих сторон и тестов.
rt_files() {
    find "$RT" -maxdepth 1 -type f \( -name '*.c' -o -name '*.h' \) \
        ! -name 'minicoro.h' ! -name 'test_*.c' | LC_ALL=C sort
}

# Число строк с хотя бы одним срабатыванием образца (не числом срабатываний:
# строка = сайт, две одинаковые операции в одной строке — один сайт).
count_lines() { # $1 = egrep-образец
    rt_files | xargs grep -E -- "$1" 2>/dev/null | wc -l | tr -d '[:space:]'
}

# Число вызовов образца вне строк, где он ОБЪЯВЛЕН.
count_calls() { # $1 = имя вызова с открывающей скобкой, $2 = образец строки-объявления
    rt_files | xargs grep -E -e "$1" 2>/dev/null | grep -Ev -- "$2" | wc -l | tr -d '[:space:]'
}

status=0
ratchet() { # $1 = ключ, $2 = фактическое значение, $3 = правило
    local key="$1" val="$2" rule="$3"
    local base
    base="$(grep -E "^${key} " "$BASE_FILE" | tail -1 | awk '{print $2}')"
    if [ -z "$base" ]; then
        echo "  ✗ $key: нет строки в базе $BASE_FILE" >&2
        status=1
        return
    fi
    if [ "$val" -gt "$base" ]; then
        echo "  ✗ $key: $val > базы $base (+$((val - base))) — правило $rule" >&2
        status=1
    elif [ "$val" -lt "$base" ]; then
        echo "  ↓ $key: $val < базы $base — улучшилось, опусти базу тем же коммитом (с причиной строкой-комментарием)" >&2
    else
        echo "  = $key: $val"
    fi
}

count_resume_sites() {
    # mco_yield( — сайтов передачи управления; nova_gopark — единственный
    # законный (плюс nova_join_yield_to_resumer и main-flow, внесённые в базу).
    rt_files | xargs grep -E -e 'mco_yield\(' 2>/dev/null | wc -l | tr -d '[:space:]'
}

echo "check-vela-wait-discipline: $RT"

ratchet wake_by_slot        "$(count_calls 'nova_sched_wake\(' 'void[[:space:]]+nova_sched_wake\(')"        "2 (будят по указателю, не по слоту)"
ratchet spin_yields         "$(count_lines '_nova_cpu_yield\(\)|sched_yield\(')"                            "4 (никакого вращения без предела)"
ratchet cancel_fanout_calls "$(count_calls 'nova_scope_deliver_cancel\(' 'void[[:space:]]+nova_scope_deliver_cancel\(')" "5 (отмена — флаг, а не действие)"
ratchet worker_wake_sends   "$(count_calls 'uv_async_send\(' 'void[[:space:]]+uv_async_send\(')"              "7 (воркер засыпает по правилу)"
ratchet resume_sites        "$(count_resume_sites)"                                                        "3 (спишь через одну функцию парковки)"

# Б. Жёсткое правило: отложенное отпирание пишется только в nova_gopark.
# Обнуление (clear после возврата из park) и определение TLS в effects.c —
# законны: судится только передача НЕпустого колбэка.
deferred_bad="$(rt_files | grep -v '/nova_sched\.h$' | xargs grep -En -- '_nova_park_unlock_(fn|arg)[[:space:]]*=[[:space:]]*[^= \t]' 2>/dev/null | grep -v 'NULL' || true)"
if [ -n "$deferred_bad" ]; then
    echo "  ✗ deferred_unlock: запись в _nova_park_unlock_fn/arg вне nova_sched.h (правило 3):" >&2
    echo "$deferred_bad" | sed 's/^/      /' >&2
    status=1
else
    echo "  = deferred_unlock: только nova_sched.h"
fi

if [ "$status" -ne 0 ]; then
    echo "check-vela-wait-discipline: FAIL" >&2
    exit 1
fi
echo "check-vela-wait-discipline: OK"
exit 0
