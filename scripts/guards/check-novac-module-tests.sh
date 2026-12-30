#!/bin/sh
# План 274 (docs/plans/274-novac-self-hosted-compiler.md) — нативный прогон модулей Карины.
# scripts/guards/check-novac-module-tests.sh — модульные тесты novac идут в
# ГЕЙТЕ, а не только в CI.
#
# ПОЧЕМУ ЭТОТ СТРАЖ ПОЯВИЛСЯ (2026-08-18, живой случай). Тесты
# `novac/src/*/*_test.nv` гонял только workflow nova-gate.yml. Гейт их не звал —
# и волна, менявшая контракт лексера и правило экранирования, оставила ДВА
# красных теста, которых локальный прогон не показал ни разу: их нашли руками,
# случайно, уже после зелёного гейта. Это ровно тот класс, против которого весь
# план: проверка существует, но ничего не держит. Зелёный гейт обязан значить
# «можно пушить», иначе он учит себе не верить.
#
# ПРАВИЛО: каждый `novac/src/*/*_test.nv` проходит. Ноль провалов — зелёный;
# хоть один — красный с именами упавших тестов.
#
# ПРОВЕРЯЕТ: один запуск нативного раннера b2, каждый модуль собирается
# с соседними файлами. Нужны и код 0, и полный счёт исполненных блоков и
# модулей. Второй аргумент оставлен для контрольных программ самотеста.

set -u
NAME="check-novac-module-tests"
ROOT="${1:-$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)}"
TEST_RUNNER="${2:-}"
SRC="$ROOT/novac/src"

if [ ! -d "$SRC" ]; then
    echo "$NAME ok: судить нечего (нет $SRC)"
    exit 0
fi

FILES=$(find "$SRC" -type f -name '*_test.nv' | sort)
NF=$(printf '%s' "$FILES" | grep -c .)
if [ "$NF" -eq 0 ]; then
    echo "$NAME: FAIL — ни одного *_test.nv в novac/src" >&2
    echo "  Тесты живут РЯДОМ с модулем (конвенция проекта); их отсутствие" >&2
    echo "  означает, что модули novac не проверяются вовсе." >&2
    exit 1
fi

DIRS=$(printf '%s\n' "$FILES" | sed 's#/[^/]*$##' | sort -u)
N=$(printf '%s\n' "$DIRS" | grep -c .)
rc=0
if [ -n "$TEST_RUNNER" ]; then
    # The fixture runner checks directory discovery and summary handling.
    set -- $DIRS
    OUT=$("$TEST_RUNNER" test --timeout 600 "$@" 2>&1) || rc=$?
else
    DIR=${CARINA_BOOTSTRAP_DIR:?missing independent Carina bootstrap}
    OUT=$(python3 "$ROOT/scripts/tools/carina-module-tests.py" \
        --repo "$ROOT" --b2 "${NOVAC:?missing verified Carina b2}" \
        --std "$ROOT/std/src" --runtime "$ROOT/compiler-codegen/nova_rt" \
        --libuv "$DIR/libuv/libuv.a" --work-dir "$DIR/module-tests" \
        --progress-dir "$ROOT/target/novac-partial" 2>&1) || rc=$?
    printf '%s\n' "$OUT"
fi
SUMMARY=$(printf '%s\n' "$OUT" | sed 's/\x1b\[[0-9;]*m//g' | grep -E '^PASS: [0-9]+  FAIL: [0-9]+' | tail -n 1)

if [ -z "$SUMMARY" ]; then
    echo "$NAME: FAIL — прогон не напечатал строку итога" >&2
    printf '%s\n' "$OUT" | tail -n 15 >&2
    echo "  Ноль без строки — это «не упал», а не «проверил» (реестр №645)." >&2
    exit 1
fi

FAILED=$(printf '%s\n' "$SUMMARY" | sed -E 's/.*FAIL: ([0-9]+).*/\1/')
PASSED=$(printf '%s\n' "$SUMMARY" | sed -E 's/^PASS: ([0-9]+).*/\1/')

if [ "$FAILED" != "0" ]; then
    echo "$NAME: FAIL — модульных тестов упало: $FAILED (модулей $N, файлов $NF)" >&2
    # ТАЙМАУТ ВИДЕН ОТДЕЛЬНО ОТ АССЕРТА (правка 2026-09-08): в логе яруса
    # совпала ТОЛЬКО строка итога, и отличить контракт от часов было нечем.
    printf '%s\n' "$OUT" | sed 's/\x1b\[[0-9;]*m//g' \
        | grep -E 'RUN-FAIL|TIMEOUT|timed out|FAIL:' | head -n 12 >&2
    if printf '%s\n' "$OUT" | grep -qiE 'timeout|timed out'; then
        echo '  СРЕДИ ПРОВАЛОВ ЕСТЬ ТАЙМАУТЫ — это ЧАСЫ, а не контракт.' >&2
        echo '  Перезапусти на НЕЗАНЯТОЙ машине прежде, чем искать регресс:' >&2
        echo '  соседняя сборка удваивает время и делает провал неотличимым.' >&2
    fi
    echo "  Тест держит КОНТРАКТ модуля. Если контракт сменился сознательно —" >&2
    echo "  тест едет за ним в том же слиянии, с причиной в комментарии; если" >&2
    echo "  нет — сломан модуль, а не тест." >&2
    exit 1
