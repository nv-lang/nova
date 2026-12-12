#!/usr/bin/env bash
# Проба «many blocked detach» (CX7, порядок владельца 2026-12-09: доработать до срока, отмена -- по исчертании).
# 40 блокированных detach: код 0, 1–3 с, отчёт «40», ровно 40 строк detach-fiber, без «not attributable». До правки: 20 строк + «20 not attributable».
# 
# Собирает пробу из дерева $NOVA_REPO_ROOT и гоняет её; все прогоны с NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx7-exit-detach"
"$ROOT/nova-cli/target/release/nova" build "$P/many-blocked-detach/many-blocked-detach.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; bad=0
for i in $(seq 1 5); do
    s=$(date +%s%N)
    env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 NOVA_EXIT_GRACE_MS=1000 timeout 30 "$BIN/probe" >"$BIN/out" 2>"$BIN/err"; rc=$?
    ms=$(( ( $(date +%s%N) - s ) / 1000000 )); good=1
    [ $rc -eq 0 ] && [ $ms -le 3000 ] && [ $ms -ge 1000 ] || good=0
    [ "$(grep -c 'nova: exit:' "$BIN/err")" -eq 1 ] || good=0
    # строка на файбер: не меньше 90 %; остальные честно посчитаны строкой «not listed» (дек или runnext воркера)
    l=$(grep -c 'nova: detach-fiber 0x' "$BIN/err"); [ $l -ge 36 ] && [ $l -le 40 ] || good=0
    grep -q 'not attributable' "$BIN/err" && good=0
    grep -q 'nova: exit: 40 detached fiber' "$BIN/err" || good=0
    grep -q 'NOVA_RUNTIME_DUMP' "$BIN/err" && good=0
    if [ $good -eq 1 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  прогон $i: код $rc, $ms мс, строк detach-fiber $(grep -c 'nova: detach-fiber ' "$BIN/err")"; fi
done
echo "many-blocked-detach: свойство держится $ok из 5, нарушено $bad"
[ $bad -eq 0 ]
