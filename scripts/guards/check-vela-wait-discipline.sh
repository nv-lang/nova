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
# ЧТО ПРОВЕРЯЕТ. Три рода правил.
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
# В. СГЕНЕРИРОВАННЫЙ C (базы нет, нарушение = красный). Ожидание пишет не
#    только рука в nova_rt: часть сайтов ожидания генерирует компилятор
#    (compiler-codegen/src/codegen/emit_c.rs) — раздел А их не видит, а будил
#    он по слоту и крутился в for(;;) вне базы (c87024c42). Страж собирает два
#    носителя, оставляет C (--keep-artifacts) и читает его целиком.
#    Носители (spec_tests/conformance/standalone/):
#      oncecell_lazy_wait_rules.nv — OnceCell[T].get_or_init / Lazy[T].force;
#      wait_rules_codegen.nv — каналы send/recv и `match ch.rx.recv()`,
#        select (два рукава и ОДИН рукав с охраной — приём и отправка),
#        supervised + spawn (join детей), detach + runtime.drain_orphans(),
#        sleep, вызов `#blocking fn` (nova_blocking_offload).
#    Общие ключи, по каждому носителю:
#      codegen_wait_by_slot — nova_sched_wake( [правило 2]
#      codegen_wait_spin    — _nova_cpu_yield / sched_yield в любом месте;
#                             ожидание внутри цикла без предела, где до входа
#                             ожидания стоит ещё работа [правило 4]. Законны
#                             два вида: цикл, каждая итерация которого НАЧИНА-
#                             ется вызовом входа ожидания (ждать → проверить
#                             → выйти; так пишется одиночный охраняемый рукав
#                             select), и счётный цикл с `if (!...) break;`
#                             первым оператором
#      codegen_raw_park     — сырые примитивы мимо входов ядра: mco_yield /
#                             mco_resume / mco_create (правила 1, 3),
#                             uv_async_send (правило 7), nova_goready и
#                             _nova_os_wake (правило 2: генерированный код
#                             будит только узлом, _nova_node_wake), передача
#                             отложенного отпирания (правило 3)
#      codegen_coverage     — каждый эмиттер носителя доходит до C (стереть
#                             конструкцию из носителя или из компилятора —
#                             красный, а не пустой зелёный)
#    Тела OnceCell / Lazy (get_or_init и force каждой инстанции) сверх того:
#      codegen_wait_node      — узел ожидающего опубликован до ожидания
#                               (_nova_node_init) и ожидание идёт через один
#                               вход ядра (_nova_wait_handoff) [правило 2]
#      codegen_wake_order     — будящий берёт список и будит по указателю
#                               (_nova_node_wake) ПОД замком примитива, до его
#                               отпирания [правила 2, 3, 6]
#      codegen_state_words    — состояние клетки — одно слово `state` [правило 6]
#    Входы ожидания (что страж считает ожиданием) перечислены в
#    CG_WAIT_ENTRIES; эмиттеры носителя и их след в C — в cg_coverage_items.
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
MODE="${2:-full}"
if [ "$MODE" != full ] && [ "$MODE" != --runtime-only ]; then
    echo "check-vela-wait-discipline: unknown mode: $MODE" >&2
    exit 2
fi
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
    base="$(grep -E "^${key} " "$BASE_FILE" | tail -n 1 | awk '{print $2}')"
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

# В. Сгенерированный C — все эмиттеры, где есть ожидание.
CG_DIR="$REPO_ROOT/spec_tests/conformance/standalone"
CG_CARRIERS="oncecell_lazy_wait_rules.nv wait_rules_codegen.nv"

# Входы ожидания: вызовы, ради которых генерированный код ждёт. Цикл без
# предела, внутри которого есть такой вызов, обязан либо начинаться с
# вызова входа (ждать → проверить → выйти), либо быть счётным: `if (!...)
# break;` до первого ожидания.
CG_WAIT_ENTRIES='nova_chan_(writer|reader)_(send|recv|wait_ready)\(|nova_select_park\(|nova_supervised_run\(|nova_runtime_drain_orphans\(|nova_blocking_offload\(|time_sleep_ms\(|_nova_wait_handoff\(|nova_sched_park(_with_unlock|_until)?\(|nova_gopark\('

