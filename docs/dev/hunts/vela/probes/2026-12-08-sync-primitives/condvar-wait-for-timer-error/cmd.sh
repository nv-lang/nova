#!/usr/bin/env bash
# Проба «condvar-wait-for-timer-error»: путь ошибки таймера Condvar.wait_for.
# Штатного впрыска отказа libuv в рантайме нет (NOVA_RT_DIR действует только
# для `nova test`, фикстура собирается `nova build`), поэтому проба на время
# сборки правит ОДИН заголовок в дереве $NOVA_REPO_ROOT — uv_timer_start для
# Condvar всегда отказывает — и восстанавливает его при любом выходе (trap).
# Запускать вне параллельных сборок того же дерева.
# Выход 0 — wait_for вернул TimedOut и мьютекс снова свободен; 1 — нарушение
# (в том числе висение: файбер встал в очередь мьютекса, который держит сам,
# — оно и есть дефект; таймаут 20 с).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR="$ROOT/compiler-codegen/nova_rt/sync_condvar.h"
WORK="$(mktemp -d)"; trap 'cp "$WORK/sync_condvar.h.orig" "$HDR"; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/sync_condvar.h.orig"
python3 - "$HDR" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
a = "    rc = nova_timer_start_rel(&handle->timer, _nova_condvar_tlf_timer_cb, delay_ms);\n"
assert s.count(a) == 1, "строка запуска таймера не найдена"
s = s.replace(a, a + "    rc = -1; /* sabotage: libuv refuses the timer */\n")
open(p, "w").write(s)
PY
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/condvar_wait_for_timer_error.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
cp "$WORK/sync_condvar.h.orig" "$HDR"
out="$(timeout 20 "$WORK/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение)"; exit 1; }
printf '%s' "$out" | grep -qx 'condvar wait_for timer error ok' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
