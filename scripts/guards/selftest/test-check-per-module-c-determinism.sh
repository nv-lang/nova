#!/usr/bin/env bash
# test-check-per-module-c-determinism.sh -- САМОТЕСТ стража
# `check-per-module-c-determinism.sh`.
#
# Почему обязателен: правило владельца 2026-07-27, docs/plans/231-bug-cycle-exit.md
# §4в (страж без самотеста — доверие на слово). Найден check-guard-wiring
# 2026-12-11: у стража было две строки шапки и никакого теста.
#
# Компилятор не строится и не запускается: первый аргумент стража -- путь к
# бинарю, и туда подставляется заглушка, которая кладёт в TMPDIR прогона те
# module-*.c и общий заголовок, которые скажет тест. Страж реально гоняет её
# дважды, реально собирает артефакты и реально их сравнивает. Проверяются
# ШЕСТЬ свойств:
#   1. Два прогона дают одинаковые модули и заголовок -- код 0.
#   2. Во втором прогоне один модуль другой -- код 1, FAIL называет предмет
#      (ЛОВИТ). До 2026-12-11 этот исход заканчивался кодом 1 без единого
#      слова от стража: читатель видел только вывод diff.
#   3. Прогон дал один модуль вместо нескольких -- код 1 с причиной: сравнивать
#      нечего, и страж обязан сказать это, а не сравнить пустое.
#   4. Общего заголовка нет -- код 1 с той же причиной.
#   5. Сборка не завершилась -- код 2 «вердикта нет» с причиной. До 2026-12-11
#      страж под `set -e` умирал молча: код 1 и пустой вывод, то есть читатель
#      шёл искать недетерминизм, которого никто не устанавливал (Г9). Найдено
#      этим самотестом: первая редакция заглушки выходила с кодом 1 в режиме
#      «нет заголовка» -- и страж не сказал об этом ни слова.
#
#   6. Бинаря нет -- код 2 «вердикта нет» с причиной. Тот же класс без
#      запуска сборки: страж выходил с кодом 1 и единственной строкой от
#      realpath.
#
# Счётчик прогонов -- ФАЙЛ, который перед каждым случаем УДАЛЯЕТСЯ, а не
# обнуляется: пустой существующий файл значит «прогон уже был», и тогда оба
# прогона случая 2 одинаковы (Г10).
#
# Запуск: scripts/guards/selftest/test-check-per-module-c-determinism.sh
# Выход: 0 — страж исправен, 1 — страж сломан (печатает, какое свойство упало).

set -uo pipefail
export LC_ALL=C

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
GUARD="$REPO_ROOT/scripts/guards/check-per-module-c-determinism.sh"

FAILED=0
CASES=0
ok()  { CASES=$((CASES+1)); echo "  ok: $1"; }
bad() { CASES=$((CASES+1)); echo "  ПРОВАЛ: $1" >&2; FAILED=1; }

echo "== селфтест check-per-module-c-determinism =="

tmp="$(mktemp -d "${TMPDIR:-/tmp}/test-pmcd.XXXXXXXX")"
trap 'rm -rf -- "$tmp"' EXIT

# Заглушка nova: `nova build <источник> ...`. Режим — в NOVA_STUB_MODE, счётчик
# прогонов — в файле NOVA_STUB_STATE (TMPDIR страж подменяет каталогом прогона).
cat > "$tmp/nova" <<'STUB'
#!/usr/bin/env bash
mode=${NOVA_STUB_MODE:-same}
seen=0
[ -f "${NOVA_STUB_STATE:-/nonexistent}" ] && seen=1
printf 'x\n' > "${NOVA_STUB_STATE:?}"
dir=${TMPDIR:?}
b='int b(void) { return 0; }'
if [ "$mode" = differ ] && [ "$seen" -eq 1 ]; then b='int b(void) { return 1; }'; fi
printf 'int a(void) { return 0; }\n' > "$dir/module-a.c"
[ "$mode" != onemodule ] && printf '%s\n' "$b" > "$dir/module-b.c"
[ "$mode" = noheader ] || printf 'int a(void);\n' > "$dir/prog_common.h"
[ "$mode" = crash ] && { echo "stub nova: build failed" >&2; exit 1; }
exit 0
STUB
chmod +x "$tmp/nova"
SOURCE=examples/basics/records.nv

run() { # $1 режим заглушки; вывод в $out, код в $rc
    rm -f -- "$tmp/state"
    out=$(cd "$REPO_ROOT" && NOVA_STUB_MODE="$1" NOVA_STUB_STATE="$tmp/state" \
        bash "$GUARD" "$tmp/nova" "$SOURCE" 2>&1); rc=$?
}

# ── 1. Одинаковые модули и заголовок ────────────────────────────────────────
run same
if [ "$rc" -eq 0 ] && echo "$out" | grep -q "check-per-module-c-determinism ok: per-module C output is byte-identical" \
   && echo "$out" | grep -q "2 module C files, 1 shared header"; then
    ok "два прогона с одними модулями — код 0, названо число сравнённых файлов"
else
    bad "одинаковые модули не приняты (код $rc): $out"
fi

# ── 2. Во втором прогоне один модуль другой ────────────────────────────────
run differ
if [ "$rc" -eq 1 ] && echo "$out" | grep -q "check-per-module-c-determinism FAIL: per-module C differs" \
   && ! echo "$out" | grep -q "determinism ok:"; then
    ok "разный модуль — код 1, FAIL называет предмет"
else
    bad "разный модуль не пойман (код $rc): $out"
fi

# ── 3. Один модуль: сравнивать нечего ──────────────────────────────────────
run onemodule
if [ "$rc" -eq 1 ] && echo "$out" | grep -q "Expected multiple module C files and one shared header"; then
    ok "один модуль вместо нескольких — код 1 с причиной"
else
    bad "один модуль принят или не назван (код $rc): $out"
fi

# ── 4. Нет общего заголовка ─────────────────────────────────────────────────
run noheader
if [ "$rc" -eq 1 ] && echo "$out" | grep -q "Expected multiple module C files and one shared header"; then
    ok "без общего заголовка — код 1 с причиной"
else
    bad "отсутствие заголовка принято или не названо (код $rc): $out"
fi

# ── 5. Сборка не завершилась: вердикта нет ─────────────────────────────────
run crash
if [ "$rc" -eq 2 ] && echo "$out" | grep -q "no verdict: nova build did not complete" \
   && ! echo "$out" | grep -q "determinism ok:"; then
    ok "упавшая сборка — код 2 «вердикта нет», не молчаливый код 1"
else
    bad "упавшая сборка не названа (код $rc): $out"
fi

# ── 6. Бинаря нет ──────────────────────────────────────────────────────────
out=$(cd "$REPO_ROOT" && bash "$GUARD" "$tmp/does-not-exist/nova" "$SOURCE" 2>&1); rc=$?
if [ "$rc" -eq 2 ] && echo "$out" | grep -q "no verdict: nova binary not found"; then
    ok "бинаря нет — код 2 «вердикта нет», причина названа"
else
    bad "отсутствие бинаря не названо (код $rc): $out"
fi

if [ "$FAILED" -eq 0 ]; then
    echo "селфтест check-per-module-c-determinism: $CASES/$CASES ok"
    exit 0
fi
echo "селфтест check-per-module-c-determinism: ЕСТЬ ПРОВАЛЫ" >&2
exit 1
