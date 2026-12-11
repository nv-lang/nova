#!/usr/bin/env bash
# Проба «one-cell» (X5b, 2026-12-11): изменяемая локаль, прочитанная телом
# `detach`, -- одна ячейка для родителя и отсоединённых. Три программы
# (файлы рядом), по RUNS запусков, NOVA_MAXPROCS=1:
#   nested    -- объявление внутри тела `with` (форма `aggregator`); одна
#                ячейка даёт 0, две -- родитель читает бокс: -4;
#   spawnbody -- объявление на верхнем уровне тела `spawn`; на дереве без
#                правки не компилируется (`_nova_detach_N_box_c` необъявлен);
#   looplocal -- локаль, объявленная в теле цикла: свежая ячейка на итерацию,
#                100+101+102+103 = 406; общая на все итерации даёт 400.
# Выход 0 -- все запуски дали 0, 0 и 406.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-5}"
HERE="$(cd "$(dirname "$0")" && pwd)"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rc=0
for f in nested spawnbody looplocal; do
  want=0; [ "$f" = looplocal ] && want=406
  "$NOVA" build "$HERE/$f.nv" -o "$BIN/$f" >/dev/null 2>&1 || { echo "$f: не собралась"; rc=1; continue; }
  ok=0; seen=""
  for i in $(seq 1 "$RUNS"); do
    out="$(NOVA_MAXPROCS=1 timeout 20 "$BIN/$f" 2>/dev/null | tr '\n' ' ')"
    [ "$out" = "$f=$want " ] && ok=$((ok+1)); seen="$seen$out"
  done
  echo "$f: верных $ok/$RUNS (ожидалось $f=$want); напечатано:$seen"
  [ "$ok" -eq "$RUNS" ] || rc=1
done
exit $rc
