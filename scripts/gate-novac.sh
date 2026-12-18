#!/usr/bin/env bash
# scripts/gate-novac.sh — ОТДЕЛЬНЫЙ гейт самохостящегося компилятора novac.
# Запуск из корня целевого дерева:  bash scripts/gate-novac.sh
#
# ЗАЧЕМ ОТДЕЛЬНЫЙ (решение владельца 2026-08-16, вопрос «зачем текущему
# компилятору знать, что novac соблюдает свои конвенции?»).
#
# Стражи novac жили в `scripts/gate.sh` и гонялись БЕЗУСЛОВНО. Цена не в
# секундах (замер: 7 шагов из 53, ~16с), а в СВЯЗАННОСТИ двух областей отказа:
#
#   * гейт защищает ПОСТАВЛЯЕМЫЙ компилятор; novac в v0.1 не поставляется;
#   * `check-novac-legacy-workarounds` краснеет, когда маркер `[LEGACY-#NNN]`
#     указывает на ЗАКРЫТЫЙ баг. Баги закрывает интегратор — то есть, закрыв
#     дефект оракула, он делает маркер чужого окна устаревшим и блокирует
#     СВОЙ пуш работой, которой не делал;
#   * и наоборот: правка доки novac прогоняла весь компиляторный гейт с мега-CU.
#
# ═══ ПОРЯДОК ЗДЕСЬ НОРМАТИВЕН (класс F1, 274.3) ═══
# `novac-build` обязан идти ДО всех бинарь-зависимых стражей. Иначе они честно
# скажут «судить нечего» и выйдут нулём — и гейт станет зелёным НИ О ЧЁМ.
# Наступали: сутки блокера std serde прошли для гейта зелёными.
#
# ═══ ДВА РАЗНЫХ КРАСНЫХ, И ГЕЙТ ОБЯЗАН ИХ РАЗЛИЧАТЬ (реестр №693) ═══
# Красный «novac нарушил конвенцию» и красный «бинарь оракула разошёлся с
# заголовками рантайма» выглядят одинаково — `use of undeclared identifier` в
# сгенерированном Си. За смену 2026-08-16 класс сработал ТРИЖДЫ, и различал их
# только человек. Здесь их различает машина: вывод шага сверяется с сигнатурой
# рассинхрона, и такой отказ идёт отдельным счётчиком, с отдельным вердиктом и
# отдельным кодом возврата (2, не 1). Смысл: «это не твоя ветка виновата,
# пересоберись/дождись слияния рантайма» — вывод, который иначе делают руками.
#
# ═══ ШВЫ (переменные окружения) — ДЛЯ ДЕШЁВОЙ ВЫБОРКИ В ОКНЕ, НЕ ДЛЯ ГЕЙТА ═══
#   NOVAC_CORPUS=0         пропустить корпусный храповик (examples/, дорогой)
#   NOVAC_SMOKE=0          пропустить поведенческий смоук фикстур (компиляцию C и запуск; №992)
#   NOVAC_EMISSION=0       пропустить страж объёма эмиссии (check-novac-emission-size)
#   NOVAC_COST=0           пропустить храповик цены итерации
#   NOVAC_PROVE=0          пропустить мутационную проверку самотестов
#   NOVAC_PROVE_DEADLINE   секунд на один самотест под заглушкой (умолчание 150)
#   NOVAC_SMOKE_CACHE      каталог кэша смоука (бинарь оракула, argv clang, PCH)
# Прогон с любым установленным швом НЕ печатает слово `final` — по той же
# причине, по какой ноль без строки `ok:` не считается проверкой (№645):
# «зелено на выборке» и «зелено» — разные утверждения, и путать их нельзя.
#
# ═══ ДВА ПРЕДУПРЕЖДЕНИЯ ОКНА 274 (2026-08-16), ПРОВЕРЕНЫ И НОРМАТИВНЫ ═══
# 1. `check-novac-selftest-proves-red` подменяет файлы стражей на месте с
#    восстановлением по trap. Дедлайн обязан оставлять место TERM-обработке:
#    with-deadline.sh шлёт TERM и лишь через 10с KILL — trap успевает; НЕ
#    заменять на жёсткое убийство, иначе заглушка может пережить прогон.
# 2. `novac-iteration-cost.baseline` несёт cal-ms — МАШИННУЮ калибровку
#    (один и тот же novac check: 150мс на тихой машине, 3300мс под полным
#    гейтом). При переезде гейта на другую машину первую калибровку
#    перезаписать СОЗНАТЕЛЬНО, а не «чинить» пороги.
#
# ЧТО ЗДЕСЬ НЕ ПРОВЕРЯЕТСЯ: модульные тесты novac. Они живут в CI-работе
# `novac-gate` (.github/workflows/nova-gate.yml) — там есть оракул и системный
# компилятор. Сборка novac — здесь, потому что без неё бинарь-зависимые стражи
# судят пустоту (см. F1 выше).
set -u
ROOT="${1:-$(pwd)}"
# Дверь выбора бинаря Карины (`novac_bin`, `novac_bin_out`, №1607). Без этой строки
# шаг сборки ниже падал «novac_bin_out: command not found», и весь ярус novac на CI
# судил отсутствующий бинарь с 2026-10-02 09:04 (находка nova-f2, реестр №1661).
. "$ROOT/scripts/guards/lib/novac.sh"

# BOEHM GC ГЛАВНОЙ КОПИИ ДЛЯ ДЕРЕВА ЗАДАЧИ (реестр 221.1 №1750, 2026-10-06). Шаг
# novac-build зовёт оракул, а тому нужен gc.lib с заголовками. Свежее дерево задачи
# не несёт ни `vcpkg_installed` (вне git), ни выкачанных подмодулей GC — и сборка
# падала «Boehm GC (gc.lib) not found» в каждом дереве задачи. Оракул сам умеет
# брать vcpkg главного дерева (№650), но главная копия этой машины собирает GC из
# подмодуля в `target/gc-cache` (gc.lib рядом, заголовки в `include/`), а вывод
# заголовков `lib/../include` эту раскладку не видит. Явное окружение побеждает;
# своё дерево с GC — тоже (подмодуль выкачан или vcpkg есть) — тогда не трогаем.
# Само правило — дверью `novac_borrow_main_gc` (lib/novac.sh): вторым её зовёт
# scripts/tools/double-build.sh, у которого сборка A упала тем же отказом (задача #24).
novac_borrow_main_gc "$ROOT" "novac-gate ::"

# ОДИН ГЕЙТ НА ДЕРЕВО (реестр №1389): замок берётся ДО ловушки вердикта — иначе
# отказанный второй прогон переписал бы своим RC файл вердикта живого первого.
. "$(dirname "$0")/tools/gate-lock.sh"
gate_lock_acquire gate-novac "$ROOT" "${NOVAC_TIER:-full}"

GATE_FAILS=""
GATE_FAIL_N=0
DESYNC_MSGS=""
DESYNC_N=0
GATE_T0=$(date +%s)

# Швы: какие включены — говорим вслух и запоминаем для вердикта.
# УРОВЕНЬ прогона (2026-08-19, по замеру: полный гейт 584с, из них 238с --
# мутационная проверка САМИХ стражей, а не компилятора).
#   loop — только правила по novac/src + сборка + модульные тесты (~80с);
#   push — плюс поведение: дифф с оракулом, паники, пачка, фаззер (по умолчанию);
#   full — плюс мутационный самотест стражей и замер цены цикла (CI).
NOVAC_TIER="${NOVAC_TIER:-push}"
case "$NOVAC_TIER" in
    loop|push|full) : ;;
    *) echo "NOVAC_TIER: loop | push | full (дано: $NOVAC_TIER)" >&2; exit 2 ;;
esac

