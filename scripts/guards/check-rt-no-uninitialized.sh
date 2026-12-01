#!/usr/bin/env bash
# scripts/guards/check-rt-no-uninitialized.sh — рантайм не читает
# неинициализированную локальную переменную.
#
# План/реестр: docs/plans/221.1-bug-sweep.md №2133 (ввёл №2060, коммит
# 0bf4f81f7). Пять дверей net.c (accept / connect / read / write /
# recv_from) брали метку прямого ожидания ПОСЛЕ первого `goto out`, а линии
# выхода читали её на каждом пути. Быстрый отказ (поток уже закрывается,
# пустой буфер) доходил до выхода с мусором вместо (scope, slot, mark), и
# проверка прерывания брала спинлок `pre_cancel_lock` по случайному адресу.
# На машине разработки мусор оказался нулевым словом — 30 000 прогонов
# зелёные; на раннере CI то же место крутилось вечно (№2133: два потока в
# state R, фикстура m_net2stream_close_refcount_uaf убита по таймауту).
#
# ПРАВИЛО: каждая транслируемая единица compiler-codegen/nova_rt/*.c
# (кроме автономных программ test_*.c) разбирается clang с
# -Wsometimes-uninitialized -Wconditional-uninitialized, и таких
# предупреждений ноль. Сборка глушит предупреждения (-Wno-everything / -w),
# поэтому сам компилятор C об этом не скажет никогда.
#
# НЕ проверяет: сгенерированный C (его пишет кодоген — там свой страж) и
# MSVC (у него другой механизм, судья здесь один — clang).
#
# ИСПОЛЬЗОВАНИЕ:
#   scripts/guards/check-rt-no-uninitialized.sh [корень-репы]
#   NOVA_CC — имя C-драйвера (шов: имени, которого нет, страж отвечает «НЕ СУДИЛ»).
#
# ПРОБА В ОБЕ СТОРОНЫ живёт в самотесте
# scripts/guards/selftest/test-check-rt-no-uninitialized.sh, на подложке
# через шов корня: на живом дереве красное означало бы сразу «проверка
# сломана» и «рантайм сломан» под одним цветом.
#
# Выход: 0 — чисто (или честно объявленный пропуск), 1 — красно.
set -euo pipefail

ROOT="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
CG="$ROOT/compiler-codegen"
RT="$CG/nova_rt"

if [ ! -d "$RT" ]; then
    echo "check-rt-no-uninitialized ok: НЕ СУДИЛ — нет $RT, судить нечего"
    exit 0
fi

# Судья ищется не только в PATH (каталоги — те же, что у соседа
# check-runtime-cxx-clean: у LLVM путь с пробелом внутри имени).
CC_CANDIDATES="${NOVA_CC:-clang clang-18 clang-17 clang-16}"
CC_DIRS="/c/Program Files/LLVM/bin:/usr/bin:/usr/local/bin:${NOVA_CC_DIRS:-}"

CC=""
for cand in $CC_CANDIDATES; do
    if command -v "$cand" >/dev/null 2>&1; then
        CC="$cand"
        break
    fi
    _oldifs="$IFS"; IFS=":"
    for d in $CC_DIRS; do
        IFS="$_oldifs"
        [ -n "$d" ] || continue
        if [ -x "$d/$cand" ]; then CC="$d/$cand"; break; fi
        if [ -x "$d/$cand.exe" ]; then CC="$d/$cand.exe"; break; fi
        IFS=":"
    done
    IFS="$_oldifs"
    [ -n "$CC" ] && break
done

if [ -z "$CC" ]; then
    # `ok:` — требование обёртки гейта (№645), «НЕ СУДИЛ» — чтобы зелёная
    # строка не читалась как «проверено».
    echo "check-rt-no-uninitialized ok: НЕ СУДИЛ — clang нет (искал: $CC_CANDIDATES)"
    echo "  Это НЕ зелёный вердикт: неинициализированные чтения рантайма не судились."
    echo "  Поставьте clang или назовите его в NOVA_CC."
    exit 0
fi

# ПРЕДУСЛОВИЕ, А НЕ УСЛОВНОЕ УДОБСТВО: без <uv.h> net.c останавливается на
# своём #error, и страж напечатал бы «дефект» об исправном файле (замер
# соседа, №1061: checkout без субмодулей).
UV="$RT/libuv/include"
if [ ! -f "$UV/uv.h" ]; then
    echo "check-rt-no-uninitialized FAIL: НЕТ ПРЕДУСЛОВИЯ, а не отказ проверки" >&2
    echo "  заголовков libuv нет по пути: $UV" >&2
    echo "  Это НЕ дефект №2133: судить нечем. Выкачать субмодули:" >&2
    echo "    git submodule update --init --recursive" >&2
    exit 1
fi

# Транслируемые единицы рантайма: всё, что лежит рядом, кроме автономных
# программ test_*.c (у каждой свой сценарий сборки и свои определения).
TUS=()
while IFS= read -r f; do TUS+=("$f"); done < <(find "$RT" -maxdepth 1 -name '*.c' ! -name 'test_*.c' | sort)
if [ "${#TUS[@]}" -eq 0 ]; then
    echo "check-rt-no-uninitialized ok: НЕ СУДИЛ — в $RT нет транслируемых единиц"
    exit 0
fi

# Определения — те, что ставит настоящая сборка (test_runner.rs); один
# процесс на все единицы (Г3). -Wno-everything держит прочие предупреждения
# вне приговора: судятся только неинициализированные чтения.
OUT="$("$CC" -O0 -fsyntax-only -Wno-everything -Wsometimes-uninitialized -Wconditional-uninitialized \
    -D_GNU_SOURCE -DNOVA_GC_BOEHM -DGC_THREADS -DNOVA_MAX_EFFECT_STORAGES=32 -DNOVA_USE_LIBUV=1 \
    -I "$UV" -I "$CG" "${TUS[@]}" 2>&1)" && RC=0 || RC=$?
ERRS="$(printf '%s\n' "$OUT" | grep -c 'error:' || true)"
HITS="$(printf '%s\n' "$OUT" | grep 'uninitialized' | grep -c 'warning:' || true)"

if [ "$RC" = "0" ] && [ "$HITS" -eq 0 ]; then
    echo "check-rt-no-uninitialized ok: неинициализированных чтений в рантайме 0, единиц ${#TUS[@]} (судья $CC -O0)"
    exit 0
fi

echo "check-rt-no-uninitialized FAIL ($CC): неинициализированных чтений $HITS, ошибок разбора $ERRS, реестр 221.1 №2133" >&2
printf '%s\n' "$OUT" | grep -E 'warning:.*uninitialized|error:' | sort -u | head -20 >&2
echo "" >&2
echo "ЧТО ЭТО ЗНАЧИТ: какая-то дверь рантайма читает локальную переменную на" >&2
echo "пути, где она не была присвоена (обычно — ранний \`goto out\` мимо поздней" >&2
echo "инициализации). Чинить — брать значение на входе, на каждом пути, а не" >&2
echo "глушить предупреждение (№2133)." >&2
exit 1
