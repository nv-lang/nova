#!/usr/bin/env bash
# Самотест check-rt-darwin-api.py — обе стороны, на фикстурном корне.
set -u
export LC_ALL=C
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
G="$ROOT/scripts/guards/check-rt-darwin-api.py"
PY="${PYTHON:-python3}"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); echo "  ok   $1"; }
bad() { FAIL=$((FAIL+1)); echo "  FAIL $1" >&2; }
check(){ if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (ждал '$3', получил '$2')"; fi; }
# фикстурный корень: $1 = имя, stdin = fiber_arena.c
fx() { D="$TMP/$1/compiler-codegen/nova_rt"; mkdir -p "$D"; cat > "$D/fiber_arena.c"; }
run() { "$PY" -I -X utf8 "$G" "$TMP/$1" 2>&1; echo "rc=$?"; }

PORT='static bool _nova_darwin_region_at(uintptr_t a, uintptr_t* lo, uintptr_t* hi, bool* r) {
#if defined(__APPLE__)
  mach_vm_region(0, 0, 0, 0, 0, 0, 0);
#endif
  return 0;
}
static bool _nova_darwin_stack_span(uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t* lo, uintptr_t* hi) {
#if defined(__APPLE__)
  return _nova_darwin_region_at(c, lo, hi, 0);
#endif
}
static void _nova_push_main_stack_vma(void) {
#if defined(__APPLE__)
  uintptr_t l = 0, h = 0; _nova_darwin_stack_span(0, 0, 0, &l, &h);
#endif
}
static void _nova_gc_push_other_roots(void) {
#if defined(__APPLE__)
  uintptr_t l = 0, h = 0; _nova_darwin_stack_span(0, 0, 0, &l, &h);
#endif
}
void nova_fiber_arena_register_native_stack(void) {
#if defined(__APPLE__)
  char* t = (char*)pthread_get_stackaddr_np(pthread_self()); (void)t;
#endif
}
void nova_fiber_arena_init(void) {
#if defined(__APPLE__)
  if (pthread_main_np()) { }
#endif
}
'
echo "== проходит =="
{ printf '/* pthread_getattr_np in a comment, /proc/self/maps too */\n'
  printf '#if defined(__linux__)\nvoid f(void) { pthread_attr_t a; pthread_getattr_np(pthread_self(), &a); int fd = open("/proc/self/maps", 0); }\n#endif\n'
  printf '#if defined(_WIN32) || defined(__linux__)\n#include <sys/epoll.h>\n#endif\n%s' "$PORT"; } | fx good >/dev/null
check "Linux-only под __linux__, порт на месте — зелёный" "$(run good | tail -1)" "rc=0"

echo "== ловит =="
{ printf '#if defined(__linux__) || defined(__APPLE__)\nvoid f(void) { pthread_attr_t a; pthread_getattr_np(pthread_self(), &a); }\n#endif\n%s' "$PORT"; } | fx unguarded >/dev/null

{ printf 'void f(void) { nova_gc_push_registered_roots(); }\n%s' "$PORT"; } | fx linuxroots >/dev/null
check "Linux-only root registry on Darwin" "$(run linuxroots | grep -c 'A/B: .*nova_gc_push_registered_roots')" "1"
check "pthread_getattr_np в ветке, активной на Darwin — красный" "$(run unguarded | tail -1)" "rc=1"
check "  названы файл и вызов" "$(run unguarded | grep -c 'A/B: .*fiber_arena.c:[0-9]*: pthread_getattr_np')" "1"

{ printf '#if !defined(_WIN32)\nvoid f(void) { int tid = (int)syscall(SYS_gettid); (void)tid; }\n#endif\n%s' "$PORT"; } | fx notwin >/dev/null
check "SYS_gettid под «не Windows» (истинно на Darwin) — красный" "$(run notwin | tail -1)" "rc=1"

{ printf '#if defined(POSIX_UNKNOWN_TO_GUARD)\nvoid f(void) { int fd = open("/proc/self/maps", 0); (void)fd; }\n#endif\n%s' "$PORT"; } | fx unknown >/dev/null
check "Linux-only под неизвестным стражу макросом — красный, не молчит" "$(run unknown | tail -1)" "rc=1"

