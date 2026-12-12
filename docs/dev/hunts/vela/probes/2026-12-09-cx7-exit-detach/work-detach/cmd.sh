#!/usr/bin/env bash
# Проба «work detach» (CX7, порядок владельца 2026-12-09: доработать до срока, отмена -- по исчертании).
# Срок 1000: detach дорабатывает (процесс 0,45–1,5 с, без строки «nova: exit:»); срок 100: отменяется и попадает в отчёт (≤ 0,6 с);
# срок 0: отчёт сразу (≤ 0,3 с). По 5 прогонов на каждый срок. На дереве до распоряжения (отмена сразу) detach разворачивался за 22–34 мс.
# Собирает пробу из дерева $NOVA_REPO_ROOT и гоняет её; все прогоны с NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx7-exit-detach"
"$ROOT/nova-cli/target/release/nova" build "$P/work-detach/work-detach.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
bad=0
for g in 1000 100 0; do ok=0
    for i in $(seq 1 5); do
        s=$(date +%s%N)
        env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 NOVA_EXIT_GRACE_MS=$g timeout 20 "$BIN/probe" >"$BIN/out" 2>"$BIN/err"; rc=$?
        ms=$(( ( $(date +%s%N) - s ) / 1000000 ))
        rep=$(grep -c 'nova: exit:' "$BIN/err"); good=1
        if [ $g -eq 1000 ]; then
            [ $rc -eq 0 ] && [ $ms -ge 450 ] && [ $ms -le 1500 ] && [ $rep -eq 0 ] || good=0
        elif [ $g -eq 100 ]; then
            [ $rc -eq 0 ] && [ $ms -le 600 ] && [ $rep -eq 1 ] && grep -q 'nova: detach-fiber ' "$BIN/err" || good=0
        else
            [ $rc -eq 0 ] && [ $ms -le 300 ] && [ $rep -eq 1 ] || good=0
        fi
        grep -q 'NOVA_RUNTIME_DUMP' "$BIN/err" && good=0
        if [ $good -eq 1 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  срок $g, прогон $i: код $rc, $ms мс, строк отчёта $rep"; fi
    done
    echo "  срок $g: свойство держится $ok из 5"
done
echo "work detach: нарушено $bad"
[ $bad -eq 0 ]
