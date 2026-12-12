#!/usr/bin/env bash
# Проба «chan-wait-node» (правило В2, channels.h): собрать фикстуру из дерева
# $NOVA_REPO_ROOT и запустить. Выход 0 — пинг-понг из 300 передач дошёл до
# конца; 1 — раунд остался без будильщика (124 = висение и есть дефект).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
MS="${MS:-3000}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-io-wait-node/chan-wait-node/chan-wait-node.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(NOVA_GC_INCREMENTAL=0 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение): $out"; exit 1; }
printf '%s' "$out" | grep -qx 'chan wait node ok' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
