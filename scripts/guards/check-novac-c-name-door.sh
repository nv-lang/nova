#!/bin/sh
# scripts/guards/check-novac-c-name-door.sh — ОДНА ДВЕРЬ назначения C-имён
# (К3, дополнение владельца 2026-11-29: «один модуль назначает C-имена типов,
# функций, инстансов и вспомогательных символов»). Страж назван в К3 нормой и
# отсутствовал в дереве; заведён волной «одна дверь назначения C-имён».
#
# ЧТО ДЕРЖИТ — две половины, обе названы в норме К3.
#
# 1. ТЕКСТОВАЯ (бинарь не нужен): C-имя типа, функции или инстанса НЕ ОБРАЗУЮТ
#    вне двери. Дверь — файлы модуля sem: c_name_door.nv (ключи, роли, проход
#    по занятости) и mangle*.nv (схемы написаний, которые дверь разводит по
#    ролям). Всякий другой файл novac/src краснеет на строку, где:
#      - строковый литерал НАЧИНАЕТСЯ с префикса типа, тега, мейкера или
#        вызываемого (`"Nova_`, `"NovaValue_`, `"NOVA_TAG_`, `"novac_fn_`,
#        `"nova_fn_`, `"nova_make_` ...);
#      - литерал образует имя СКЛЕЙКОЙ — кусок имени рядом с дырой `${...}`
#        (`_method_${`, `_static_${`, `_consume_${`, `____${`);
#      - литерал ЦЕЛИКОМ зовёт метод оболочки (`Nova_StringBuilder_method_..`);
#      - занятость спрашивают у частного случая (`interop.has_body(`) вместо
#        двери (`c_name_body_defined` / `c_name_struct_taken`).
#    Строки-комментарии и цитаты в `` `..` `` не судятся: проза об имени — не имя. Тесты
#    (`*_test.nv`) не судятся: они СРАВНИВАЮТ написания, а не образуют.
#
#    ЧТО ЭТОЙ ВОЛНОЙ НЕ ПЕРЕВЕДЕНО и здесь НЕ судится — перечислено, а не
#    скрыто (К3 относит это отдельной волне): замыкания, обработчики, `spawn`,
#    embed, строковые литералы, TypeInfo, локали и метки (`_novac_tmp_*`,
#    `novac_cenv_*`, `NOVAC_TYPEINFO_*`); вызовы РАНТАЙМА, собранные эмиттером
#    из имени примитива (`nova_${row.name}_checked_add`, `nova_print_int`) —
#    граница ABI рантайма, не имена сущностей программы.
#
# 2. БИНАРНАЯ (нужен novac; без него половина пропускается СКАЗАННО): одна
#    единица компиляции, снятая ДВАЖДЫ, даёт побайтно один C, и имена в нём —
#    двери, по владельцу. Порядок вопросов, доходящих до двери, от запуска не
#    зависит — измерено, а не заявлено. ПОРЯДОК МОДУЛЕЙ НА ВХОДЕ командной
#    строкой не управляется (обход корня отсортирован, novac/src/main.nv), поэтому
#    перестановка доказана на уровне конвейера модулем-тестом
#    pipeline/c_name_order_test.nv (единицы программы в трёх порядках — один C);
#    здесь — два запуска одного входа.
#
# ИСКЛЮЧЕНИЯ — ЯВНЫЕ, ПО ОДНОМУ С КОММЕНТАРИЕМ (ALLOW ниже). Исключение
# пропускает только ЦЕЛЫЙ литерал (факт написания); литерал с дырой `${` в
# исключённом файле всё равно красный: факт — не образование.
#
# КОНТРАКТ (реестр №645): exit 0 без строки с `ok:` — «не упал», не «проверил».
# $1 — корень репозитория (default: вычислить от себя).
# $2 — override каталога novac/src (шов самотеста).
# $3 — override бинаря novac (шов самотеста); иначе дверь novac_bin ($NOVAC, файл дерева).
# Самотест: scripts/guards/selftest/test-check-novac-c-name-door.sh.
# Проверялся: Linux (Faraday), 2026-11-29.
export LC_ALL=C

NAME=check-novac-c-name-door
GD="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT="${1:-$(CDPATH= cd -- "$GD/../.." && pwd)}"
ROOT="$(cd "$ROOT" 2>/dev/null && pwd || printf '%s' "$ROOT")"
SRC="${2:-$ROOT/novac/src}"

# ФАЙЛЫ ДВЕРИ (пути от novac/src): c_name_door.nv — ключи и проход;
# mangle*.nv — схемы написаний; все в одном модуле sem.
DOOR=" sem/c_name_door.nv sem/mangle.nv sem/mangle_home.nv sem/mangle_instance.nv sem/mangle_spelling.nv "

