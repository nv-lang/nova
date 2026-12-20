#!/bin/sh
# scripts/guards/check-fixture-marker.sh — фикстура без ожидания (инцидент CX2b,
# 2026-12-09; правило — docs/dev/test-conventions.md, «Маркер — на отдельной
# первой строке»).
#
# РЕЕСТР: реестр 221.1, запись «№TBD — Восемь фикстур standalone несут маркер
# позже 30-й строки» (задача X6, hunts/vela/2026-12-11-x6-test-infra.md);
# правило и разрешение — docs/dev/test-conventions.md.
#
# ЗАЧЕМ. Файл без EXPECT_-маркера — легальная дорожка «скомпилировалась, вышла
# с нулём»: раннер ставит ей PASS на любом дереве. Поэтому потеря маркера нема:
# при переписывании заголовка фикстуры выпал EXPECT_STDOUT, и дефект в базе был
# скрыт около двух часов. Запретить все такие файлы одной волной нельзя — их
# 159 (test-блоки, файлы-пиры), — значит храповик: то, что есть, легально,
# НОВОЕ — нет.
#
# ЧТО КРАСНИТ:
#   1. фикстур без маркера стало БОЛЬШЕ, чем markerless в базе
#      fixture-marker.baseline. Рост — красный. Вниз — свободно, а базу опускают
#      тем же коммитом: оставленная высокой, она разрешит откат ровно на то,
#      на чём продвинулись, и молча;
#   2. файл, у которого в HEAD маркер БЫЛ, а в дереве его нет, без разрешения —
#      выпавший маркер, тот самый CX2b. Судится одним `git grep` по HEAD;
#   3. разрешение нечитаемой формы: `// no-marker:` без причины, либо
#      разрешение рядом с живым маркером (устаревшее);
#   4. маркер ЕСТЬ, но за горизонтом раннера (позже 30-й строки): ожидание
#      на бумаге есть, раннер его не читает — та же немая дорожка, что в CX2b.
#      При заведении стража таких было восемь (строки 31–57), все перенесены;
#   5. база отсутствует, или ключ markerless= встречается не ровно один раз.
#
# РАЗРЕШЕНИЕ — строка `// no-marker: <причина>` в первых 30 строках файла.
# Причина обязательна: разрешение без причины — тот же молчаливый PASS.
#
# СЧИТАЮТСЯ КОНСТРУКЦИИ, А НЕ ТЕКСТ (RATCHETS.md, правило 3): маркер — тело
# комментария, НАЧИНАЮЩЕЕСЯ с EXPECT_ (то же чтение, что у раннера). Проза,
# лишь называющая маркер, им не считается.
#
# СПОСОБ ОКРУЖИТЬ (для селфтеста): NOVA_FIXTURE_DIR — каталог вместо
# spec_tests/conformance/standalone; NOVA_FIXTURE_MARKER_BASELINE — файл базы.
# Без git в корне вторая половина (потеря против HEAD) ПРОПУСКАЕТСЯ ВСЛУХ, а не
# зеленеет молча (Г15).
#
# Самотест: scripts/guards/selftest/test-check-fixture-marker.sh.
export LC_ALL=C
ROOT="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
ROOT="$(cd "$ROOT" && pwd)"
DIR="${NOVA_FIXTURE_DIR:-$ROOT/spec_tests/conformance/standalone}"
BASE="${NOVA_FIXTURE_MARKER_BASELINE:-$(cd "$(dirname "$0")" && pwd)/fixture-marker.baseline}"

fail() {
    echo "check-fixture-marker: FAIL — $1" >&2
    exit 1
}

# ── база: ключ строго один раз ────────────────────────────────────────────
NKEY=$(grep -cE '^markerless=' "$BASE" 2>/dev/null || true)
[ "${NKEY:-0}" -eq 1 ] || fail "в базе $BASE ключ markerless= встречается ${NKEY:-0} раз(а), должен ровно один"
BASE_N=$(grep -E '^markerless=' "$BASE" | cut -d= -f2)
case "$BASE_N" in ''|*[!0-9]*) fail "в базе $BASE ключ markerless= не целое: «$BASE_N»" ;; esac
[ -d "$DIR" ] || fail "нет каталога фикстур $DIR — считать нечего"

# ── разбор: один awk на все файлы (Г2: процесс на элемент запрещён) ───────
T="${TMPDIR:-/tmp}/fixture-marker.$$"
mkdir -p "$T"
trap 'rm -rf "$T"' 0 2 15
# Поля вывода: kind <TAB> путь. kind: file | nomarker | badperm | stale | late
find "$DIR" -type f -name '*.nv' -exec awk '
    # У пустого файла нет FNR == 1. Список текущей пачки даёт ARGV.
    BEGIN {
        for (i = 1; i < ARGC; i++) {
            unseen[ARGV[i]] = 1
            print "file" "\t" ARGV[i]
        }
    }
    FNR == 1 {
        delete unseen[FILENAME]
        if (prev != "") emit()
        prev = FILENAME; marker = 0; perm = 0; reason = 0; late = 0
    }
    # Маркер где угодно в файле — кандидат «за горизонтом»; читается раннером
    # только тот, что в первых 30 строках.
    {
        sub(/\r$/, "")
        if ($0 ~ /^[ \t]*\/\/[!\/]?[ \t]*EXPECT_[A-Z_]+/) {
            if (FNR <= 30) marker = 1; else late = 1
        }
        if (FNR <= 30 && $0 ~ /^[ \t]*\/\/[!\/]?[ \t]*no-marker:/) {
            perm = 1
            if ($0 ~ /^[ \t]*\/\/[!\/]?[ \t]*no-marker:[ \t]*[^ \t]/) reason = 1
        }
    }
    function emit() {
        if (perm) {
            if (!reason)        print "badperm" "\t" prev
            else if (marker)    print "stale"   "\t" prev
        } else if (!marker) {
            print "nomarker" "\t" prev
            if (late)           print "late"     "\t" prev
        }
    }
    END {
        if (prev != "") emit()
        for (path in unseen) print "nomarker" "\t" path
    }
