#!/usr/bin/env bash
# Проба «consume-release» (X5c, 2026-12-12): ресурс из хвостового значения области, истёкшей по дедлайну: освобождается областью ровно один раз, ДО хендлера вызывающего, и хендлер вызывается один раз.
# Дерево «дефект жив» -- откат правки; там строка освобождения отсутствует.
# Выход 0 -- каждый запуск напечатал освобождение, «handler ran 1 time» и не паниковал.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-20}"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rm -rf "$ROOT/target/.nova-cache"
cd "$ROOT" || exit 9
"$NOVA" build "$ROOT/docs/dev/hunts/vela/probes/2026-12-12-x5c-supervised-tail-b/consume-release/consume_release.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
bad=0
for i in $(seq 1 "$RUNS"); do
  out="$(NOVA_MAXPROCS=1 timeout 20 "$BIN/probe" 2>/dev/null)"; rc=$?
  { [ "$rc" -eq 0 ] && printf '%s' "$out" | grep -qxF 'expired: released before the handler' && printf '%s' "$out" | grep -qxF 'expired: handler ran 1 time' && [ "$(printf '%s\n' "$out" | grep -c 'released before the handler')" -eq 3 ]; } || bad=$((bad+1))
done
echo "верных запусков $((RUNS - bad))/$RUNS (ожидалось: expired освобождён, handler ran 1 time, ровно три освобождения)"
[ "$bad" -eq 0 ]
