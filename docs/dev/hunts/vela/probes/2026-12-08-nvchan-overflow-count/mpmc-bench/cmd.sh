#!/usr/bin/env bash
# Проба «mpmc-bench»: бенч 221.1-lost-ready-notify-storm (4 производителя,
# 4 потребителя, 400 000 значений за раунд), release. 20 прогонов по 60 с.
# Выход 0 — все завершились; 1 — есть незавершившиеся (заморозка). NOVA_MAXPROCS
# действует на все прогоны.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build --mode release "$(dirname "${BASH_SOURCE[0]}")/zz_mpmc_bench.nv" -o "$BIN/bench" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; hang=0; other=0
for i in $(seq 1 20); do
  timeout 60 "$BIN/bench" > /dev/null 2>&1; rc=$?
  case $rc in 0) ok=$((ok+1));; 124) hang=$((hang+1));; *) other=$((other+1));; esac
done
echo "проба: завершено $ok из 20, заморозка $hang, иное $other"
[ $hang -eq 0 ] && [ $other -eq 0 ]
