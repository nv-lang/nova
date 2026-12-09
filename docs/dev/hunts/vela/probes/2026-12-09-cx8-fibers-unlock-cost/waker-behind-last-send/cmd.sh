#!/usr/bin/env bash
# Проба «waker-behind-last-send»: отправка в канал — последний оператор тела
# `supervised`. Печатает, что происходит, по конфигурации NOVA_MAXPROCS:
# сторонa A — сама проба (выход 124 = висение), сторона B — близнец с
# println после send. Выход 0 скрипта — если факт воспроизводится: A виснет
# во всех конфигурациях, B завершается с `done=true`. Это не дефект
# рантайма: см. шапку .nv (D414 §4, хвост — после join).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-10}"
DIR="$(cd "$(dirname "$0")" && pwd)"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
"$ROOT/nova-cli/target/release/nova" build "$DIR/waker_behind_last_send.nv" -o "$BIN/a" >/dev/null 2>&1 || { echo "проба: сборка A не удалась"; exit 1; }
"$ROOT/nova-cli/target/release/nova" build "$DIR/../waker-behind-last-send-println/waker_behind_last_send_println.nv" -o "$BIN/b" >/dev/null 2>&1 || { echo "проба: сборка B не удалась"; exit 1; }
fact=0
for mp in 1 2 4 0; do
  ha=0; okb=0
  for i in $(seq 1 "$RUNS"); do
    if [ "$mp" = 0 ]; then
      timeout 6 "$BIN/a" >/dev/null 2>&1; [ $? -eq 124 ] && ha=$((ha+1))
      out="$(timeout 6 "$BIN/b" 2>/dev/null)"
    else
      NOVA_MAXPROCS=$mp timeout 6 "$BIN/a" >/dev/null 2>&1; [ $? -eq 124 ] && ha=$((ha+1))
      out="$(NOVA_MAXPROCS=$mp timeout 6 "$BIN/b" 2>/dev/null)"
    fi
    printf '%s' "$out" | grep -qx 'done=true' && okb=$((okb+1))
  done
  if [ "$mp" = 0 ]; then cfg="без лимита"; else cfg="MAXPROCS=$mp"; fi
  echo "$cfg: A (send — хвост) висений $ha/$RUNS; B (println после send) done=true $okb/$RUNS"
  [ "$ha" -eq "$RUNS" ] && [ "$okb" -eq "$RUNS" ] && fact=$((fact+1))
done
[ "$fact" -eq 4 ] && { echo "факт воспроизведён: отправка стоит после join (D414 §4), пробудка не теряется"; exit 0; }
echo "факт НЕ воспроизведён во всех конфигурациях ($fact из 4)"
exit 1
