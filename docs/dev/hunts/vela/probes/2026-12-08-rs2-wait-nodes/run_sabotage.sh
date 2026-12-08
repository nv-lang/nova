#!/usr/bin/env bash
# Общий прогон саботаж-зонда отчёта 2026-12-08-rs2-wait-nodes.
# Аргументы: <заголовок в compiler-codegen/nova_rt/> <фикстура в spec_tests/conformance/standalone/>
#            <строка ожидаемого вывода фикстуры> <python-патч саботажа> [число прогонов]
# Правит заголовок в дереве на время сборки и восстанавливает по trap (при любой исходе),
# собирает фикстуру с выключенным кэшем (NOVA_CACHE=0: кэш объектов не видит правки
# заголовков) и запускает её на восстановленном дереве.
# Выход 0 — саботаж ПОЙМАН: фикстура красная (не её строка, ненулевой код, 124 = висение);
#      1 — носитель слеп: фикстура зелёная под саботажем; 2 — зонд не сработал.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HDR_REL="$1"; FIX="$2"; OKLINE="$3"; PATCH="$4"; RUNS="${5:-3}"
HDR="$ROOT/compiler-codegen/nova_rt/$HDR_REL"
WORK="$(mktemp -d)"; trap 'cp "$WORK/orig" "$HDR" 2>/dev/null; rm -rf "$WORK"' EXIT
cp "$HDR" "$WORK/orig"
python3 -I "$PATCH" "$HDR" || { echo "проба: саботаж не наложился"; exit 2; }
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/$FIX.nv" -o "$WORK/probe" >/dev/null 2>&1 \
    || { echo "проба: сборка не удалась"; exit 2; }
cp "$WORK/orig" "$HDR"
caught=0
for _ in $(seq 1 "$RUNS"); do
    out="$(NOVA_GC_INCREMENTAL=0 timeout 30 "$WORK/probe" 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -qx -- "$OKLINE"; then
        caught=$((caught + 1))
        [ "$caught" -eq 1 ] && printf '  сигнал: код %s, %s\n' "$rc" "$(printf '%s' "$out" | head -1 | cut -c1-120)"
    fi
done
[ "$caught" -eq "$RUNS" ] || { echo "проба: НОСИТЕЛЬ СЛЕП или фликер: поймано $caught из $RUNS"; exit 1; }
echo "проба ok: саботаж пойман $caught из $RUNS"
