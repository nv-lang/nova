#!/usr/bin/env bash
# Самотест: ОБРЫВ СТРАЖА В ПАРАЛЛЕЛЬНОМ БЛОКЕ `gate-novac` НАЗЫВАЕТСЯ ОБРЫВОМ,
# А НЕ ПРИЧИНОЙ СТРАЖА (Г16 и Г9, реестр 221.1 №1113).
#
# КЛАСС: остановка, надевшая одежду результата. До правки 2026-09-15 разбор
# блока брал `_rc=1` по умолчанию, когда файла кода возврата не было, — то есть
# ОБРЫВ («о предмете не узнали ничего») уезжал в сводку ЗАГОТОВЛЕННОЙ причиной
# стража. Измеренный носитель: ярус интегратора умер на шаге `novac-behaviour`,
# и доложить он должен был «дифф-гейт красный: расхождение поведения вне
# реестра» — вердикт о расхождении двух компиляторов, ни одного из которых не
# судили. По такому докладу идут чинить код, которого никто не мерил.
#
# ПОЧЕМУ САМОТЕСТ, А НЕ ТОЛЬКО ПРАВКА: различение живёт в трёх строках разбора,
# и оно ровно того рода, который снимают при первой же уборке «лишнего» — как
# сняли бы хвост идентичности вердикта (см. test-gate-verdict-identity.sh).
#
# ЧЕТЫРЕ СЛУЧАЯ, и каждый куплен ошибкой или контролирует соседний:
#   1. подоболочка умерла, файла .rc нет      -> сводка говорит ОБРЫВ;
#   2. и в этом случае причина стража НЕ звучит (Г9: механизм не называет
#      причину, которой не устанавливал);
#   3. страж вышел кодом убитого (137)        -> тоже ОБРЫВ, а не вердикт;
#   4. ОБРАТНАЯ ПРОБА: живой страж с кодом 1  -> причина стража печатается
#      КАК ПРЕЖДЕ. Без неё правка могла бы просто перестать называть причины
#      вообще, и тест был бы зелен на сломанном механизме.
#
# Компилятор и гейт НЕ запускаются: функция `par_run` извлекается из файла и
# гоняется с заглушками вместо стражей — приём и форма те же, что у
# test-gate-verdict-identity.sh (извлечённая функция рубежа).
#
# Запуск: bash scripts/guards/selftest/test-gate-novac-par-abort.sh
# Выход: 0 — различение цело, 1 — сломано.

set -uo pipefail
export LC_ALL=C

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
GATE="$ROOT/scripts/gate-novac.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); echo "  ok   $1"; }
bad() { FAIL=$((FAIL+1)); echo "  FAIL $1" >&2; }
has()    { case "$2" in *"$1"*) ok "$3" ;; *) bad "$3 (не нашёл '$1')" ;; esac; }
has_no() { case "$2" in *"$1"*) bad "$3 (нашёл лишнее '$1')" ;; *) ok "$3" ;; esac; }

[ -f "$GATE" ] || { echo "нет $GATE" >&2; exit 1; }

# ── Извлекаем разбор блока вместе с его окружением ───────────────────────────
awk '/^par_run\(\) \{/,/^\}/' "$GATE" > "$TMP/par_run.sh"
[ -s "$TMP/par_run.sh" ] || { echo "не извлёк par_run из гейта" >&2; exit 1; }
awk '/^is_desync\(\) \{/,/^\}/' "$GATE" > "$TMP/is_desync.sh"
[ -s "$TMP/is_desync.sh" ] || { echo "не извлёк is_desync из гейта" >&2; exit 1; }
# ЧТО ЕЩЁ НУЖНО par_run (правка 2026-09-23, реестр №1236). С 66a56f766 она берёт
# предел стража у `floor_for` и `PAR_DEADLINE_DEFAULT`, определённых В ГЕЙТЕ вне
# неё. Без них предел выходил нулевым, `with-deadline.sh` отказывал («предел
# должен быть больше нуля»), заглушка стража не запускалась, и самотест краснел
# словами «не нашёл ОБРЫВ» — не о том. Значение берётся строкой ИЗ ГЕЙТА, а не
# вписывается сюда: вторая копия числа разошлась бы с первой молча.
awk '/^floor_for\(\) \{/,/^\}/' "$GATE" > "$TMP/floor_for.sh"
[ -s "$TMP/floor_for.sh" ] || { echo "не извлёк floor_for из гейта" >&2; exit 1; }
grep -m1 '^PAR_DEADLINE_DEFAULT=' "$GATE" > "$TMP/par_deadline.sh"
[ -s "$TMP/par_deadline.sh" ] || { echo "не извлёк PAR_DEADLINE_DEFAULT из гейта" >&2; exit 1; }

