#!/usr/bin/env bash
# Проба «drain-in-spawn» (X5b, 2026-12-11, попутное наблюдение):
# `runtime.drain_orphans()` в теле `spawn` на одном воркере не возвращается.
# Захвата изменяемой локали нет -- к правке X5b отношения не имеет.
# RUNS запусков на режим; печатает число зависаний (выход 124) и число
# возвращений. Выход 0 -- если зависаний нет ни в одном режиме.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-3}"
HERE="$(cd "$(dirname "$0")" && pwd)"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
"$NOVA" build "$HERE/drain_in_spawn.nv" -o "$BIN/a" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
rc=0
for procs in 1 2; do
  hangs=0; done_=0
  for i in $(seq 1 "$RUNS"); do
    NOVA_MAXPROCS=$procs timeout 15 "$BIN/a" >/dev/null 2>&1
    case $? in 124) hangs=$((hangs+1));; 0) done_=$((done_+1));; esac
  done
  echo "NOVA_MAXPROCS=$procs: зависаний $hangs/$RUNS, вернулось $done_/$RUNS"
  [ "$hangs" -eq 0 ] || rc=1
done
exit $rc
