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
# В. СГЕНЕРИРОВАННЫЙ C (базы нет, нарушение = красный): C-код OnceCell[T] и
#    Lazy[T] пишет компилятор (compiler-codegen/src/codegen/emit_c.rs), а не
#    рука в nova_rt — раздел А его не видит, и он будил по слоту и крутился в
#    for(;;) вне базы. Страж собирает носитель
#    spec_tests/conformance/standalone/oncecell_lazy_wait_rules.nv,
#    оставляет C (--keep-artifacts) и читает два тела, которые ждут:
#    get_or_init() и force() каждой инстанции.
#      codegen_wait_by_slot   — nova_sched_wake( в сгенерированном C [правило 2]
#      codegen_wait_spin      — for(;;) / while (1) / _nova_cpu_yield в теле
#                               ожидания [правило 4]
#      codegen_wait_node      — узел ожидающего опубликован до ожидания
#                               (_nova_node_init) и ожидание идёт через один
#                               вход ядра (_nova_wait_handoff) [правило 2]
#      codegen_wake_order     — будящий берёт список и будит по указателю
#                               (_nova_node_wake) ПОД замком примитива, до его
#                               отпирания [правила 2, 3, 6]
#      codegen_state_words    — состояние клетки — одно слово `state` [правило 6]
#    Компилятор: $NOVA_BIN, иначе nova-cli/target/release/nova. Нет носителя —
#    раздел пропущен (игрушечная репа самотеста); носитель есть, компилятора
#    нет — красный.
#
# НЕ ПРОВЕРЯЕТ: качество самих сайтов (ratchet судит число, не смысл — норму
#    судит приёмка); правило 1 (одно слово состояния — его держит §0.5 и
#    check-single-mco-resume); правило 8 — его держат фикстуры.
#
# ИСПОЛЬЗОВАНИЕ:
#   scripts/guards/check-vela-wait-discipline.sh [корень-репы]
# Выход: 0 — все счётчики ≤ базы и жёсткие правила целы; 1 — рост или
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

# В. Сгенерированный C OnceCell[T] / Lazy[T].
CARRIER="$REPO_ROOT/spec_tests/conformance/standalone/oncecell_lazy_wait_rules.nv"
if [ ! -f "$CARRIER" ]; then
    echo "  - codegen: нет носителя $CARRIER — раздел пропущен"