# --- ИСКЛЮЧЕНИЯ: путь от novac/src, по комментарию у каждого ----------------
# builtins/builtins.nv — ФИКСИРОВАННЫЕ написания вселенной и оболочки, хранимые
#   как ФАКТЫ (П5: «компилятору законно знать universe — примитивы и их ABI-имена
#   рантайма»; единственный законный дом строковых литералов имён): `NovaTuple_`,
#   `NovaOpt_`, `NOVA_TAG_Option_Some`, `NovaRes_`, `Nova_FmtCtx_static_bare`.
#   Целые литералы без дыр — не образование имени; с дырой — краснеет.
ALLOW="builtins/builtins.nv"

# --- ИМЕНОВАННЫЕ ИСКЛЮЧЕНИЯ: «файл:образ» — по комментарию у каждого ----------
# emit_c/emit_interp.nv:Nova_StringBuilder_method_append( — ЛИТЕРАЛЬНЫЙ ВЫЗОВ
#   метода оболочки `StringBuilder.append` в четырёх местах эмиттера
#   интерполяции: написание оболочки на границе ABI (П25), дыра `${sb}` --
#   АРГУМЕНТ вызова, не кусок имени. Через дверь (`c_shell_method` от типа
#   `StringBuilder`) не переведено: это требует поиска типа std по имени, а
#   эмиттер печатает литерал и там, где декларации в единице нет -- перевод
#   сменил бы поведение. ПЕРЕВЕСТИ следующей волне; здесь — названо.
EXCEPT_METHOD="emit_c/emit_interp.nv"

# Префикс типа, тега, мейкера или вызываемого в НАЧАЛЕ строкового литерала.
P_PREFIX='"(Nova_|NovaValue_|NovaTuple_|_NovaTuple_|NOVA_TAG_|NOVAC_TAG_|NovaOpt_|NovaRes_|NovaVtable_|nova_make_|novac_make_|novac_fn_|nova_fn_)'
# Кусок имени РЯДОМ С ДЫРОЙ: склейка имени из частей.
P_HOLE='(_method_\$|_static_\$|_consume_\$|____\$)'
# Целиком литеральный вызов метода оболочки (`Nova_StringBuilder_method_append(`).
# Судится ТОЛЬКО там, где это не исключено именем (EXCEPT_METHOD ниже).
P_LITERAL_METHOD='Nova_[A-Za-z0-9]+_method_[A-Za-z0-9]+\('
# Занятость, спрашенная у частного случая вне двери.
P_QUESTION='interop\.has_body\('

FAILS=0
BAD=""
note() {
    BAD="$BAD
  * $1"
    FAILS=$((FAILS + 1))
}

if [ ! -d "$SRC" ]; then
    echo "$NAME ok: судить нечего (нет $SRC)"
    exit 0
fi

T="${TMPDIR:-/tmp}/novac-c-name-door.$$"
mkdir -p "$T"
trap 'rm -rf "$T"' 0 1 2 15

# --- 1. ТЕКСТОВАЯ ПОЛОВИНА -------------------------------------------------
FILES=0
for f in $(find "$SRC" -type f -name '*.nv' ! -name '*_test.nv' | sort); do
    rel="${f#"$SRC"/}"
    case "$DOOR" in *" $rel "*) continue ;; esac
    FILES=$((FILES + 1))
    # Комментарий с начала строки -- проза; ПРОЗА В КОВЫЧКАХ-АПОСТРОФАХ (`..`) --
    # цитата имени в доке поля, её вырезаем и судим остаток строки.
    hits=$(grep -nE -e "$P_PREFIX" -e "$P_HOLE" -e "$P_LITERAL_METHOD" -e "$P_QUESTION" "$f" 2>/dev/null \
           | grep -vE '^[0-9]+:[[:space:]]*//' \
           | sed 's/`[^`]*`//g' \
           | grep -E -e "$P_PREFIX" -e "$P_HOLE" -e "$P_LITERAL_METHOD" -e "$P_QUESTION" || true)
    [ -n "$hits" ] || continue
    case "$rel" in
        $EXCEPT_METHOD)
        # Именованное исключение литерального вызова: снимает ТОЛЬКО его образ.
        hits=$(printf '%s\n' "$hits" | grep -vE "$P_LITERAL_METHOD" || true) ;;
    esac
    case " $ALLOW " in
        *" $rel "*)
            # Исключённый файл: остаётся только образование — строка с дырой.
            hits=$(printf '%s\n' "$hits" | grep '\${' || true)
            ;;
    esac
    [ -n "$hits" ] || continue
    first=$(printf '%s\n' "$hits" | head -n 1)
    note "C-имя образовано вне двери (К3, дополнение 2026-11-29): $rel:${first%%:*}
      $(printf '%s' "$first" | cut -c1-200)
      Имя типа, функции или инстанса назначает одна дверь: sem/c_name_door.nv (ключ -- роль + объявление + подстановка)
      и схемы sem/mangle*.nv. Отнеси образование в дверь (роль + ключ), а снаружи попроси имя ключом,
      например ctx.c_name(c_key_ty(CNameRole.Struct, t)). Вопрос занятости -- тоже двери:
      c_name_body_defined / c_name_struct_taken, а не interop.has_body."
