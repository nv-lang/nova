#!/bin/sh
# scripts/tools/novac-e1-smoke.sh — the E1/E2 vertical smoke: a file compiled
# by novac must BEHAVE identically to the oracle's binary (plan 274 §9 core).
#
# Cost discipline (plan 274 §1.4 «цена итерации», owner 2026-08-15): the
# oracle's `nova build` spends ~20s OUTSIDE the compiler; the smoke pays it
# ONCE per file+oracle and never again:
#   1. the ORACLE binary is cached by (file content, oracle mtime);
#   2. novac's C is linked DIRECTLY by clang with the oracle's exact argv,
#      captured ONCE through the NOVA_CLANG interception door on the same
#      build that produced the reference binary; -g dropped, lld linker;
#   3. the runtime headers (nova_rt.h -> gc/libuv, ~82k preprocessed lines,
#      0.43s of the 0.5s compile) are a PCH built once per oracle;
#   4. the hot path forks as few processes as MSYS allows: no git/cygpath/
#      md5sum per run — the cache key is the file's bytes via cksum, paths
#      are computed once into the argv cache.
# Warm target: <= 2s per file (emit + clang ~0.5s + two runs).
#
# Usage: sh scripts/tools/novac-e1-smoke.sh [file.nv [novac-file.nv]]   (default: hello)
#
# ВТОРОЙ ФАЙЛ — БЛИЗНЕЦ (2026-10-03, трек D133, D476): оракул собирает ПЕРВЫЙ файл,
# novac — ВТОРОЙ, и сверяется вывод. Нужен там, где норму реализовал только novac
# (D476 у оракула нет, реестр 221.1 №1107): программа, записанная нормой, и та же
# программа, записанная её явным разворотом, обязаны вести себя одинаково — и это
# проверяется байт в байт, а не объявляется. Без второго файла — как прежде.
# Так же — где оракул форму отвергает (свой дефект, исход в allow): близнец
# написан так, чтобы оракул его принял.
# Проверялся: Windows (Git Bash), 2026-08-15.
export LC_ALL=C
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
# `--prepare` — только общее на прогон (перехват argv, PCH), без фикстуры (№1717).
# Его зовёт дифференциал ОДИН раз перед пулом: смоуки, стартующие разом над пустым
# кэшем, собирали бы пробу наперегонки и писали `link-*.argv` друг поверх друга.
PREPARE=0
if [ "${1:-}" = "--prepare" ]; then PREPARE=1; shift; fi
FILE="${1:-examples/basics/hello.nv}"
NFILE="${2:-$FILE}"
# NOVAC_BIN — мерить ПРИВАТНУЮ сборку, не устанавливая общий бинарь. Дисциплина
# уже принята («под идущим гейтом собирай в приватный путь»), а инструмент её не
# поддерживал: 2026-09-03 общий novac.exe оказался ЗАНЯТ открытым хэндлом после
# гейта, `cp` не прошёл пять попыток подряд, и смоук молча померил ПРЕЖНИЙ
# бинарь — три строки «результата», которые ничего не доказывали. Шов дешевле
# борьбы с блокировкой и убирает целый класс ложных замеров.
. "$ROOT/scripts/guards/lib/novac.sh"
NOVAC="${NOVAC_BIN:-$(novac_bin "$ROOT")}"
CACHE="${NOVAC_SMOKE_CACHE:-${TMPDIR:-/tmp}/novac-smoke-cache}"
T="${TMPDIR:-/tmp}/novac-smoke.$$"
mkdir -p "$CACHE" "$T"
trap 'rm -rf "$T"; if [ -n "${FLAGKEY:-}" ]; then rm -f "$LINKCMD.$$" "$CFLAGS.$$" "$PCH.$$" "$CACHE/prelude-$FLAGKEY.h.$$"; fi' 0
fail() { echo "novac-e1-smoke: FAIL — $1" >&2; exit 1; }
[ -f "$NOVAC" ] || fail "нет $NOVAC (собери novac)"
cd "$ROOT" || exit 2

# ---- oracle location & stamp: computed once per cache dir ---------------
if [ ! -f "$CACHE/oracle.path" ]; then
    ORACLE_MAIN=$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
