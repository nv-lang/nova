#!/usr/bin/env bash
# test-check-vela-wait-discipline.sh — САМОТЕСТ стража
# `check-vela-wait-discipline.sh` (дисциплина ожидания в Vela, конвенция §16).
#
# Почему самотест обязателен (требование владельца, план 231 трек Ж): механизм
# принуждения без собственного теста — доверие на слово. Страж обязан доказать
# ОБА свойства:
#   (1) ЛОВИТ нарушение — каждый из пяти счётчиков краснеет на новом сайте,
#       жёсткое правило краснеет на отложенном отпирании вне nova_gopark;
#       раздел В (сгенерированный C всех эмиттеров ожидания) краснеет на
#       будении по слоту, ожидании без предела, пробуждении после отпирания,
#       будении не по узлу, паре слов состояния и отсутствующем компиляторе;
#       его общая часть краснеет на будении по слоту, вращении, работе до
#       входа ожидания в цикле без предела, сыром примитиве мимо входа ядра и
#       эмиттере, не дошедшем до C;
#   (2) НЕ ловит законный случай — равенство базе, снижение, обнуление колбэка,
#       строка-объявление, сторонние и тестовые файлы, реальная репа, C,
#       который ждёт по правилам.
#
# Игрушечная репа собирается с КОПИЕЙ стража и своей базой: страж читает базу
# рядом с собой, поэтому натравливать его на чужой каталог нельзя.
# Запуск: scripts/guards/selftest/test-check-vela-wait-discipline.sh
# Выход: 0 — страж исправен, 1 — страж сломан (печатает, какое свойство упало).

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
GUARD_SRC="$REPO_ROOT/scripts/guards/check-vela-wait-discipline.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

fails=0
check() { # имя, ожидаемый_код, фактический_код
    if [ "$2" -eq "$3" ]; then
        echo "  ok: $1"
    else
        echo "  ПРОВАЛ: $1 — ожидался код $2, получен $3" >&2
        fails=$((fails + 1))
    fi
}

# Игрушечная репа: база «2 1 1 1 1», файлы ровно под неё.
#   nova_sched.h — объявления (не считаются) и два вызова nova_sched_wake,
#   один _nova_cpu_yield, один uv_async_send, mco_yield в nova_gopark,
#   запись непустого колбэка — здесь она законна.
#   sync_x.h — один вызов nova_scope_deliver_cancel.
mk_toy() { # $1 = каталог
    mkdir -p "$1/compiler-codegen/nova_rt" "$1/scripts/guards"
    cp "$GUARD_SRC" "$1/scripts/guards/check-vela-wait-discipline.sh"
    printf 'wake_by_slot 2\nspin_yields 1\ncancel_fanout_calls 1\nworker_wake_sends 1\nresume_sites 1\n' \
        > "$1/scripts/guards/vela-wait-discipline.baseline"
    cat > "$1/compiler-codegen/nova_rt/nova_sched.h" <<'H'
static inline void nova_sched_wake(NovaFiberQueue* scope, int slot) { nova_goready(co); }
static inline void nova_gopark(void) {
    _nova_park_unlock_fn  = unlock_fn;
    _nova_park_unlock_arg = unlock_arg;
    mco_yield(co);
    _nova_park_unlock_fn  = NULL;
}
void a(void) { nova_sched_wake(s, 1); }
void b(void) { nova_sched_wake(s, 2); _nova_cpu_yield(); uv_async_send(h); }
H
    cat > "$1/compiler-codegen/nova_rt/sync_x.h" <<'H'
void c(void) { nova_scope_deliver_cancel(q); }
H
}

run() { # $1 = репа
    bash "$1/scripts/guards/check-vela-wait-discipline.sh" "$1" >/dev/null 2>&1
}

echo "самотест check-vela-wait-discipline:"

