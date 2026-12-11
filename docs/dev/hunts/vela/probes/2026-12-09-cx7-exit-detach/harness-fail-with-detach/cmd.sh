#!/usr/bin/env bash
# Проба «harness fail with detach» (CX7, порядок владельца 2026-12-09: доработать до срока, отмена -- по исчертании).
# Падающий harness зовёт exit(1) из корутины main (дорога «atexit из корутины»): код 1, ≤ 2,5 с, отчёт, без дампа. До правки: 30,02–30,03 с и дамп pre-exit-drain-10s.
# 
# Собирает пробу из дерева $NOVA_REPO_ROOT и гоняет её; все прогоны с NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx7-exit-detach"
"$ROOT/nova-cli/target/release/nova" test "$P/harness-fail-with-detach/harness-fail-with-detach.nv" --keep-artifacts >/dev/null 2>&1
X="$(find /tmp/*-nova_tests/t-*/ -maxdepth 1 -type f -executable -name 'harness-fail-with-detach' 2>/dev/null | head -1)"
[ -n "$X" ] || { echo "проба: бинарник harness'а не найден"; exit 1; }
cp "$X" "$BIN/probe"; rm -rf "${X%%/t-*}"  # only the root this run made (X6, №2090)
ok=0; bad=0
for i in $(seq 1 5); do
    s=$(date +%s%N)
    env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 timeout 45 "$BIN/probe" >"$BIN/out" 2>"$BIN/err"; rc=$?
    ms=$(( ( $(date +%s%N) - s ) / 1000000 )); good=1
    [ $rc -eq 1 ] && [ $ms -le 2500 ] || good=0
    grep -q 'nova: exit: .* did not finish within the exit grace' "$BIN/err" || good=0
    grep -q 'nova: detach-fiber ' "$BIN/err" || good=0
    grep -q 'NOVA_RUNTIME_DUMP' "$BIN/err" && good=0
    if [ $good -eq 1 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  прогон $i: код $rc, $ms мс"; fi
done
echo "harness-fail-with-detach: свойство держится $ok из 5, нарушено $bad"
[ $bad -eq 0 ]
