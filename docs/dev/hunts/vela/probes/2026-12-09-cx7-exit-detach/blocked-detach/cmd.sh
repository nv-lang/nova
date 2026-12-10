#!/usr/bin/env bash
# Проба «blocked detach»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить 5 раз.
# Считает прогоны с кодом 0, закончившиеся не позже чем за 3 с, со строкой отчёта «nova: exit:» и строкой «detach-fiber» на stderr — зелёная сторона;
# всё остальное (другой код, висение, дамп состояния) — красная. Порядок владельца 2026-12-09 (доработать до срока,
# отмена -- по исчертании): срок 1000 мс плюс окно разворота 1000 мс = 2,02 с (при отмене сразу было 1,04 с).
# На дереве до исправления блокированные пробы держат процесс 30 с (пока не вернётся сам вызов sleep).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx7-exit-detach/blocked-detach/blocked-detach.nv"
"$ROOT/nova-cli/target/release/nova" build "$P" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; bad=0
for i in $(seq 1 5); do
    s=$(date +%s%N)
    env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 timeout 15 "$BIN/probe" >"$BIN/out" 2>"$BIN/err"; rc=$?
    secs=$(( ( $(date +%s%N) - s ) / 1000000 ))
    good=1
    [ $rc -eq 0 ] && [ $secs -le 3000 ] || good=0
    grep -q 'nova: exit: .* did not finish within the exit grace' "$BIN/err" || good=0
    grep -q 'nova: detach-fiber ' "$BIN/err" || good=0
    grep -q 'NOVA_RUNTIME_DUMP' "$BIN/err" && good=0
    if [ $good -eq 1 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  прогон $i: код $rc, $secs мс"; fi
done
echo "blocked detach: свойство держится $ok из 5, нарушено $bad"
[ $bad -eq 0 ]
