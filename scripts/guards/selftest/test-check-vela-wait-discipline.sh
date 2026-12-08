#!/usr/bin/env bash
# test-check-vela-wait-discipline.sh — САМОТЕСТ стража
# `check-vela-wait-discipline.sh` (дисциплина ожидания в Vela, конвенция §16).
#
# Почему самотест обязателен (требование владельца, план 231 трек Ж): механизм
# принуждения без собственного теста — доверие на слово. Страж обязан доказать
# ОБА свойства:
#   (1) ЛОВИТ нарушение — каждый из пяти счётчиков краснеет на новом сайте,
#       жёсткое правило краснеет на отложенном отпирании вне nova_gopark;
#       раздел В (сгенерированный C OnceCell/Lazy) краснеет на будении по
#       слоту, ожидании без предела, пробуждении после отпирания, будении не по
#       узлу, паре слов состояния и отсутствующем компиляторе;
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

# ── Раздел В: сгенерированный C OnceCell[T] / Lazy[T] ──────────────────────
# Носитель есть в игрушечной репе, компилятор — подставной ($NOVA_BIN): он
# «собирает» носитель, записывая $FAKE_C в C-файл рядом с -o.

mk_toy_cg() { # $1 = каталог, $2 = содержимое сгенерированного C
    mk_toy "$1"
    mkdir -p "$1/spec_tests/conformance/standalone"
    : > "$1/spec_tests/conformance/standalone/oncecell_lazy_wait_rules.nv"
    cat > "$1/fake-nova.sh" <<'SH'
#!/usr/bin/env bash
# Подставной компилятор: $FAKE_C становится C-файлом сборки.
out=""
while [ $# -gt 0 ]; do
    if [ "$1" = "-o" ]; then out="$2"; shift 2; else shift; fi
done
printf '%s\n' "$FAKE_C" > "$(dirname "$out")/gen.c"
SH
    chmod +x "$1/fake-nova.sh"
    printf '%s\n' "$2" > "$1/fake.c"
}

run_cg() { # $1 = репа; C — из fake.c, куда его положил mk_toy_cg
    FAKE_C="$(cat "$1/fake.c")" NOVA_BIN="$1/fake-nova.sh" bash "$1/scripts/guards/check-vela-wait-discipline.sh" "$1" >/dev/null 2>&1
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

if [ "$fails" -ne 0 ]; then
    echo "самотест check-vela-wait-discipline: FAIL ($fails)" >&2
    exit 1
fi
echo "самотест check-vela-wait-discipline: OK"
exit 0
