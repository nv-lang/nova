#!/usr/bin/env bash
# Проба «park-mutex-spin»: саботаж-зонд правила В4 для nova_park_mutex_lock
# (sync.h). На время сборки сон на слове замка заменяется безграничным
# чтением: захват снова крутится, пока держатель не отпустит (так держал
# старый цикл: пауза и sched_yield без предела). Носитель — фикстура
# thread_waiter_bounded.nv, её замер park_mutex_thread_wait.
# Заголовок восстанавливается при любом выходе (trap).
# Выход 0 — саботаж пойман (строка VIOLATION); 1 — НЕ пойман.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig.h" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig.h"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
a = "        _nova_os_wait(&m->v, 2, NULL);\n"
assert s.count(a) == 1, "сон захвата паркового замка не найден"
s = s.replace(a, "        while (__atomic_load_n(&m->v, __ATOMIC_ACQUIRE) != 0) { }  /* sabotage: spin */\n")
open(p, "w").write(s)
PY
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/thread_waiter_bounded.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
cp "$WORK/orig.h" "$HDR"
out="$(NOVA_GC_INCREMENTAL=0 timeout 30 "$WORK/probe" 2>&1)"; rc=$?
printf '%s\n' "$out"
if printf '%s' "$out" | grep -q '^VIOLATION: the thread spun on the park mutex'; then
    echo "проба: саботаж пойман"; exit 0
fi
echo "проба: саботаж НЕ пойман (код $rc, 124 = висение)"; exit 1