# ── ВЕРДИКТ ЯРУСА, НАЗЫВАЮЩИЙ СЕБЯ (реестр 221.1 №988) ────────────────────
# ЗАЧЕМ. `check-merge-discipline.sh` пускает слияние в `main` по вердикту
# гейта. До 2026-09-06 вердикт был ОДИН — `/tmp/gate_full.done` от основного
# яруса, и он не говорил, КАКОЙ ярус его выдал. А ярусы судят РАЗНОЕ: этот
# файл зовёт 87 уникальных стражей `check-novac-*`, `scripts/gate.sh` — ни
# одного. Значит зелёный основной гейт открывал слияние ветки `novac/**`,
# которого ни один из этих 87 не видел; интегратор так и влил 7994d75ce и
# 7e6e6ad82, и механизм не возразил, потому что возражать было нечем.
#
# ПОЧЕМУ ХЕШ СНИМАЕТСЯ ЗДЕСЬ, ДО ПРОВЕРОК: это дерево, которое ярус и будет
# судить. Хеш, снятый в конце, назвал бы дерево, изменившееся по ходу.
#
# ПОЧЕМУ СТАРЫЙ ВЕРДИКТ УДАЛЯЕТСЯ В НАЧАЛЕ: пока прогон идёт, прежний файл
# описывает ДРУГОЕ дерево. Оставить его значит разрешить слияние по вердикту
# позапрошлого прогона ровно в ту минуту, когда идёт нынешний.
#
# ПОЧЕМУ ВЫБОРКА ПОЛУЧАЕТ ДРУГОЙ ЯРУС (`novac-sample`): прогон со швом НЕ
# полный, он и слово `final` не печатает. Страж слияния требует ровно
# `TIER=novac`, поэтому выборка его не откроет — и при этом скажет о себе,
# а не промолчит (класс №519: молчание читается как отсутствие проблемы).
NOVAC_DONE="${NOVA_NOVAC_VERDICT:-/tmp/gate_novac.done}"
NOVAC_VERDICT_HASH=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo unknown)
NOVAC_VERDICT_BRANCH=$(git -C "$ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null || echo unknown)
# ИДЕНТИЧНОСТЬ ДЕРЕВА — И В ТЕРМИНАЛ, А НЕ ТОЛЬКО В ФАЙЛ-ВЕРДИКТ.
# Файл читает СКРИПТ, строку в терминале — ЧЕЛОВЕК, и это разные
# читатели с разными нуждами (слово интегратора 2026-09-07): за один вечер он
# трижды сверял хэш вердикта с ожидаемой вершиной руками, а сосед один раз
# решил, что прогон судит чужое дерево. Класс тот же, что в основном гейте:
# вердикт, снятый не с того дерева, читается точно так же, как снятый с нужного.
# ФОРМА СОГЛАСОВАНА С `scripts/gate.sh`: префикс строки не трогается (его
# грепают люди, планы и страж слияния — ему нужно ровно `TIER=novac`),
# идентичность едет ХВОСТОМ. В файл-вердикт пишется ПОЛНЫЙ хэш (его сверяет
# скрипт), в терминал — короткий.
NOVAC_VERDICT_SHORT=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)
NOVAC_TREE_TAIL=" [tree=$ROOT head=$NOVAC_VERDICT_SHORT branch=$NOVAC_VERDICT_BRANCH]"
echo "novac-gate :: дерево $ROOT, коммит $NOVAC_VERDICT_SHORT, ветка $NOVAC_VERDICT_BRANCH, ярус $NOVAC_TIER"
# ВЕРДИКТ — ЕЩЁ И В ДЕРЕВО (реестр 221.1 №1750, 2026-10-06). `/tmp/gate_novac.done`
# один на машину, а гейтов novac идёт по одному на задачу: окна подряд переписывают
# его, и страж слияния кандидата (check-merge-discipline) читал бы вердикт чужой
# задачи — «судил другое содержимое» без вины судимого. Копия в `target/` дерева,
# где шёл прогон, принадлежит только ему; страж берёт её первой. Общий файл
# остаётся: его читают gate-bg и merge-precheck. Путь подменён (`NOVA_NOVAC_VERDICT`,
# так делают самотесты) — копии в дерево НЕТ: поддельный вердикт самотеста лёг бы
# в настоящее `target/` и открыл бы слияние, которого никто не судил.
NOVAC_DONE_TREE=""
[ -z "${NOVA_NOVAC_VERDICT:-}" ] && NOVAC_DONE_TREE="$ROOT/target/gate_novac.done"
rm -f "$NOVAC_DONE"
[ -n "$NOVAC_DONE_TREE" ] && rm -f "$NOVAC_DONE_TREE"
# ЗЕЛЁНЫЙ ВЕРДИКТ ДАЁТ ТОЛЬКО ПРОГОН, ДОШЕДШИЙ ДО СВОЕЙ ПОСЛЕДНЕЙ СТРОКИ (№1307).
# Ловушка EXIT берёт `$?` ПОСЛЕДНЕЙ ЗАВЕРШЁННОЙ КОМАНДЫ, а не исход прогона.
# Прогон, убитый сигналом посреди работы (сторож окна, остановка фоновой задачи,
# «стоп» владельца), выходит через эту же ловушку — и наследует 0 от последнего
# успешного шага. Замер 2026-09-23: гейт убит на 49-й секунде, в файл лёг
# `RC=0 SEC=49 TIER=novac HASH=16b501ea7…`, и страж слияния открыл бы им слияние,
# которого никто не судил. Основной гейт этой дыры не имеет: там код пишет
# обёртка по коду САМОГО процесса (`PIPESTATUS`), и убитый прогон у него красный.
# Флаг ставится ТОЛЬКО рядом с двумя зелёными `exit 0`; без него ноль становится
# 125 с пометкой INTERRUPTED=1. Красный код не трогается — он и так честен.
# Самотест: scripts/guards/selftest/test-gate-novac-interrupted-verdict.sh.
NOVAC_REACHED_VERDICT=0
_novac_write_verdict() {
    _rc=$?
    # Snapshot before releasing the lock; never replace the original exit code.
    if [ "$_rc" -ne 0 ] || [ "$NOVAC_REACHED_VERDICT" != "1" ]; then
        if declare -F par_snapshot >/dev/null; then par_snapshot || :; fi
    fi
    _tail=""
    [ "$NOVAC_REACHED_VERDICT" = "1" ] || _tail=" INTERRUPTED=1"
    if [ "$_rc" -eq 0 ] && [ "$NOVAC_REACHED_VERDICT" != "1" ]; then
        _rc=125
        _tail=" INTERRUPTED=1"
    fi
    _tier=novac
    [ -n "${SEAMS:-}" ] && _tier=novac-sample
    echo "RC=$_rc SEC=$(( $(date +%s) - GATE_T0 )) TIER=$_tier HASH=$NOVAC_VERDICT_HASH BRANCH=$NOVAC_VERDICT_BRANCH$_tail" \
        > "$NOVAC_DONE"
    if [ -n "$NOVAC_DONE_TREE" ]; then
        mkdir -p "$ROOT/target" 2>/dev/null && cp "$NOVAC_DONE" "$NOVAC_DONE_TREE" 2>/dev/null
    fi
    gate_lock_release
    return $_rc
}
trap _novac_write_verdict EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

SEAMS=""
[ "${NOVAC_CORPUS:-1}" = "0" ] && SEAMS="$SEAMS NOVAC_CORPUS=0"
[ "${NOVAC_COST:-1}" = "0" ] && SEAMS="$SEAMS NOVAC_COST=0"
[ "${NOVAC_PROVE:-1}" = "0" ] && SEAMS="$SEAMS NOVAC_PROVE=0"
[ "${NOVAC_SMOKE:-1}" = "0" ] && SEAMS="$SEAMS NOVAC_SMOKE=0"
[ "${NOVAC_EMISSION:-1}" = "0" ] && SEAMS="$SEAMS NOVAC_EMISSION=0"

# КАЛИБРОВКА МАШИНЫ: во сколько раз она сейчас медленнее эталонной.
# Замеряется ОДИН раз на прогон -- сама проба стоит секунды, и повторять её
# перед каждым дедлайном значило бы платить за измерение дороже, чем за
# измеряемое. Смысл числа -- в `scripts/tools/cal-factor.sh`: пределы стояли
# константами, а пропускная способность машины меняется в разы от посторонней
# нагрузки, и ложный отказ по таймауту стоит сорокаминутного перезапуска и
# учит не верить гейту.
CAL=$(bash "$ROOT/scripts/tools/cal-factor.sh" 2>/dev/null || echo 1)
case "$CAL" in ''|*[!0-9]*) CAL=1 ;; esac
[ "$CAL" -ge 1 ] || CAL=1

# ПОЛ по имени стража: сколько секунд он получает ВСЕГДА, независимо от
# калибровки. Пол существует там, где известна нижняя граница честной работы:
# фаззер прогоняет 462 мутации, самотесты -- полсотни стражей с мутацией
# каждого. На быстрой машине (CAL=1) пол не даёт срезать предел до значения,
# при котором страж не успевает доказать НИЧЕГО, а красный по таймауту читается
# как «сломано» -- то есть как ложь.
# ПРЕДЕЛ ДЛЯ ПАРАЛЛЕЛЬНЫХ СТРАЖЕЙ (заведён 2026-09-16, реестр №1138).
# До него `par_run` звал стражей голым `bash`, без всякого предела: машинерия
# `with-deadline`/`floor_for` работала только на последовательном пути `guard
# --deadline`. Значит единственным ограничителем оставался предел JOB'а на CI —
# 45 минут, — а он не отказ, а ОТМЕНА: проверки не досчитались, и в списке
# job'ов это выглядит тем же крестом. Замер: шаг `novac-heavy` шёл 37 минут и
# не кончился, сборка Карины и её модульные тесты не начинались вовсе.
#
# Число — на ЭТАЛОННОЙ машине, домножается калибровкой, как и всюду здесь.
# Разбор кодов в par_run уже умеет отличить снятие от отказа (124/137/143 —
# «ОБРЫВ, вердикта нет»), так что снятый страж теперь называет СЕБЯ, а не
# превращается в отмену всего job'а.
PAR_DEADLINE_DEFAULT=${NOVAC_PAR_DEADLINE:-600}