# (1) НЕ ловит: сайты равны базе, непустой колбэк пишется в nova_sched.h.
mk_toy "$tmp/clean"
run "$tmp/clean"; check "НЕ ловит репу, равную базе" 0 $?

# (2) ЛОВИТ: новый сайт пробуждения по слоту (правило 2).
mk_toy "$tmp/wake"; echo 'void d(void) { nova_sched_wake(s, 3); }' >> "$tmp/wake/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/wake"; check "ловит новый nova_sched_wake(" 1 $?

# (3) ЛОВИТ: новое вращение (правило 4).
mk_toy "$tmp/spin"; echo 'void e(void) { sched_yield(); }' >> "$tmp/spin/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/spin"; check "ловит новый sched_yield()" 1 $?

# (4) ЛОВИТ: новый адресат веера отмены (правило 5).
mk_toy "$tmp/cancel"; echo 'void f(void) { nova_scope_deliver_cancel(q); }' >> "$tmp/cancel/compiler-codegen/nova_rt/nova_sched.h"
run "$tmp/cancel"; check "ловит новый nova_scope_deliver_cancel(" 1 $?

# (5) ЛОВИТ: новый uv_async_send — на этих сайтах держится аргумент №694 (правило 7).
mk_toy "$tmp/send"; echo 'void g(void) { uv_async_send(h2); }' >> "$tmp/send/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/send"; check "ловит новый uv_async_send(" 1 $?

# (6) ЛОВИТ: новая точка передачи управления вне nova_gopark (правило 3).
mk_toy "$tmp/yield"; echo 'void h(void) { mco_yield(co); }' >> "$tmp/yield/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/yield"; check "ловит новый mco_yield(" 1 $?

# (7) ЛОВИТ: отложенное отпирание пишется вне nova_sched.h (правило 3, жёсткое).
mk_toy "$tmp/defer"
echo 'void i(void) { _nova_park_unlock_fn = my_unlock; }' >> "$tmp/defer/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/defer"; check "ловит передачу колбэка отпирания вне nova_gopark" 1 $?

# (8) НЕ ловит: обнуление колбэка вне nova_sched.h — это не передача.
mk_toy "$tmp/clear"
echo 'void j(void) { _nova_park_unlock_fn = NULL; }' >> "$tmp/clear/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/clear"; check "НЕ ловит обнуление _nova_park_unlock_fn" 0 $?

# (9) НЕ ловит: снижение — храповик только вниз или равно.
mk_toy "$tmp/down"; rm "$tmp/down/compiler-codegen/nova_rt/sync_x.h"
run "$tmp/down"; check "НЕ ловит снижение (сайт убран)" 0 $?

# (10) НЕ ловит: третья сторона и тесты вне счета.
mk_toy "$tmp/third"
printf 'mco_yield(a); nova_sched_wake(s, 9); _nova_cpu_yield();\n' > "$tmp/third/compiler-codegen/nova_rt/minicoro.h"
printf 'nova_sched_wake(s, 9); uv_async_send(h);\n' > "$tmp/third/compiler-codegen/nova_rt/test_x.c"
run "$tmp/third"; check "НЕ ловит minicoro.h и test_*.c" 0 $?

# (11) НЕ ловит реальную репу (страж не ломает себя).
run "$REPO_ROOT"; check "НЕ ловит реальную репу" 0 $?

# ── Раздел В: сгенерированный C ────────────────────────────────────────────
# Носители есть в игрушечной репе, компилятор — подставной ($NOVA_BIN): он
# «собирает» носитель, записывая $FAKE_C (OnceCell/Lazy) или $FAKE_C2 (все
# остальные эмиттеры; по умолчанию — законный CG_WAIT_GOOD) в C-файл сборки.

