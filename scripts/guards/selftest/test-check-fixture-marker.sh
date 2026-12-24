#!/bin/sh
# selftest/test-check-fixture-marker.sh — страж фикстур без ожидания умеет краснеть.
# Живая половина + здоровый макет + семь подделок (счётчики red/green ведутся
# переменными: число в итоговой строке — замер, а не литерал, Г10). Макет с
# настоящим git: половина «маркер выпал против HEAD» судит историю.
export LC_ALL=C
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
GUARD="$ROOT/scripts/guards/check-fixture-marker.sh"
T="${TMPDIR:-/tmp}/selftest-fixture-marker.$$"
mkdir -p "$T"
trap 'rm -rf "$T"' 0 2 15
rc=0
RED=0
GREEN=0

run() {  # run <ожидание: red|green> <что> ; страж получает макет $M корнем
    _want="$1"; _what="$2"
    if NOVA_FIXTURE_DIR="$M/std" NOVA_FIXTURE_MARKER_BASELINE="$M/base" sh "$GUARD" "$M" >"$T.out" 2>&1; then _got=green; else _got=red; fi
    if [ "$_got" = "$_want" ]; then
        if [ "$_want" = red ]; then RED=$((RED + 1)); else GREEN=$((GREEN + 1)); fi
    else
        echo "FAIL: $_what — ожидалось $_want, вышло $_got:" >&2
        tail -2 "$T.out" | sed 's/^/    /' >&2
        rc=1
    fi
}

# ── живая половина: настоящее дерево с настоящей базой ────────────────────
if sh "$GUARD" "$ROOT" >"$T.live" 2>&1; then
    GREEN=$((GREEN + 1))
else
    echo "FAIL: живая половина красная на настоящем дереве:" >&2
    tail -3 "$T.live" | sed 's/^/    /' >&2
    rc=1
fi

# ── здоровый макет ─────────────────────────────────────────────────────────
# a: маркер первой строкой; b: test-блоки без ожидания; c: файл-пир. Без маркера — 2.
M="$T/mk"
rm -rf "$M"; mkdir -p "$M/std"
printf '// EXPECT_STDOUT ok\nfn main() Io -> () => print("ok")\n' > "$M/std/a.nv"
printf '// b: test blocks only\ntest "t" { assert(1 == 1) }\n' > "$M/std/b.nv"
printf '// c: peer file, no main\nfn helper() -> int => 1\n' > "$M/std/c.nv"
printf 'markerless=2\n' > "$M/base"
export GIT_AUTHOR_NAME=selftest GIT_COMMITTER_NAME=selftest
export GIT_AUTHOR_EMAIL=selftest@example.com GIT_COMMITTER_EMAIL=selftest@example.com
git -C "$M" init -q
git -C "$M" add std/a.nv std/b.nv std/c.nv
git -C "$M" commit -qm "three fixtures"
run green "здоровый макет (два без маркера при базе 2)"
out="$(NOVA_FIXTURE_DIR="$M/std" NOVA_FIXTURE_MARKER_BASELINE="$M/base" sh "$GUARD" "$M" 2>&1 | tail -1)"
case "$out" in *"без маркера 2 (база 2), потеряно против HEAD 0"*) ;; *) echo "FAIL: здоровый макет не назвал своих чисел: $out" >&2; rc=1 ;; esac

# №2623. Потерянная мишень, пустой файл и CR без текста причины.
roster="$M"
M="$T/scan"
mkdir -p "$M/std"
printf 'markerless=0\n' > "$M/base"
run red "дерево без файлов Nova принято за проверку"
printf '// EXPECT_STDOUT ok\nfn main() Io => print("ok")\n' > "$M/std/control.nv"
: > "$M/std/empty.nv"
run red "файл нулевой длины пропал при чтении"
printf '// no-marker:  \r\nfn helper() -> int => 1\r\n' > "$M/std/empty.nv"
run red "перевод строки принят за причину"
printf '// no-marker: imported helper\r\nfn helper() -> int => 1\r\n' > "$M/std/empty.nv"
run green "разрешение с причиной в CRLF-файле отвергнуто"
M="$roster"