floor_for() {
    case "$1" in
        check-novac-fuzz-zero-panic.sh)      echo 300 ;;
        check-novac-selftest-proves-red.sh)  echo 600 ;;
        check-novac-iteration-cost.sh)       echo 600 ;;
        check-novac-mangle-fixed-point.sh)   echo 300 ;;
        # Дифференциал в ярусе full несёт этап 3 (корпус), в push — нет (№1442).
        # Замер CI (калибровка 1, блок novac-behaviour): все три этапа 590с и
        # ~600с, третий снят пределом 600с на affa00973. Пол 1200 = двойной
        # замер: этап 3 растёт с корпусом, а предел по умолчанию — нет.
        # Замер 2026-10-03 (помощник, письмо интегратору 03:10): фикстуры
        # novac/fixtures/**/pos_*.nv выросли 109 (2488a47be, зелёный,
        # 2026-10-02 01:20Z) -> 141 (e4269b734, первый обрыв 600с, тот же день
        # 23:46Z) -> 186 (e41b47d44), время идёт линейно с корпусом — 600с не
        # хватило уже в push-ярусе (этапы 1–2), без этапа 3. Поэтому пол 1200
        # теперь и в push; рост дальше — шардинг/кэш оракула (реестр №1717).
        # Cold Oracle cache, run 50215114979: 90s for phase 1 and 312/353
        # phase-2 verdicts in 1410s. Projected total 1686s, rounded up to
        # 30 minutes. Full runs the same phases plus the corpus.
        check-novac-differential.sh)
            _diff_seconds=1800
            if [ "${NOVAC_DIFF_TIER:-push}" = full ]; then
                _diff_seconds=$(( _diff_seconds + 300 ))
            fi
            echo "$_diff_seconds" ;;
        # Тот же класс, что и дифференциал: корпус вырос 226 -> 284 фикстуры
        # за тот же день, обрыв 600с на e41b47d44 (замер 2026-10-03 выше).
        check-novac-no-panic.sh)               echo 1200 ;;
        *)                                   echo 0 ;;
    esac
}

step() {
    printf '[%5ds] == novac-gate: %s ==\n' "$(( $(date +%s) - GATE_T0 ))" "$1"
}
fail() {
    echo "NOVAC-GATE FAIL: $1" >&2
    GATE_FAILS="$GATE_FAILS
  * $1"
    GATE_FAIL_N=$(( GATE_FAIL_N + 1 ))
}
desync() {
    echo "NOVAC-GATE РАССИНХРОН: $1" >&2
    DESYNC_MSGS="$DESYNC_MSGS
  * $1"
    DESYNC_N=$(( DESYNC_N + 1 ))
}
# Сигнатура рассинхрона рантайм/оракул (№693): бинарь эмитит вызов функции,
# которой в заголовках ЭТОГО дерева ещё нет. Смотрим по тексту отказа, потому
# что отказ приходит от чужого компилятора (clang) и другого способа нет.
is_desync() {
    printf '%s\n' "$1" | grep -qE "undeclared identifier '?nova_|implicit declaration of function '?nova_|too few arguments to function call.*nova_|nova_[a-z_]+' undeclared"
}
# Тот же контракт, что в главном гейте (реестр №645): ноль без строки `ok:` —
# это «не упал», а не «проверил». Плюс классификация рассинхрона (№693).
guard() {
    local deadline=""
    if [ "$1" = "--deadline" ]; then deadline="$2"; shift 2; fi
    local g="$1"; shift
    local runner=bash out rc
    case "$g" in *.py) runner=python ;; esac
    if [ -n "$deadline" ]; then
        # Предел = написанное число, умноженное на калибровку, но не ниже
        # именного пола. Написанное число остаётся смыслом («столько это
        # стоит на эталонной машине»), а машина сама говорит, во сколько раз
        # она сегодня медленнее.
        _fl=$(floor_for "$(basename "$g")")
        deadline=$(( deadline * CAL ))
        [ "$deadline" -ge "$_fl" ] || deadline=$_fl
        out="$(NOVAC_STEP_DEADLINE="$deadline" bash "$ROOT/scripts/tools/with-deadline.sh" "$deadline" "$runner" "$g" "$@" 2>&1)"; rc=$?
    else
        out="$("$runner" "$g" "$@" 2>&1)"; rc=$?
    fi
    printf '%s\n' "$out"
    if [ "$rc" -ne 0 ]; then
        if is_desync "$out"; then
            desync "$(basename "$g"): бинарь оракула зовёт функцию рантайма, которой нет в заголовках этого дерева"
            return 0
        fi
        return "$rc"
    fi
    printf '%s\n' "$out" | grep -q 'ok:' && return 0
    echo "ШАГ НИЧЕГО НЕ ДОКАЗАЛ: $(basename "$g") вышел с нулём, но не напечатал строку ok:" >&2
    echo "  Ноль без строки — это «не упал», а не «проверил» (реестр №645)." >&2
    return 1
}