. "$(CDPATH= cd -- "$(dirname -- "$0")/../guards" && pwd)/lib/novac.sh"
ORACLE="$(novac_find_oracle "$(pwd)" || true)"
    [ -f "$ORACLE" ] || ORACLE="$ROOT/nova-cli/target/release/nova.exe"
    [ -f "$ORACLE" ] || fail "нет оракула"
    printf '%s\n' "$ORACLE" > "$CACHE/oracle.path"
fi
read -r ORACLE < "$CACHE/oracle.path"
# СВОЙ ОРАКУЛ ДЕРЕВА СТАРШЕ ЗАПОМНЕННОГО ПУТИ (реестр 221.1). Каталог кэша
# общий на все деревья машины, а `oracle.path` писался первым пришедшим деревом
# и жил неделями: 2026-12-07 смоуки линии 0.1.14 судили оракулом ЧУЖОЙ копии
# от 29 ноября — 342 «оракул не собрал» про `.compare_bytes`, которых свежий
# оракул этого дерева не печатал. Запись остаётся для дерева без своей сборки;
# у дерева со своей сборкой старше она.
if [ -f "$ROOT/nova-cli/target/release/nova.exe" ]; then
    ORACLE="$ROOT/nova-cli/target/release/nova.exe"
elif [ -f "$ROOT/nova-cli/target/release/nova" ]; then
    ORACLE="$ROOT/nova-cli/target/release/nova"
fi
# КЛЮЧ КЭША ВКЛЮЧАЕТ ЗАГОЛОВКИ РАНТАЙМА (2026-08-23). PCH прелюдии собирается
# из `nova_rt/nova_rt.h` и всего, что тот втягивает, а ключ знал только штамп
# ОРАКУЛА. Слияние main тронуло `nova_rt/fibers.h`, и clang отказался пятью
# фикстурами подряд: «file has been modified since the precompiled header was
# built: size changed». Отказ выглядел как поломка смоука, а был протухшим
# кэшом — то есть ключ, знающий меньше, чем содержимое от чего зависит.
# Берётся МАКСИМУМ штампов: оракул плюс самый свежий заголовок рантайма.
ORACLE_STAMP=$(stat -c %Y "$ORACLE")
_RT_STAMP=$(find "$ROOT/compiler-codegen/nova_rt" -name '*.h' -printf '%T@\n' 2>/dev/null \
            | sort -rn | head -1 | cut -d. -f1)
if [ -n "$_RT_STAMP" ] && [ "$_RT_STAMP" -gt "$ORACLE_STAMP" ] 2>/dev/null; then
    ORACLE_STAMP="$_RT_STAMP"
else
    # Заголовки старше бинаря: ключ остаётся штампом оракула, как и был.
    :
fi
# КАКОЙ clang НАСТОЯЩИЙ. Путь Windows — это ДЕФОЛТ WINDOWS, а не факт мира:
# на Linux его нет, и инструмент молча уезжал в «нет такого файла». Признак
# системы здесь — `cygpath`: он есть в MSYS и его нет нигде больше.
if command -v cygpath >/dev/null 2>&1; then
    REAL_CLANG="${NOVA_CLANG:-C:/Program Files/LLVM/bin/clang.exe}"
else
    REAL_CLANG="${NOVA_CLANG:-$(command -v clang || printf 'clang')}"
fi

# ---- 0. the SHELL's effect count: the flags must be built for IT ----------
# ЧИСЛО ЭФФЕКТОВ БЕРЁТСЯ У ШЕЛЛА, НЕ У ФИКСТУРЫ (2026-09-30, Э.9 шаг 1). Флаги
# перехватывались у сборки оракулом САМОЙ фикстуры, а в них стоит
# -DNOVA_MAX_EFFECT_STORAGES=<число эффектов ЭТОЙ программы>, и по нему же
# выбран архив рантайма. Эмиссия novac несёт шелл целиком, и шелл регистрирует
# СВОИ эффекты (маркер `nova-effect-count: N` в его первой строке). Пока оба
# числа случайно были 6, всё сходилось; шелл с Fs/Os дал 10, и каждая программа
# novac падала при запуске «effect-registry overflow (count=6, max=6)». Флаги,
# архив и PCH теперь берутся у сборки ПРОБЫ шелла (её эмиссия и есть шелл, N
# то же по построению), и ключ кэша несёт N.
EFFN=$(sed -n '1s/.*nova-effect-count: \([0-9][0-9]*\).*/\1/p' "$ROOT/novac/src/emit_c/shell.tpl.c")
[ -n "$EFFN" ] || fail "в первой строке novac/src/emit_c/shell.tpl.c нет маркера nova-effect-count"
FLAGKEY="$ORACLE_STAMP-e$EFFN-single-tu"

