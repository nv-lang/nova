#!/usr/bin/env bash
# Проба «dump-env-exit-segv»: проба nested-scope-channel-hang охоты W6
# (docs/dev/hunts/vela/2026-12-08-w6-mech, ветка bb/vela-w6-tsan-1-8-thr_92zxku6b4k)
# по N раз с обеими переменными дампа наблюдателя. Печатает числа; выход 0 —
# дефект виден: с переменными хотя бы один SIGSEGV (код 139) после строки
# «finished»; 1 — иначе.
# На дереве до исправления: 9 SIGSEGV и 6 висений из 15 (та же проба без
# переменных виснет 6 из 15 — отдельная находка W6 nested-scope-channel-hang,
# она остаётся). После исправления: 0 SIGSEGV, 5 висений из 15.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-15}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-idledump-timer/dump-env-exit-segv/nested-scope-channel-hang.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
segv=0; hang=0; ok=0; rc
for i in $(seq 1 "$N"); do
    out="$(NOVA_WATCHDOG_DUMP_SECS=2 NOVA_WATCHDOG_DUMP_IDLE_SECS=2 timeout 15 "$BIN/probe" 2>/dev/null)"; rc=$?
    case "$rc" in
        139) segv=$((segv+1)); printf '%s' "$out" | grep -q finished || echo "проба: SIGSEGV до строки finished";;
        124) hang=$((hang+1));;
        0) ok=$((ok+1));;
    esac
done
echo "проба: с переменными n=$N — segv=$segv висений=$hang ok=$ok"
[ "$segv" -gt 0 ]