# ── Заглушки вместо стражей ──────────────────────────────────────────────────
# ОБРЫВ моделируется честно: заглушка убивает СВОЮ подоболочку, поэтому
# `echo $? > .rc` в ней не выполняется и файла кода возврата не остаётся —
# ровно то, что случается с убитым или снятым по памяти процессом.
# Сон после убийства — КОРОТКИЙ и намеренно: заглушка переживает свою
# подоболочку сиротой ровно столько, сколько он длится, а самотест идёт в
# общем прогоне гейта, где бюджет считают секундами. Первая редакция спала 30с
# и оставляла сироту на полминуты на каждый прогон — цена, которой я сам
# попрекал бы чужой шаг. Двух секунд хватает: если `kill` почему-то не
# сработал, подоболочка допишет код возврата и случай 1 покраснеет ГРОМКО,
# а не молча позеленеет.
cat > "$TMP/g_abort.sh" <<'EOF'
echo "начал работу и не дожил"
kill -9 $PPID
sleep 2
EOF
cat > "$TMP/g_killed.sh" <<'EOF'
echo "меня сняли"
exit 137
EOF
cat > "$TMP/g_red.sh" <<'EOF'
echo "нашёл расхождение"
exit 1
EOF

MSG_ABORT="дифф-гейт красный: расхождение поведения вне реестра"
MSG_RED="пачечный проход раннера разобран"

run_case() { # <файл-заглушки> <сообщение-стража> -> печатает сводку
    (
        set +e
        ROOT="$ROOT"
        NOVAC_JOBS=2
        PAR_DIR="$TMP/par.$$"
        PAR_N=0
        GATE_FAILS=""; GATE_FAIL_N=0; DESYNC_MSGS=""; DESYNC_N=0
        fail()   { echo "СВОДКА-FAIL: $1"; }
        desync() { echo "СВОДКА-DESYNC: $1"; }
        # shellcheck disable=SC1090
        . "$TMP/par_deadline.sh"
        . "$TMP/floor_for.sh"
        . "$TMP/is_desync.sh"
        . "$TMP/par_run.sh"
        mkdir -p "$PAR_DIR"
        PAR_N=1
        printf '%s\n' "$1" > "$PAR_DIR/1.cmd"
        printf '%s\n' "$2" > "$PAR_DIR/1.msg"
        par_run
        echo "ГЕЙТ ДОЖИЛ ДО КОНЦА БЛОКА"
    ) 2>&1
}

# Exercise the real parallel launcher. The module guard covers the entire
# inventory, while the fixture below that deliberately hangs uses a short cap.
cat > "$TMP/check-novac-module-tests.sh" <<'STUB'
echo "module-limit=[$NOVAC_STEP_DEADLINE]"
STUB
for tier in push full; do
    budget=$(NOVAC_TIER=$tier NOVAC_PAR_DEADLINE=600 CAL=1 run_case "$TMP/check-novac-module-tests.sh" "$MSG_RED")
    has "module-limit=[1200]" "$budget" "module inventory has its own finite budget ($tier)"