' {} + > "$T/scan" || fail "awk не смог прочитать фикстуры в $DIR"

N_ALL=$(grep -c '^file' "$T/scan" || true)
[ "$N_ALL" -gt 0 ] || fail "нет ни одной фикстуры *.nv в $DIR"
grep '^nomarker' "$T/scan" | cut -f2- > "$T/nomarker"
grep '^badperm' "$T/scan" | cut -f2- > "$T/badperm"
grep '^stale'   "$T/scan" | cut -f2- > "$T/stale"
grep '^late'    "$T/scan" | cut -f2- > "$T/late"
N_NOMARKER=$(grep -c . "$T/nomarker" || true)

rc=0

# ── (3) форма разрешения ─────────────────────────────────────────────────
while IFS= read -r f; do
    [ -n "$f" ] || continue
    echo "check-fixture-marker: FAIL — разрешение «// no-marker:» без причины: $f — после двоеточия обязана стоять причина" >&2
    rc=1
done < "$T/badperm"
while IFS= read -r f; do
    [ -n "$f" ] || continue
    echo "check-fixture-marker: FAIL — в $f разрешение «// no-marker:» стоит рядом с живым маркером: разрешение устарело — убери его" >&2
    rc=1
done < "$T/stale"

# ── (4) маркер за горизонтом ────────────────────────────────────────────
while IFS= read -r f; do
    [ -n "$f" ] || continue
    echo "check-fixture-marker: FAIL — $f: маркер стоит позже 30-й строки, раннер читает только первые 30 — ожидание не проверяется; перенеси маркер первой строкой" >&2
    rc=1
done < "$T/late"

# ── (2) потеря против HEAD ───────────────────────────────────────────────
HEAD_NOTE=""
if git -C "$ROOT" rev-parse --git-dir > /dev/null 2>&1 && git -C "$ROOT" rev-parse -q --verify HEAD > /dev/null 2>&1; then
    # Один git grep по HEAD; пути — как их печатает git (относительно корня).
    # Тот же горизонт, что у awk: -n даёт номер строки, и берутся только
    # первые 30. Без этого окна файл с маркером на 31-й строке читался как
    # «потерял маркер», хотя раннер его и в HEAD не видел (восемь таких).
    git -C "$ROOT" grep -n -E '^[[:space:]]*//[/!]?[[:space:]]*EXPECT_[A-Z_]+' HEAD -- "$DIR" 2>/dev/null \
        | sed 's/^HEAD://' | awk -F: '$2 ~ /^[0-9]+$/ && $2 <= 30 { print $1 }' \
        | sort -u > "$T/had" || : > "$T/had"
    # файлы, которых в HEAD не было, — кандидаты «новый без маркера»: их страж
    # и называет; legacy-файлы (они в базе) перечислять не нужно
    git -C "$ROOT" ls-tree -r --name-only HEAD -- "$DIR" 2>/dev/null | sort > "$T/existed" || : > "$T/existed"
    : > "$T/new"
    N_LOST=0
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        rel=${f#"$ROOT"/}
        grep -qxF "$rel" "$T/existed" || echo "$f" >> "$T/new"
        if grep -qxF "$rel" "$T/had"; then
            echo "check-fixture-marker: FAIL — $f: в HEAD маркер был, в дереве его нет, и разрешения «// no-marker: <причина>» нет — маркер выпал (CX2b)" >&2
            N_LOST=$((N_LOST + 1))
            rc=1
        fi
    done < "$T/nomarker"
else
    cp "$T/nomarker" "$T/new" || fail "не удалось перечислить файлы без маркера"
    HEAD_NOTE="; потеря против HEAD НЕ СУДИЛАСЬ: нет git-истории в $ROOT"
fi

# ── (1) храповик ─────────────────────────────────────────────────────────
if [ "$N_NOMARKER" -gt "$BASE_N" ]; then
    echo "check-fixture-marker: FAIL — фикстур без маркера стало БОЛЬШЕ: $N_NOMARKER > базы $BASE_N. Новые файлы без маркера (маркер первой строкой, либо «// no-marker: <причина>»):" >&2
    if [ -s "$T/new" ]; then
        sed 's/^/    /' "$T/new" >&2
    else
        echo "    новых файлов нет: без маркера стал существующий (см. «в HEAD маркер был» выше) — почини базу файла, а не стража" >&2
    fi
    echo "  Рост базы — только с обоснованием в её летописи (RATCHETS.md, правило 2)." >&2
    rc=1
fi

[ "$rc" -eq 0 ] || exit "$rc"
echo "check-fixture-marker ok: фикстур $N_ALL, без маркера $N_NOMARKER (база $BASE_N), потеряно против HEAD 0, маркеров за горизонтом 0, разрешений негодной формы 0$HEAD_NOTE"
