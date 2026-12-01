#!/bin/sh
# Самотест check-rt-no-uninitialized.sh (реестр 221.1 №2133). Доказывает
# ЧЕТЫРЕ стороны, и ни одна не смотрит на живое дерево: шов — аргумент
# корня, подложка своя.
#
# 1. единица без неинициализированных чтений -> зелено, вердикт назван;
# 2. ранний `goto out` мимо поздней инициализации (форма №2060) -> красно,
#    в тексте назван №2133 и НЕ названо «НЕТ ПРЕДУСЛОВИЯ»;
# 3. clang нет                          -> ПРОПУЩЕНО вслух, а не тихое зелёное;
# 4. заголовков libuv нет               -> красно как НЕТ ПРЕДУСЛОВИЯ, не как №2133.
#
# Случай 2 — главный: пока страж судит только «компилятор вообще
# разбирает файл», он зелёный и на дереве, которое вешает CI (№2133).
export LC_ALL=C
GD="$(cd "$(dirname "$0")/.." && pwd)"
G="$GD/check-rt-no-uninitialized.sh"
T="${TMPDIR:-/tmp}/rt-no-uninitialized-selftest.$$"
trap 'rm -rf "$T"' 0
fails=0
cases=0
ok()   { echo "  ok: $1"; }
bad()  { echo "  FAIL: $1" >&2; fails=$((fails+1)); }
skip() { echo "  ПРОПУСК: $1"; }

mk() {
    d="$T/$1"; mkdir -p "$d/compiler-codegen/nova_rt/libuv/include"
    # Предусловие стража — ФАЙЛ uv.h, а не каталог (тот же урок, что №1236 у
    # соседа: подложка без файла краснела на предусловии, а не на предмете).
    echo '/* stub: the units below include no libuv header */' > "$d/compiler-codegen/nova_rt/libuv/include/uv.h"
    echo "$d"
}

run() { bash "$G" "$1" > "$T/out" 2> "$T/err"; echo $?; }

# --- случай 1: чтение по пути, где значение присвоено ------------------------
cases=$((cases+1))
D=$(mk clean)
cat > "$D/compiler-codegen/nova_rt/door.c" <<'EOF'
int door(int v) {
    int r;
    int m = v + 1;
    if (v < 0) { r = -1; goto out; }
    r = m;
out:
    return r + m;
}
EOF
rc=$(run "$D")
if grep -q "НЕ СУДИЛ" "$T/out"; then
    skip "случай 1: clang на машине нет — судить нечем (это проверяет случай 3)"
elif [ "$rc" -eq 0 ]; then
    grep -q " ok: " "$T/out" && ok "единица без неинициализированных чтений — зелено, вердикт назван" \
        || bad "вышел с нулём, но вердикт не назван словом ok"
else
    bad "чистая единица покраснела: $(cat "$T/err")"
fi

# --- случай 2: ГЛАВНЫЙ — ранний goto out мимо инициализации (форма №2060) ----
cases=$((cases+1))
D=$(mk broken)
cat > "$D/compiler-codegen/nova_rt/door.c" <<'EOF'
typedef struct { int lock; } Scope;
extern Scope* active_scope(void);
extern int wait_mark(Scope* s, int slot);
extern int check(Scope* s, int slot, int mark);
int door(int v) {
    Scope* sv = active_scope();
    int r;
    if (v < 0) { r = -1; goto out; }
    Scope* scope = active_scope();
    int slot = v;
    int wm = wait_mark(scope, slot);
    r = wm;
out:
    return r + check(scope, slot, wm);
}
EOF
rc=$(run "$D")
if grep -q "НЕ СУДИЛ" "$T/out"; then
    skip "случай 2: clang на машине нет"
elif [ "$rc" -eq 0 ]; then
    bad "ранний goto out мимо инициализации прошёл зелёным — страж не судит того, ради чего заведён"
elif grep -q "НЕТ ПРЕДУСЛОВИЯ" "$T/err"; then
    bad "красно, но на ПРЕДУСЛОВИИ, а не на чтении — контроль краснеет по чужой причине"
else
    grep -q "2133" "$T/err" && grep -q "door.c" "$T/err" \
        && ok "ранний goto out — красно, запись реестра и файл названы" \
        || bad "красно, но в тексте нет №2133 или имени единицы: чинящий не найдёт, куда идти"
fi

# --- случай 3: clang нет — пропуск обязан быть ГРОМКИМ ------------------------
cases=$((cases+1))
D=$(mk noc)
cat > "$D/compiler-codegen/nova_rt/door.c" <<'EOF'
int door(int v) { return v; }
EOF
if NOVA_CC="no-such-cc-driver-4f2a" bash "$G" "$D" > "$T/out3" 2> "$T/err3"; then
    if grep -q "ok:" "$T/out3" && grep -q "НЕ СУДИЛ" "$T/out3"; then
        ok "без clang — пропуск назван вслух, а не тихое зелёное"
    else
        bad "вышел с нулём, но пропуск не объявлен: строка читается как «проверено»"
    fi
else
    bad "без clang страж покраснел — ложный отказ, судить было нечем"
fi

# --- случай 4: заголовков libuv нет — отказ ПО ПРЕДУСЛОВИЮ, а не «дефект №2133»
cases=$((cases+1))
D="$T/nouv"; mkdir -p "$D/compiler-codegen/nova_rt"
cp "$T/clean/compiler-codegen/nova_rt/door.c" "$D/compiler-codegen/nova_rt/door.c"
rc=$(run "$D")
if grep -q "НЕ СУДИЛ" "$T/out"; then
    skip "случай 4: clang на машине нет"
elif [ "$rc" -eq 0 ]; then
    bad "без заголовков libuv страж позеленел — судил без предусловия, молча"
elif grep -q "НЕТ ПРЕДУСЛОВИЯ" "$T/err"; then
    ok "без libuv — отказ назван предусловием, а не дефектом единиц"
else
    bad "без libuv красно, но не как предусловие: $(head -1 "$T/err")"
fi

echo "test-check-rt-no-uninitialized: случаев $cases, отказов $fails"
[ "$fails" -eq 0 ] || exit 1
