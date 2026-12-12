#!/usr/bin/env bash
# Проба «waker-without-unlink»: саботаж-зонд правила «будящий снимает запись
# под замком ДО пробуждения» (nova_sync_wait_handoff). На время сборки из
# Mutex.unlock() убирается снятие записи с очереди — пробуждение остаётся.
# Ожидающий просыпается, видит запись в списке, не видит отмены и паркуется
# снова: без будильника. Носитель — фикстура mutex_unlock_removes_waiter.nv с
# дедлайном и диагностикой (иначе висение тихое: stdout буферизован и
# теряется при убийстве раннером). Заголовок восстанавливается при любом
# выходе (trap); запускать вне параллельных сборок того же дерева.
# Выход 0 — проба поймала саботаж (напечатана строка VIOLATION, код 1);
# 1 — саботаж НЕ пойман (фикстура зелёная на испорченном дереве или висит).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync_primitives.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig.h" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig.h"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
a = """            w = m->head;
            m->head = w->next;
            if (m->head) m->head->prev = NULL;
            else {
                m->tail = NULL;
                m->starving = false;
            }
"""
assert s.count(a) == 1, "строки снятия записи в unlock() не найдены"
s = s.replace(a, """            w = m->head;  /* sabotage: the record stays linked */
            if (0) {
                m->tail = NULL;
                m->starving = false;
            }
""")
open(p, "w").write(s)
PY
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/mutex_unlock_removes_waiter.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
cp "$WORK/orig.h" "$HDR"
out="$(timeout 20 "$WORK/probe" 2>&1)"; rc=$?
printf '%s\n' "$out"
if [ "$rc" -eq 1 ] && printf '%s' "$out" | grep -q '^VIOLATION: the waiter never got the lock'; then
    echo "проба: саботаж пойман"; exit 0
fi
echo "проба: саботаж НЕ пойман (код $rc, 124 = висение)"; exit 1