# ПАРАЛЛЕЛЬНЫЙ блок независимых текстовых стражей (2026-08-19).
#
# Они не зависят друг от друга и читают одно и то же дерево только на чтение.
# Последовательно это ~45 запусков по 3-5 секунд = две с половиной минуты
# ожидания человеком; параллельно — секунды. Вывод собирается в файлы и
# ПЕЧАТАЕТСЯ В ПОРЯДКЕ ОБЪЯВЛЕНИЯ: недетерминированный порядок красных строк
# читался бы как разные прогоны.
PAR_DIR="${TMPDIR:-/tmp}/novac-gate-par.$$"
PAR_N=0
par_snapshot() {
    # Only the active pool's allowlisted files: no environment or arbitrary tree.
    [ -d "${PAR_DIR:-}" ] || return 0
    local dest="$ROOT/target/novac-partial/$(basename "$PAR_DIR")" i now start elapsed state rc suffix
    mkdir -p "$dest" || return 0
    now=$(date +%s)
    echo "novac-par partial snapshot (not a verdict)"
    for ((i=1; i<=PAR_N; i++)); do
        state=queued; elapsed=0; rc=unknown
        if [ -f "$PAR_DIR/$i.start" ]; then
            state=started
            read -r start < "$PAR_DIR/$i.start"
            elapsed=$((now - start))
        fi
        if [ -f "$PAR_DIR/$i.rc" ]; then
            state=completed
            read -r rc < "$PAR_DIR/$i.rc"
        fi
        [ ! -f "$PAR_DIR/$i.sec" ] || read -r elapsed < "$PAR_DIR/$i.sec"
        for suffix in cmd out rc sec start; do
            [ ! -f "$PAR_DIR/$i.$suffix" ] || cp "$PAR_DIR/$i.$suffix" "$dest/$i.$suffix" 2>/dev/null || :
        done
        printf 'status=%s elapsed_sec=%s rc=%s\n' "$state" "$elapsed" "$rc" > "$dest/$i.status"
        printf 'guard=%s ' "$i"
        cat "$dest/$i.status"
        [ ! -f "$dest/$i.cmd" ] || cat "$dest/$i.cmd"
        [ ! -f "$dest/$i.out" ] || cat "$dest/$i.out"
    done
}
par_reset() { rm -rf "$PAR_DIR"; mkdir -p "$PAR_DIR"; PAR_N=0; }
par_add() {
    # Страж, ПОДМЕНЯЮЩИЙ файлы стражей в дереве, в параллельный блок не
    # допускается: соседи исполнили бы его заглушку (см. вызов ниже, у яруса
    # full). Отказ громкий — тихо переставить его в очередь значило бы снова
    # спрятать гонку.
    case "$1" in
        *check-novac-selftest-proves-red.sh)
            fail "check-novac-selftest-proves-red подменяет стражей в дереве и не может идти параллельно с ними (ci-green-0930)"
            return 0 ;;
    esac
    PAR_N=$((PAR_N + 1))
    printf '%s\n' "$1" > "$PAR_DIR/$PAR_N.cmd"
    printf '%s\n' "$2" > "$PAR_DIR/$PAR_N.msg"
}
par_run() {
    # ПРЕДЕЛ одновременности: запуск всех разом на восьми ядрах не ускоряет,
    # а толкается -- каждый страж сам порождает процессы. Число берётся из
    # NOVAC_JOBS, по умолчанию 8.
    _jobs="${NOVAC_JOBS:-8}"
    # ВСЕ питоновские стражи -- ОДНИМ процессом. Интерпретатор стартует 73мс
    # (замер 2026-08-19), работа самого стража -- 40..60мс: на сорока стражах
    # старт стоит дороже проверки. Раннер пишет те же N.out и N.rc, поэтому
    # разбор ниже не знает, кто их написал.
    # `read` — ВСТРОЕННАЯ команда: строка читается без порождения процесса.
    # Прежняя редакция звала `cat` на каждый .cmd, и разбор очереди стоил
    # дороже работы, которую он разбирает (замер 2026-08-19: 10с на блоке,
    # где стражи считаются за 1.7с).
    _py=""
    _i=1
    while [ "$_i" -le "$PAR_N" ]; do
        read -r _g < "$PAR_DIR/$_i.cmd"
        case "$_g" in *.py) _py="$_py $_i" ;; esac
        _i=$((_i + 1))
    done
    if [ -n "$_py" ]; then
        # shellcheck disable=SC2086
        python "$ROOT/scripts/guards/run-guards.py" "$ROOT" "$PAR_DIR" $_py &
    fi
    _i=1
    _running=0
    while [ "$_i" -le "$PAR_N" ]; do
        read -r _g < "$PAR_DIR/$_i.cmd"
        case "$_g" in *.py) _i=$((_i + 1)); continue ;; esac
        _pdl=$(floor_for "${_g##*/}")
        _pcal=$(( PAR_DEADLINE_DEFAULT * ${CAL:-1} ))
        [ "$_pdl" -ge "$_pcal" ] || _pdl=$_pcal
        # NOVAC_STEP_DEADLINE — предел ЭТОГО шага, отданный стражу: у кого
        # внутри свой бюджет времени (фаззер), тот обязан уложиться в предел,
        # а не узнавать о нём по сигналу (реестр №1372, ci-green-0930).
        ( _t0=$(date +%s)
          printf '%s\n' "$_t0" > "$PAR_DIR/$_i.start"
          NOVAC_STEP_DEADLINE="$_pdl" bash "$ROOT/scripts/tools/with-deadline.sh" "$_pdl" bash "$_g" "$ROOT" \
              > "$PAR_DIR/$_i.out" 2>&1
          rc=$?
          echo $(( $(date +%s) - _t0 )) > "$PAR_DIR/$_i.sec"
          # ТРЕТЬЕ СЛОВО РЯДОМ С ВЫЗОВОМ (Г16). Разбор ниже собирает исходы со
          # всех потоков и переводит 124/137/143 в «ОБРЫВ, вердикта нет», но
          # НАЗВАН исход должен быть там, где случился: иначе и человек, и
          # страж видят предел без различения снятия и отказа.
          # 124 — и время, и ПАМЯТЬ (with-deadline.sh, задача #6: раздувшийся
          # страж прежде съедал раннер, и шаг гейта умирал кодом 143 без
          # строки); какой из двух — говорит строка обёртки выше в этом .out.
          [ "$rc" -eq 124 ] && echo "СНЯТ ПРЕДЕЛОМ (${_pdl}с или память, см. строку with-deadline): вердикта нет" >> "$PAR_DIR/$_i.out"
          echo "$rc" > "$PAR_DIR/$_i.rc" ) &
        _running=$((_running + 1))
        # ОСВОБОДИВШЕЕСЯ МЕСТО ЗАНИМАЕТСЯ СРАЗУ (реестр 221.1 №1717). Здесь стоял
        # голый `wait` — он ждёт ВСЮ пачку, и девятый страж блока стартовал только
        # после самого долгого из первых восьми. Замер CI 2026-10-05 (run
        # 37342004286): fixture-expect ждал снятия дифференциала (1200с) и затем
        # шёл ещё 222с один — блок стоил сумму, а не максимум. `wait -n` (bash 4.3+)
        # возвращает на первом завершившемся.
        if [ "$_running" -ge "$_jobs" ]; then
            wait -n
            _running=$((_running - 1))
        fi
        _i=$((_i + 1))
    done
    wait
    _i=1
    while [ "$_i" -le "$PAR_N" ]; do
        # .out читается ОДИН раз в переменную: печать, поиск строки ok: и
        # разбор рассинхрона идут по ней, а не тремя процессами по файлу.
        _out=$(cat "$PAR_DIR/$_i.out" 2>/dev/null)
        [ -n "$_out" ] && printf '%s\n' "$_out"
        # Стена каждого shell-стража блока (№1717): без неё лог CI говорил только
        # время блока целиком, и вопрос «кто его держит» решался догадкой.
        if [ -f "$PAR_DIR/$_i.sec" ]; then
            read -r _sec < "$PAR_DIR/$_i.sec"
            read -r _cmd < "$PAR_DIR/$_i.cmd"
            echo "  [стена ${_cmd##*/}: ${_sec}с]"
        fi
        # ТРИ ИСХОДА, А НЕ ДВА (Г16, реестр №1113). Прежде здесь стояло
        # `_rc=1` по умолчанию: пропавший файл кода возврата — то есть
        # ОБРЫВ, о предмете не узнали ничего — переводился в единицу и уезжал
        # в сводку ЗАГОТОВЛЕННОЙ причиной стража («дифф-гейт красный:
        # расхождение поведения вне реестра»). Так оборванный ярус сообщал о
        # расхождении двух компиляторов, ни одного из которых не судили, и
        # звал чинить код, которого никто не мерил (замер 2026-09-15: ровно
        # это случилось с ярусом интегратора).
        #
        # Пустая строка здесь означает «вердикта нет» и отличима от любого
        # числа. Второй признак обрыва — код, каким отвечает убитый процесс:
        # 124 (предел `with-deadline.sh` перекладывает 137/143 в него), 137
        # (KILL) и 143 (TERM). Страж, вышедший так, не вынес вердикта — его
        # сняли.
        _rc=""
        [ -f "$PAR_DIR/$_i.rc" ] && read -r _rc < "$PAR_DIR/$_i.rc"
        case "$_rc" in 124|137|143) _rc="" ;; esac
        read -r _msg < "$PAR_DIR/$_i.msg"
        read -r _cmd < "$PAR_DIR/$_i.cmd"
        _base=${_cmd##*/}
        if [ -z "$_rc" ]; then
            # КРАСНЫЙ, но БЕЗ чужой причины (Г9): обрыв — не вердикт, и
            # называть предмет плохим механизм права не имеет. Красным он
            # обязан быть, иначе превращается в тихий пропуск (Г15).
            echo "ОБРЫВ: $_base снят, не дойдя до вердикта — кода возврата нет" >&2
            echo "  Это НЕ приговор предмету: о нём не узнали ничего (Г16)." >&2
            fail "$_base: ОБРЫВ, вердикта нет — предмет не судили (Г16, №1113)"
        elif [ "$_rc" -ne 0 ]; then
            if is_desync "$_out"; then
                desync "$_base: рассинхрон рантайма"
            else
                fail "$_msg"
            fi
        else
            case "$_out" in
                *ok:*) : ;; # зелёный со строкой доказательства
                *)
                    echo "ШАГ НИЧЕГО НЕ ДОКАЗАЛ: $_base вышел с нулём, но не напечатал 'ok:'" >&2
                    fail "$_msg"
                    ;;
            esac
        fi
        _i=$((_i + 1))
    done
    rm -rf "$PAR_DIR"
}