done
small=$(NOVAC_PAR_DEADLINE=1 CAL=1 run_case "$TMP/check-novac-module-tests.sh" "$MSG_RED")
has "module-limit=[1200]" "$small" "a smaller default cannot cut the module floor"
large=$(NOVAC_PAR_DEADLINE=700 CAL=2 run_case "$TMP/check-novac-module-tests.sh" "$MSG_RED")
has "module-limit=[1400]" "$large" "a larger calibrated default remains effective"
cat > "$TMP/g_hang.sh" <<'STUB'
sleep 20
echo unexpected-completion
STUB
hung=$(NOVAC_PAR_DEADLINE=1 CAL=1 run_case "$TMP/g_hang.sh" "$MSG_RED")
has "ОБРЫВ: g_hang.sh" "$hung" "a real timeout still aborts the parallel guard"
has_no "unexpected-completion" "$hung" "hung guard did not finish"
has_no "$MSG_RED" "$hung" "timeout is not a test verdict"

echo "== 1-2. подоболочка умерла: файла .rc нет =="
OUT_ABORT="$(run_case "$TMP/g_abort.sh" "$MSG_ABORT")"
has    "ОБРЫВ"   "$OUT_ABORT" "сводка называет ОБРЫВ"
has_no "$MSG_ABORT" "$OUT_ABORT" "причина стража НЕ названа (Г9)"

echo "== 3. код убитого процесса (137) — тоже не вердикт =="
OUT_KILLED="$(run_case "$TMP/g_killed.sh" "$MSG_ABORT")"
has    "ОБРЫВ"   "$OUT_KILLED" "снятый по коду 137 назван обрывом"
has_no "$MSG_ABORT" "$OUT_KILLED" "причина стража НЕ названа и здесь"

echo "== 4. обратная проба: живой красный страж называет свою причину =="
OUT_RED="$(run_case "$TMP/g_red.sh" "$MSG_RED")"
has    "$MSG_RED" "$OUT_RED" "красный вердикт печатает причину стража КАК ПРЕЖДЕ"
has_no "ОБРЫВ"    "$OUT_RED" "живой красный обрывом не зовётся"

# 5. СТРАЖ, РАЗДУВШИЙСЯ ПО ПАМЯТИ (задача #6, реестр 221.1 №1731). Замер CI run
# 37319155528/37340303025: `novac check` в пачке фаззера дорос до 15 ГБ RSS
# при 16 ГБ у раннера, раннер снял ВЕСЬ шаг кодом 143 — без ОБРЫВА и без имени
# стража. Модель: внук стража забирает 300 МБ и спит (сам ограничен, чтобы
# сломанный сторож не съел машину прогона). Предел 64 МБ. Ждём: гейт дожил,
# страж назван ОБРЫВОМ, обёртка назвала ПАМЯТЬ, причина стража не звучит.
# Только Linux: сторож памяти with-deadline.sh живёт там (на прочих — пропуск).
if [ "$(uname -s 2>/dev/null)" = Linux ]; then
    echo "== 5. страж сверх предела памяти: гейт жив, страж — ОБРЫВ =="
    cat > "$TMP/g_hog.sh" <<'EOF'
sh -c 'awk "BEGIN { for (i = 0; i < 300; i++) a[i] = sprintf(\"%1048576s\", i); system(\"sleep 20\") }"; :'
echo "дожил до вердикта"
exit 1
EOF
    OUT_HOG="$(NOVA_MEM_CAP_MB=64 run_case "$TMP/g_hog.sh" "$MSG_ABORT")"
    has    "ГЕЙТ ДОЖИЛ"       "$OUT_HOG" "гейт пережил раздувшегося стража"
    has    "ОБРЫВ: g_hog.sh"  "$OUT_HOG" "сводка называет ОБРЫВ именно этого стража"
    has    "ПРЕДЕЛ ПАМЯТИ"    "$OUT_HOG" "обёртка называет причиной память, а не время"
    has_no "$MSG_ABORT"       "$OUT_HOG" "причина стража НЕ названа (Г9)"
    has_no "дожил до вердикта" "$OUT_HOG" "страж снят, а не доработал"
else
    echo "== 5. пропуск: сторож памяти with-deadline.sh живёт только на Linux =="
fi

echo ""
echo "итог: $PASS ok, $FAIL FAIL"
[ "$FAIL" -eq 0 ] || exit 1