# ---- 1. oracle binary (per file) + captured argv (per oracle and shell) ---
# БИНАРЬ ФИКСТУРЫ — ПО СОДЕРЖИМОМУ (реестр 221.1 №1717, 2026-10-05). Замер на
# Windows, 8 фикстур корпуса: сборка оракулом 10.7с из ~18с на фикстуру, то есть
# больше половины стоимости дифференциала — и она ПОВТОРЯЛАСЬ в каждом прогоне CI,
# потому что ключ был штампом времени оракула, а оракул там собирается заново.
# Ключ теперь — sha256 текста фикстуры плюс novac_oracle_key (оракул, рантайм, std,
# clang — по содержимому); дифференциал считает его один раз и подаёт через
# NOVAC_SMOKE_ORACLE_KEY. Считает его только `--prepare`: ключ стоит ~2.6с на
# Windows (git по двум деревьям), а одиночный вызов без ключа — горячий путь
# check-novac-iteration-cost (smoke-warm-ms), и там остаётся прежний дешёвый штамп
# с префиксом `t`, в своём пространстве имён. Вне git — тот же штамп. Каталог
# бинарей отдельный (NOVAC_SMOKE_EXE_CACHE): только его и можно переносить между
# прогонами, argv и PCH ссылаются на пути этой машины. Слово «из кэша» в строке ok
# — для счёта.
if [ -z "${NOVAC_SMOKE_ORACLE_KEY:-}" ]; then
    NOVAC_SMOKE_ORACLE_KEY="t$ORACLE_STAMP"
    if [ "$PREPARE" = 1 ]; then
        _ck=$(novac_oracle_key "$ROOT" "$ORACLE" "$REAL_CLANG") && NOVAC_SMOKE_ORACLE_KEY="$_ck"
    fi
fi
EXE_CACHE="${NOVAC_SMOKE_EXE_CACHE:-$CACHE}"
mkdir -p "$EXE_CACHE"
# ФАЙЛЫ, КОТОРЫЕ ФИКСТУРА ВСТРАИВАЕТ (D412, 2026-10-06, приёмка задачи #2, круг 4).
# Оракул собирает КОПИЮ фикстуры в pkgless, а `embed("путь")` разрешается от файла
# вызова: копия без файла данных давала E_EMBED_NOT_FOUND на CI (embed/pos_1), а
# локально это прятал близнец. Поэтому каждый файл, названный литералом `embed`,
# едет в pkgless тем же относительным путём. Путь выше каталога фикстуры (`..`) или
# абсолютный копия унести не может — это отказ по имени, а не тихая подмена.
# Файлы данных входят и в КЛЮЧ кэша: правка данных при той же фикстуре давала бы
# прежний бинарь оракула.
FDIR=$(dirname "$FILE")
grep -o 'embed("[^"\\]*")' "$FILE" | sed 's/^embed("//; s/")$//' | sort -u > "$T/embed.paths"
: > "$T/embed.files"
while IFS= read -r rel; do
    case "$rel" in
        /*|[A-Za-z]:*|..|../*|*/../*|*/..)
            fail "фикстура $FILE встраивает \`$rel\` вне своего каталога: копия pkgless его не унесёт" ;;
        *) [ -f "$FDIR/$rel" ] && printf '%s\n' "$rel" >> "$T/embed.files" ;;
    esac