# ── Стражи БЕЗ бинаря: текст, дока, форма исходника. Идут первыми — дёшевы. ──
# Восемь стражей до рубежа F1 шли ПО ОДНОМУ: восемь стартов процесса строго
# по очереди ради восьми заголовков в логе. Пачка даёт то же самое — своё
# сообщение об отказе и своя строка ok: у каждого, — но питоновские идут ОДНИМ
# процессом (run-guards.py), а shell-овые параллельно.
step "novac-text (карта, маркеры, леджер, рёбра — до рубежа F1, бинарь не нужен)"
par_reset
par_add "$ROOT/scripts/guards/check-novac-arch-class-proofs.py" "класс в архитектуре novac без трёх доказательств (274.1, владелец 2026-08-14)"
par_add "$ROOT/scripts/guards/check-novac-arch-invariants.py" "раздел карты архитектуры novac без счётчика инвариантов (274.1 §2б)"
par_add "$ROOT/scripts/guards/check-novac-keyword-parity.py" "разница между списком зарезервированных слов спеки и таблицей лексера novac не объявлена: слово, которого лексер не знает, не молчит — оно ЛЖЁТ (реестр #1089, план 274.7 В10)"
par_add "$ROOT/scripts/guards/check-novac-no-naked-panic.py" "голый panic( в novac/src вне двери ice() (конвенция novac П12.1)"
par_add "$ROOT/scripts/guards/check-novac-no-crutch.py" "механизм novac назван костылём вместо того, чтобы быть названным правилом (П34)"
par_add "$ROOT/scripts/guards/check-novac-no-unwrap-compare.py" "завёрнутый индекс распакован ради сравнения — обёртка перестала защищать (П19)"
par_add "$ROOT/scripts/guards/check-novac-cursor-is-range.py" "курсор с шагом один написан вручную вместо диапазона (П32)"
par_add "$ROOT/scripts/guards/check-novac-wrapper-is-stored.py" "завёрнутое пространство нигде не хранится — обёртка вокруг шага, а не личности (§9.1г.1)"
par_add "$ROOT/scripts/guards/check-novac-import-exists.py" "импортируется имя, которого нет — оракул этого не сверяет (замер 2026-08-22)"
par_add "$ROOT/scripts/guards/check-novac-export-has-caller.py" "экспорт без вызывающего — имя оправдывает спрос, а не симметрия (П35)"
par_add "$ROOT/scripts/guards/check-ratchet-moves.sh" "храповик сдвинут без причины в том же диффе (274 §10.4)"
par_add "$ROOT/scripts/guards/check-novac-acceptance-donor.py" "приёмка волны не называет донора (П27-класс)"
par_add "$ROOT/scripts/guards/check-novac-selftest-interpreter.py" "самотест зовёт стража напрямую — на Linux это ноль случаев (274 §9.1д К2)"
par_add "$ROOT/scripts/guards/check-novac-smoke-wrapper.sh" "POSIX-обёртка перехвата clang-argv сломана — эта машина ею не ходит (274 §9.1д К3)"
par_add "$ROOT/scripts/guards/check-novac-local-only-work.sh" "работа живёт ровно на одном диске: ветка с невлитым и без копии на origin (274 §9.1д К7)"
par_add "$ROOT/scripts/guards/check-novac-legacy-workarounds.py" "обход бага оракула в novac без маркера/с закрытым багом (274 §1.5)"
par_add "$ROOT/scripts/guards/check-novac-oracle-tax-link.py" "маркер [LEGACY-#N] в novac/src разошёлся со списком плана 274.10 (274.10, Порядок работы п.1)"
par_add "$ROOT/scripts/guards/check-guard-honesty.py" "страж может соврать или промолчать вместо проверки"
par_add "$ROOT/scripts/guards/check-novac-bin-door.py" "бинарь Карины выбран по имени файла, а не дверью novac_bin (№1607)"
par_add "$ROOT/scripts/guards/check-diag-paths.py" "текст компилятора ссылает пользователя на несуществующий файл (№1109)"
par_add "$ROOT/scripts/guards/check-lint-rule-covered.py" "правило линта не названо ни одной фикстурой (№1114)"
par_add "$ROOT/scripts/guards/check-novac-plan-liveline.py" "живая строка плана отстала от кода"
par_add "$ROOT/scripts/guards/check-novac-time-ledger.py" "коммит в novac/** без строки в леджере времени (274 §1.4)"
par_add "$ROOT/scripts/guards/check-novac-deps.py" "импорт в novac/src вне таблицы рёбер (архитектура §3, класс К4)"
par_run

# СВЕЖЕСТЬ ОРАКУЛА — ПЕРЕД РУБЕЖОМ, потому что оракулом судится всё, что за
# ним: им строится novac, его эмиссией считается оболочка, с ним сверяются
# мэнгл и корпус. Замер 2026-08-23: бинарь отстал на трое суток, локальный
# гейт зеленел, CI краснел четырьмя отказами — и объяснить их было нечем.
guard "$ROOT/scripts/guards/check-novac-oracle-fresh.sh" "$ROOT" || fail "бинарь оракула старше своих исходников: гейт судит вчерашним компилятором (274 §9.1д К4)"

# ── РУБЕЖ F1: дальше идут бинарь-зависимые. Бинарь строит ГЕЙТ. ──
step "novac-build (274.3/F1: бинарь novac строится ГЕЙТОМ — иначе «судить нечего» неотличимо от «зелено»)"
# Ревью трёх линз 2026-08-15 (274.3, класс К-A): все бинарь-зависимые стражи novac
# начинались с «нет бинаря — ok, судить нечего», а гейт бинарь не строил; сутки
# блокера std serde прошли для гейта зелёными. Теперь: если novac/src/main.nv
# существует, гейт ОБЯЗАН собрать novac; провал сборки — красный (это регресс
# оракула по подмножеству novac либо регресс novac — оба требуют глаз, не тишины).
if [ -f "$ROOT/novac/src/main.nv" ]; then
    # ОРАКУЛ — ДВЕРЬЮ novac_find_oracle (реестр 221.1 №1750, 2026-10-06). Дерево
    # задачи своего `nova-cli/target` не несёт (сборка одна на все деревья, №650),
    # и шаг краснел «оракул не собран» в КАЖДОМ дереве задачи — гейт novac там не
    # бывал зелёным, исполнители видели красное окружения и переставали ему верить.
    # Дверь берёт свой бинарь, а при его отсутствии — бинарь главной копии.
    NOVA_BIN="$(novac_find_oracle "$ROOT" 2>/dev/null || true)"
    [ -n "$NOVA_BIN" ] || NOVA_BIN="$ROOT/nova-cli/target/release/nova"
    if [ -f "$NOVA_BIN" ]; then
        mkdir -p "$ROOT/target" "$ROOT/novac/target"
        # ПЕРЕСБОРКА ТОЛЬКО ПО НУЖДЕ (П14). Пять секунд на каждой правке текста
        # — а правок текста в цикле большинство. Условие консервативное:
        # пропускаем, только если бинарь есть, ни один .nv не новее его и оракул
        # не новее его. Ошибиться тут дороже, чем пересобрать: свежий на вид, но
        # протухший бинарь — ровно класс 274.3/F1, из-за которого сборку завели.
        NOVAC_OUT="$(novac_bin_out "$ROOT")"   # #1607: the door, not a file name
        NOVAC_FRESH=0
        if [ -f "$NOVAC_OUT" ] && [ ! "$NOVA_BIN" -nt "$NOVAC_OUT" ] \
           && [ -z "$(find "$ROOT/novac/src" -name '*.nv' -newer "$NOVAC_OUT" 2>/dev/null | head -n 1)" ]; then
            NOVAC_FRESH=1
        fi
        BUILD_T0=$(date +%s)
        if [ "$NOVAC_FRESH" -eq 1 ]; then
            echo "novac-build ok: бинарь новее всех .nv и оракула — пересборка не нужна"
        elif ! bash "$ROOT/scripts/tools/with-deadline.sh" 300 "$NOVA_BIN" build "$ROOT/novac/src/main.nv" -o "$NOVAC_OUT" >"$ROOT/target/novac-build.log" 2>&1; then
            BUILD_OUT="$(cat "$ROOT/target/novac-build.log" 2>/dev/null || true)"
            if is_desync "$BUILD_OUT"; then
                desync "novac-build: оракул эмитит вызов рантайма, которого нет в заголовках этого дерева — см. target/novac-build.log"
            else
                fail "novac не собирается текущим оракулом (274.3/F1) - см. target/novac-build.log; регресс оракула по подмножеству novac или регресс novac"
            fi
        fi
        # ЦЕНА СБОРКИ ВЫЧИТАЕТСЯ ИЗ БЮДЖЕТА ЯРУСА (2026-08-23). Бюджет судит
        # ПРОВЕРКИ: сколько стоит прогнать стражей. Пересборка novac — не
        # проверка, а условие, при котором есть что проверять, и её тридцать
        # секунд появляются ровно тогда, когда сдвинулся оракул. Замер того же
        # дня: ярус loop идёт 15с на свежем бинаре и 26с сразу после слияния,
        # которое пересобрало оракула, — и второй прогон краснел на ЗДОРОВОМ
        # дереве при калибровке 1. Ложный отказ дороже пропущенной проверки: он
        # учит перезапускать гейт вместо того, чтобы ему верить (тот же довод,
        # ради которого заведена сама калибровка).
        GATE_BUILD_SEC=$(( $(date +%s) - BUILD_T0 ))
    else
        fail "оракул nova-cli/target/release/nova не собран — novac нечем строить (274.3/F1)"
    fi
