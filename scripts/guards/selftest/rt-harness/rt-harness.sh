#!/usr/bin/env bash
# scripts/guards/selftest/rt-harness/rt-harness.sh — прогон двух C-гармесов
# рантайма: слово ожидания OS-потока (sync.h) и обход регионов стека на
# Darwin (fiber_arena.c). Носители того, что статические стражи судить не
# могут: время, CPU, пробуждение. Форма — как у самотестов соседей
# (`итог: N ok, M FAIL`, выход 1 при M > 0); в цикл гейта НЕ включён и
# запускается отдельно от автоматического цикла test-*.sh.
#
# Что собирается и гонится (Linux, gcc; тяжёлого нет -- два маленьких TU):
#   wait  native  — sync.h дерева (Linux: futex);
#   wait  poll    — копия runtime, селектор NOVA_OS_WAIT_NATIVE принудительно
#                   на рукаве poll (то, что берёт Darwin);
#   wait  hot     — та же копия, но poll без сна (мутация: горячий цикл);
#   span          — три функции обхода, ВЫРЕЗАННЫЕ из fiber_arena.c во время
#                   прогона (копии кода порта здесь нет), с таблицей entry
#                   вместо mach_vm_region.
# Ожидания:
#   native: FAIL ровно {T3} — известный дефект «EINTR трактован как
#           таймаут» в _nova_thread_wait_wait (реестр 221.1, №2404), не
#           регрессия; всё остальное PASS;
#   poll:   FAIL пусто;
#   hot:    FAIL содержит T5 (заблокированный поток сжёг hold целиком);
#   span:   FAIL пусто.
#
# Запуск: scripts/guards/selftest/rt-harness/rt-harness.sh [корень репо]
# Слот nova-heavy-slot — по общему правилу для всякой сборки и прогона.
set -u
export LC_ALL=C
ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)}"
ROOT="$(cd "$ROOT" 2>/dev/null && pwd || printf '%s' "$ROOT")"
HERE="$ROOT/scripts/guards/selftest/rt-harness"
PY="${PYTHON:-python3}"
CC="${CC:-gcc}"
RT="$ROOT/compiler-codegen/nova_rt"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); echo "  ok   $1"; }
bad() { FAIL=$((FAIL+1)); echo "  FAIL $1" >&2; }
check(){ if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (ждал '$3', получил '$2')"; fi; }

command -v "$CC" >/dev/null 2>&1 || { echo "rt-harness: СЛОМАН — нет компилятора '$CC'" >&2; exit 2; }
[ -f "$RT/sync.h" ] && [ -f "$RT/fiber_arena.c" ] || { echo "rt-harness: СЛОМАН — нет runtime в $RT" >&2; exit 2; }

echo "== слово ожидания (sync.h) =="
# копии runtime: poll -- селектор принудительно мимо futex; hot -- он же без сна
for v in poll hot; do
  mkdir -p "$TMP/$v/nova_rt" || exit 2
done
"$PY" - "$RT/sync.h" "$TMP/poll/nova_rt/sync.h" "$TMP/hot/nova_rt/sync.h" <<'PYX'
import sys
from pathlib import Path
src, poll, p = sys.argv[1:]
t = Path(src).read_text(encoding="utf-8")
selector = "#elif defined(__linux__) && defined(SYS_futex)"
if t.count(selector) != 1:
    sys.exit("sync.h changed: cannot force the poll branch")
t = t.replace(selector, "#elif 0 /* force poll */")
Path(poll).write_text(t, encoding="utf-8")
old = "        while (nanosleep(&tick, &tick) != 0 && errno == EINTR &&"
assert t.count(old) == 1, "the poll arm of sync.h changed -- update the hot mutation"
open(p, "w", encoding="utf-8").write(t.replace(old, "        while (0 && nanosleep(&tick, &tick) != 0 && errno == EINTR &&"))
PYX
[ $? -eq 0 ] || { echo "rt-harness: СЛОМАН — мутация hot не наложилась" >&2; exit 2; }

expected_fail() {  # $1 = вариант, $2 = файл результата -> список FAIL-строк сверх ожидания
  case "$1" in
    native) grep -E '^FAIL ' "$2" | grep -v '^FAIL T3 ' ;;
    poll)   grep -E '^FAIL ' "$2" ;;
    hot)    grep -E '^FAIL ' "$2" | sed 's/^FAIL \(T[0-9]*\) .*/\1/' ;;
  esac
}
for v in native poll hot; do
  inc="$RT"; [ "$v" != native ] && inc="$TMP/$v/nova_rt"
  bin="$TMP/wait-$v"
  # -iquote: <string.h> и <time.h> каталога runtime не должны заслонять libc
  "$CC" -O2 -std=gnu11 -DNOVA_RT_NO_TEST_DOORS=1 -iquote"$inc" -iquote"$RT" -o "$bin" "$HERE/rt_wait_harness.c" -lpthread 2>"$TMP/cc-$v.err"
  if [ $? -ne 0 ]; then bad "wait/$v собирается"; sed -n 1,6p "$TMP/cc-$v.err" >&2; continue; fi
  "$bin" > "$TMP/wait-$v.out" 2>&1
  rc=$?
  mode=0
  [ "$v" = native ] && mode=1
  grep -q "^mode: NOVA_OS_WAIT_NATIVE=$mode " "$TMP/wait-$v.out" || { bad "wait/$v: wrong backend"; continue; }
  if [ "$v" = hot ] && grep -q '^FAIL T6 ' "$TMP/wait-$v.out"; then
    # The same mutation also removes the park mutex's sleep.
    expected="HARNESS FAIL: PASS 5 FAIL 2"; want=1
  elif [ "$v" = poll ]; then
    expected="HARNESS ok: PASS 7 FAIL 0"; want=0
  else
    expected="HARNESS FAIL: PASS 6 FAIL 1"; want=1
  fi
  if [ "$rc" -ne "$want" ] || ! grep -Fxq "$expected" "$TMP/wait-$v.out"; then
    bad "wait/$v: incomplete or unexpected result (exit $rc)"
    cat "$TMP/wait-$v.out" >&2
    continue
  fi
  echo "  [$v] $(head -1 "$TMP/wait-$v.out")"
  case "$v" in
    native) [ -z "$(expected_fail native "$TMP/wait-$v.out")" ] && grep -q '^FAIL T3 ' "$TMP/wait-$v.out"; n=$?; check "wait/native: всё PASS, кроме известного T3 (EINTR = таймаут)" "$n" "0" ;;
    poll)   [ -z "$(expected_fail poll "$TMP/wait-$v.out")" ]; check "wait/poll (ветка Darwin): ни одного FAIL" "$?" "0" ;;
    hot)    grep -q '^FAIL T5 ' "$TMP/wait-$v.out" && [ -z "$(expected_fail hot "$TMP/wait-$v.out" | grep -Ev '^T[56]$')" ]; check "wait/hot (poll без сна): T5 красный — заблокированный поток сжёг hold" "$?" "0" ;;
  esac