else
    NOVA_BIN="${NOVA_BIN:-$REPO_ROOT/nova-cli/target/release/nova}"
    if [ ! -x "$NOVA_BIN" ]; then
        echo "  ✗ codegen: компилятор не собран ($NOVA_BIN; cd nova-cli && cargo build --release)" >&2
        status=1
    else
        if [ -n "${BB_THREAD_STORAGE:-}" ]; then
            mkdir -p -- "$BB_THREAD_STORAGE/scratchpad"
            cg_work="$(mktemp -d -- "$BB_THREAD_STORAGE/scratchpad/vela-codegen.XXXXXXXX")"
        else
            cg_work="$(mktemp -d -- "${TMPDIR:-/tmp}/vela-codegen.XXXXXXXX")"
        fi
        trap 'rm -rf -- "$cg_work"' EXIT
        # Кэш сборки не замечает смены заголовков: носитель собирается мимо кэша.
        if ! TMPDIR="$cg_work" NOVA_CACHE=0 "$NOVA_BIN" build "$CARRIER" \
                --toolchain clang --keep-artifacts -o "$cg_work/carrier.bin" \
                > "$cg_work/build.log" 2>&1; then
            echo "  ✗ codegen: носитель не собрался (лог: $cg_work/build.log):" >&2
            tail -5 -- "$cg_work/build.log" | sed 's/^/      /' >&2
            trap - EXIT
            status=1
        else
            cg_fail=0
            # cg_bad <ключ> <что> — записать нарушение раздела В.
            cg_bad() {
                echo "  ✗ $1: $2" >&2
                cg_fail=1
            }
            # cg_ok <ключ> — строка «=» раздела В (по одному ключу на носитель).
            cg_ok() { echo "  = $1"; }
            # Тело одного ОПРЕДЕЛЕНИЯ C-функции (не места вызова): от строки
            # определения `static ... <Имя><подпись>` до закрывающей скобки в
            # колонке 0. $1 = подпись метода, $2 = C-файл.
            cg_fn_body() {
                awk -v sig="$1" '
                    !open && index($0, sig) {
                        i = index($0, sig)
                        if ($0 ~ /^static / && i > 1 && substr($0, i - 1, 1) ~ /[A-Za-z_0-9]/) open = 1
                    }
                    open { print; if ($0 == "}") exit }' "$2"
            }
            cg_have=0
            while IFS= read -r cg_c; do
                grep -q -- '_method_get_or_init(' "$cg_c" || continue
                cg_have=1
                # codegen_wait_by_slot: весь файл, не только тело ожидания.
                if grep -q -- 'nova_sched_wake(' "$cg_c"; then
                    cg_bad codegen_wait_by_slot "nova_sched_wake( в сгенерированном C ($cg_c)"
                fi
                # codegen_state_words: состояние клетки — одно слово `state`.
                if grep -q -- 'has_value' "$cg_c"; then
                    cg_bad codegen_state_words "has_value — второе слово состояния рядом со state в сгенерированном C ($cg_c)"
                fi
                for cg_sig in '_method_get_or_init(' '_method_force('; do
                    # метода в этом файле нет (другая инстанция) — не его судят
                    grep -q -- "$cg_sig" "$cg_c" || continue
                    cg_body="$(cg_fn_body "$cg_sig" "$cg_c")"
                    if [ -z "$cg_body" ]; then
                        cg_bad codegen_wait_node "определение с $cg_sig не найдено в $cg_c"
                        continue
                    fi
                    cg_where="в $(printf '%s\n' "$cg_body" | head -1 | sed -E 's/^static (inline )?[^ ]+ //; s/[ (].*//') ($cg_c)"
                    # codegen_wait_spin (правило 4): в теле ожидания нет цикла без предела.
                    if printf '%s\n' "$cg_body" | grep -Eq -- 'for ?\(\;;\)|while ?\((1|true)\)|_nova_cpu_yield'; then
                        cg_bad codegen_wait_spin "ожидание без предела $cg_where"
                    fi
                    # codegen_wait_node (правило 2): узел ожидающего инициализирован,
                    # опубликован в списке ДО ожидания, ожидание — через один вход ядра.
                    cg_line() { printf '%s\n' "$cg_body" | grep -n -F -- "$1" | "$2" -1 | cut -d: -f1; }
                    cg_link="$(cg_line '->waiters = &' head -1)"
                    cg_wait="$(cg_line '_nova_wait_handoff(&_h,' head -1)"
                    if ! printf '%s\n' "$cg_body" | grep -q -- '_nova_node_init(&'; then
                        cg_bad codegen_wait_node "узел ожидающего не инициализирован $cg_where"
                    elif [ -z "$cg_link" ] || [ -z "$cg_wait" ] || [ "$cg_link" -ge "$cg_wait" ]; then
                        cg_bad codegen_wait_node "запись ожидающего не опубликована до ожидания $cg_where"
                    fi
                    # codegen_wake_order (правила 2, 3, 6): будящий берёт список и будит
                    # по указателю ПОД замком примитива, до его отпирания.
                    cg_lock="$(cg_line 'nova_park_mutex_lock(&' tail -1)"
                    cg_take="$(cg_line '->waiters = NULL;' head -1)"
                    cg_wake="$(cg_line '_nova_node_wake(&' head -1)"
                    cg_unlock="$(cg_line 'nova_park_mutex_unlock(&' tail -1)"
                    if [ -z "$cg_lock" ] || [ -z "$cg_take" ] || [ -z "$cg_wake" ] || [ -z "$cg_unlock" ] \
                            || [ "$cg_lock" -ge "$cg_take" ] || [ "$cg_take" -ge "$cg_wake" ] \
                            || [ "$cg_wake" -ge "$cg_unlock" ]; then
                        cg_bad codegen_wake_order "замок < взять список < будить по указателю < отпереть — нарушено $cg_where"
                    fi
                done
            done < <(find "$cg_work" -type f -name '*.c')
            if [ "$cg_have" -eq 0 ]; then
                cg_bad codegen_wait_node "носитель не содержит инстанции OnceCell[T]"
            fi
            if [ "$cg_fail" -ne 0 ]; then
                echo "  (лог сборки носителя сохранён: $cg_work)" >&2
                trap - EXIT
                status=1
            else
                cg_ok "codegen_wait_by_slot: 0"
                cg_ok "codegen_wait_spin: 0"
                cg_ok "codegen_wait_node: узел опубликован, ожидание через _nova_wait_handoff"
                cg_ok "codegen_wake_order: список взят и разбужен по указателю под замком"
                cg_ok "codegen_state_words: одно слово state"
            fi
        fi
    fi
fi

if [ "$status" -ne 0 ]; then
    echo "check-vela-wait-discipline: FAIL" >&2
    exit 1
fi
echo "check-vela-wait-discipline: OK"
exit 0
