#!/usr/bin/env bash
# Самотест КОРПУСНОЙ половины check-novac-differential.sh — храповика НА
# ПРОГРЕСС (план 274 §10.4). Норма самотестов — план 231 §4в.
#
# ЗАЧЕМ ОТДЕЛЬНЫЙ ФАЙЛ. У стража две половины. Фикстурную (исход novac против
# оракула на novac/fixtures/pos_*.nv) уже судят test-check-novac-differential.sh
# и test-check-novac-binary-guards.sh. Корпусная — та, что читает машинную
# строку scripts/tools/novac-diff-corpus.sh и сверяет числа с
# scripts/guards/novac-corpus.baseline В ОБЕ СТОРОНЫ — до сих пор не была
# покрыта ничем, то есть главный храповик плана 274 держался на слово.
#
# ПОДЛОЖКА. Корпусная половина достижима только через зелёную фикстурную,
# поэтому временный корень несёт всё сразу: одну фикстуру pos_*.nv,
# поддельного оракула по фиксированному пути nova-cli/target/release/nova.exe,
# поддельный бинарь novac (шов $2 стража), поддельный раннер
# scripts/tools/novac-diff-corpus.sh (печатает заготовленный текст и выходит
# заготовленным кодом), базу храповика и базу цены. Настоящий прогон корпуса
# идёт минуты — судить надо ЛОГИКУ сверки чисел, а не корпус.
#
# Копия lib/novac.sh кладётся в подложку намеренно (см. тот же приём в
# test-check-novac-iteration-cost.sh).
set -u
export LC_ALL=C
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
G="$ROOT/scripts/guards/check-novac-differential.sh"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
# Ярус приходит от гейта (№1442): утёкший из окружения, он переключил бы
# случаи ниже на этапы 1–2. Случаи, которым он нужен, ставят его сами.
unset NOVAC_DIFF_TIER
PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); echo "  ok   $1"; }
bad() { FAIL=$((FAIL+1)); echo "  FAIL $1" >&2; }
check(){ if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (ждал '$3', получил '$2')"; fi; }
has()  { if grep -q "$2" "$1"; then ok "$3"; else bad "$3 (нет '$2' в $1: $(tr '\n' '|' < "$1"))"; fi; }

FIX="$TMP/root"
mkdir -p "$FIX/novac/fixtures" "$FIX/nova-cli/target/release" \
         "$FIX/scripts/tools" "$FIX/scripts/guards/lib"
cp "$ROOT/scripts/guards/lib/novac.sh" "$FIX/scripts/guards/lib/novac.sh"
printf 'fn main() {}\n' > "$FIX/novac/fixtures/pos_a.nv"
mkdir -p "$FIX/spec_tests/conformance"
printf 'fn main() {}\n' > "$FIX/spec_tests/conformance/registered.nv"
printf 'spec_tests/conformance/registered.nv\n' > "$FIX/scripts/guards/novac-conformance.list"

# Оракул и novac согласны на legacy и registered фикстурах — фикстурная половина
# зелёная, значит доходим до корпусной.
printf '#!/bin/sh\nexit 0\n' > "$FIX/nova-cli/target/release/nova.exe"
chmod +x "$FIX/nova-cli/target/release/nova.exe"
BIN="$TMP/novac.exe"
printf '#!/bin/sh\nexit 0\n' > "$BIN"; chmod +x "$BIN"

# Поддельный дифф-раннер: печатает заготовку, выходит заготовленным кодом.
cat > "$FIX/scripts/tools/novac-diff-corpus.sh" <<'FAKE'
#!/bin/sh
R="$(cd "$(dirname "$0")/../.." && pwd)"
cat "$R/corpus.out.fixture"
exit "$(cat "$R/corpus.rc.fixture")"
FAKE
chmod +x "$FIX/scripts/tools/novac-diff-corpus.sh"

BASE="$FIX/scripts/guards/novac-corpus.baseline"
COST="$FIX/scripts/guards/novac-iteration-cost.baseline"
# Обманка печатает ТУ ЖЕ форму строк, что настоящий раннер (последние строки
# scripts/tools/novac-diff-corpus.sh): страж читает их якорными grep/sed, и
# обманка, разошедшаяся с реальностью, красила бы самотест зелёным на форме,
# которой в природе нет — та же дыра, что закрывает F9, только этажом ниже.
# Что форма не разошлась, судит блок «обманка не разошлась с раннером» ниже.
# $1 contract-match, $2 behavior-match, $3 стена прогона (мс)
# Units of the self-build (registry №1350): one line per unit, and the headline
# fields the guard recomputes from them. Defaults agree; the unit cells below
# change them to make the headline lie.
UNITS='novac/src/a files 10 rejected 0
novac/src/b files 8 rejected 0'
SU='2/2'
SUF='18/18'
corpus_out() {
    {
        printf 'novac-diff-corpus: oracle-pin=c5a0bc425 oracle-HEAD=abcdef123 spec-point=2026-08-14 spec-queue=0 (в nova.toml: 0) сборка novac=single-file корпус=examples\n'
        printf 'novac-diff-corpus: файлов 60 — совпали-приняли %s · совпали-отвергли 0 · отставание 40 · вне-точки 0 · заблокировано-оракулом 9 · DANGER 0 · PANIC 0 · allow 0\n' "$1"
        printf 'novac-diff-corpus: поведенчески совпали %s из %s · самосборка: отвергнуто 0 из 18\n' "$2" "$1"
        printf '%s\n' "$UNITS" | sed 's/^/novac-diff-corpus self-unit: /'
        printf 'novac-diff-corpus: цена прогона — novac 40000ms, оракул 20000ms, стена %sms\n' "$3"
        printf 'novac-diff-corpus baseline-numbers: contract-match=%s behavior-match=%s out-of-point=0 oracle-blocked=9 self-units=%s self-unit-files=%s self-distance=0/18 self-mode=%s\n' "$1" "$2" "$SU" "$SUF" "${4:-batch-unit}"
        printf 'novac-diff-corpus ok\n'
    } > "$FIX/corpus.out.fixture"
}
mkrc()   { printf '%s\n' "$1" > "$FIX/corpus.rc.fixture"; }
mkbase() { printf 'contract-match %s\nbehavior-match %s\n' "$1" "$2" > "$BASE"; }
mkcost() { printf 'diff-corpus-ms %s\n' "$1" > "$COST"; }
run() { NOVAC_CORPUS=1 sh "$G" "$FIX" "$BIN" > "$TMP/out" 2> "$TMP/err"; echo $?; }

mkrc 0; corpus_out 11 5 68000; mkbase 11 5; mkcost 140000

echo "== обманка не разошлась с настоящим раннером =="
REAL="$ROOT/scripts/tools/novac-diff-corpus.sh"
hasF() { if grep -qF "$2" "$1"; then ok "$3"; else bad "$3 (нет '$2' в $1)"; fi; }
hasE() { if grep -qE "$2" "$1"; then ok "$3"; else bad "$3 (не нашёл /$2/ в $1)"; fi; }
hasF "$REAL" 'novac-diff-corpus baseline-numbers: contract-match=' "машинная строка зовётся так же, как в обманке"
hasF "$REAL" 'behavior-match=' "второе число храповика зовётся так же"
hasF "$REAL" 'out-of-point=' "корзина «вне точки» зовётся так же"
hasF "$REAL" 'self-distance=' "хвост машинной строки тот же"
hasF "$REAL" 'self-mode=' "поле режима самосборки зовётся так же (№1310)"
hasF "$REAL" 'self-units=' "поле чистых единиц зовётся так же (№1350)"
hasF "$REAL" 'self-unit-files=' "поле файлов в чистых единицах зовётся так же (№1350)"
hasF "$REAL" 'novac-diff-corpus self-unit: ' "строка единицы зовётся так же (№1350)"
hasF "$REAL" 'novac-diff-corpus: цена прогона' "строка цены зовётся так же"
hasE "$REAL" 'стена .*ms' "стена печатается в мс — её и парсит бюджет П14"
hasF "$REAL" 'novac-diff-corpus: поведенчески совпали' "строка поведения зовётся так же"

echo "== дверь: без бинаря судить нечего, с исходником — нет =="
check "бинаря нет, novac/src/main.nv нет — зелёный" \
      "$(NOVAC_CORPUS=1 sh "$G" "$FIX" "$TMP/absent" > "$TMP/out" 2> "$TMP/err"; echo $?)" "0"
has "$TMP/out" 'ok: судить нечего' "«судить нечего» напечатано (№645)"
mkdir -p "$FIX/novac/src"; printf 'fn main() {}\n' > "$FIX/novac/src/main.nv"
check "novac/src/main.nv есть, бинаря нет — красный (274.3/F1)" \
      "$(NOVAC_CORPUS=1 sh "$G" "$FIX" "$TMP/absent" > "$TMP/out" 2> "$TMP/err"; echo $?)" "1"
rm -rf "$FIX/novac/src"

echo "== числа равны базе — проходит =="
check "contract/behavior == база — зелёный" "$(run)" "0"
# The expected texts follow the guard's three-stage verdicts (19cf7c8ff, №1199):
# stage 1 and 2 say "НЕ ВЕРДИКТ", and only the final line may carry `ok:`. Until
# 2026-09-23 these two cells and the skip cell below still expected the pre-19cf
# wording and were red for three days (registry 221.1 №1236).
has "$TMP/out" 'этап 1/3 ИСХОДЫ' "фикстурная половина пройдена (иначе до корпуса не дойти)"
has "$TMP/out" 'ИСХОДЫ: .* НЕ ВЕРДИКТ' "этап 1 не выдаёт себя за вердикт (№1199)"
has "$TMP/out" 'ok: ИТОГ ВСЕХ ТРЁХ ЭТАПОВ' "корпусная зелёная строка"
has "$TMP/out" '== база' "равенство базе названо"
has "$TMP/out" 'поведенчески совпали' "корзины раннера напечатаны рядом с базой"

echo "== ловит откат и рост =="
corpus_out 10 5 68000
check "contract МЕНЬШЕ базы — красный (откат)" "$(run)" "1"
has "$TMP/err" 'ОТКАТ' "откат назван откатом"

corpus_out 11 4 68000
check "behavior МЕНЬШЕ базы — красный (откат)" "$(run)" "1"
has "$TMP/err" 'ОТКАТ' "откат назван и по второму числу"

corpus_out 12 5 68000
check "contract БОЛЬШЕ базы — красный (рост без поднятия базы)" "$(run)" "1"
has "$TMP/err" 'без поднятия базы' "рост назван ростом"
has "$TMP/err" 'novac-corpus.baseline' "подсказка «как чинить» называет файл базы"

corpus_out 11 6 68000
check "behavior БОЛЬШЕ базы — красный" "$(run)" "1"

corpus_out 12 6 68000; mkbase 12 6
check "числа выросли И база поднята тем же коммитом — зелёный" "$(run)" "0"
mkbase 11 5; corpus_out 11 5 68000

echo "== самосборка обязана идти пачкой (реестр №1310) =="
corpus_out 11 5 68000 perfile-fallback
check "self-mode=perfile-fallback без причины — красный" "$(run)" "1"
has "$TMP/err" 'НЕ пачкой' "откат самосборки назван, а не проглочен"
check "self-mode=perfile-fallback С причиной — зелёный" \
      "$(NOVAC_SELFBUILD_FALLBACK_OK='проба самотеста' NOVAC_CORPUS=1 sh "$G" "$FIX" "$BIN" > "$TMP/out" 2> "$TMP/err"; echo $?)" "0"
has "$TMP/out" 'принято по причине: проба самотеста' "причина снятия напечатана в вердикте"
corpus_out 11 5 68000
sed -i 's/ self-mode=[a-z-]*//' "$FIX/corpus.out.fixture"
check "поля self-mode нет вовсе — красный (формат разошёлся, а не «всё хорошо»)" "$(run)" "1"
has "$TMP/err" 'поля нет в строке раннера' "пропажа поля названа"
# С 2026-09-23 мера 0.2 — пачка МОДУЛЯМИ (NOVAC_UNIT=1, консенсус окна Карины и
# интегратора). Пофайловая пачка `batch` — прежняя мера, и молча вернуться к ней
# нельзя: число снова ответило бы на другой вопрос под тем же именем.
corpus_out 11 5 68000 batch
check "self-mode=batch (пофайловая пачка, прежняя мера) — красный" "$(run)" "1"
corpus_out 11 5 68000

echo "== принимается единица, а не файл (реестр №1350) =="
check "счёт единиц сходится со строками — зелёный" "$(run)" "0"
has "$TMP/out" 'по единицам: чисто 2 из 2' "счёт единиц напечатан в вердикте"
# ПРОБА ПРИЁМКИ ИНТЕГРАТОРА: единица b несёт один отказ, а заголовок засчитал
# принятыми и её файлы -- именно то, что мера делала до №1350.
UNITS='novac/src/a files 10 rejected 0
novac/src/b files 8 rejected 1'
corpus_out 11 5 68000
check "файл единицы с отказом засчитан принятым — красный" "$(run)" "1"
has "$TMP/err" 'засчитан принятым' "ложный счёт назван"
SU='1/2'; SUF='10/18'; corpus_out 11 5 68000
check "та же единица, счёт честный (1/2, файлов 10) — зелёный" "$(run)" "0"
sed -i 's/ self-units=[0-9\/]*//; s/ self-unit-files=[0-9\/]*//' "$FIX/corpus.out.fixture"
check "полей self-units / self-unit-files нет — красный" "$(run)" "1"
has "$TMP/err" 'нет self-units' "пропажа полей названа"
UNITS='novac/src/a files 10 rejected 0
novac/src/b files 8 rejected 0'
SU='2/2'; SUF='18/18'
corpus_out 11 5 68000

echo "== ловит непарсимое =="
printf 'novac-diff-corpus baseline-numbers: contract-match=? behavior-match=?\n' > "$FIX/corpus.out.fixture"
check "строка есть, чисел нет — красный" "$(run)" "1"
has "$TMP/err" 'не распарсил числа' "непарсимость названа"

printf 'novac-diff-corpus: прогон без машинной строки\n' > "$FIX/corpus.out.fixture"
check "машинной строки нет вовсе — красный" "$(run)" "1"
has "$TMP/err" 'не распарсил числа' "отсутствие строки названо тем же вердиктом"

corpus_out 11 5 68000
printf 'contract-match одиннадцать\nbehavior-match пять\n' > "$BASE"
check "числа в БАЗЕ не числа — красный" "$(run)" "1"
has "$TMP/err" 'не распарсил числа' "непарсимая база названа"
mkbase 11 5

# Граничный зелёный: база, пришедшая из checkout с core.autocrlf=true. Страж
# чистит CR перед разбором — числа обязаны совпасть, а не «не распарситься».
printf 'contract-match 11\r\nbehavior-match 5\r\n' > "$BASE"
check "база с CRLF (реальность Windows) — зелёный, а не «не распарсил»" "$(run)" "0"
mkbase 11 5

echo "== раннер упал / цена вышла из бюджета =="
mkrc 3
check "раннер вернул не 0 — красный" "$(run)" "1"
has "$TMP/err" 'корпусный прогон красный' "падение раннера названо"
mkrc 0

corpus_out 11 5 200000
check "стена раннера > бюджета diff-corpus-ms — красный (П14)" "$(run)" "1"
has "$TMP/err" 'ПРОСАДКА цены дифф-раннера' "просадка цены названа"

rm -f "$COST"
check "базы цены нет — цена не судится, храповик зелёный" "$(run)" "0"
mkcost 140000; corpus_out 11 5 68000

echo "== выключатели =="
rm -f "$BASE"
check "базы храповика нет — зелёный (Э1: храповика ещё нет)" "$(run)" "0"
has "$TMP/out" 'храповика ещё нет' "отсутствие базы названо честной строкой"
mkbase 11 5

mkrc 1; corpus_out 10 4 200000
check "NOVAC_CORPUS=0 — зелёный, раннер не зовётся" \
      "$(NOVAC_CORPUS=0 sh "$G" "$FIX" "$BIN" > "$TMP/out" 2> "$TMP/err"; echo $?)" "0"
has "$TMP/out" 'стадия КОРПУСА пропущена' "пропуск назван строкой"

echo "== ярус push судит этапы 1–2, корпус — ярус full (реестр №1442) =="
# Обманка всё ещё КРАСНАЯ (код 1, числа ниже базы): ярус push обязан её не
# звать и дать полный вердикт этапов 1–2; ярус full — позвать и покраснеть.
# Без второй половины первая была бы зелёной и на страже, который просто
# перестал судить корпус.
check "NOVAC_DIFF_TIER=push при красном корпусе — зелёный, вердикт этапов 1–2" \
      "$(NOVAC_DIFF_TIER=push NOVAC_CORPUS=1 sh "$G" "$FIX" "$BIN" > "$TMP/out" 2> "$TMP/err"; echo $?)" "0"
has "$TMP/out" 'ok: ИТОГ ЯРУСА push' "вердикт яруса push назван своим именем"
has "$TMP/out" 'судит ярус full' "куда уехал этап 3, сказано в вердикте"
check "NOVAC_DIFF_TIER=full при красном корпусе — красный (корпус судится)" \
      "$(NOVAC_DIFF_TIER=full NOVAC_CORPUS=1 sh "$G" "$FIX" "$BIN" > "$TMP/out" 2> "$TMP/err"; echo $?)" "1"
has "$TMP/err" 'корпусный прогон красный' "в ярусе full отказ корпуса назван по сути"

echo "== монотонность САМОГО файла базы: откат обязан быть ОБЪЯВЛЕН =="
# Блок стража сверяет базу с версией в HEAD, поэтому подложке нужен git —
# без него он молча пропускался, и правило стояло без доказательства
# (2026-08-20). Репозиторий одноразовый, конфиг НЕ трогаем: имя и почта
# передаются -c на команду.
mkrc 0    # блок выключателей оставил обманку с кодом 1: раннер обязан пройти
GIT="git -C $FIX -c user.name=selftest -c user.email=selftest@example.invalid"
$GIT init -q >/dev/null 2>&1
mkbase 11 5
$GIT add -f scripts/guards/novac-corpus.baseline >/dev/null 2>&1
$GIT commit -q -m base >/dev/null 2>&1
if $GIT show HEAD:scripts/guards/novac-corpus.baseline >/dev/null 2>&1; then
    corpus_out 11 5 68000
    check "база == HEAD, прогон == база — зелёный" "$(run)" "0"

    # Опущена рукой, без строки: главный случай правила.
    mkbase 10 4; corpus_out 10 4 68000
    check "база опущена БЕЗ строки RATCHET-DOWN — красный" "$(run)" "1"
    has "$TMP/err" 'ОПУЩЕНА рукой' "красный назван (опущена рукой)"
    has "$TMP/err" 'RATCHET-DOWN' "красный показывает, как объявляют законно"

    # ЦЕНТРАЛЬНЫЙ случай: строка есть, но про ДРУГОЙ переход. Маркер не должен
    # работать наперёд, иначе одна строка разрешает все будущие откаты.
    printf 'contract-match 10\nbehavior-match 4\n# RATCHET-DOWN contract-match 9 -> 8 (чужой переход)\n' > "$BASE"
    check "строка RATCHET-DOWN про ДРУГИЕ числа — красный" "$(run)" "1"

    # Объявлен именно этот переход — законно, и страж говорит это вслух.
    printf 'contract-match 10\nbehavior-match 4\n# RATCHET-DOWN contract-match 11 -> 10 (тот самый)\n# RATCHET-DOWN behavior-match 5 -> 4 (тот самый)\n' > "$BASE"
    check "оба перехода объявлены — зелёный" "$(run)" "0"
    has "$TMP/out" 'откат объявлен' "законный откат назван строкой в выводе"
else
    bad "подложке не удалось завести git — случай отката не доказан"
fi

# Exercise the real behaviour phase with independent, deterministic fake
# compilers. A missing worker is a broken run, even on an allowed path.
cp "$ROOT/scripts/tools/novac-diff-corpus.sh" "$FIX/scripts/tools/" || exit 1
mkdir -p "$FIX/examples" "$FIX/novac/src" || exit 1
printf '%s\n' '# oracle-pin: 012345678' '# spec-point: 2026-08-14' '# spec-queue: 0' > "$FIX/novac/nova.toml"
printf 'fn main() {}\n' > "$FIX/examples/first.nv"
printf 'fn main() {}\n' > "$FIX/examples/second.nv"
printf 'fn other() {}\n' > "$FIX/examples/peer.nv"
cat > "$FIX/scripts/tools/novac-e1-smoke.sh" <<'SMOKE'
#!/bin/sh
case "$1" in
    --prepare)
        if [ "$MODE" = fallback ]; then exit 2; fi
        echo 'ключ оракула deadbeef'
        exit 0 ;;
    examples/first.nv|examples/second.nv)
        printf '%s\n' "$1" >> calls
        if [ "$MODE" = fallback ]; then
            [ -z "$NOVAC_SMOKE_ORACLE_KEY" ]
        else
            [ "$NOVAC_SMOKE_ORACLE_KEY" = deadbeef ] &&
                { [ "$MODE" != fail ] || [ "$1" != examples/first.nv ]; }
        fi ;;
    *) exit 1 ;;