mk_toy_cg() { # $1 = каталог, $2 = содержимое сгенерированного C
    mk_toy "$1"
    mkdir -p "$1/spec_tests/conformance/standalone"
    : > "$1/spec_tests/conformance/standalone/oncecell_lazy_wait_rules.nv"
    : > "$1/spec_tests/conformance/standalone/wait_rules_codegen.nv"
    cat > "$1/fake-nova.sh" <<'SH'
#!/usr/bin/env bash
# Подставной компилятор: $FAKE_C (носитель OnceCell/Lazy) или $FAKE_C2
# (носитель остальных эмиттеров) становится C-файлом сборки.
# Keep generated files in the scan directory on Unix and Windows.
[[ -n ${TMPDIR:-} && ${TEMP:-} == "$TMPDIR" && ${TMP:-} == "$TMPDIR" ]] || exit 2
out=""
src=""
while [ $# -gt 0 ]; do
    if [ "$1" = "-o" ]; then out="$2"; shift 2; else
        case "$1" in *wait_rules_codegen*) src="2";; esac
        shift
    fi
done
if [ "$src" = "2" ]; then printf '%s\n' "${FAKE_C2:-$WAIT_GOOD}" > "$(dirname "$out")/gen2.c"
else printf '%s\n' "$FAKE_C" > "$(dirname "$out")/gen.c"; fi
SH
    chmod +x "$1/fake-nova.sh"
    printf '%s\n' "$2" > "$1/fake.c"
}

run_cg() { # $1 = репа; C — из fake.c, куда его положил mk_toy_cg
    FAKE_C="$(cat "$1/fake.c")" WAIT_GOOD="$CG_WAIT_GOOD" NOVA_BIN="$1/fake-nova.sh" bash "$1/scripts/guards/check-vela-wait-discipline.sh" "$1" >/dev/null 2>&1
}

# Ожидание по правилам: узел опубликован до ожидания, один вход ядра, список
# взят и разбужен по указателю под замком.
CG_GOOD='static inline int Nova_OnceCell____nova_int_method_get_or_init(void* _c) {
    nova_park_mutex_lock(&_c->mu);
    NovaOnceWaiter w; _nova_node_init(&w.node);
    w.next = _c->waiters; _c->waiters = &w;
    if (!_nova_wait_handoff(&_h, &w.node, -1)) nova_sync_throw_wait_cancel(&_h);
    nova_park_mutex_lock(&_c->mu);
    _c->waiters = NULL;
    _nova_node_wake(&w.node, 1);
    nova_park_mutex_unlock(&_c->mu);
}'

# Общая часть раздела В: C носителя wait_rules_codegen.nv, который ждёт по
# правилам, — каждый эмиттер на месте, ожидание в цикле без предела только
# первым оператором (safepoint перед ним не работа), счётный цикл с `break`
# до первого ожидания.
CG_WAIT_GOOD='static void Nova_OnceCell_int_method_get_or_init(void) {}
static void Nova_Lazy_int_method_force(void) {}
static void wr(void) {
    nova_fiber_spawn_into(q, 0, fn);
    nova_runtime_spawn_orphan(q, 0, fn);
    for (;;) {
        int r = nova_chan_reader_wait_ready(c, 1);
        nova_preempt_check();
        if (r == 2) break;
    }
    for (;;) {
        nova_chan_writer_wait_ready(w, 1);
    }
    while (1) {
        nova_bool t = (i < n);
        if (!t) break;
        NovaOpt_int o = nova_chan_reader_recv(c);
        (void)(nova_chan_writer_send(w, o));
        nova_select_park(&ctx);
        nova_supervised_run(&q);
        time_sleep_ms(5);
        nova_blocking_offload(q, 0, fn, &ctx);
    }
    nova_runtime_drain_orphans();
}'
# (12) НЕ ловит сгенерированный C, который ждёт по правилам.
mk_toy_cg "$tmp/cg_good" "$CG_GOOD"; run_cg "$tmp/cg_good"
check "НЕ ловит ожидание по правилам в сгенерированном C" 0 $?