# ── подделка 1 (CX2b): новый файл без маркера и без разрешения ─────────────
printf 'fn main() Io -> () => print("x")\n' > "$M/std/new.nv"
run red "подделка 1: новый файл без маркера прошёл — храповик не держит"
rm "$M/std/new.nv"

# ── подделка 2: маркер был, его сняли при переписывании шапки ──────────────
# База с запасом: без этого случай краснеет ХРАПОВИКОМ (число выросло), а не
# своим правилом — саботаж «правило выключено» оставался незаметным.
printf 'markerless=5\n' > "$M/base"
printf '// rewritten header, marker forgot\nfn main() Io -> () => print("ok")\n' > "$M/std/a.nv"
run red "подделка 2: файл потерял маркер против HEAD и прошёл — CX2b не пойман"
git -C "$M" checkout -q -- std/a.nv
printf 'markerless=2\n' > "$M/base"

# ── подделка 3: маркер за горизонтом раннера ───────────────────────────────
# База с запасом — по той же причине, что и в подделке 2.
printf 'markerless=5\n' > "$M/base"
{
    for i in $(seq 1 30); do echo "// header line $i"; done
    echo '// EXPECT_STDOUT ok'
    echo 'fn main() Io -> () => print("ok")'
} > "$M/std/late.nv"
run red "подделка 3: маркер на 31-й строке прошёл — ожидание не проверяется"
rm "$M/std/late.nv"
printf 'markerless=2\n' > "$M/base"

# ── подделка 4: разрешение без причины ─────────────────────────────────────
printf '// no-marker:\nfn main() Io -> () => print("x")\n' > "$M/std/new.nv"
run red "подделка 4: «// no-marker:» без причины прошёл — тот же молчаливый PASS"
rm "$M/std/new.nv"

# ── подделка 5: разрешение рядом с живым маркером ──────────────────────────
printf '// EXPECT_STDOUT ok\n// no-marker: left over from an older edit\nfn main() Io -> () => print("ok")\n' > "$M/std/a.nv"
run red "подделка 5: разрешение рядом с маркером прошёл — устаревшее разрешение вводит в заблуждение"
git -C "$M" checkout -q -- std/a.nv

# ── подделка 6: базы нет; ключа два ────────────────────────────────────────
mv "$M/base" "$M/base.away"
run red "подделка 6a: без файла базы страж прошёл"
mv "$M/base.away" "$M/base"
printf 'markerless=2\nmarkerless=3\n' > "$M/base"
run red "подделка 6b: ключ markerless= встретился дважды и прошёл (tail -1 взял бы второй)"
printf 'markerless=2\n' > "$M/base"

# ── законные пути: новый файл с маркером; новый файл с разрешением ──────────
printf '// EXPECT_STDOUT ok\nfn main() Io -> () => print("ok")\n' > "$M/std/new.nv"
run green "новый файл с маркером первой строкой краснит — законный путь отвергнут"
printf '// no-marker: peer of d.nv, imported for its helper\nfn helper() -> int => 2\n' > "$M/std/new.nv"
run green "новый файл с разрешением и причиной краснит — законный путь отвергнут"
rm "$M/std/new.nv"

# ── без git: вторая половина пропускается ВСЛУХ, а не молча (Г15) ──────────
M="$T/mk-nogit"
rm -rf "$M"; mkdir -p "$M/std"
cp "$T/mk/std/b.nv" "$M/std/"
printf 'markerless=1\n' > "$M/base"
out="$(NOVA_FIXTURE_DIR="$M/std" NOVA_FIXTURE_MARKER_BASELINE="$M/base" sh "$GUARD" "$M" 2>&1 | tail -1)"
case "$out" in *"НЕ СУДИЛАСЬ: нет git-истории"*) GREEN=$((GREEN + 1)) ;; *) echo "FAIL: без git страж зелёнеет молча: $out" >&2; rc=1 ;; esac

[ "$rc" -eq 0 ] && echo "test-check-fixture-marker ok: подделок покраснели $RED, зелёных $GREEN (живая половина, здоровый макет, законные пути, пропуск без git)"
exit "$rc"
