#!/usr/bin/env bash
# scripts/tools/tsan-smoke.sh — TSan-прогон одной фикстуры с ЖИВЫМИ
# fiber-аннотациями minicoro.
#
# ЗАЧЕМ. Постоянного TSan-гейта нет (scripts/guards/tsan_concurrency.sh
# мёртв, реестр 221.1 №1041), а ручной рецепт нетривиален и дважды
# наступал на одни и те же грабли. Этот скрипт — единственная дверь:
#
#   bash scripts/tools/tsan-smoke.sh spec_tests/conformance/standalone/nvchan_select_mn_stress.nv
#
# ТРИ НЕОЧЕВИДНОСТИ, которые скрипт инкапсулирует (реестр 221.1, запись
# «TSan-аннотации minicoro»):
#
#  1. fiber-аннотации minicoro (__tsan_create_fiber / __tsan_switch_to_fiber)
#     НЕСУЩИЕ: компилируются только когда fibers.c (единственный TU с
#     MINICORO_IMPL) собран с -fsanitize=thread. Без них TSan падает
#     SEGV на первом же переключении файбера (замерено 2026-12-06);
#     с ними прогон доезжает до конца. Поэтому рантайм здесь собирается
#     ПОФАЙЛОВО с инструментацией, а не берётся из libnova_rt.a.
#  2. gcc-TSan не живёт с PIE/high-entropy ASLR: линковка -no-pie и запуск
#     через `setarch -R`, иначе «FATAL: ThreadSanitizer: unexpected memory
#     mapping».
#  3. `-I nova_rt` в команде компиляции НЕЛЬЗЯ: <string.h> внутри
#     minicoro.h тогда резолвится в nova_rt/string.h и MINICORO_IMPL
#     разворачивается дважды. Инклюды рантайма идут относительными
#     кавычками, -I нужен только для libuv и для generated-TU (-I на
#     каталог compiler-codegen, не на nova_rt).
#
# ОСТАТОК. Отчёты, которые остаются при живых аннотациях, — формальные
# кросс-поточные чтения протокола park/wake (mco_status в nova_goready
# против записи состояния в mco_yield и т.п.) — классифицированы в записи
# 221.1; это НЕ вывод «гонок нет» и НЕ автоматически дефекты.
#
# ХВОСТ ПРОГОНА. После отчётов Boehm GC может абортьнуть процесс
# («Signals delivery fails constantly»): stop-the-world сигналы GC под
# TSan — среда, не диагноз; отчёты к этому моменту уже напечатаны, скрипт
# их считает до анализа кода возврата.
#
# Зависимости: gcc (TSan-рантайм), setarch (util-linux), libgc-dev,
# собранный compiler-codegen/target/{debug,release}/nova-codegen.

set -euo pipefail

FIXTURE="${1:?usage: tsan-smoke.sh <fixture.nv> [extra TSAN_OPTIONS]}"
EXTRA_TSAN_OPTS="${2:-}"

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
RT="$ROOT/compiler-codegen/nova_rt"
CODEGEN="$ROOT/compiler-codegen/target/debug/nova-codegen"
[ -x "$CODEGEN" ] || CODEGEN="$ROOT/compiler-codegen/target/release/nova-codegen"
[ -x "$CODEGEN" ] || { echo "tsan-smoke: nova-codegen not built" >&2; exit 2; }
command -v setarch >/dev/null || { echo "tsan-smoke: setarch (util-linux) required" >&2; exit 2; }

WORK="$(mktemp -d /tmp/nova-tsan-smoke.XXXXXX)"
trap 'rm -rf "$WORK"' EXIT

echo "tsan-smoke: codegen $FIXTURE"
"$CODEGEN" test-build "$FIXTURE" --toolchain clang --keep-artifacts >/dev/null
GEN_C="$(ls -t /tmp/nova_tests/*.c | head -1)"
[ -n "$GEN_C" ] || { echo "tsan-smoke: generated C not found" >&2; exit 2; }
cp "$GEN_C" "$WORK/main.c"

LIBUV_A="$(ls -t "$ROOT"/target/libuv-cache/*/libuv.a 2>/dev/null | head -1)"
[ -n "$LIBUV_A" ] || { echo "tsan-smoke: libuv.a cache not found (run nova test once)" >&2; exit 2; }

TSAN_CFLAGS=(-fsanitize=thread -O0 -g -w -fPIC -fno-omit-frame-pointer
             -D_GNU_SOURCE -DNOVA_USE_LIBUV=1 -DNOVA_GC_BOEHM -DGC_THREADS)

echo "tsan-smoke: compiling runtime with -fsanitize=thread"
# Список — те же TU, что кладёт Plan 218 в libnova_rt.a (без test_*/win).
for f in alloc_boehm driver effects eventloop fiber_arena fiber_stats \
         fibers fs net process runtime segv_diag typeid; do
    gcc -c "$RT/$f.c" -o "$WORK/$f.o" "${TSAN_CFLAGS[@]}" \
        -I"$RT/libuv/include"
done
# generated TU: -I на compiler-codegen (для "nova_rt/nova_rt.h"), НЕ на nova_rt.
gcc -c "$WORK/main.c" -o "$WORK/main.o" "${TSAN_CFLAGS[@]}" \
    -I"$ROOT/compiler-codegen" -I"$RT/libuv/include"
# bench.h-символы, которые в штатной сборке определяет bench-mode codegen.
printf 'volatile int _nova_bench_heap_sampler_stop = 0;\nunsigned long _nova_bench_heap_sample_interval_ns = 0;\n' \
    > "$WORK/benchdef.c"
gcc -c "$WORK/benchdef.c" -o "$WORK/benchdef.o" "${TSAN_CFLAGS[@]}"

echo "tsan-smoke: linking (-no-pie)"
gcc -fsanitize=thread -no-pie -o "$WORK/stress" "$WORK"/*.o "$LIBUV_A" \
    -lgc -lpthread -ldl -lm

echo "tsan-smoke: running under setarch -R"
set +e
TSAN_OPTIONS="halt_on_error=0${EXTRA_TSAN_OPTS:+ $EXTRA_TSAN_OPTS}" \
    timeout 300 setarch -R "$WORK/stress" > "$WORK/out.txt" 2>&1
RC=$?
set -e
if [ "$RC" -eq 124 ]; then
    echo "tsan-smoke: СНЯТ ПРЕДЕЛОМ 300с: вердикта нет (стресс не дошёл до конца, отчётов TSan не слышно)"
    exit 1
fi

N="$(grep -c 'WARNING: ThreadSanitizer' "$WORK/out.txt" || true)"
echo "tsan-smoke: rc=$RC, TSan reports: $N"
if [ "$N" -gt 0 ]; then
    echo "tsan-smoke: top frames:"
    grep -A2 'WARNING: ThreadSanitizer' "$WORK/out.txt" \
        | grep -E '#0 ' | sed 's/ (.*//' | sort | uniq -c | sort -rn | head -10
    echo "tsan-smoke: full log kept at $WORK/out.txt (workdir not removed)"
    trap - EXIT
    exit 1
fi
echo "tsan-smoke: clean"
