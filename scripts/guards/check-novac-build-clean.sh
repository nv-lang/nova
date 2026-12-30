#!/bin/sh
# scripts/guards/check-novac-build-clean.sh — сборка novac идёт БЕЗ
# предупреждений компилятора (конвенция П30).
#
# Адрес: план 274 (novac) — конвенция П30 живёт в нём.
#
# ПОЧЕМУ ЭТО СТРАЖ, А НЕ ПОЖЕЛАНИЕ. 2026-08-17 сборка novac печатала
# двадцать пять предупреждений «doc-comment (`///`) before bare module-level
# `ro` is ignored» — то есть двадцать пять мест, где я писал документацию,
# которую компилятор ВЫБРАСЫВАЛ. Ни одно из них не было замечено месяц:
# предупреждение, на котором никто не краснеет, — это правило, которого нет.
# Тот же класс, что О-2 в реестре расхождений («правило объявлено, механизма
# нет»), только с обратной стороны: механизм говорил, а слушателя не было.
#
# Проверяется журнал независимой сборки b2. Отсутствие свежего журнала
# прерывает проверку. Сборку выполняет только bootstrap-драйвер.
# $1 — корень репозитория; $2 — override пути лога (шов самотеста).
# Проверялся: Windows (Git Bash), 2026-08-17.
export LC_ALL=C
# Корень приводится к АБСОЛЮТНОМУ пути: относительный `.` уводил поиск
# бинаря мимо цели, и страж писал «сломан раннер» о здоровом дереве
# (2026-08-18). Ложная краснота стоит дороже отсутствующей проверки:
# по ней идут искать поломку, которой нет, и в стража перестают верить.
# Если cd не удался — значение СОХРАНЯЕТСЯ как было: пустой ROOT судил бы
# корень файловой системы, а это хуже исходной болезни.
ROOT="${1:-$(dirname "$0")/../..}"
ROOT="$(cd "$ROOT" 2>/dev/null && pwd || printf '%s' "$ROOT")"
LOG="${2:-${CARINA_BUILD_LOG:-$ROOT/target/novac-build.log}}"
NAME=check-novac-build-clean

if [ "$#" -ge 2 ]; then
    set -- "$LOG"
else
    set -- "$LOG" "${CARINA_BOOTSTRAP_DIR:?missing bootstrap directory}/prototypes.log"
fi
for evidence do
    if [ ! -s "$evidence" ] || [ ! -r "$evidence" ]; then
        echo "$NAME: FAIL — missing or empty Carina build log: $evidence" >&2
        exit 1
    fi
    if [ -d "$ROOT/novac/src" ] && [ -n "$(find "$ROOT/novac/src" -name '*.nv' -newer "$evidence" -print -quit)" ]; then
        echo "$NAME: FAIL — stale Carina build log: $evidence" >&2
        exit 1
    fi
done

# Предупреждение НАШЕ, если оно не указывает в чужую землю. Прежний фильтр
# отбрасывал строки со словами novac/target и nova-cli/target — то есть по
# каталогам СБОРКИ, а не по владельцу кода, и шапка обещала не то, что делал
# код (адверсарная проверка 2026-08-17). Чужая земля — std, рантайм, оракул,
# vcpkg и любые target/: предупреждения оттуда не наш красный. Всё
# остальное, включая строки без пути (оракул печатает span без файла), —
# наше, потому что собираем мы novac.
W=$(mktemp "${TMPDIR:-/tmp}/novac-build-clean.XXXXXXXX") || exit 1
trap 'rm -f "$W"' 0
awk '
    FILENAME == ARGV[2] && tolower($0) ~ /warning:/ { print; next }
    FILENAME == ARGV[1] && tolower($0) ~ /warning/ && $0 !~ /(^|[^a-z])(std\/|nova-cli\/|compiler-codegen\/|vcpkg|nova_tests\/|[A-Za-z0-9_.-]*target\/)/ { print }
' "$@" > "$W" || exit 1
n=$(wc -l < "$W") || exit 1

if [ "$n" -gt 0 ]; then
    echo "$NAME: FAIL — сборка novac печатает $n предупреждени(й) (П30):" >&2
    sort "$W" | uniq -c | sort -rn | head -n 8 | sed 's/^/  /' >&2
    echo "  Предупреждение, на котором никто не краснеет, — правило, которого нет." >&2
    echo "  Почини причину; если предупреждение чужое и неустранимое — оно" >&2
    echo "  подавляется маркером [LEGACY-#NNN] со сроком, а не привычкой." >&2
    exit 1
fi
echo "$NAME ok: предупреждений сборки novac: 0 (лог $(basename "$LOG"))"
exit 0
