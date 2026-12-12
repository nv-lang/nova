#!/usr/bin/env bash
# Проба «waker-behind-last-send»: отправка в канал — последний оператор тела
# `supervised`; принявший файбер не запускается. Выход 0 — `done=true`; 1 —
# висение (код 124) или иной выход. Дерево с дефектом: база перепридания
# 276f2de1a и дерево этой перепридания (НЕ ИСПРАВЛЕНО: файлы каналов и
# supervised — других нитей).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx4-deferred-dispatch/waker-behind-last-send/waker_behind_last_send.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(cd "$BIN" && timeout 15 ./probe 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение — дефект жив)"; exit 1; }
printf '%s' "$out" | grep -qx 'done=true' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
exit 0
