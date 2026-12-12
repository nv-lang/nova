#!/usr/bin/env bash
# Проба «many parked detach» (CX7, порядок владельца 2026-12-09: доработать до срока, отмена -- по исчертании).
# 40 detach, припаркованных на recv навсегда: дорабатывают до срока, затем отмена; ровно 40 строк detach-fiber (отчёт берётся на границе срока, до отмены), код 0, 1,0–4 с, без дампа.
# 
# Собирает пробу из дерева $NOVA_REPO_ROOT и гоняет её; все прогоны с NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx7-exit-detach"
"$ROOT/nova-cli/target/release/nova" build "$P/many-parked-detach/many-parked-detach.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; bad=0
for i in $(seq 1 5); do
    s=$(date +%s%N)
    env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 NOVA_EXIT_GRACE_MS=1000 timeout 30 "$BIN/probe" >"$BIN/out" 2>"$BIN/err"; rc=$?
    ms=$(( ( $(date +%s%N) - s ) / 1000000 )); good=1
    [ $rc -eq 0 ] && [ $ms -le 4000 ] && [ $ms -ge 900 ] || good=0
    [ "$(grep -c 'nova: exit:' "$BIN/err")" -eq 1 ] || good=0
    [ "$(grep -c 'nova: detach-fiber ' "$BIN/err")" -eq 40 ] || good=0
    grep -q 'not attributable\|not listed' "$BIN/err" && good=0
    grep -q 'NOVA_RUNTIME_DUMP' "$BIN/err" && good=0
    if [ $good -eq 1 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  прогон $i: код $rc, $ms мс, строк detach-fiber $(grep -c 'nova: detach-fiber ' "$BIN/err")"; fi
done
echo "many-parked-detach: свойство держится $ok из 5, нарушено $bad"
[ $bad -eq 0 ]
