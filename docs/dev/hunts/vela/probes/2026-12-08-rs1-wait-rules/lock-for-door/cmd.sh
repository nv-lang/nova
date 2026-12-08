#!/usr/bin/env bash
# Проба «lock-for-door»: тестовая дверь mutex_wait_queued() уведомляется
# только из lock(). На время сборки из lock_for() убирается уведомление:
# фикстура, ждущая у двери очередь таймерного ожидания, висит на одном
# предикате — так вела себя masked_cancel_mutex_lock_for на базе
# f8ee2468f. Носитель — сама фикстура (её дедлайн таймера: 10 с).
# Заголовок восстанавливается при любом выходе (trap).
# Выход 0 — саботаж пойман (фикстура не напечатала свою строку за 20 с);
# 1 — НЕ пойман.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync_primitives.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig.h" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig.h"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8-sig").read()
a = """    m->tail = &w;
    _nova_test_mutex_door_notify(m);
    if (_nova_node_fiber(&w.node)) {
        uint64_t delay_ms"""
assert s.count(a) == 1, "уведомление двери в lock_for() не найдено"
s = s.replace(a, """    m->tail = &w;
    if (_nova_node_fiber(&w.node)) {  /* sabotage: the door is not notified */
        uint64_t delay_ms""")
open(p, "w", encoding="utf-8-sig").write(s)
PY
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/masked_cancel_mutex_lock_for.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
cp "$WORK/orig.h" "$HDR"
out="$(NOVA_GC_INCREMENTAL=0 timeout 20 "$WORK/probe" 2>&1)"; rc=$?
printf '%s\n' "$out" | head -5
if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -q 'masked cancel mutex lock for ok'; then
    echo "проба: саботаж пойман (код $rc, 124 = висение)"; exit 0
fi
echo "проба: саботаж НЕ пойман"; exit 1