done

# --- 2. БИНАРНАЯ ПОЛОВИНА --------------------------------------------------
# Бинарь -- ДВЕРЬЮ (novac_bin, lib/novac.sh: $NOVAC, иначе файл дерева), не именем
# файла: платформа и свежесть выбирает дверь (реестр #1607).
BIN="${3:-}"
if [ -z "$BIN" ] && [ -f "$GD/lib/novac.sh" ]; then
    . "$GD/lib/novac.sh"
    BIN="$(novac_bin "$ROOT" 2>/dev/null || true)"
fi
BINARIES="бинарная половина не судилась (бинарь novac не найден -- судить нечего)"
# Дверь отвечает ПУТЁМ сборки и там, где бинаря ещё нет: задан ли он шовом ($3)
# или найден дверью -- решает, чем ответить: отсутствующий заданный -- нарушение,
# отсутствующий найденный -- «судить нечего».
if [ -n "$BIN" ] && [ ! -f "$BIN" ] && [ -z "${3:-}" ]; then
    BIN=""
fi
if [ -n "$BIN" ]; then
    if [ ! -f "$BIN" ]; then
        note "бинарь novac не найден: $BIN"
    else
        # Единица компиляции: три модуля, имена которых переходят границу модуля.
        mkdir -p "$T/prog/a" "$T/prog/b"
        printf '%s\n' 'module door_guard.a' 'export type Point { x int, y int }' \
            'export fn make(v int) -> Point { Point { x: v, y: v } }' > "$T/prog/a/a.nv"
        printf '%s\n' 'module door_guard.b' 'import ../a.{Point, make}' 'export type Line { p Point, q Point }' \
            'export fn width(l Line) -> int { l.q.x - l.p.x }' > "$T/prog/b/b.nv"
        printf '%s\n' 'module door_guard.main' 'import ./a.{make}' 'import ./b.{Line, width}' \
            'fn main() { ro l = Line { p: make(1), q: make(4) }; println(width(l)) }' > "$T/prog/main.nv"
        emit() {
            NOVAC_SELF_PATH="$T/prog" NOVA_STD_PATH="$ROOT/std/src" "$BIN" emit "$T/prog/main.nv" \
                > "$T/$1.c" 2> "$T/$1.err"
        }
        if ! emit run1; then
            note "novac не собрал пробу двери (первый запуск): $(head -c 300 "$T/run1.err" "$T/run1.c" | tr '\n' ' ')"
        elif ! emit run2; then
            note "novac не собрал пробу двери (второй запуск): $(head -c 300 "$T/run2.err" "$T/run2.c" | tr '\n' ' ')"
        elif ! cmp -s "$T/run1.c" "$T/run2.c"; then
            note "два запуска одной единицы компиляции дали РАЗНЫЙ C ($(wc -c < "$T/run1.c" | tr -d '[:space:]') и \
$(wc -c < "$T/run2.c" | tr -d '[:space:]') байт); первое расхождение: $(cmp "$T/run1.c" "$T/run2.c" 2>&1 | head -n 1)"
        elif ! grep -q 'novac_fn_door_guard_a_make__nova_int__to_Point' "$T/run1.c"; then
            note "в C нет имени двери novac_fn_door_guard_a_make__nova_int__to_Point -- имя функции не по ключу (роль Callable, модуль-владелец)"
        elif ! grep -q 'struct Nova_Point' "$T/run1.c"; then
            note "в C нет struct Nova_Point -- имя типа не по ключу (роль Struct)"
        else
            BINARIES="два запуска одной единицы -- побайтно один C ($(wc -c < "$T/run1.c" | tr -d '[:space:]') байт), имена в нём -- двери"
        fi
    fi
fi

if [ "$FAILS" -ne 0 ]; then
    echo "$NAME: FAIL -- $FAILS нарушений двери C-имён (файлов вне двери судилось: $FILES; $BINARIES):" >&2
    printf '%s\n' "$BAD" >&2
    exit 1
fi
echo "$NAME ok: C-имена типов, функций и инстансов образуются только в двери (судилось $FILES файлов вне двери, \
исключений с комментарием: $(printf '%s' "$ALLOW" | wc -w | tr -d '[:space:]')); $BINARIES"
exit 0
