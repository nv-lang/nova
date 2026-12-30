#!/bin/sh
# Самотест check-novac-lint.sh (П16).
#
# ЗАЧЕМ ИМЕННО ЭТОТ. 2026-08-18 страж написал «вывод nova lint не распознан
# (сломан разбор)» о совершенно здоровом дереве — потому что его позвали с
# ОТНОСИТЕЛЬНЫМ корнем, он собрал аргумент `./novac/src`, а `nova lint` с
# ведущим `./` отвечает «no .nv files to lint» и кодом 0 (дефект оракула,
# репро — docs/dev/repro/lint_dot_slash_path). Ложная краснота стоит дороже
# отсутствующей проверки: по ней идут искать поломку, которой нет.
#
# Корень стража с тех пор приводится к абсолютному пути. Этот тест держит
# правило: одинаковый вердикт из абсолютного корня, из `.` и из `..`.
export LC_ALL=C
GD="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$GD/../.." && pwd)"
G="$GD/check-novac-lint.sh"
fails=0
ok()  { echo "  ok: $1"; }
bad() { echo "  FAIL: $1" >&2; fails=$((fails+1)); }

# Оракул — той же дверью, что у стража (№1750): в дереве задачи своего бинаря нет,
# и самотест молча пропускался там, где страж уже находил бинарь главной копии.
. "$GD/lib/novac.sh"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/novac-lint.XXXXXXXX") || exit 1
tmp=$(cd "$tmp" && pwd) || exit 1
trap 'rm -f "$tmp/lint"; rmdir "$tmp"' EXIT
trap 'exit 1' HUP INT TERM

# Самотест проверяет вызов стража даже в независимой сборке Карины.
# Отсутствие бинаря обязано давать именно отказ стража.
missing=$(sh "$G" "$ROOT" "$tmp/missing" 2>&1); rc=$?
case "$rc:$missing" in
    1:*"бинарь nova не найден: $tmp/missing"*) ok "нет бинаря — страж отказал" ;;
    *) bad "нет ожидаемого отказа при отсутствии бинаря ($rc): $missing" ;;
esac

# Контроль пути не зависит от установленного Oracle. Настоящий lint
# по-прежнему проверяется отдельно при наличии компилятора.
cat >"$tmp/lint" <<'EOF'
#!/bin/sh
[ "$#" -eq 2 ] && [ "$1" = lint ] && [ "$2" = "$EXPECTED_SRC" ] || exit 1
echo "path probe: 0 findings"
EOF
chmod +x "$tmp/lint" || exit 1
export EXPECTED_SRC="$ROOT/novac/src"
for base in "$ROOT" "$ROOT/novac"; do
    rel=.
    [ "$base" = "$ROOT" ] || rel=..
    out=$(cd "$base" && sh "$G" "$rel" "$tmp/lint" 2>&1); rc=$?
    case "$rc:$out" in
        0:*"path probe: 0 findings"*) ok "проверен путь из $rel" ;;
        *) bad "неверный вызов из $rel ($rc): $out" ;;
    esac
done

if ! novac_find_oracle "$ROOT" >/dev/null 2>&1; then
    echo "test-check-novac-lint: Oracle отсутствует, проверяем отказ на реальном пути"
    sh "$G" "$ROOT" >/dev/null 2>&1 && bad "страж принял дерево без Oracle"
fi

abs_out=$(sh "$G" "$ROOT" 2>&1); abs_rc=$?

# из корня, относительный `.`
rel_out=$(cd "$ROOT" && sh "$G" . 2>&1); rel_rc=$?
[ "$rel_rc" = "$abs_rc" ] && ok "относительный '.' даёт тот же код ($abs_rc)" \
    || bad "'.' дал код $rel_rc против $abs_rc — корень снова не абсолютный"
case "$rel_out" in
    *"не распознан"*) bad "'.' вернул «вывод не распознан» — регрессия 2026-08-18" ;;
    *) ok "'.' не даёт «вывод не распознан»" ;;
esac

# из подкаталога, относительный `..`
sub_rc=1
if [ -d "$ROOT/novac" ]; then
    sub_out=$(cd "$ROOT/novac" && sh "$G" .. 2>&1); sub_rc=$?
    [ "$sub_rc" = "$abs_rc" ] && ok "относительный '..' из подкаталога даёт тот же код" \
        || bad "'..' дал код $sub_rc против $abs_rc"
    case "$sub_out" in
        *"не распознан"*) bad "'..' вернул «вывод не распознан»" ;;
        *) ok "'..' не даёт «вывод не распознан»" ;;
    esac
else
    ok "подкаталога novac нет — шаг пропущен"
fi

# несуществующий корень: страж обязан отказать, а не судить корень ФС
sh "$G" /no/such/place >/dev/null 2>&1 \
    && bad "несуществующий корень прошёл — пустой ROOT судил бы корень ФС" \
    || ok "несуществующий корень красный"

[ "$fails" -eq 0 ] && echo "test-check-novac-lint: ok" || exit 1
