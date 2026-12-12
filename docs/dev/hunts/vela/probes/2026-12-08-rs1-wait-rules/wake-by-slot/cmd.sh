#!/usr/bin/env bash
# Проба «wake-by-slot»: есть ли у перехода на пробуждение по указателю
# (правило В2) детерминированный красный носитель? На время сборки
# Mutex.unlock() возвращается к прежней форме: отпереть замок, затем
# разбудить слот (nova_sched_wake(scope, slot)). Носитель —
# sync_wake_vs_park_stress.nv (4000 раундов на сайт, отпускание
# распылено по окну парковки).
# Заголовок восстанавливается при любом выходе (trap).
# Выход 0 — старая форма ПОЙМАНА (фикстура красная);
# 1 — старая форма ЗЕЛЁНАЯ: детерминированного носителя у В2 нет.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync_primitives.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig.h" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig.h"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8-sig").read()
a = """        _nova_node_wake(&w->node, NOVA_WAIT_GRANTED);
        nova_park_mutex_unlock(&m->mu);
    } else {
        m->locked = false;"""
assert s.count(a) == 1, "пробуждение по указателю в Mutex.unlock() не найдено"
s = s.replace(a, """        { NovaFiberQueue* scope = w->node.scope; int slot = w->node.slot;
        nova_park_mutex_unlock(&m->mu);
        nova_sched_wake(scope, slot); }  /* the old form: wake by slot */
    } else {
        m->locked = false;""")
open(p, "w", encoding="utf-8-sig").write(s)
PY
cd "$ROOT"
out="$(NOVA_GC_INCREMENTAL=0 timeout 150 "$ROOT/nova-cli/target/release/nova" test spec_tests --filter sync_wake_vs_park_stress 2>&1)"; rc=$?
printf '%s\n' "$out" | grep -E '^PASS:|VIOLATION|TIMEOUT|FAIL' | head -5
if printf '%s' "$out" | grep -q '^PASS: 1'; then
    echo "проба: старая форма зелёная -- носителя у В2 нет"; exit 1
fi
echo "проба: старая форма поймана (код $rc)"; exit 0
