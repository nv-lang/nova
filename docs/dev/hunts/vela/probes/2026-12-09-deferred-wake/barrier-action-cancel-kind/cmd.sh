#!/usr/bin/env bash
# Проба «barrier-action-cancel-kind» (CX4): вид выхода последнего пришедшего
# из Barrier.wait_with_action(), чьё действие прервано отменой его области.
# Правило В5 (mn-coding-conventions.md §16.1): ожидание в теле дитяти бросает
# CANCEL; действие обязано перевыбросить тем же CANCEL, не Fail.
# Фикстура корпуса — носитель; выход 0 — 5 из 5 «barrier action cancel kind ok»;
# 1 — нарушение, таймаут 40 с или «unhandled Fail» (код 101).
# RED показывается откатом правки sync_barrier.h на том же дереве:
#   git diff -- compiler-codegen/nova_rt/sync_barrier.h > /tmp/ba.patch
#   git apply -R /tmp/ba.patch
#   NOVA_REPO_ROOT=<корень> bash .../barrier-action-cancel-kind/cmd.sh   # RED 5 из 5
#   git apply /tmp/ba.patch
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/barrier_action_cancel_kind.nv" \
    -o "$BIN/ba" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 2; }
ok=0; bad=0
for i in $(seq 1 5); do
    out="$(NOVA_CACHE=0 NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL=0 timeout 40 "$BIN/ba" 2>&1)"; rc=$?
    if [ $rc -eq 0 ] && printf '%s' "$out" | grep -q 'barrier action cancel kind ok'; then ok=$((ok + 1))
    else bad=$((bad + 1)); printf 'rc=%s %s\n' "$rc" "$(printf '%s' "$out" | tail -1)"; fi
done
echo "ok=$ok violation=$bad"
[ "$ok" -eq 5 ]