fi

if [ "$rc" -ne 0 ]; then
    echo "$NAME: FAIL — runner exited $rc despite a passing summary" >&2
    exit 1
fi
if [ -z "$TEST_RUNNER" ] && ! printf '%s\n' "$OUT" | grep -Eq '^Blocks: PASS [1-9][0-9]*  FAIL 0  UNRUN 0  CONTROL PASS$'; then
    echo "$NAME: FAIL — incomplete block execution or missing control" >&2
    exit 1
fi

# -- СЧЁТ ОБЯЗАН СОЙТИСЬ (правка 2026-09-08, интегратор нашёл это в СВОЁМ же страже) --
#
# ЧЕГО ЗДЕСЬ НЕ ХВАТАЛО. Выше проверено, что строка итога ЕСТЬ (№645) и что
# `FAIL: 0`. Этого мало: `PASS: 0  FAIL: 0` удовлетворяет обеим проверкам и
# уезжало в зелёное «ok» — то есть прогон, не исполнивший НИ ОДНОГО теста,
# читался как доказательство. Ровно эту форму я в тот же день завёл строкой
# реестра №1040 (`--filter` выбирает ноль фикстур и выходит с rc=0) и №1041
# (TSAN-страж печатает «acceptance MET», не запустив ничего) — и нашёл её у
# себя, разворачивая класс по дереву. Свой инструмент проверяется последним,
# и это как раз тот случай, ради которого правило «разверни класс» и заведено.
#
# КРИТЕРИЙ ВЗЯТ СВОЙСТВОМ, А НЕ ЧИСЛОМ: не «PASS должно быть 26» (число
# устареет молча на первом новом модуле), а «каждый найденный файл учтён
# исходом»: PASS + SKIP == N. Такой критерий переживает рост корпуса сам.
#
# ПРОПУСК СЧИТАЕТСЯ ОТДЕЛЬНО И ГОВОРИТСЯ ВСЛУХ: пропущенный тест — не
# пройденный. Он не роняет страж (лейн/платформа — законные причины), но
# печатается, потому что тихий пропуск и есть способ, которым фикстуры
# уезжают из проверки незамеченными (№453).
SKIPPED=$(printf %s "$SUMMARY" | sed -nE 's/.*SKIP: ([0-9]+).*/\1/p')
[ -n "$SKIPPED" ] || SKIPPED=0

if [ "$PASSED" = "0" ]; then
    echo "$NAME: FAIL — исполнено НОЛЬ тестов при $N модулях, $NF файлах ($SUMMARY)" >&2
    echo "  Ноль исполненных — это НЕ ЗАМЕР, а пустая выборка, надевшая одежду" >&2
    echo "  успеха (класс №1040/№1041). Смотри, дошла ли команда до фикстур:" >&2
    printf '%s\n' "$OUT" | tail -n 15 >&2
    exit 1
fi

if [ "$(( PASSED + SKIPPED ))" -ne "$N" ]; then
    echo "$NAME: FAIL — счёт не сошёлся: модулей $N, а исходов $((PASSED + SKIPPED)) (PASS $PASSED + SKIP $SKIPPED)" >&2
    echo "  Каждый каталог с *_test.nv обязан кончиться ОДНИМ исходом. Меньше — часть" >&2
    echo "  не дошла до прогона МОЛЧА; больше — каталог не один модуль, и раннер" >&2
    echo "  разбил его на элементы (единица прогона выше считана неверно)." >&2
    printf '%s\n' "$OUT" | sed 's/\x1b\[[0-9;]*m//g' | tail -n 15 >&2
    exit 1
fi

if [ -z "$TEST_RUNNER" ] && [ "$SKIPPED" != "0" ]; then
    echo "$NAME: FAIL — native runner skipped $SKIPPED modules" >&2
    exit 1
fi
if [ "$SKIPPED" != "0" ]; then
    echo "$NAME: ВНИМАНИЕ — пропущено модулей: $SKIPPED из $N. Пропущенный тест" >&2
    echo "  НЕ пройден; если лейн/платформа — так и должно быть, но это надо" >&2
    echo "  видеть, а не узнавать из тишины." >&2
fi

echo "$NAME ok: модульных тестов novac: модулей $N (файлов $NF), PASS $PASSED, SKIP $SKIPPED, FAIL 0 (счёт сошёлся, один пачечный вызов, модуль собран один раз)"
exit 0
