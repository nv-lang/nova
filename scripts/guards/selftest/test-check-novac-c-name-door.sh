#!/bin/sh
# Самотест check-novac-c-name-door.sh (П16): двусторонний, с швом.
#
# ЗЕЛЁНАЯ СТОРОНА: чистое дерево (имена образует только дверь; локали, метки и
# вызовы рантайма вне двери — вне волны и не судятся) — зелёный; то же
# образование в строке-комментарии, в файле двери и в тесте — зелёный;
# фиксированный литерал в исключённом builtins — зелёный.
#
# КРАСНАЯ СТОРОНА — ИСТОРИЧЕСКИЕ СТРОКИ, каждая стояла в дереве до волны
# 2026-11-29 (поэтому они и есть клетки, а не выдумка):
#   мейкер инстанса в emit_applied_sum.nv; consume-метод оболочки в
#   sem/coerce.nv; пространство имён дисплей-вызовов в emit_interp.nv;
#   вопрос занятости `interop.has_body(` в emit_instance_structs.nv;
#   литеральный вызов `Nova_StringBuilder_method_append(` в emit_interp.nv.
#   Плюс: склейка `_method_${`; образование С ДЫРОЙ в исключённом builtins.
#
# БИНАРНАЯ ПОЛОВИНА — на ПОДМЕШАННОМ бинаре (скрипт-заглушка), чтобы красный
# случай был достижим без сборки Карины: два одинаковых ответа — зелёный;
# второй ответ отличается — красный «РАЗНЫЙ C»; в C нет имени двери — красный;
# бинаря нет — «судить нечего» сказано, текстовая половина судилась.
#
# Шовы: $2 стража — каталог novac/src, $3 — бинарь.
export LC_ALL=C
GD="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$GD/../.." && pwd)"
G="$GD/check-novac-c-name-door.sh"
T="${TMPDIR:-/tmp}/novac-c-name-door-selftest.$$"
mkdir -p "$T"
trap 'rm -rf "$T"' 0
fails=0
ok()  { echo "  ok: $1"; }
bad() { echo "  FAIL: $1" >&2; fails=$((fails+1)); }

# tree DIR — чистое дерево: дверь и один эмиттер вне её.
tree() {
    rm -rf "$T/$1"
    mkdir -p "$T/$1/src/sem" "$T/$1/src/emit_c" "$T/$1/src/builtins"
    printf '%s\n' 'module novac.sem' 'fn x() -> str => "Nova_${"a"}_Tag"' \
        'export fn y() -> str => "novac_fn_${"a"}"' > "$T/$1/src/sem/mangle.nv"
    printf '%s\n' 'module novac.sem' 'export fn z() -> str => "Nova_${"a"}"' > "$T/$1/src/sem/c_name_door.nv"
    printf '%s\n' 'module novac.emit_c' 'fn t() -> str => "_novac_tmp_t1"' \
        'fn r(n str) -> str => "nova_${n}_checked_add("' 'fn q() -> str => "nova_print_int"' \
        > "$T/$1/src/emit_c/emit_place.nv"
}
run() { sh "$G" "$1" "$2" "$3" > "$T/out" 2> "$T/err"; }
# red ОЖИДАНИЕ-ПОДСТРОКА СЛУЧАЙ — страж красный И назвал виновника.
red() {
    if run "$T/root" "$T/$1/src" ""; then bad "$4: страж зелёный — не ловит"; return; fi
    if ! grep -q "$2" "$T/err"; then bad "$4: красный, но виновник не назван ($2): $(head -c 300 "$T/err")"; return; fi
    if ! grep -q "$3" "$T/err"; then bad "$4: красный, но не назван класс ($3): $(head -c 300 "$T/err")"; return; fi
    ok "$4"
}

# --- 1. чистое дерево — зелёный --------------------------------------------
tree clean
if run "$T/root" "$T/clean/src" ""; then ok "чистое дерево — зелёный"
else bad "чистое дерево покраснело: $(cat "$T/err")"; fi

