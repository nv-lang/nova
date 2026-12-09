#!/usr/bin/env bash
# Проба «parked detach»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить 5 раз.
# Порядок владельца 2026-12-09 (доработать до срока, отмена -- по исчертании): припаркованный навсегда detach ждёт весь срок (1000 мс),
# попадает в отчёт, получает отмену и разворачивается в окне. Зелёная сторона: код 0, 1,0–1,6 с, строка отчёта «nova: exit:» и строка
# «detach-fiber» на stderr, без дампа состояния. При отмене сразу (порядок до распоряжения) было 140–161 мс без отчёта;
# на дереве до исправления -- 1,125–1,127 с (ранний orphan-stop).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx7-exit-detach/parked-detach/parked-detach.nv"
"$ROOT/nova-cli/target/release/nova" build "$P" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; bad=0
for i in $(seq 1 5); do
    s=$(date +%s%N)
    env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 timeout 13 "$BIN/probe" >"$BIN/out" 2>"$BIN/err"; rc=$?
    secs=$(( ( $(date +%s%N) - s ) / 1000000 ))
    good=1
    [ $rc -eq 0 ] && [ $secs -ge 1000 ] && [ $secs -le 1600 ] || good=0
    grep -q 'nova: exit: .* did not finish within the exit grace' "$BIN/err" || good=0
    grep -q 'nova: detach-fiber .*slot 0:' "$BIN/err" || good=0
    grep -q 'NOVA_RUNTIME_DUMP' "$BIN/err" && good=0
    if [ $good -eq 1 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  прогон $i: код $rc, $secs мс"; fi
done
echo "parked detach: свойство держится $ok из 5, нарушено $bad"
[ $bad -eq 0 ]
