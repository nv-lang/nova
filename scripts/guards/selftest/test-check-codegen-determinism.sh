#!/usr/bin/env bash
# test-check-codegen-determinism.sh -- САМОТЕСТ стража `check-codegen-determinism.sh`.
#
# Почему обязателен: правило владельца 2026-07-27, docs/plans/231-bug-cycle-exit.md
# §4в (страж без самотеста — доверие на слово). Найден check-guard-wiring
# 2026-12-11: у стража была шапка в четыре строки и никакого теста.
#
# Компилятор не строится и не запускается: страж судит СРАВНЕНИЕ двух прогонов
# сборки, и вместо `nova build` подставляется заглушка (NOVA_BIN), которая
# пишет в кэш тот C, который скажет тест. Заглушка -- не подделка вывода
# стража: страж реально гоняет её два раза, реально разносит кэш по сторонам
# и реально сравнивает файлы. Проверяются ПЯТЬ свойств:
#   1. Два прогона дают одинаковый C -- код 0, и вердикт называет фикстуру.
#   2. Второй прогон дал другой C -- код 1, FAIL называет предмет (ЛОВИТ).
#   3. Сборка не завершилась -- код 2 «вердикта нет», а НЕ 0: то, что не
#      сравнилось, не может читаться как «одинаково» (Г16, Г19).
#   4. Сборка завершилась, но C не дала -- код 2: пустое сравнение не зелёное.
#   5. Путь вне examples/ -- код 2: страж не выходит за названный ему периметр.
#
# Счётчик прогонов -- ФАЙЛ, который перед каждым случаем УДАЛЯЕТСЯ, а не
# обнуляется: пустой существующий файл для заглушки значит «прогон уже был», и
# первая редакция теста по этой причине гоняла случай 2 с двумя «вторыми»
# прогонами -- они совпадали, и ЛОВЛЯ выходила провалом (Г10: случай кодирует
# замер, а не то, что автор предполагал).
#
# Запуск: scripts/guards/selftest/test-check-codegen-determinism.sh
# Выход: 0 — страж исправен, 1 — страж сломан (печатает, какое свойство упало).

set -uo pipefail
export LC_ALL=C

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
GUARD="$REPO_ROOT/scripts/guards/check-codegen-determinism.sh"

FAILED=0
CASES=0
ok()  { CASES=$((CASES+1)); echo "  ok: $1"; }
bad() { CASES=$((CASES+1)); echo "  ПРОВАЛ: $1" >&2; FAILED=1; }

echo "== селфтест check-codegen-determinism =="

tmp="$(mktemp -d "${TMPDIR:-/tmp}/test-cd.XXXXXXXX")"
trap 'rm -rf -- "$tmp"' EXIT

# Заглушка nova: `nova build <фикстура> ...`. Режим — в NOVA_STUB_MODE, счётчик
# прогонов — в файле NOVA_STUB_STATE (TMPDIR страж подменяет своим scratch).
cat > "$tmp/nova" <<'STUB'
#!/usr/bin/env bash
mode=${NOVA_STUB_MODE:-same}
seen=0
[ -f "${NOVA_STUB_STATE:-/nonexistent}" ] && seen=1
printf 'x\n' > "${NOVA_STUB_STATE:?}"
case "$mode" in
    fail2) [ "$seen" -eq 1 ] && { echo "stub nova: build failed" >&2; exit 1; } ;;
esac
[ "$mode" = noc ] && exit 0
body='int main(void) { return 0; }'
if [ "$mode" = differ ] && [ "$seen" -eq 1 ]; then body='int main(void) { return 1; }'; fi
mkdir -p target/.nova-cache && printf '%s\n' "$body" > target/.nova-cache/program.c
STUB
chmod +x "$tmp/nova"
FIXTURE=examples/basics/records.nv

run() { # $1 режим заглушки, остальные -- аргументы стража; вывод в $out, код в $rc
    local mode=$1; shift
    rm -f -- "$tmp/state"
    out=$(cd "$REPO_ROOT" && NOVA_BIN="$tmp/nova" NOVA_STUB_MODE="$mode" NOVA_STUB_STATE="$tmp/state" \
        bash "$GUARD" "$@" 2>&1); rc=$?
}

# ── 1. Одинаковый C: зелёное с названной фикстурой ─────────────────────────
run same "$FIXTURE"
if [ "$rc" -eq 0 ] && echo "$out" | grep -q "ok: $FIXTURE produced byte-identical C"; then
    ok "два прогона с одним C — код 0, вердикт называет фикстуру"
else
    bad "одинаковый C не принят (код $rc): $out"
fi

# ── 2. Второй прогон дал другой C ──────────────────────────────────────────
run differ "$FIXTURE"
if [ "$rc" -eq 1 ] && echo "$out" | grep -q "FAIL: generated C differs for $FIXTURE" \
   && ! echo "$out" | grep -q "^ok:"; then
    ok "разный C — код 1, FAIL называет фикстуру, ok не напечатан"
else
    bad "разный C не пойман (код $rc): $out"
fi

# ── 3. Сборка не завершилась: вердикта нет, и это не зелёное ───────────────
run fail2 "$FIXTURE"
if [ "$rc" -eq 2 ] && echo "$out" | grep -q "no verdict" \
   && ! echo "$out" | grep -q "byte-identical"; then
    ok "сборка упала — код 2 «вердикта нет», не 0 и не «одинаково»"
else
    bad "упавшая сборка прочитана как результат (код $rc): $out"
fi

# ── 4. C не получен: пустое сравнение не зелёное ────────────────────────────
run noc "$FIXTURE"
if [ "$rc" -eq 2 ] && echo "$out" | grep -q "no verdict: expected one nonempty cached C file"; then
    ok "сборка без C — код 2 «вердикта нет», причина названа"
else
    bad "отсутствие C принято за совпадение (код $rc): $out"
fi

# ── 5. Путь вне examples/ отвергнут до сборки ──────────────────────────────
run same std/src/lib.nv
if [ "$rc" -eq 2 ] && echo "$out" | grep -q "expected a repo-relative examples/\*.nv path"; then
    ok "путь вне examples/ — код 2 с причиной"
else
    bad "путь вне examples/ принят (код $rc): $out"
fi

if [ "$FAILED" -eq 0 ]; then
    echo "селфтест check-codegen-determinism: $CASES/$CASES ok"
    exit 0
fi
echo "селфтест check-codegen-determinism: ЕСТЬ ПРОВАЛЫ" >&2
exit 1
