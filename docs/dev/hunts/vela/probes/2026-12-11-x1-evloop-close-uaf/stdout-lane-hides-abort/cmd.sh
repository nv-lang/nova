#!/usr/bin/env bash
# Проба «stdout-lane-hides-abort» (раннер): одна фикстура, две дорожки
# Прогоняет носитель один раз дорожкой stdout и один раз дорожкой выхода из
# дерева $NOVA_REPO_ROOT и печатает обе строки результата. На дереве до правки:
# stdout — PASS (падение на выходе не видно), выход — NEG-WRONG-EXIT.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
FIX="process_spawn_fail_handle_leaves_loop"
TMPDIR_ROOT="${TMPDIR_ROOT:-/tmp}"; TMP="$(mktemp -d "$TMPDIR_ROOT/x1-probe.XXXXXX")"
cd "$ROOT"
for lane in "" "--full"; do
    rm -rf target/.nova-cache target/rt-archive-cache
    out="$(TMPDIR="$TMP" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 ulimit -c 0; timeout 120 "$NOVA" test spec_tests --filter "$FIX" $lane 2>&1)"
    printf 'дорожка %s: rc=%s %s\n' "${lane:-(обычная)}" "$?" "$(printf '%s' "$out" | grep -E '^(PASS|FAIL|SKIP|NEG)' | head -n 2 | cut -c1-160 | tr '\n' ';')"
done
rm -rf "$TMP"