done

echo "== обход регионов (fiber_arena.c, mach_vm_region = таблица) =="
"$PY" - "$RT/fiber_arena.c" "$TMP/span_extracted.inc" <<'PYX'
import sys
src = open(sys.argv[1], "rb").read().decode("utf-8", "surrogateescape").split("\n")
a = next(i for i, l in enumerate(src) if l.startswith("static bool _nova_darwin_region_at"))
b = next(i for i, l in enumerate(src) if "The roots of a stack were not found" in l)
while src[b - 1].strip() == "":
    b -= 1
assert src[b - 1] == "}", src[b - 1]
open(sys.argv[2], "w").write("\n".join(src[a:b]))
PYX
[ $? -eq 0 ] || { echo "rt-harness: СЛОМАН — функции обхода не найдены в fiber_arena.c (порт Darwin)" >&2; exit 2; }
"$CC" -O1 -std=gnu11 -I"$TMP" -I"$HERE" -o "$TMP/span" "$HERE/rt_span_harness.c" 2>"$TMP/cc-span.err"
if [ $? -eq 0 ]; then
  "$TMP/span" > "$TMP/span.out" 2>&1; rc=$?
  sed -n '1,/^SPAN HARNESS/p' "$TMP/span.out" | sed 's/^/  /'
  grep -Fxq "SPAN HARNESS: PASS 12 FAIL 0" "$TMP/span.out" || rc=1
  check "span: 12/12 (guard, split, дыра, границы, переполнение, stale, лимит)" "$rc" "0"
else
  bad "span собирается"; sed -n 1,6p "$TMP/cc-span.err" >&2
fi

echo "итог: $PASS ok, $FAIL FAIL"
[ "$FAIL" -eq 0 ] || exit 1