# --- 2..6. исторические строки — красный, виновник назван ------------------
tree maker;    printf '%s\n' 'fn m(inst TyId, v VariantRow) -> str { return "nova_make_${c_struct(@ctx, inst)}_${@ctx.variant_rows[raw_vrow(v)].name}" }' > "$T/maker/src/emit_c/emit_applied_sum.nv"
red maker "emit_applied_sum.nv:1" "образовано вне двери" "мейкер инстанса в эмиттере (emit_applied_sum.nv до волны)"

tree consume;  printf '%s\n' 'fn s(t TyId) -> str { return "Nova_${ty_source_name(ctx, t)}_consume_${fd.name}" }' > "$T/consume/src/sem/coerce.nv"
red consume "sem/coerce.nv:1" "образовано вне двери" "consume-метод оболочки вне двери (sem/coerce.nv до волны)"

tree interp;   printf '%s\n' 'fn d() -> str { ro sb_ns = "nova_fn_7runtime14string_builder"' '    "${sb_ns}16str_display_spec" }' > "$T/interp/src/emit_c/emit_interp.nv"
red interp "emit_interp.nv:1" "образовано вне двери" "пространство имён дисплей-вызовов в эмиттере (emit_interp.nv до волны)"

tree append;   printf '%s\n' 'fn a(sb str) -> () { @body.append("    Nova_StringBuilder_method_append(${sb}, (nova_str){.ptr=(const uint8_t*)\")"); }' > "$T/append/src/emit_c/emit_expr.nv"
red append "emit_expr.nv:1" "образовано вне двери" "литеральный вызов метода оболочки вне именованного исключения"

tree except
printf '%s\n' 'fn a(sb str) -> () { @body.append("    Nova_StringBuilder_method_append(${sb}, (nova_str){.ptr=(const uint8_t*)\")"); }' \
    'fn m(inst TyId, v VariantRow) -> str { return "nova_make_${c_struct(@ctx, inst)}_${v}" }' > "$T/except/src/emit_c/emit_interp.nv"
red except "emit_interp.nv:2" "образовано вне двери" "в файле исключения ДРУГОЕ образование — красный (исключение снимает один образ)"
sed -i '2d' "$T/except/src/emit_c/emit_interp.nv"
if run "$T/root" "$T/except/src" ""; then ok "литеральный вызов StringBuilder.append в emit_interp.nv — зелёный (именованное исключение с комментарием)"
else bad "именованное исключение не сработало: $(cat "$T/err")"; fi

tree body;     printf '%s\n' 'fn e(sn str) { if @ctx.interop.has_body(sn) { return } }' > "$T/body/src/emit_c/emit_instance_structs.nv"
red body "emit_instance_structs.nv:1" "образовано вне двери" "вопрос занятости у частного случая (emit_instance_structs.nv до волны)"

tree hole;     printf '%s\n' 'fn h(body str, name str) -> str { return "${body}_method_${name}" }' > "$T/hole/src/emit_c/emit_expr.nv"
red hole "emit_expr.nv:1" "образовано вне двери" "склейка метода оболочки вне двери"

# --- 7..9. то же образование — комментарий, дверь, тест: зелёный -----------
tree comment
printf '%s\n' '// The shell spells it `nova_make_${c_struct(..)}_${v}` -- in the door now.' 'fn c() -> str => "x"' > "$T/comment/src/emit_c/emit_applied_sum.nv"
if run "$T/root" "$T/comment/src" ""; then ok "образование в строке-комментарии — зелёный (проза, не имя)"
else bad "комментарий покраснел: $(cat "$T/err")"; fi

tree docfield
printf '%s\n' '    stubs NameTable /// the erased layer `Nova_Vec_method_equal(..) { (void)..; }` -- carried, never callable' \
    'export const C = "nova_unit"' > "$T/docfield/src/sem/interop.nv"
if run "$T/root" "$T/docfield/src" ""; then ok "цитата имени в доке поля (в апострофах) — зелёный (проза, не имя)"
else bad "док поля покраснел: $(cat "$T/err")"; fi

tree testfile
printf '%s\n' 'test "historic spelling" { assert(x == "NOVA_TAG_Result_Ok") assert(y == "nova_fn_3std3os3env") }' > "$T/testfile/src/emit_c/emit_place_test.nv"
if run "$T/root" "$T/testfile/src" ""; then ok "образование в *_test.nv — зелёный (тест сравнивает, не образует)"
else bad "тест покраснел: $(cat "$T/err")"; fi

