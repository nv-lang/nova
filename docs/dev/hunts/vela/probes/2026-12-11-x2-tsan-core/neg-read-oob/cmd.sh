#!/usr/bin/env bash
# Проба отчёта 2026-12-11-x2-tsan-core, дополнение 2: необработанный
# типизированный Fail из main печатается типизированной дорогой.
#
#   cmd.sh [n | r]
#
# Носитель — spec_tests/conformance/neg/neg_read_oob.nv на дорожке --full.
#   n (по умолчанию) — дерево как есть: ждём PASS (runtime-panic).
#   r                 — красная сторона: коммит правки e22291501 откачен
#                       (git show e22291501 | git apply -R), ждём
#                       NEG-WRONG-PANIC; проба сама возвращает правку назад.
# Вывод раннера — в neg-read-oob-<n|r>.log, итог — строка RESULT.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
SCR="${SCRATCH_DIR:-$HERE/.scratch}"
mkdir -p "$SCR/tmp"
export TMPDIR="$SCR/tmp" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
ulimit -c 0
cd "$ROOT"
mode="${1:-n}"
NOVA=nova-cli/target/release/nova
if [ "$mode" = r ]; then
  git show e22291501 -- compiler-codegen/nova_rt | git apply -R || exit 3
  trap 'git show e22291501 -- compiler-codegen/nova_rt | git apply' EXIT
fi
"$NOVA" test spec_tests --full --filter neg_read_oob > "$HERE/neg-read-oob-$mode.log" 2>&1
rc=$?
verdict=$(grep -aE '^(PASS  |NEG-|FAIL)' "$HERE/neg-read-oob-$mode.log" | head -1 | awk '{print $1}')
echo "RESULT mode=$mode rc=$rc verdict=$verdict"
[ "$mode" = n ] && [ "$verdict" = PASS ] && exit 0
[ "$mode" = r ] && [ "$verdict" = NEG-WRONG-PANIC ] && exit 0
exit 1