# Эмиттер -> что обязано быть в C носителя wait_rules_codegen.nv.
cg_coverage_items() {
    cat <<'ITEMS'
OnceCell get_or_init|_method_get_or_init(
Lazy force|_method_force(
channel send|nova_chan_writer_send(
channel recv, match over Chan|nova_chan_reader_recv(
select, two arms|nova_select_park(
select, one guarded arm (recv)|nova_chan_reader_wait_ready(
select, one guarded arm (send)|nova_chan_writer_wait_ready(
supervised (join of the children)|nova_supervised_run(
spawn|nova_fiber_spawn_into(
detach|nova_runtime_spawn_orphan(
join of the detached (drain_orphans)|nova_runtime_drain_orphans(
sleep|time_sleep_ms(
blocking offload|nova_blocking_offload(
unbounded wait loop|for (;;) {
ITEMS
}

# Циклы без предела с ожиданием внутри, которые не начинаются с ожидания.
# Печатает `<файл>:<строка>:<первый оператор>` на каждый нарушенный цикл.
CG_LOOP_AWK='
BEGIN { WAIT = ENVIRON["CG_WAIT_ENTRIES"]; if (WAIT == "") { print "check-vela-wait-discipline: CG_WAIT_ENTRIES не передан" > "/dev/stderr"; exit 2 } }
# Скобки считаются по коду без комментариев и строковых литералов: в C,
# который генерирует компилятор, echo-комментарии `/* SRC: … { */` несут
# скобки самой программы.
function strip(s,  t, k) {
    t = s
    if (inc) { k = index(t, "*/"); if (k == 0) return ""; t = substr(t, k + 2); inc = 0 }
    while (match(t, /"([^"\\]|\\.)*"/)) t = substr(t, 1, RSTART - 1) substr(t, RSTART + RLENGTH)
    while (match(t, /\047[^\\\047]*\047/)) t = substr(t, 1, RSTART - 1) substr(t, RSTART + RLENGTH)
    while (match(t, /\/\*.*\*\//)) t = substr(t, 1, RSTART - 1) substr(t, RSTART + RLENGTH)
    k = index(t, "/*"); if (k > 0) { t = substr(t, 1, k - 1); inc = 1 }
    sub(/\/\/.*/, "", t)
    return t
}
function depth(s,  t, o, c) { t = s; gsub(/\{/, "", t); o = length(s) - length(t); t = s; gsub(/\}/, "", t); c = length(s) - length(t); return o - c }
function entryfirst(line,  f) {
    # `[тип] имя = ВХОД(` (объявление или присваивание, инициализированное
    # вызовом входа) или голый `ВХОД(` — цикл, каждая итерация которого
    # начинается с ожидания: ждать → проверить → выйти.
    f = line; sub(/^void[ \t]*/, "", f); sub(/^\(/, "", f)
    sub(/^[A-Za-z_][A-Za-z_0-9 *]*[ *][A-Za-z_][A-Za-z_0-9]* = /, "", f)
    return (f ~ ("^" WAIT))
}
{
    code = strip($0)
    if (!open && code ~ /^[ \t]*(for ?\(\s*;\s*;\s*\)|while ?\((1|true)\))[ \t]*\{/) {
        # d = 1: открывающая скобка заголовка.
        open = 1; d = 1; start = NR; first = ""; have = 0; prebreak = 0; firstseen = 0; waitfirst = 0; next
    }
    if (open && NR > start) {
        line = code; sub(/^[ \t]+/, "", line)
        iswait = (line ~ WAIT)
        if (!have && line ~ /^if \(!.*\) break;/) prebreak = 1
        if (iswait) have = 1
        # Первый оператор цикла (safepoint `nova_preempt_check();` не в счёт).
        if (!firstseen && line != "" && line != "nova_preempt_check();") {
            firstseen = 1; first = NR ":" line
            if (entryfirst(line)) waitfirst = 1
        }
        d += depth(code)
        if (d <= 0) {
            if (have && !prebreak && !waitfirst) printf "%s:%s:%s\n", FILENAME, start, first
            open = 0
        }
    }
}'

# Тело одного ОПРЕДЕЛЕНИЯ C-функции (не места вызова): от строки
# определения `static ... <Имя><подпись>` до закрывающей скобки в
# колонке 0. $1 = подпись метода, $2 = C-файл.
# cg_fn_body <сигнатура> <файл> — тело определения со строкой-заголовком, или пусто.
# Определение узнаётся по открываемому телу, а не по слову `static`: под multi-TU
# (умолчание с 0.1.14) метод инстанции OnceCell[T] / Lazy[T] имеет внешнюю связь --
# `nova_int Nova_OnceCell____nova_int_method_get_or_init(...) {` -- и лежит в одной
# единице на инстанцию, остальные единицы зовут его по прототипу из общего
# заголовка. Вызов (`... = Name(args);`) и прототип (`...;`) телом не открываются.
cg_fn_body() {
    awk -v sig="$1" '
        !open && index($0, sig) {
            i = index($0, sig)
            if (i > 1 && substr($0, i - 1, 1) ~ /[A-Za-z_0-9]/ \
                && $0 ~ /\{[[:space:]]*$/) open = 1
        }
        open { print; if ($0 == "}") exit }' "$2"
}

# cg_owner <сигнатура> — единица C носителя с определением метода, или пусто.
cg_owner() {
    find "$cg_work" -type f -name '*.c' | while IFS= read -r cg_f; do
        [ -n "$(cg_fn_body "$1" "$cg_f")" ] && { printf '%s\n' "$cg_f"; break; }
    done
}

if [ "$MODE" = --runtime-only ]; then
    if [ "$status" -ne 0 ]; then
        echo "check-vela-wait-discipline: FAIL (runtime source)" >&2
        exit 1
    fi
    echo "check-vela-wait-discipline ok: runtime source; generated C is checked after the push build"
    exit 0
fi

cg_present=0
cg_fail=0
# cg_bad <ключ> <что> — записать нарушение раздела В.
cg_bad() {
    echo "  ✗ $1: $2" >&2
    cg_fail=1
}

if [ -d "$CG_DIR" ]; then
    NOVA_BIN="${NOVA_BIN:-$REPO_ROOT/nova-cli/target/release/nova}"
    for cg_carrier in $CG_CARRIERS; do
        cg_src="$CG_DIR/$cg_carrier"
        [ -f "$cg_src" ] || continue
        cg_present=1
        if [ ! -x "$NOVA_BIN" ]; then
            echo "  ✗ codegen: компилятор не собран ($NOVA_BIN; cd nova-cli && cargo build --release)" >&2
            cg_fail=1
            break
        fi
        if [ -n "${BB_THREAD_STORAGE:-}" ]; then
            mkdir -p -- "$BB_THREAD_STORAGE/scratchpad"
            cg_work="$(mktemp -d -- "$BB_THREAD_STORAGE/scratchpad/vela-codegen.XXXXXXXX")"
        else
            cg_work="$(mktemp -d -- "${TMPDIR:-/tmp}/vela-codegen.XXXXXXXX")"
        fi
        trap 'rm -rf -- "$cg_work"' EXIT
        # Кэш сборки не замечает смены заголовков: носитель собирается мимо кэша.
        # Windows uses TEMP for retained C files, Unix uses TMPDIR.
        if ! TMPDIR="$cg_work" TEMP="$cg_work" TMP="$cg_work" NOVA_CACHE=0 "$NOVA_BIN" build "$cg_src" \
                --toolchain clang --keep-artifacts -o "$cg_work/carrier.bin" \
                > "$cg_work/build.log" 2>&1; then
            cg_bad "codegen [${cg_carrier%.nv}]" "носитель не собрался (лог: $cg_work/build.log)"
            tail -n 5 -- "$cg_work/build.log" | sed 's/^/      /' >&2
            trap - EXIT
            continue
        fi
        cg_name="${cg_carrier%.nv}"
        # cg_grep <образец> — строки с срабатыванием во всех C носителя.
        cg_grep() { find "$cg_work" -type f -name '*.c' -exec grep -nE -- "$1" {} + 2>/dev/null; }
        # cg_lines <образец> — число строк с срабатыванием.
        cg_lines() { cg_grep "$1" | grep -c . | tr -d '[:space:]'; }
        # cg_fixed <строка> — есть ли литерал (без регэкспа) хоть в одном C.
        cg_fixed() { find "$cg_work" -type f -name '*.c' -exec grep -lF -- "$1" {} + 2>/dev/null | grep -q .; }
        # cg_show <строки> — первые три, с коротким именем файла.
        cg_show() { printf '%s\n' "$1" | sed -E 's#^.*/([^/]+):#  \1:#' | head -3; }

        # codegen_wait_by_slot (правило 2): весь файл.
        cg_hit="$(cg_grep 'nova_sched_wake\(')"
        [ -z "$cg_hit" ] || cg_bad codegen_wait_by_slot "nova_sched_wake( в сгенерированном C ($cg_name):
$(cg_show "$cg_hit")"

        # codegen_wait_spin (правило 4): вращение в любом месте...
        cg_hit="$(cg_grep '_nova_cpu_yield\(|sched_yield\(')"
        [ -z "$cg_hit" ] || cg_bad codegen_wait_spin "вызов _nova_cpu_yield / sched_yield в сгенерированном C ($cg_name):
$(cg_show "$cg_hit")"
        # ... и ожидание в цикле без предела не первым оператором.
        cg_hit="$(find "$cg_work" -type f -name '*.c' \
            -exec env CG_WAIT_ENTRIES="$CG_WAIT_ENTRIES" awk "$CG_LOOP_AWK" {} + 2>/dev/null)"
        [ -z "$cg_hit" ] || cg_bad codegen_wait_spin "ожидание в цикле без предела не первым оператором ($cg_name):
$(cg_show "$cg_hit")"

        # codegen_raw_park (правила 1, 2, 3, 7): сырые примитивы мимо входов ядра.
        cg_hit="$(cg_grep 'mco_(yield|resume|create)\(|uv_async_send\(|nova_goready\(|_nova_os_wake\(')"
        [ -z "$cg_hit" ] || cg_bad codegen_raw_park "сырой примитив мимо входа ядра в сгенерированном C ($cg_name):
$(cg_show "$cg_hit")"
        cg_hit="$(cg_grep '_nova_park_unlock_(fn|arg)[[:space:]]*=[[:space:]]*[^= \t]' | grep -v 'NULL')"
        [ -z "$cg_hit" ] || cg_bad codegen_raw_park "передача отложенного отпирания в сгенерированном C ($cg_name):
$(cg_show "$cg_hit")"

        # codegen_coverage: каждый эмиттер доходит до C.
        if [ "$cg_carrier" = "wait_rules_codegen.nv" ]; then
            while IFS='|' read -r cg_what cg_tok; do
                cg_fixed "$cg_tok" || cg_bad codegen_coverage "в C носителя нет «$cg_what» ($cg_name)"
            done < <(cg_coverage_items)
        fi

        # Тела OnceCell[T] / Lazy[T].
        if [ "$cg_carrier" = "oncecell_lazy_wait_rules.nv" ]; then
            cg_have=0
            while IFS= read -r cg_c; do
                grep -q -- '_method_get_or_init(' "$cg_c" || continue
                cg_have=1
                # codegen_state_words: состояние клетки — одно слово `state`.
                if grep -q -- 'has_value' "$cg_c"; then
                    cg_bad codegen_state_words "has_value — второе слово состояния рядом со state в сгенерированном C ($cg_c)"
                fi
                for cg_sig in '_method_get_or_init(' '_method_force('; do
                    # Метода в C носителя нет вовсе (другая инстанция) -- не его судят.
                    cg_fixed "$cg_sig" || continue
                    # Судят единицу, где лежит ОПРЕДЕЛЕНИЕ метода. Единица, где только
                    # вызов или прототип (другая единица того же носителя под multi-TU),
                    # телом не отвечает -- cg_fn_body пуст, и она пропущена.
                    cg_body="$(cg_fn_body "$cg_sig" "$cg_c")"
                    if [ -z "$cg_body" ]; then
                        # упомянут (вызов, прототип), а определения нет ни в одной единице
                        [ -n "$(cg_owner "$cg_sig")" ] \
                            || cg_bad codegen_wait_node "определение с $cg_sig не найдено ни в одной единице C носителя"
                        continue
                    fi
                    cg_where="в $(printf '%s\n' "$cg_body" | head -1 | sed -E 's/^static (inline )?[^ ]+ //; s/[ (].*//') ($cg_c)"
                    # codegen_wait_spin (правило 4): в теле ожидания нет цикла без предела.
                    if printf '%s\n' "$cg_body" | grep -Eq -- 'for ?\(\;;\)|while ?\((1|true)\)|_nova_cpu_yield'; then
                        cg_bad codegen_wait_spin "ожидание без предела $cg_where"
                    fi
                    # codegen_wait_node (правило 2): узел ожидающего инициализирован,
                    # опубликован в списке ДО ожидания, ожидание — через один вход ядра.
                    cg_line() { printf '%s\n' "$cg_body" | grep -n -F -- "$1" | "$2" -n 1 | cut -d: -f1; }
                    cg_link="$(cg_line '->waiters = &' head)"
                    cg_wait="$(cg_line '_nova_wait_handoff(&_h,' head)"
                    if ! printf '%s\n' "$cg_body" | grep -q -- '_nova_node_init(&'; then
                        cg_bad codegen_wait_node "узел ожидающего не инициализирован $cg_where"
                    elif [ -z "$cg_link" ] || [ -z "$cg_wait" ] || [ "$cg_link" -ge "$cg_wait" ]; then
                        cg_bad codegen_wait_node "запись ожидающего не опубликована до ожидания $cg_where"
                    fi
                    # codegen_wake_order (правила 2, 3, 6): будящий берёт список и будит
                    # по указателю ПОД замком примитива, до его отпирания.
                    cg_lock="$(cg_line 'nova_park_mutex_lock(&' tail)"
                    cg_take="$(cg_line '->waiters = NULL;' head)"
                    cg_wake="$(cg_line '_nova_node_wake(&' head)"
                    cg_unlock="$(cg_line 'nova_park_mutex_unlock(&' tail)"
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
        fi
        rm -rf -- "$cg_work"; trap - EXIT
    done
    if [ "$cg_present" -eq 0 ]; then
        echo "  - codegen: нет носителей в $CG_DIR — раздел пропущен"
    elif [ "$cg_fail" -ne 0 ]; then
        status=1
    else
        echo "  = codegen_wait_by_slot: 0"
        echo "  = codegen_wait_spin: 0 (ожидание в цикле без предела — только первым оператором)"
        echo "  = codegen_raw_park: 0"
        echo "  = codegen_coverage: все эмиттеры wait_rules_codegen.nv дошли до C"
        echo "  = codegen_wait_node: узел опубликован, ожидание через _nova_wait_handoff"
        echo "  = codegen_wake_order: список взят и разбужен по указателю под замком"
        echo "  = codegen_state_words: одно слово state"
    fi
fi

if [ "$status" -ne 0 ]; then
    echo "check-vela-wait-discipline: FAIL" >&2
    exit 1
fi
echo "check-vela-wait-discipline ok: runtime counters and unlock rules passed; generated-C availability reported above"
exit 0