# --- 10..11. исключение builtins: целый литерал — зелёный, с дырой — красный --
tree fixed
printf '%s\n' 'export const PAREN_RECORD_C_PREFIX = "NovaTuple_"' 'export const OPTION_FAMILY_C = "NovaOpt_"' > "$T/fixed/src/builtins/builtins.nv"
if run "$T/root" "$T/fixed/src" ""; then ok "фиксированный литерал в builtins — зелёный (факт, исключение с комментарием)"
else bad "целый литерал builtins покраснел: $(cat "$T/err")"; fi
tree holed
printf '%s\n' 'export const X = "Nova_${"a"}"' > "$T/holed/src/builtins/builtins.nv"
red holed "builtins/builtins.nv:1" "образовано вне двери" "образование С ДЫРОЙ в исключённом builtins — красный"

# --- 12..15. бинарная половина на заглушках --------------------------------
cat > "$T/same-bin" <<'EOF'
#!/bin/sh
case "$1" in emit) printf '/* c */\nstruct Nova_Point;\nnovac_fn_door_guard_a_make__nova_int__to_Point();\n' ;; esac
EOF
cat > "$T/diff-bin" <<'EOF'
#!/bin/sh
case "$1" in emit)
    if [ -f "@STAMP@" ]; then printf '/* c2 */\nstruct Nova_Point;\nnovac_fn_door_guard_a_make__nova_int__to_Point();\n'
    else : > "@STAMP@"; printf '/* c1 */\nstruct Nova_Point;\nnovac_fn_door_guard_a_make__nova_int__to_Point();\n'; fi ;; esac
EOF
cat > "$T/noname-bin" <<'EOF'
#!/bin/sh
case "$1" in emit) printf '/* c */\nstruct Nova_Line;\n' ;; esac
EOF
sed -i "s|@STAMP@|$T/stamp|" "$T/diff-bin"
chmod +x "$T/same-bin" "$T/diff-bin" "$T/noname-bin"
tree clean
if run "$T/root" "$T/clean/src" "$T/same-bin" && grep -q "побайтно один C" "$T/out"; then ok "заглушка отвечает одинаково — зелёный, и это сказано"
else bad "два одинаковых ответа не сошлись: $(cat "$T/out" "$T/err")"; fi
rm -f "$T/stamp"
if run "$T/root" "$T/clean/src" "$T/diff-bin"; then bad "второй ответ отличается — страж зелёный: сравнение не судит"
elif grep -q "РАЗНЫЙ C" "$T/err"; then ok "второй ответ отличается — красный «РАЗНЫЙ C»"
else bad "красный не по делу: $(cat "$T/err")"; fi
if run "$T/root" "$T/clean/src" "$T/noname-bin"; then bad "в C нет имени двери — страж зелёный"
elif grep -q "нет имени двери" "$T/err"; then ok "в C нет имени двери — красный по имени"
else bad "красный не по делу: $(cat "$T/err")"; fi
if run "$T/root" "$T/clean/src" "$T/absent-bin"; then bad "бинарь задан, но его нет — страж зелёный"
elif grep -q "бинарь novac не найден" "$T/err"; then ok "заданный бинарь отсутствует — красный по имени"
else bad "красный не по делу: $(cat "$T/err")"; fi
mkdir -p "$T/bare"
if run "$T/bare" "$T/clean/src" "" && grep -q "бинарная половина не судилась" "$T/out" && grep -q " ok: " "$T/out"; then
    ok "бинаря нет — «судить нечего» сказано, текстовая половина судилась"
else bad "без бинаря молчит или краснит: $(cat "$T/out" "$T/err")"; fi

if [ "$fails" -ne 0 ]; then
    echo "selftest check-novac-c-name-door: FAIL ($fails)" >&2
    exit 1
fi
echo "selftest check-novac-c-name-door: OK (чистое / 6 исторических образований / именованное исключение и его граница / док-цитата / комментарий / тест / builtins целый и с дырой / заглушки: одинаково, разное, без имени, без бинаря)"
exit 0
