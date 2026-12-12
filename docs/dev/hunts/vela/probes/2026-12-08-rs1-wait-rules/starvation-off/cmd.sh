#!/usr/bin/env bash
# Проба «starvation-off»: саботаж-зонд режима голодания несправедливого
# Mutex (донор — Go sync/mutex.go mutexStarving). На время сборки из
# lock() убирается включение режима: ожидающий, прошедший порог, больше
# его не включает, и unlock() снова раздаёт замок LIFO. Носитель —
# фикстура mutex_unfair_starvation.nv (порядок получения H, W3, W1, W2).
# Заголовок восстанавливается при любом выходе (trap).
# Выход 0 — саботаж пойман (строка VIOLATION); 1 — НЕ пойман.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync_primitives.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig.h" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig.h"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8-sig").read()
a = "            m->starving = true;\n"
assert s.count(a) == 1, "включение режима голодания не найдено"
s = s.replace(a, "            ;  /* sabotage: starvation mode never set */\n")
open(p, "w", encoding="utf-8-sig").write(s)
PY
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/mutex_unfair_starvation.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
cp "$WORK/orig.h" "$HDR"
out="$(NOVA_GC_INCREMENTAL=0 timeout 30 "$WORK/probe" 2>&1)"; rc=$?
printf '%s\n' "$out"
if printf '%s' "$out" | grep -q '^VIOLATION: after a waiter starved past the threshold'; then
    echo "проба: саботаж пойман"; exit 0
fi
echo "проба: саботаж НЕ пойман (код $rc)"; exit 1