{ printf '#if defined(__linux__)\nvoid f(void) { }\n#endif\n'; } | fx noport >/dev/null
check "порт Darwin на месте не стоит (нет mach_vm_region/pthread_*_np) — красный" "$(run noport | tail -1)" "rc=1"
check "  названы все шесть вызовов" "$(run noport | grep -c 'C: ')" "6"

# мутации порта на копии настоящего файла
mkdir -p "$TMP/nomain/compiler-codegen/nova_rt" "$TMP/stdio/compiler-codegen/nova_rt"
cp "$ROOT/compiler-codegen/nova_rt/fiber_arena.c" "$TMP/nomain-patch.c"
"$PY" - "$TMP/nomain-patch.c" <<'PYX'
import sys
p = sys.argv[1]; t = open(p, "rb").read().decode("utf-8", "surrogateescape")
i = t.index("static void _nova_push_main_stack_vma(void) {")
j = t.index("\n}", i)
body = t[i:j]
assert "_nova_darwin_stack_span(" in body
body = body.replace("_nova_darwin_stack_span(", "(0 && _nova_darwin_stack_span_never(")
open(p, "wb").write((t[:i] + body + t[j:]).encode("utf-8", "surrogateescape"))
PYX
cp "$TMP/nomain-patch.c" "$TMP/nomain/compiler-codegen/nova_rt/fiber_arena.c"
check "обход убран из толкания стека main — красный" "$(run nomain | tail -1)" "rc=1"
check "  названа функция" "$(run nomain | grep -c 'C: .*_nova_push_main_stack_vma.*_nova_darwin_stack_span')" "1"

"$PY" - "$ROOT/compiler-codegen/nova_rt/fiber_arena.c" "$TMP/stdio/compiler-codegen/nova_rt/fiber_arena.c" <<'PYX'
import sys
t = open(sys.argv[1], "rb").read().decode("utf-8", "surrogateescape")
i = t.index("static void _nova_gc_push_other_roots(void) {")
j = t.index("\n}", i)
body = t[i:j].replace("_nova_darwin_roots_fail(\"thread stack: bounds hold no readable span\");",
                      'fprintf(stderr, "mut\n"); _nova_darwin_roots_fail("thread stack: bounds hold no readable span");')
assert body != t[i:j]
open(sys.argv[2], "wb").write((t[:i] + body + t[j:]).encode("utf-8", "surrogateescape"))
PYX
check "fprintf на пути отказа в колбэке GC — красный" "$(run stdio | tail -1)" "rc=1"

# мутация: узел, не купленный из-за нехватки памяти, глотается молча
mkdir -p "$TMP/oom/compiler-codegen/nova_rt"
"$PY" - "$ROOT/compiler-codegen/nova_rt/fiber_arena.c" "$TMP/oom/compiler-codegen/nova_rt/fiber_arena.c" <<'PYX'
import sys
t = open(sys.argv[1], "rb").read().decode("utf-8", "surrogateescape")
i = t.index("void nova_fiber_arena_register_native_stack(void) {")
j = t.index("\n}", i)
body = t[i:j]
k = body.index("if (!nd) {")
body = body[:k] + "if (!nd) return; }" + body[body.index("\n", body.index('_nova_darwin_roots_fail("out of memory', k)) + 1:]
open(sys.argv[2], "wb").write((t[:i] + body + t[j:]).encode("utf-8", "surrogateescape"))
PYX
check "поток без узла стека молча (OOM) — красный" "$(run oom | tail -1)" "rc=1"
check "  названо место" "$(run oom | grep -c 'C: .*register_native_stack\|C: .*: поток остался без узла')" "1"

mkdir -p "$TMP/no-file/compiler-codegen/nova_rt"
check "нет fiber_arena.c — страж сломан" "$(run no-file | tail -1)" "rc=2"

echo "== настоящее дерево =="
"$PY" -I -X utf8 "$G" "$ROOT" >/dev/null 2>&1
check "nova_rt проекта: Linux-only только вне Darwin" "$?" "0"

echo "итог: $PASS ok, $FAIL FAIL"
[ "$FAIL" -eq 0 ] || exit 1