else
    fail "novac/src/main.nv не найден: гейт novac запущен не из корня дерева novac (274.3/F1)"
fi

step "novac-guards (Э1-набор: файл/атомики/ключи/глобалы/форма/фикстуры + бинарь-четвёрка)"
par_reset
par_add "$ROOT/scripts/guards/check-novac-file-size.py" "файл novac длиннее 1000 строк (решение 12)"
par_add "$ROOT/scripts/guards/check-novac-atomics-door.py" "атомики/TLS мимо одной двери (274 §8.1)"
par_add "$ROOT/scripts/guards/check-novac-no-string-keys.py" "строковый ключ таблицы вне names (архитектура §4а, К2)"
par_add "$ROOT/scripts/guards/check-novac-no-global-state.py" "глобальное изменяемое состояние в novac (274 §4 п.5)"
par_add "$ROOT/scripts/guards/check-novac-frontend-shape.py" "Result в сигнатуре фронтенда novac (274 §4 п.1)"
par_run

# ═══ НАБОР ОКНА 274 — влит слиянием 2026-08-16 вместе с файлами ═══
# Порядок: дешёвые статические — потом дедлайновые — потом мутационный —
# реестр стражей последним (судит сам набор).
step "novac-conventions (П13..П27: доки, имена, реестры, двери, доноры)"
par_reset
par_add "$ROOT/scripts/guards/check-novac-type-field-docs.py" "тип/поле/функция novac без документации (П13)"
par_add "$ROOT/scripts/guards/check-novac-doc-language.py" "русский текст в .nv novac (П13)"
par_add "$ROOT/scripts/guards/check-novac-grammar-kinds.py" "правила грамматики и виды узлов разошлись (274.13 Ш.2)"
par_add "$ROOT/scripts/guards/check-novac-no-name-hardcode.py" "имя языка/std строкой вне builtins (П5)"
par_add "$ROOT/scripts/guards/check-novac-no-prelude-shadow.py" "novac объявил имя, которое экспортирует прелюдия"
par_add "$ROOT/scripts/guards/check-novac-ctx-tables.py" "таблица строк в Ctx без строки плана §10.3б (П17)"
par_add "$ROOT/scripts/guards/check-novac-row-fields.py" "поле строки реестра без записи в §10.3в (П22/П23)"
par_add "$ROOT/scripts/guards/check-novac-ref-field-names.py" "поле-ссылка без суффикса пространства (П19)"
par_add "$ROOT/scripts/guards/check-novac-no-alloc-in-lookup.py" "дверь поиска аллоцирует (П18)"
par_add "$ROOT/scripts/guards/check-novac-ice-messages.py" "текст ice() повторяется или без модуля (П20)"
par_add "$ROOT/scripts/guards/check-novac-no-default-branch.py" "ветка «всё остальное» на закрытом множестве (П21)"
par_add "$ROOT/scripts/guards/check-novac-lattice-readers.py" "читатель решётки без строки в перечне или без проверки отказа (реестр 984)"
par_add "$ROOT/scripts/guards/check-novac-mangling-one-way.py" "C-имя разбирается обратно (П24)"
par_add "$ROOT/scripts/guards/check-novac-c-name-door.sh" "C-имя образовано вне двери; два запуска единицы — разный C (К3, 2026-11-29)"
par_add "$ROOT/scripts/guards/check-novac-effects-at-door.sh" "способность ниже двери (П15)"
par_add "$ROOT/scripts/guards/check-novac-second-door.py" "вторая дверь: одна операция написана дважды"
par_add "$ROOT/scripts/guards/check-novac-lowering-one-door.py" "форма значения понижена в эмиттере, а не в lower (274.8)"
par_add "$ROOT/scripts/guards/check-novac-seams-listed.py" "шов яруса novac читается стражем, но не стоит в SEAMS gate-novac.sh (или стоит без читателя): метка novac-sample честна ровно настолько, насколько полон список (№992)"
par_add "$ROOT/scripts/guards/check-novac-empty-str-door.py" "пустота строки спрошена длиной представления, а не сравнением с пустой строкой (П37)"
par_add "$ROOT/scripts/guards/check-novac-one-door-export.py" "одна операция из двух модулей (274.1 §2в)"
par_add "$ROOT/scripts/guards/check-novac-edge-payload.py" "ребро §3 без «что течёт» (274.1 §2в)"
par_add "$ROOT/scripts/guards/check-novac-surface.py" "публичная поверхность разошлась с базой (274 §10.4)"
par_add "$ROOT/scripts/guards/check-novac-temp-edges.py" "временное ребро без срока или истекло (274.1 §2в)"
par_add "$ROOT/scripts/guards/check-novac-module-donor.py" "модуль novac без донора-указателя в заголовке (П27)"
# П25/П27 п.2а судились только по шапкам модулей и сообщениям коммитов — ТЕКСТ
# плана не читал никто, и «донор: оракул» прожил в 274 с 20 по 23 августа при
# зелёном гейте (нашёл владелец глазами). Разрешённые вхождения — списком с
# причинами, novac-plan-donor.allow, тоже под храповиком.
par_add "$ROOT/scripts/guards/check-novac-plan-donor.py" "оракул назван донором в тексте плана/конвенций novac (П25/П27 2а)"
guard "$ROOT/scripts/guards/check-novac-commit-donor.sh" /dev/null "$ROOT" || fail "check-novac-commit-donor не отвечает на пустом входе"
guard "$ROOT/scripts/guards/check-novac-commit-forms.sh" /dev/null "$ROOT" || fail "check-novac-commit-forms не отвечает на пустом входе"
guard "$ROOT/scripts/guards/check-novac-commit-no-simplification.py" /dev/null "$ROOT" || fail "check-novac-commit-no-simplification not runnable"
guard "$ROOT/scripts/guards/check-tbd-branch-freshness.sh" "$ROOT" || fail "check-tbd-branch-freshness не отвечает на текущем дереве"
par_add "$ROOT/scripts/guards/check-novac-resolve-discipline.py" "резолв с тихим дефолтом или линейным сканом имён"
par_add "$ROOT/scripts/guards/check-novac-channel-one-writer.py" "у канала чекера второй писатель или вывод типа ниже чекера"
par_add "$ROOT/scripts/guards/check-novac-invented-name-not-named.py" "имя, выдуманное компилятором, отдано двери \`named\` — двери АВТОРСКИХ имён (274.8 M3)"
par_add "$ROOT/scripts/guards/check-novac-match-exhaustive.py" "match по сумме novac не покрывает все варианты (оракул это не ловит)"
par_add "$ROOT/scripts/guards/check-novac-tuple-no-second-door.py" "у кортежа завелась вторая бухгалтерия: он записывается и строится не дверями записи"
par_add "$ROOT/scripts/guards/check-novac-no-silent-skip.py" "ветка прохода канала ушла молча (ни записи, ни отказа, ни ice)"
par_add "$ROOT/scripts/guards/check-novac-pch.py" "PCH исчез из горячего пути (274.2 §1а)"
par_add "$ROOT/scripts/guards/check-novac-line-length.py" "строка длиннее 120 символов вне исключений (П29)"
par_add "$ROOT/scripts/guards/check-novac-precondition.py" "предусловие двери спрятано в теле (П20 п.5)"
par_add "$ROOT/scripts/guards/check-novac-emitted-names.py" "печатаемое C-имя вне объявленных пространств (П24)"
par_add "$ROOT/scripts/guards/check-novac-table-is-match.py" "таблица написана цепочкой if вместо match (П21 п.4)"
par_add "$ROOT/scripts/guards/check-novac-no-grammar-excuse.py" "диагностика ссылается на незнание грамматики (§9.4)"
par_add "$ROOT/scripts/guards/check-novac-no-undeclared-simplification.py" "незаявленное упрощение: маркер срезанного угла без номера реестра, [M-…]/[INV-…], плана или D-блока (требование владельца 2026-09-13: без упрощений, ровно по спеке, как для прода)"
par_add "$ROOT/scripts/guards/check-novac-no-copy-loop.py" "коллекция перекладывается поэлементно вместо append (П32)"
par_add "$ROOT/scripts/guards/check-novac-string-build-door.py" "строка собирается склейкой самой с собой вместо StringBuilder (П36)"
par_add "$ROOT/scripts/guards/check-novac-required-token-door.py" "требуемый грамматикой токен взят необязательной дверью (#809/#815)"
par_add "$ROOT/scripts/guards/check-novac-recovery-closer.py" "место восстановления парсера может съесть закрывающий токен объемлющей формы (274.3/F15)"
par_add "$ROOT/scripts/guards/check-novac-prim-id-compare.py" "«это целое?» спрошено сравнением с одним id вместо двери семьи (№910): сравнений с prims.int_id/f64_id больше базы"
par_add "$ROOT/scripts/guards/check-novac-one-branch-head.py" "голову ветвления C печатает не только названная дверь (П21, волна M2b-2)"
par_add "$ROOT/scripts/guards/check-novac-table-one-filler.py" "у таблицы реестра появился ВТОРОЙ наполнитель: наполняющий и спрашивающий связаны только намерением автора (274.5 §3-пред62)"
par_add "$ROOT/scripts/guards/check-novac-deferral-address.py" "комментарий отсылает ответственность («это проверит X»), не называя адреса: отсылка в дверь, которая не открывается (П6)"
par_add "$ROOT/scripts/guards/check-novac-module-decl-uniform.py" "папка novac/src объявляет разные модули в своих файлах: расколотая папка — не folder-модуль, E_D78 через каталог (2026-09-05)"
par_add "$ROOT/scripts/guards/check-novac-subset-debt-dated.py" "отказ «пока не компилируется» без этапа: долг без срока становится нормой"
par_add "$ROOT/scripts/guards/check-novac-tyid-door.py" "идентификатор типа сравнивается с нулём вместо двери (П18)"
par_add "$ROOT/scripts/guards/check-novac-file-decls-door.py" "объявления файла берутся мимо двери file_decls (П18)"
par_add "$ROOT/scripts/guards/check-novac-branch-complete.py" "неполные ветвления выросли (П31)"
par_add "$ROOT/scripts/guards/check-novac-conventions-coverage.py" "правило конвенции без названного механизма"
par_add "$ROOT/scripts/guards/check-gate-budget.py" "механизм бюджета времени гейта выхолощен (конвенция гейтов, Г4)"
par_add "$ROOT/scripts/guards/check-guard-external-caller.py" "страж без внешнего вызывающего: рост числа (конвенция гейтов, Г8)"
par_run
step "novac-lint (свод nv-coding-style по novac/src)"
guard --deadline 300 "$ROOT/scripts/guards/check-novac-lint.sh" "$ROOT" || fail "nova lint нашёл замечания в novac/src"
# ПОВЕДЕНЧЕСКИЕ проверки: они ЗАПУСКАЮТ novac и корпус, а не читают текст.
# До 2026-08-19 они стояли среди текстовых правил, и человек ждал их в цикле
# «правка → проверка»: один только дифф стоил полутора минут. Здесь они идут
# вместе с фаззером и мутационным самотестом — то есть перед пушем, а не на
# каждый чих (замер того же дня: текстовая часть 260с → 80с без них).
if [ "$NOVAC_TIER" != "loop" ]; then
    step "novac-behaviour (запускают novac и корпус: дифф, паники, пачка, чистая сборка)"
    par_reset
    # Ярус — дифференциалу: в push он судит этапы 1–2, этап 3 (корпус) — в full
    # (№1442, замер в шапке пола выше и в самом страже). Экспорт только на блок:
    # самотесты, которые гейт зовёт позже, зовут стража без яруса — всеми тремя.
    export NOVAC_DIFF_TIER="$NOVAC_TIER"
    # ОДИН `novac check` НА ФИКСТУРУ ЗА ПРОГОН (реестр 221.1 №1717). Замер CI
    # 2026-10-05 (run 37353522969): no-panic, diag-schema, no-cascade, fixture-expect
    # и этап 1 дифференциала гоняли novac по одним и тем же фикстурам — ~1200
    # запусков вместо ~390, — и на четырёх ядрах diag-schema, no-cascade и
    # fixture-expect снимались пределом 600с. Корпус прогоняется здесь один раз,
    # стражи читают итог дверью novac_check; оборванный прогон кэша никого не
    # делает зелёным — записи нет, страж зовёт novac сам.
    NOVAC_CHECK_CACHE=$(mktemp -d "${TMPDIR:-/tmp}/novac-check-cache.XXXXXX")
    export NOVAC_CHECK_CACHE
    # Стена 1067: замер на CI-VM 2026-10-26 (задача 124, круг 2) — 760с, 840с,
    # 847с на трёх плацдарм-раннерах и 853с в четвёртом полном прогоне
    # (финальный CI 40333870507, VM ...046040; засчитан замерным словом
    # интегратора 17:38); убитый на 625с прогон 40312847975 — нижняя граница,
    # в выборку не входит. 1067 = ceil(max(853) x 1.25). Разброс VM до 1.65x
    # против быстрой (516с) — локальный замер его не видит. Летопись —
    # scripts/guards/gate-budget.baseline (2026-10-26, круг 2).
    bash "$ROOT/scripts/tools/with-deadline.sh" $(( 1067 * CAL )) sh "$ROOT/scripts/tools/novac-check-cache.sh" "$ROOT" "$NOVAC_CHECK_CACHE" \
        || echo "novac-check-cache: прогон не завершён — стражи досчитают недостающее сами"
    par_add "$ROOT/scripts/guards/check-novac-grammar-fixture-coverage.sh" "форма грамматики без наблюдающих фикстур (К7)"
    par_add "$ROOT/scripts/guards/check-novac-differential.sh" "дифф-гейт красный: расхождение поведения вне реестра ЛИБО счётчик spec-queue -- причину называет строка стража выше"
    par_add "$ROOT/scripts/guards/check-novac-no-panic.sh" "паника/крэш novac на фикстурах (решение 11: ноль паник)"
    par_add "$ROOT/scripts/guards/check-novac-cli-surface.sh" "команда novac, которой нет у nova-cli (П26)"
    par_add "$ROOT/scripts/guards/check-novac-batch.sh" "пачечный проход раннера разобран (274.2 §1б.1)"
    par_add "$ROOT/scripts/guards/check-novac-build-clean.sh" "сборка novac печатает предупреждения компилятора (П30)"
    par_add "$ROOT/scripts/guards/check-novac-diag-schema.sh" "диагностика novac не по схеме §7"
    par_add "$ROOT/scripts/guards/check-novac-no-cascade.sh" "каскад диагностик от одной причины (274 §6)"
    par_add "$ROOT/scripts/guards/check-novac-fixture-expect.sh" "фикстура пришпилила текст отказа, а получила другой (№1170)"
    guard --deadline 300 "$ROOT/scripts/guards/check-novac-emission-size.sh" "$ROOT" || fail "объём эмиссии novac разошёлся с базой (274.2 §1б.2)"
    # 19с на пятнадцати фикстурах (замер 2026-08-23): пятнадцать запусков
    # процесса, а не медленная проверка. Поэтому ярус push, не loop.
    # Стена 542: замер на CI-VM 2026-10-26 (задача 124, круг 2) — 380с, 423с,
    # 430с на трёх плацдарм-раннерах и 433с в четвёртом полном прогоне
    # (финальный CI 40333870507; засчитан замерным словом интегратора 17:38);
    # убитый на 300с прогон 40312847975 — нижняя граница, в выборку не входит.
    # 542 = ceil(max(433) x 1.25). Зелёный ~257с (2026-10-06) и убийства в
    # каскаде реестра reg 1926 — тот же класс «предел впритык». Летопись —
    # scripts/guards/gate-budget.baseline (2026-10-26, круг 2).
    # 2026-12-02 (№TBD): цена шага изменена СТРУКТУРНО — эмиссия пачками
    # (`novac emit <список>`), разбор std один раз на пачку вместо процесса
    # на фикстуру; стена 542 НЕ тронута. Летопись — gate-budget.baseline
    # (2026-12-02).
    guard --deadline 542 "$ROOT/scripts/guards/check-novac-emitted-unique.py" "$ROOT" || fail "одно C-имя определено дважды в юните (274 §9.1д п.4)"
    # Храповик меры 0.2 (реестр №1665): ОДИН процесс `novac check` по всему
    # novac/src, множество отвергнутых сверено с базой в обе стороны. Один
    # процесс — секунды (замер в REPORT-p1665.md), поэтому не в par-блоке:
    # там питоновские стражи идут в общем процессе run-guards.py, а запуск
    # бинаря Карины — это субпроцесс с пределом времени, ему место у соседей
    # с тем же свойством (emitted-unique выше).
    guard --deadline 300 "$ROOT/scripts/guards/check-novac-self-accepted.py" "$ROOT" || fail "самосборка отвергла файл вне базы (регресс меры 0.2, реестр №1665) — или база не сужена"
    par_run
    unset NOVAC_DIFF_TIER
    # Кэш живёт ровно блок: самотесты ниже подают своих поддельных novac.
    rm -rf "${NOVAC_CHECK_CACHE:?}"
    unset NOVAC_CHECK_CACHE
