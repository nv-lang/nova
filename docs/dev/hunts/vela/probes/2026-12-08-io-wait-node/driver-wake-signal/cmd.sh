#!/usr/bin/env bash
# Проба «driver-wake-signal» (правило В7, driver.c): собрать фикстуру из дерева
# $NOVA_REPO_ROOT и запустить. Выход 0 — все 96 снов по 5 мс уложились в порог
# MS (по умолчанию 500: зелёное дерево даёт ~70 мс, потерянный сигнал — не
# меньше секунды: его ловит только тикающий таймер драйвера); 1 — сигнал пробуждения потерян либо не возвращён
# (каждый раунд ждёт секундного тика драйвера — 124 = висение).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
MS="${MS:-500}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-io-wait-node/driver-wake-signal/driver-wake-signal.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(NOVA_GC_INCREMENTAL=0 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение): $out"; exit 1; }
ms="$(printf '%s' "$out" | sed -n 's/^driver-wake-signal ok \([0-9]*\)$/\1/p')"
[ -n "$ms" ] || { echo "проба: unexpected output: $out"; exit 1; }
[ "$ms" -lt "$MS" ] || { echo "проба: ${ms} мс >= порога ${MS}: сон ждал тика драйвера, а не сигнала"; exit 1; }
echo "проба ok: ${ms} мс"
