#!/usr/bin/env bash
# Проба «thread-waiter-spin»: саботаж-зонд правила В4 для ожидающего без
# файбера. На время сборки из _nova_thread_wait_wait (sync.h) убирается
# предел и сон: поток снова крутится в безграничном цикле, как twelve
# старых спин-петель. Носитель — фикстура thread_waiter_bounded.nv: она
# меряет процессорное время ожидающего потока за удержание примитива.
# Заголовок восстанавливается при любом выходе (trap); запускать вне
# параллельных сборок того же дерева.
# Выход 0 — саботаж пойман (напечатана строка VIOLATION);
# 1 — НЕ пойман (фикстура зелёная на испорченном дереве или висит).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig.h" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig.h"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
a = """        if (__atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
    }
    for (;;) {
        struct timespec rel;"""
assert s.count(a) == 1, "предел и сон ожидающего потока не найдены"
s = s.replace(a, """        if (__atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
    }
    for (;;) {  /* sabotage: no bound, no sleep */
        if (__atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
        if (timeout_ns >= 0 && __atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
        if (1) continue;
        struct timespec rel;""")
open(p, "w").write(s)
PY
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/thread_waiter_bounded.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
cp "$WORK/orig.h" "$HDR"
out="$(NOVA_GC_INCREMENTAL=0 timeout 30 "$WORK/probe" 2>&1)"; rc=$?
printf '%s\n' "$out"
if printf '%s' "$out" | grep -q '^VIOLATION: the thread spun'; then
    echo "проба: саботаж пойман"; exit 0
fi
echo "проба: саботаж НЕ пойман (код $rc, 124 = висение)"; exit 1