fi

if [ "$NOVAC_TIER" != "loop" ]; then
    step "novac-heavy (дедлайновые: мэнглинг, шаблон, цена, мутационная проверка самотестов)"
    par_reset
    par_add "$ROOT/scripts/guards/check-novac-mangle-fixed-point.sh" "мэнгл novac разошёлся с оракулом"
    par_add "$ROOT/scripts/guards/check-novac-fuzz-zero-panic.sh" "фаззер нашёл падение novac: приёмка Э1 ранга CORE (274.3/F2)"
    par_add "$ROOT/scripts/guards/check-novac-module-tests.sh" "модульный тест novac упал (контракт модуля)"
    par_add "$ROOT/scripts/guards/check-novac-shell-freshness.sh" "shell.tpl.c протух"
    par_run
fi

# МУТАЦИОННАЯ ПРОВЕРКА САМОТЕСТОВ ИДЁТ ОДНА, после параллельного блока (правка
# 2026-09-30, ветка ci-green-0930). Она ПОДМЕНЯЕТ файлы стражей В ДЕРЕВЕ
# заглушкой `exit 0` — по одному, на время их самотеста. Стоя в одном блоке
# с мэнглом, фаззером, модульными тестами и свежестью шаблона, она подменяла
# и ИХ, пока они шли: страж исполнял заглушку, выходил нулём без строки `ok:`,
# и гейт писал «мэнгл разошёлся», «shell.tpl.c протух», «модульный тест упал»
# о предметах, которых никто не судил. Замер: ночные прогоны `full`
# 35834073573, 36110822507, 36306183881, 36399847143, 36545179713 (23..29.09)
# несут эти отказы (27.09 — дословно «module-tests вышел с нулём, но не
# напечатал ok:»), а прогон `push` того же коммита f52edcad2 (36213934073,
# без этой проверки) — ни одного из них. Правило то же, что у `iteration-cost` ниже:
# проверка, меняющая общий предмет, не делит время с его читателями.
if [ "$NOVAC_TIER" = "full" ]; then guard --deadline 600 "$ROOT/scripts/guards/check-novac-selftest-proves-red.sh" "$ROOT" || fail "самотест стража novac проходит над заглушкой (П16)"; fi

