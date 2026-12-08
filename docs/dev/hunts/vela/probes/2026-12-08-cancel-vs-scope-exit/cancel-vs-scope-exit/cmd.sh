#!/usr/bin/env bash
# Проба «cancel-vs-scope-exit»: собрать пробу из дерева $NOVA_REPO_ROOT и
# запустить N раз с NOVA_MAXPROCS=2, потом N раз с NOVA_MAXPROCS=1 (контроль).
# Дефект редкий: две серии по 15 дали «1 SIGSEGV, 1 вис» и «0, 0»; поэтому
# N по умолчанию 30, и висение при =2 само по себе ничего не доказывает,
# пока контроль при =1 не чист — сравнивай строку вывода целиком. Выход 0 — с двумя воркерами увиден хотя бы
# один SIGSEGV (139) или висение (124): дефект жив; 1 — иначе (тогда проба
# обязана стать фикстурой корпуса, а запись реестра — закрыться).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
# `nova build` ищет nova.toml от текущего каталога: собираем из корня.
cd "$ROOT"
N="${N:-30}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-scope-exit/cancel-vs-scope-exit.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
count() { # $1 = NOVA_MAXPROCS; печатает "segv hang ok"
    local segv=0 hang=0 ok=0 rc
    for i in $(seq 1 "$N"); do
        NOVA_MAXPROCS="$1" timeout 15 "$BIN/probe" >/dev/null 2>&1; rc=$?
        case "$rc" in 139) segv=$((segv+1));; 124) hang=$((hang+1));; 0) ok=$((ok+1));; esac
    done
    echo "$segv $hang $ok"
}
read -r s2 h2 o2 <<<"$(count 2)"
read -r s1 h1 o1 <<<"$(count 1)"
echo "проба: NOVA_MAXPROCS=2 — segv=$s2 висений=$h2 ok=$o2 из $N; NOVA_MAXPROCS=1 (контроль) — segv=$s1 висений=$h1 ok=$o1 из $N"
[ "$s2" -gt 0 ] || [ "$h2" -gt 0 ]
