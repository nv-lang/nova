#!/usr/bin/env bash
# Проба «wait-rules-codegen» (страж check-vela-wait-discipline.sh, раздел В:
# сгенерированный C всех эмиттеров ожидания). Прогоняет страж на базе (ожидание
# — зелёный) и с десятью саботажниками сгенерированного C (ожидание — красный,
# каждый своим ключом). Серия прогонов стража подряд — тяжёлая: запускать
# одну за раз (NOVA_REPO_ROOT=<корень> bash cmd.sh), при load выше 24 —
# подождать; красное под нагрузкой повторить одиночно. Выход 0 — база зелёная
# и все саботажники пойманы.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
GUARD="$ROOT/scripts/guards/check-vela-wait-discipline.sh"
SAB="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cz2-v7-guard/wait-rules-codegen/sabotage-nova.sh"
fails=0
out="$(bash "$GUARD" "$ROOT" 2>&1)"; rc=$?
echo "  база: код $rc"
[ "$rc" -eq 0 ] || fails=$((fails + 1))
check() { # имя, ожидаемый ключ, sed
    out="$(NOVA_REAL_BIN="$ROOT/nova-cli/target/release/nova" NOVA_BIN="$SAB" SAB_SED="$3" bash "$GUARD" "$ROOT" 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] && printf '%s\n' "$out" | grep -q "✗ $2:"; then echo "  ok: $1 → $2"; else echo "  ПРОВАЛ: $1 (код $rc)"; fails=$((fails + 1)); fi
}
check "G1 будит по слоту"            codegen_wait_by_slot 's|nova_runtime_drain_orphans\(\);|nova_sched_wake(q, 1); nova_runtime_drain_orphans();|'
check "G2 _nova_cpu_yield"           codegen_wait_spin    's|^(\s*)nova_preempt_check\(\);|\1nova_preempt_check(); _nova_cpu_yield();|'
check "G3 работа до входа ожидания (одной строкой)" codegen_wait_spin 's|^(\s*)(int _nv_sel_ready_[0-9]+ = nova_chan_reader_wait_ready)|\1ro_work = 1; \2|'
check "G4 работа до входа ожидания (своей строкой)" codegen_wait_spin 's|^(\s*)(int _nv_sel_ready_[0-9]+ = nova_chan_reader_wait_ready)|\1_nova_scratch = nova_alloc(8);\n\2|'
check "G5 работа до входа ожидания (рукав отправки)" codegen_wait_spin 's|^(\s*)(int _nv_sel_ready_[0-9]+ = nova_chan_writer_wait_ready)|\1_nova_scratch = nova_alloc(8); \2|'
check "G6 uv_async_send"            codegen_raw_park    's|^(\s*)nova_supervised_run\(&_nova_main_scope\);|\1uv_async_send(h); nova_supervised_run(\&_nova_main_scope);|'
check "G7 nova_goready"             codegen_raw_park    's|^(\s*)nova_supervised_run\(&_nova_main_scope\);|\1nova_goready(co); nova_supervised_run(\&_nova_main_scope);|'
check "G8 mco_yield"                codegen_raw_park    's|^(\s*)nova_supervised_run\(&_nova_main_scope\);|\1mco_yield(co); nova_supervised_run(\&_nova_main_scope);|'
check "G9 эмиттер не дошёл до C (сон)" codegen_coverage 's|time_sleep_ms\(|time_sleep_ms_gone(|g'
check "G10 sched_yield в цикле ожидания" codegen_wait_spin 's|^(\s*)(if \(_nv_sel_ready_[0-9]+ == 2\) \{)|\1sched_yield(); \2|'
[ "$fails" -eq 0 ] || { echo "проба: провалов $fails"; exit 1; }
echo "проба ok: база зелёная, 10 саботажников пойманы"