# `iteration-cost` ИЗМЕРЯЕТ время цикла и потому идёт ОДИН: рядом с фаззером
# он мерил бы чужую нагрузку и краснел на здоровом дереве.
if [ "$NOVAC_TIER" = "full" ]; then guard --deadline 600 "$ROOT/scripts/guards/check-novac-iteration-cost.sh" "$ROOT" || fail "цена цикла вышла из бюджета (П14)"; fi
step "novac-registry (реестр стражей: план ↔ файлы ↔ вызовы ↔ самотесты)"
# Реестр стражей сверяет ГЕЙТ с планом, а не компилятор с языком (21с):
# в цикле «правка → вердикт» он не нужен, перед пушем обязателен.
if [ "$NOVAC_TIER" != "loop" ]; then guard "$ROOT/scripts/guards/check-novac-guard-registry.py" "$ROOT" || fail "реестр стражей novac разошёлся"; fi
# ЦЕНА ЯРУСА — ЧАСТЬ ВЫБОРА МЕСТА (замер 2026-08-23, П14). Счётчики реестра
# я сперва поставил в ярус loop, и он подорожал с 13с до 38с: страж запускает
# ВСЕ девять самотестов, это 27с из 38. Первый же прогон в тот день был
# КРАСНЫМ по бюджету (46с при пределе 40) — поймал не я, поймал
# check-gate-budget. Место определяется не «полезно ли», а ЧТО МЕНЯЕТСЯ: числа
# в реестре меняются вместе со стражами, а кто правит стража — гоняет push. В
# loop меняются .nv, и ярус для них обязан оставаться дешёвым. Потому этот
# страж живёт там же, где его напарник по реестру, — и по той же причине.
if [ "$NOVAC_TIER" != "loop" ]; then guard "$ROOT/scripts/guards/check-novac-registry-counts.sh" "$ROOT" || fail "число в реестре стражей не равно факту (класс doc-truth)"; fi

# ── БЮДЖЕТ ЯРУСА (конвенция гейтов, Г4): гейт меряет СЕБЯ. ────────────────────────────────
# Гейт, который идёт девять минут, не гоняют — а правило, которое не гоняют, не
# правило. Цену возвращают не проверки, а форма: процессы на учёт, старты
# интерпретатора, пересборка без нужды. Здесь она измерена и сравнена с
# записанным потолком; предел масштабируется калибровкой машины.
GATE_BUILD_SEC="${GATE_BUILD_SEC:-0}"
GATE_ELAPSED=$(( $(date +%s) - GATE_T0 - GATE_BUILD_SEC ))
# СВОЙ файл бюджета, а не общий (слияние 2026-08-23). Главный гейт строит
# компилятор и гоняет мега-CU, его потолки — сотни и тысячи секунд; ярус
# loop novac стоит 15с. Под общим потолком 240с сегодняшняя находка
# (loop подорожал до 46с и вышел за предел 40) просто не состоялась бы.
BUDGET_FILE="$ROOT/scripts/guards/novac-gate-budget.baseline"
BUDGET=""
if [ -f "$BUDGET_FILE" ]; then
    while read -r _k _v _rest; do
        [ "$_k" = "$NOVAC_TIER" ] && BUDGET="$_v"
    done < "$BUDGET_FILE"
fi
if [ -n "$BUDGET" ]; then
    BUDGET_LIMIT=$(( BUDGET * CAL ))
    if [ "$GATE_ELAPSED" -gt "$BUDGET_LIMIT" ]; then
        echo "novac-gate: ЯРУС $NOVAC_TIER занял ${GATE_ELAPSED}с при бюджете ${BUDGET_LIMIT}с (база $BUDGET x калибровка $CAL; сборка novac ${GATE_BUILD_SEC}с вычтена)" >&2
        echo "  Сначала ищи ФОРМУ, а не проверку: процессы на учёт, старт интерпретатора" >&2
        echo "  на каждого стража, пересборка без нужды — так уже было (558с, 2026-08-19)." >&2
        echo "  Если работа честно выросла — подними число в $BUDGET_FILE ЗАМЕРОМ и тем же" >&2
        echo "  слиянием, назвав, чем она выросла." >&2
        fail "ярус $NOVAC_TIER вышел за бюджет времени (конвенция гейтов, Г4)"
    else
        echo "novac-gate ok: ярус $NOVAC_TIER — ${GATE_ELAPSED}с при бюджете ${BUDGET_LIMIT}с (сборка novac ${GATE_BUILD_SEC}с не в счёт: бюджет судит проверки)"
    fi
else
    # Молчание тут было бы вечнозелёным: ярус без строки бюджета не судится
    # вовсе, и об этом надо СКАЗАТЬ, а не промолчать (класс №519).
    echo "novac-gate: ярус $NOVAC_TIER — ${GATE_ELAPSED}с, строки бюджета для него нет (не судится)"
fi

# Рубеж ПЕРЕД вердиктом — иначе красный прогон печатает зелёную строку (№690).
if [ "$GATE_FAIL_N" -gt 0 ]; then
    echo "" >&2
    echo "NOVAC-GATE: отказов novac — $GATE_FAIL_N:$GATE_FAILS$NOVAC_TREE_TAIL" >&2
    [ "$DESYNC_N" -gt 0 ] && echo "  (плюс рассинхронов рантайм/оракул: $DESYNC_N — см. выше)" >&2
    exit 1
fi
if [ "$DESYNC_N" -gt 0 ]; then
    echo "" >&2
    echo "NOVAC-GATE BLOCKED: рассинхрон рантайм/оракул — $DESYNC_N:$DESYNC_MSGS$NOVAC_TREE_TAIL" >&2
    echo "  Это НЕ нарушение конвенций novac. Бинарь оракула и заголовки рантайма" >&2
    echo "  взяты из РАЗНЫХ деревьев (реестр №693). Судить novac нечем: бинарь-" >&2
    echo "  зависимые стражи не отработали. Лечится слиянием рантайма, не правкой novac." >&2
    exit 2
fi
NOVAC_REACHED_VERDICT=1
if [ -n "$SEAMS" ]; then
    echo "NOVAC-GATE OK (ВЫБОРКА, швы:$SEAMS — это не полный прогон)$NOVAC_TREE_TAIL"
    exit 0
fi
echo "NOVAC-GATE OK (final)$NOVAC_TREE_TAIL"
exit 0
