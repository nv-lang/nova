#!/usr/bin/env bash
# Самотест check-rt-wait-portability.py — обе стороны, на фикстурном корне.
set -u
export LC_ALL=C
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
G="$ROOT/scripts/guards/check-rt-wait-portability.py"
PY="${PYTHON:-python3}"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); echo "  ok   $1"; }
bad() { FAIL=$((FAIL+1)); echo "  FAIL $1" >&2; }
check(){ if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (ждал '$3', получил '$2')"; fi; }

SEL='#define NOVA_OS_WAIT_NATIVE_LINUX   1
#define NOVA_OS_WAIT_NATIVE_WINDOWS 2
#define NOVA_OS_WAIT_NATIVE_POLL    0
#if defined(_WIN32)
  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_WINDOWS
#elif defined(__linux__) && defined(SYS_futex)
  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_LINUX
#else
  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_POLL
#endif
'
# фикстурный корень: $1 = имя, stdin = sync.h
# фикстурный корень: $1 = имя, stdin = sync.h; рукав поллинга добавляется сам
# (пункт D судит его, и «хороший» корень обязан его иметь)
ARM='
#define NOVA_OS_WAIT_POLL_STEP_NS 50000LL
static inline int64_t _nova_wait_clock_ns(void) { struct timespec now; clock_gettime(CLOCK_MONOTONIC, &now); return (int64_t)now.tv_sec * 1000000000LL + now.tv_nsec; }
static inline bool _nova_os_wait(const int32_t* addr, int32_t expected, const struct timespec* rel) {
#if NOVA_OS_WAIT_NATIVE == NOVA_OS_WAIT_NATIVE_LINUX
    (void)addr; (void)expected; (void)rel; return true;
#else  /* the poll: one step at a time */
    int64_t deadline_ns = _nova_wait_clock_ns();
    for (;;) {
        int64_t left_ns = deadline_ns - _nova_wait_clock_ns();
        if (left_ns <= 0) return false;
        struct timespec tick = { 0, (long)(NOVA_OS_WAIT_POLL_STEP_NS % 1000000000LL) };
        while (nanosleep(&tick, &tick) != 0 && tick.tv_nsec > 0) {}
    }
#endif
}
'
fx() { D="$TMP/$1/compiler-codegen/nova_rt"; mkdir -p "$D"; cat > "$D/sync.h"; printf '%s' "$ARM" >> "$D/sync.h"; echo "$D"; }
run() { "$PY" -I "$G" "$TMP/$1" 2>&1; echo "rc=$?"; }

echo "== проходит =="
{ printf '#include <time.h>\n%s' "$SEL"; printf '\nstatic void f(void) { nanosleep(0, 0); }\n'; } | fx good >/dev/null
check "публичный селектор, time.h выше — зелёный" "$(run good | tail -1)" "rc=0"

{ printf '#include <time.h>\n%s' "$SEL"; } | fx commented >/dev/null
printf '/* sys/ulock.h */\n// __ulock_wait(0)\n' > "$TMP/commented/compiler-codegen/nova_rt/other.h"
check "частный символ только в комментарии — зелёный" "$(run commented | tail -1)" "rc=0"

echo "== ловит =="
# ветка Darwin -> __ulock с частным заголовком
{ printf '#include <time.h>\n#define NOVA_OS_WAIT_NATIVE_DARWIN 3\n'
  printf '%s' "$SEL" | sed 's/^#elif defined(__linux__)/#elif defined(__APPLE__)\n  #include <sys\/ulock.h>\n  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_DARWIN\n&/'
  printf '\nstatic void f(void) { nanosleep(0, 0); }\n'; } | fx darwin-ulock >/dev/null
check "ветка Darwin -> __ulock (частный SDK) — красный" "$(run darwin-ulock | tail -1)" "rc=1"
run darwin-ulock | grep -q 'A: .*sys/ulock.h'; check "  назван частный заголовок" "$?" "0"

# ветка Darwin -> свой механизм, БЕЗ частного заголовка: красный только по выбору
{ printf '#include <time.h>\n#define NOVA_OS_WAIT_NATIVE_DARWIN 3\n'
  printf '%s' "$SEL" | sed 's/^#elif defined(__linux__)/#elif defined(__APPLE__)\n  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_DARWIN\n&/'
  printf '\nstatic void f(void) { nanosleep(0, 0); }\n'; } | fx darwin-native >/dev/null
check "ветка Darwin -> свой механизм без частного заголовка — красный по выбору" \
      "$(run darwin-native | tail -1)" "rc=1"
run darwin-native | grep -q 'B: Darwin: NOVA_OS_WAIT_NATIVE = NOVA_OS_WAIT_NATIVE_DARWIN, должно NOVA_OS_WAIT_NATIVE_POLL'
check "  названо именно расхождение выбора" "$?" "0"

# nanosleep без <time.h>
{ printf '%s' "$SEL"; printf '\nstatic void f(void) { nanosleep(0, 0); }\n'; } | fx no-time >/dev/null
check "nanosleep без #include <time.h> — красный" "$(run no-time | tail -1)" "rc=1"

# nanosleep выше <time.h>
{ printf 'static void f(void) { nanosleep(0, 0); }\n#include <time.h>\n%s' "$SEL"; } | fx time-late >/dev/null
check "nanosleep выше #include <time.h> — красный" "$(run time-late | tail -1)" "rc=1"

# <time.h> только в Linux-ветке: на Apple вызов жив, включения нет (класс bench.h)
{ printf '#if defined(_WIN32)\n#  include <windows.h>\n#elif defined(__APPLE__)\n#  include <mach/mach_time.h>\n#elif defined(__linux__) || defined(__unix__)\n#  include <time.h>\n#endif\n%s' "$SEL"
  printf '\nstatic void g(void) { nanosleep(0, 0); }\n'; } | fx apple-arm >/dev/null
check "<time.h> только в Linux-ветке, nanosleep жив и на Apple — красный" "$(run apple-arm | tail -1)" "rc=1"
run apple-arm | grep -q 'C: .*sync.h:[0-9]* \[Darwin\]'
check "  названа платформа Darwin" "$?" "0"

# шаг поллинга своим литералом (50 мкс спим, 50 мс списывали): копия sync.h
mkdir -p "$TMP/literal-step/compiler-codegen/nova_rt" "$TMP/no-sleep/compiler-codegen/nova_rt"
sed 's/int64_t step_ns = NOVA_OS_WAIT_POLL_STEP_NS;/int64_t step_ns = 50000000LL;/' \
    "$ROOT/compiler-codegen/nova_rt/sync.h" > "$TMP/literal-step/compiler-codegen/nova_rt/sync.h"
check "шаг поллинга литералом вместо константы — красный" "$(run literal-step | tail -1)" "rc=1"
run literal-step | grep -q 'D: .*NOVA_OS_WAIT_POLL_STEP_NS'
check "  назван пункт D" "$?" "0"

# дедлайн списыванием шагов вместо часов
mkdir -p "$TMP/charged-step/compiler-codegen/nova_rt"
sed 's/left_ns = deadline_ns - _nova_wait_clock_ns();/left_ns -= NOVA_OS_WAIT_POLL_STEP_NS;/' \
    "$ROOT/compiler-codegen/nova_rt/sync.h" > "$TMP/charged-step/compiler-codegen/nova_rt/sync.h"
check "дедлайн поллинга списыванием шагов, а не по часам — красный" "$(run charged-step | tail -1)" "rc=1"

# рукав поллинга без сна -- горячий цикл
sed 's/nanosleep(&tick, &tick)/(void)\&tick/' \
    "$ROOT/compiler-codegen/nova_rt/sync.h" > "$TMP/no-sleep/compiler-codegen/nova_rt/sync.h"
check "рукав поллинга без nanosleep — красный" "$(run no-sleep | tail -1)" "rc=1"

# условие, которого оценщик не читает, — красный, не молчит
{ printf '#include <time.h>\n%s' "$SEL" | sed 's/defined(SYS_futex)/SYS_futex/'; } | fx bare >/dev/null
check "условие, которого оценщик не читает, — красный, не молчит" "$(run bare | tail -1)" "rc=1"

mkdir -p "$TMP/no-selector/compiler-codegen/nova_rt"
check "нет sync.h — страж сломан" "$(run no-selector | tail -1)" "rc=2"

echo "== настоящее дерево =="
"$PY" -I "$G" "$ROOT" >/dev/null 2>&1
check "sync.h проекта выбирает публичный механизм" "$?" "0"

echo "итог: $PASS ok, $FAIL FAIL"
[ "$FAIL" -eq 0 ] || exit 1