# (13) ЛОВИТ: будит по слоту (правило 2).
mk_toy_cg "$tmp/cg_wake" "$CG_GOOD
void x(void) { nova_sched_wake(s, 1); }"; run_cg "$tmp/cg_wake"
check "ловит nova_sched_wake( в сгенерированном C" 1 $?

# (14) ЛОВИТ: ожидание без предела (правило 4).
mk_toy_cg "$tmp/cg_spin" "${CG_GOOD/    nova_park_mutex_lock(&_c->mu);\n    NovaOnceWaiter/    for (;;) { _nova_cpu_yield(); }\n    nova_park_mutex_lock(&_c->mu);\n    NovaOnceWaiter}"; run_cg "$tmp/cg_spin"
check "ловит for(;;) в теле ожидания" 1 $?

# (15) ЛОВИТ: будит после отпирания замка (правила 2, 3).
mk_toy_cg "$tmp/cg_late" "$(printf '%s\n' "$CG_GOOD" | sed -e '/_nova_node_wake/d' -e 's|    nova_park_mutex_unlock(&_c->mu);|    nova_park_mutex_unlock(&_c->mu); _nova_node_wake(\&w.node, 1);|')"; run_cg "$tmp/cg_late"
check "ловит пробуждение после отпирания замка" 1 $?

# (16) ЛОВИТ: будит не по узлу ожидающего (правило 2).
mk_toy_cg "$tmp/cg_nowake" "$(printf '%s\n' "$CG_GOOD" | sed -e '/_nova_node_wake/d')"; run_cg "$tmp/cg_nowake"
check "ловит ожидание без пробуждения по указателю" 1 $?

# (17) ЛОВИТ: пара слов состояния вместо одного (правило 6).
mk_toy_cg "$tmp/cg_state" "$CG_GOOD
void y(void) { if (c->has_value) x(); }"; run_cg "$tmp/cg_state"
check "ловит has_value рядом со state" 1 $?

# (18) ЛОВИТ: носитель есть, компилятор не собран.
mk_toy_cg "$tmp/cg_nobin" "$CG_GOOD"
NOVA_BIN="$tmp/cg_nobin/no-such-nova" bash "$tmp/cg_nobin/scripts/guards/check-vela-wait-discipline.sh" "$tmp/cg_nobin" >/dev/null 2>&1
check "ловит отсутствующий компилятор при наличии носителя" 1 $?

# (19) НЕ ловит репу без носителя: раздел В пропущен (игрушечные репы выше).
run "$tmp/clean"; check "НЕ ловит репу без носителя раздела В" 0 $?

run_cg2() { # $1 = репа; C второго носителя — из fake2.c
    FAKE_C2="$(cat "$1/fake2.c")" run_cg "$1"
}
mk_toy_w() { # $1 = каталог, $2 = C второго носителя
    mk_toy_cg "$1" "$CG_GOOD"
    printf '%s\n' "$2" > "$1/fake2.c"
}
wr_sed() { printf '%s\n' "$CG_WAIT_GOOD" | sed -e "$1"; }

# (20) НЕ ловит C, где все эмиттеры ждут по правилам.
mk_toy_w "$tmp/w_good" "$CG_WAIT_GOOD"; run_cg2 "$tmp/w_good"
check "НЕ ловит сгенерированный C всех эмиттеров, который ждёт по правилам" 0 $?

# (21) ЛОВИТ: работа до входа ожидания в цикле без предела (правило 4).
mk_toy_w "$tmp/w_work" "$(wr_sed 's|^        int r = nova_chan_reader_wait_ready|        x = 1; int r = nova_chan_reader_wait_ready|')"; run_cg2 "$tmp/w_work"
check "ловит работу до входа ожидания в цикле без предела" 1 $?