done < "$T/embed.paths"
# Имя файла — тоже вход: оракул собирает копию с `module`, переписанным по имени
# (шаг ниже), и тот же текст под другим именем — другая программа.
_STEMK=${FILE##*/}
# ВХОД ПРОГРАММЫ (274.11 E.10 шаг 2б, задача #23): строка `// NOVAC_PROGRAM` — модули
# фикстуры лежат в подкаталогах её каталога. Тогда novac печатает C ВСЕЙ программы
# (`NOVAC_SELF_PATH=<каталог> novac emit <вход>`), оракул собирает вход НА МЕСТЕ —
# копия pkgless унесла бы один файл, а пакет `novac_fixtures` даёт модулям их пути
# (D78 «каталог/файл»), — и ключ кэша знает текст и путь КАЖДОГО модуля.
novac_program_root "$FILE"
PROG_ROOT="$NOVAC_PROG_ROOT"
if [ -n "$PROG_ROOT" ]; then
    find "$PROG_ROOT" -type f -name '*.nv' | sort > "$T/prog.files"
fi
KEY=$( { cat "$FILE"; while IFS= read -r rel; do cat "$FDIR/$rel"; done < "$T/embed.files"
         [ -n "$PROG_ROOT" ] && while IFS= read -r pf; do printf '%s\n' "$pf"; cat "$pf"; done < "$T/prog.files"; } \
       | sha256sum | cut -c1-16)-${_STEMK%.nv}-$NOVAC_SMOKE_ORACLE_KEY
ORACLE_EXE="$EXE_CACHE/oracle-$KEY.exe"
LINKCMD="$CACHE/link-$FLAGKEY.argv"
CFLAGS="$CACHE/cflags-$FLAGKEY.argv"
PCH="$CACHE/prelude-$FLAGKEY.pch"
EXE_FROM="из кэша"
if [ "$PREPARE" = 0 ] && [ ! -f "$ORACLE_EXE" ] && [ -n "$PROG_ROOT" ]; then
    EXE_FROM="собран"
    "$ORACLE" build "$FILE" -o "$T/oracle.exe" >"$T/oracle.out" 2>&1 \
        || fail "оракул не собрал программу $FILE: $(tail -3 "$T/oracle.out")"
    cp "$T/oracle.exe" "$ORACLE_EXE.$$" && { mv -f "$ORACLE_EXE.$$" "$ORACLE_EXE" 2>/dev/null || rm -f "$ORACLE_EXE.$$"; }
    [ -f "$ORACLE_EXE" ] || fail "бинарь оракула не лёг в кэш: $ORACLE_EXE"
fi
if [ "$PREPARE" = 0 ] && [ ! -f "$ORACLE_EXE" ]; then
    EXE_FROM="собран"
    STEM=$(basename "$FILE" .nv)
    mkdir -p "$T/pkgless"
    sed "s/^module [a-zA-Z_.]*${STEM}\$/module ${STEM}/" "$FILE" > "$T/pkgless/$STEM.nv"
    while IFS= read -r rel; do
        mkdir -p "$T/pkgless/$(dirname "$rel")"
        cp "$FDIR/$rel" "$T/pkgless/$rel"
    done < "$T/embed.files"
    # Копия лежит ВНЕ дерева проекта (оракул идёт из cwd = $ROOT), и граница embed для
    # такого файла сужается до ближайшего nova.toml над ним (compiler-codegen
    # embed_resolve.rs `per_file_embed_root`); без манифеста оракул отвечал
    # E_EMBED_OUTSIDE_PROJECT. Манифест пишется ТОЛЬКО фикстуре с данными: прочие
    # собираются ровно как прежде.
    if [ -s "$T/embed.files" ]; then
        printf '[package]\nname = "%s"\nversion = "0.0.0"\n' "$STEM" > "$T/pkgless/nova.toml"
    fi
    "$ORACLE" build "$T/pkgless/$STEM.nv" -o "$T/oracle.exe" >"$T/oracle.out" 2>&1 \
        || fail "оракул не собрал $FILE: $(tail -3 "$T/oracle.out")"
    # Публикация атомарна: соседний смоук пула видит либо целый бинарь, либо ничего.
    cp "$T/oracle.exe" "$ORACLE_EXE.$$" && { mv -f "$ORACLE_EXE.$$" "$ORACLE_EXE" 2>/dev/null || rm -f "$ORACLE_EXE.$$"; }
    [ -f "$ORACLE_EXE" ] || fail "бинарь оракула не лёг в кэш: $ORACLE_EXE"
fi
if [ ! -s "$LINKCMD" ] || [ ! -s "$CFLAGS" ]; then
    LOG="$T/cc.log"; : > "$LOG"
    # ПЕРЕХВАТ clang-argv — ОДНА идея в ДВУХ формах, и вторая появилась по
    # красному CI 2026-08-23 (класс К3, план 274 §9.1д): обёртка была только
    # `.cmd`, то есть Windows-only, и на Linux инструмент печатал `cygpath:
    # command not found` на каждой фикстуре, а гейт объявлял «перехват не
    # сработал» — отказ, по которому идут искать поломку в компиляторе.
    # Форма разная, потому что оболочка разная; смысл один: записать каждый
    # аргумент строкой, поставить `__END__` и позвать настоящий clang.
    if command -v cygpath >/dev/null 2>&1; then
        WIN_T=$(cygpath -w "$T"); WIN_LOG=$(cygpath -w "$LOG")
        printf '@echo off\r\nsetlocal\r\n:loop\r\nif "%%~1"=="" goto run\r\necho %%1>> "%s"\r\nshift\r\ngoto loop\r\n:run\r\necho __END__>> "%s"\r\n"%s" %%*\r\n' "$WIN_LOG" "$WIN_LOG" "$(cygpath -w "$REAL_CLANG")" > "$T/clang-log.cmd"
        WRAPPER="$WIN_T\\clang-log.cmd"
    else
        printf '#!/bin/sh\nfor a in "$@"; do printf "%%s\\n" "$a" >> "%s"; done\nprintf "__END__\\n" >> "%s"\nexec "%s" "$@"\n' "$LOG" "$LOG" "$REAL_CLANG" > "$T/clang-log.sh"
        chmod +x "$T/clang-log.sh"
        WRAPPER="$T/clang-log.sh"
    fi
    # The shell probe, built as the regenerator builds it (a package-less copy).
    mkdir -p "$T/probe"
    sed 's/^module probe\.shell_probe$/module shell_probe/' "$ROOT/novac/probe/shell_probe.nv" > "$T/probe/shell_probe.nv"
    # The smoke compiles one generated C file. Capture the matching compiler
    # and linker invocation, including the runtime header search paths.
    # Capture a fresh single-unit clang compile independently of generated-C
    # reuse and automatic toolchain selection.
    NOVA_CACHE=0 NOVA_MULTI_TU=0 NOVA_CLANG="$WRAPPER" "$ORACLE" build "$T/probe/shell_probe.nv" --toolchain clang -o "$T/probe.exe" >"$T/probe.out" 2>&1 \
        || fail "оракул не собрал пробу шелла: $(tail -3 "$T/probe.out")"
    # link argv: everything but -o/<exe>/<input>; -g dropped; lld added.
    # The multi-TU probe contributes temporary module objects. They belong
    # to the probe program, and the oracle deletes them before reuse.
    # THE CALL THAT LINKS THE RUNTIME, not the first call: a fresh effect
    # count makes the oracle build its runtime archive first, in calls of its
    # own -- the program's call is the one naming libnova_rt.
    awk '/^__END__/{ if (hit) { for (i = 1; i <= n; i++) print buf[i]; exit } n = 0; hit = 0; skip = 0; next }
         /libnova_rt/{ hit = 1 }
         skip{ skip = 0; next } /^-o$/{ skip = 1; next } /\.(c|o|obj)"?$/{ next } /^-g$/{ next }
         { buf[++n] = $0 }' "$LOG" \
        | tr -d '\r' | sed 's|\\|/|g' > "$LINKCMD.$$"
    printf '%s\n' "-fuse-ld=lld" >> "$LINKCMD.$$"
    grep -q "libnova_rt" "$LINKCMD.$$" || fail "перехват clang-argv не сработал; команд $(grep -c __END__ "$LOG"); вывод пробы: $(tail -12 "$T/probe.out")"
    # compile-only flags (for the PCH and the -c step): no libs/linker flags
    # `.a`/`.so` РЯДОМ С `.lib` (2026-08-23, по красному CI). Фильтр знал
    # только Windows-имена библиотек, и на Linux архивы `libnova_rt.a` и
    # `libuv.a` оставались в CFLAGS — то есть в команду сборки PCH попадал
    # ВХОД, а не флаг, и clang отвечал «cannot specify -o when generating
    # multiple output files». Отказ выглядел как поломка перехвата, хотя
    # перехват работал: он честно записал argv, а фильтр вырезал не всё.
    # АРГУМЕНТ `-L` УХОДИТ ВМЕСТЕ С ФЛАГОМ (реестр 221.1 №1737, 2026-10-06). Фильтр
    # снимал `-L` отдельной строкой, а его каталог узнавал по хвосту `/lib`; оракул с
    # вендорной GC кладёт её в `target/gc-cache`, каталог оставался в CFLAGS входом —
    # и тот же отказ «cannot specify -o». Парный флаг судится парой, не по имени пути.
    awk 'skip { skip = 0; next } /^-L$/ { skip = 1; next }
         /\.lib$|\.a$|\.so$|^-l|^-L|Wl,|^-ffunction-sections|^-fdata-sections|^-fuse-ld/ { next }
         { print }' "$LINKCMD.$$" > "$CFLAGS.$$"
    grep -q -- "-DNOVA_MAX_EFFECT_STORAGES=$EFFN" "$CFLAGS.$$" \
        || fail "флаги пробы шелла не несут -DNOVA_MAX_EFFECT_STORAGES=$EFFN (маркер шелла): шелл устарел относительно пробы -- sh scripts/tools/novac-regen-shell.sh"
    # Publish complete flags before the link command advertises a ready cache.
    mv -f "$CFLAGS.$$" "$CFLAGS" || fail "cannot publish compiler flags"
    mv -f "$LINKCMD.$$" "$LINKCMD" || fail "cannot publish link flags"
fi

# ---- 2. PCH of the runtime prelude, once per oracle ----------------------
if [ ! -s "$PCH" ]; then
    # the PCH records its source header's path — keep it in the cache too
    printf '#include "nova_rt/nova_rt.h"\n' > "$CACHE/prelude-$FLAGKEY.h".$$
    # Do not change the inode or mtime of a header already used by a PCH.
    if [ ! -e "$CACHE/prelude-$FLAGKEY.h" ]; then
        ln "$CACHE/prelude-$FLAGKEY.h".$$ "$CACHE/prelude-$FLAGKEY.h" 2>/dev/null || \
            [ -s "$CACHE/prelude-$FLAGKEY.h" ] || fail "cannot publish PCH header"
    fi
    cmp -s "$CACHE/prelude-$FLAGKEY.h".$$ "$CACHE/prelude-$FLAGKEY.h" \
        || fail "cached PCH header differs from the runtime prelude"
    # ОТКАЗ ОБЯЗАН ПОКАЗАТЬ ПЕРЕХВАЧЕННЫЕ ФЛАГИ (2026-08-23). На CI (Linux) этот
    # шаг ответил «cannot specify -o when generating multiple output files» — то
    # есть в CFLAGS попал ВХОД, а не только флаги, — и по одному этому
    # сообщению нельзя сказать, какой именно: argv оракула на Linux другой, а
    # машины под рукой нет. Теперь отказ несёт первые строки CFLAGS, и разбор
    # идёт по факту, а не по догадке.
    eval "\"$REAL_CLANG\" $(tr '\n' ' ' < "$CFLAGS") -x c-header \"$CACHE/prelude-$FLAGKEY.h\" -o \"$PCH.$$\"" > "$T/pch.out" 2>&1 \
        || fail "PCH не собрался: $(head -3 "$T/pch.out") | перехваченные CFLAGS ($(grep -c '' "$CFLAGS") строк): $(tr '\n' ' ' < "$CFLAGS" | head -c 400)"
    mv -f "$PCH.$$" "$PCH" || fail "cannot publish precompiled header"
fi
if [ "$PREPARE" = 1 ]; then
    # Текущий ключ — рядом с бинарями: по нему CI чистит каталог от бинарей
    # прежних оракулов, прежде чем сохранить его между прогонами.
    printf '%s\n' "$NOVAC_SMOKE_ORACLE_KEY" > "$EXE_CACHE/current-oracle-key"
    echo "novac-e1-smoke ok: подготовлено (argv и PCH для ключа $FLAGKEY в $CACHE), ключ оракула $NOVAC_SMOKE_ORACLE_KEY"
    exit 0
fi

# ---- 3. novac emit -> compile against PCH -> link with the oracle's argv --
# ОТКАЗ ОБЯЗАН ПОКАЗАТЬ ДИАГНОСТИКИ (2026-09-04). novac печатает диагностики
# JSON-строками в STDOUT, а этот шаг читал только stderr — и на пробе из десяти
# отказов `E_NOVAC_SUBSET` дым сказал «novac emit упал:» и НИЧЕГО после
# двоеточия. Отказ без слов — тот же класс, что «молчание читается как успех»:
# по нему идут искать крах компилятора, а был обычный отказ по подмножеству.
novac_emit() {
    if [ -n "$PROG_ROOT" ]; then NOVAC_SELF_PATH="$PROG_ROOT" "$NOVAC" emit "$1"; else "$NOVAC" emit "$1"; fi
}
novac_emit "$NFILE" > "$T/novac.c" 2>"$T/emit.err" \
    || fail "novac emit упал: stderr «$(cat "$T/emit.err")»; диагностики из stdout ($(grep -c '"code"' "$T/novac.c") шт.): $(grep -o '"message":"[^"]*"' "$T/novac.c" | head -3 | tr '\n' ' ' | cut -c1-400)"
# the emission's first include IS the PCH prelude; drop that one line
sed '0,/^#include "nova_rt\/nova_rt.h"$/{//d}' "$T/novac.c" > "$T/body.c"
eval "\"$REAL_CLANG\" $(tr '\n' ' ' < "$CFLAGS") -include-pch \"$PCH\" -c \"$T/body.c\" -o \"$T/body.o\"" > "$T/cc.out" 2>&1 \
    || fail "clang -c упал: $(head -5 "$T/cc.out")"
eval "\"$REAL_CLANG\" $(tr '\n' ' ' < "$LINKCMD") -o \"$T/emitted_prog.exe\" \"$T/body.o\"" > "$T/link.out" 2>&1 \
    || fail "clang не слинковал: $(head -5 "$T/link.out")"

# ---- 4. behavior diff ---------------------------------------------------
"$ORACLE_EXE" > "$T/out.oracle" 2> "$T/err.oracle" </dev/null; e_o=$?
"$T/emitted_prog.exe"  > "$T/out.novac"  2> "$T/err.novac" </dev/null; e_n=$?
# Optional exact observation sidecar for the one registry-backed known-red.
# Keep stdout and stderr separate; normalize only Windows CRLF to LF so the
# signature describes program behavior rather than the host text mode.
if [ -n "${NOVAC_SMOKE_SIGNATURE_FILE:-}" ]; then
    python - "$NOVAC_SMOKE_SIGNATURE_FILE" "$T/out.oracle" "$T/err.oracle" "$e_o" \
        "$T/out.novac" "$T/err.novac" "$e_n" <<'PY'
import base64, json, pathlib, sys

def observed(out_path, err_path, status):
    def read(path):
        return pathlib.Path(path).read_bytes().replace(b"\r\n", b"\n")
    return {
        "exit": int(status),
        "stdout_b64": base64.b64encode(read(out_path)).decode("ascii"),
        "stderr_b64": base64.b64encode(read(err_path)).decode("ascii"),
    }

payload = {
    "oracle": observed(sys.argv[2], sys.argv[3], sys.argv[4]),
    "carina": observed(sys.argv[5], sys.argv[6], sys.argv[7]),
}
pathlib.Path(sys.argv[1]).write_text(
    json.dumps(payload, sort_keys=True, separators=(",", ":")) + "\n",
    encoding="utf-8",
)
PY
fi
# `head -3` показывал только «1c1», строку оракула и разделитель — НАШЕЙ строки
# в отчёте не было вовсе (замерено 2026-08-27 на `[7, 8].cap()`: видно «< 8»,
# не видно «> 2»). Отчёт, показывающий одну сторону расхождения, заставляет
# лезть за второй руками — и это тот же класс, что «молчание читается как
# успех». Двенадцать строк: хватает на несколько расходящихся строк вывода.
cmp -s "$T/out.oracle" "$T/out.novac" || fail "stdout расходится (< оракул, > novac): $(diff "$T/out.oracle" "$T/out.novac" | head -12)"
cmp -s "$T/err.oracle" "$T/err.novac" || fail "stderr расходится (< оракул, > novac): $(diff "$T/err.oracle" "$T/err.novac" | head -12)"
[ "$e_o" -eq "$e_n" ] || fail "exit-коды расходятся: oracle=$e_o novac=$e_n"
echo "novac-e1-smoke ok: $FILE — поведение идентично оракулу (stdout байт-в-байт, exit $e_o; оракул $EXE_FROM)"
exit 0