esac
SMOKE
corpus_run() {
    : > "$FIX/calls"
    NOVAC="$BIN" NOVAC_POOL_JOBS="$1" MODE="$2" NOVAC_SMOKE_ORACLE_KEY='' \
        sh "$FIX/scripts/tools/novac-diff-corpus.sh" > "$TMP/real.out" 2>&1
}
printf 'examples/first.nv\nexamples/second.nv\n' > "$TMP/expected"
for jobs in 1 4; do
    if corpus_run "$jobs" normal &&
        grep -q 'contract-match=3 behavior-match=2 no-entry=1 behavior-allowed=0' "$TMP/real.out" &&
        sort "$FIX/calls" | cmp -s - "$TMP/expected"; then
        ok "вызваны оба примера ровно по одному разу, peer только проверен ($jobs)"
    else
        bad "состав примеров или счётчики ($jobs)"
    fi
done
corpus_run 4 fallback && ok "ошибка подготовки возвращает последовательный прогон" || bad "ошибка подготовки"
if corpus_run 4 fail; then bad "пропущено расхождение"; else has "$TMP/real.out" 'ПОВЕДЕНИЕ РАЗОШЛОСЬ: examples/first.nv' 'расхождение названо'; fi
printf 'examples/first.nv\n' > "$FIX/novac/divergences.allow"
if corpus_run 4 fail; then
    has "$TMP/real.out" 'behavior-match=1 no-entry=1 behavior-allowed=1' 'allow посчитан отдельно'
else
    bad "отказ по разрешённому расхождению"
fi
printf '\nnovac_pool() { :; }\n' >> "$FIX/scripts/guards/lib/novac.sh"
if corpus_run 4 normal; then bad "не замечен отсутствующий ответ"; else has "$TMP/real.out" 'missing or invalid smoke result' 'потеря результата не покрывается allow'; fi

echo "итог: $PASS ok, $FAIL FAIL"
if [ "$FAIL" -eq 0 ]; then
    echo "test-check-novac-differential-corpus ok: $PASS/$PASS"
    exit 0
fi
exit 1