# (22) ЛОВИТ: ожидание не первым оператором, отдельной строкой (правило 4).
mk_toy_w "$tmp/w_work2" "$(wr_sed 's|^        nova_chan_writer_wait_ready|        y = 2;\n        nova_chan_writer_wait_ready|')"; run_cg2 "$tmp/w_work2"
check "ловит оператор перед ожиданием в цикле без предела" 1 $?

# (23) ЛОВИТ: вращение в теле ожидания (правило 4).
mk_toy_w "$tmp/w_yield" "$(wr_sed 's|^        nova_preempt_check();|        nova_preempt_check(); _nova_cpu_yield();|')"; run_cg2 "$tmp/w_yield"
check "ловит _nova_cpu_yield в сгенерированном C" 1 $?

# (24) ЛОВИТ: будит по слоту (правило 2).
mk_toy_w "$tmp/w_wake" "$(wr_sed 's|^    nova_runtime_drain_orphans();|    nova_sched_wake(q, 1); nova_runtime_drain_orphans();|')"; run_cg2 "$tmp/w_wake"
check "ловит nova_sched_wake( во втором носителе" 1 $?

# (25) ЛОВИТ: сырой примитив мимо входа ядра (правила 1, 3, 7).
for prim in 'uv_async_send(h);' 'nova_goready(co);' 'mco_yield(co);'; do
    mk_toy_w "$tmp/w_raw" "$(wr_sed "s|^    nova_runtime_drain_orphans();|    $prim nova_runtime_drain_orphans();|")"; run_cg2 "$tmp/w_raw"
    check "ловит сырой примитив $prim" 1 $?
done

# (26) ЛОВИТ: эмиттер не дошёл до C (сон стёрт) — зелёный не может быть пустым.
mk_toy_w "$tmp/w_cov" "$(wr_sed 's|time_sleep_ms(|time_sleep_ms_gone(|')"; run_cg2 "$tmp/w_cov"
check "ловит отсутствующий в C эмиттер (сон)" 1 $?

# (27) НЕ ловит: safepoint перед ожиданием и цикл без ожидания.
mk_toy_w "$tmp/w_more" "$CG_WAIT_GOOD
static void other(void) { for (;;) { nova_preempt_check(); } }"; run_cg2 "$tmp/w_more"
check "НЕ ловит safepoint перед ожиданием и цикл без ожидания" 0 $?

# Метод инстанции под multi-TU: определение с внешней связью (без `static`),
# остальные единицы зовут его по прототипу из общего заголовка.

# (28) НЕ ловит: определение с внешней связью, тело ждёт по правилам.
CG_EXT="${CG_GOOD/static inline int/int}"
mk_toy_cg "$tmp/cg_ext" "$CG_EXT"; run_cg "$tmp/cg_ext"
check "НЕ ловит ожидание по правилам в определении с внешней связью (multi-TU)" 0 $?

# (29) ЛОВИТ: то же определение, ожидание без предела (правило 4).
mk_toy_cg "$tmp/cg_ext_spin" "${CG_EXT/    nova_park_mutex_lock(&_c->mu);\n    NovaOnceWaiter/    for (;;) { _nova_cpu_yield(); }\n    nova_park_mutex_lock(&_c->mu);\n    NovaOnceWaiter}"; run_cg "$tmp/cg_ext_spin"
check "ловит for(;;) в теле определения с внешней связью (multi-TU)" 1 $?

# (30) ЛОВИТ: метод упомянут (прототип и вызов), определения нет ни в одной единице.
mk_toy_cg "$tmp/cg_call_only" "$CG_EXT
int Nova_Lazy____nova_int_method_force(void* _c);
int caller(void* _c) { return Nova_Lazy____nova_int_method_force(_c); }"; run_cg "$tmp/cg_call_only"
check "ловит упомянутый метод без определения ни в одной единице C" 1 $?

if [ "$fails" -ne 0 ]; then
    echo "самотест check-vela-wait-discipline: FAIL ($fails)" >&2
    exit 1
fi
echo "самотест check-vela-wait-discipline: OK"
exit 0
