#!/bin/sh
# selftest/test-check-hunter-debt.sh — страж долга охоты умеет краснеть.
# Живая половина + макет-репозиторий git: долг над бюджетом краснит, свежий
# отчёт (коммит с ДОБАВЛЕНИЕМ файла) гасит долг, свёртка (удаление) — НЕ гасит.
export LC_ALL=C
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
GUARD="$ROOT/scripts/guards/check-hunter-debt.sh"
T="${TMPDIR:-/tmp}/selftest-hunter-debt.$$"
trap 'rm -rf "$T"' 0 2 15
rc=0

# Живая половина: настоящее дерево обязано быть зелёным.
if ! sh "$GUARD" "$ROOT" >"$T.live" 2>&1; then
    echo "FAIL: живая половина красная на настоящем дереве:" >&2
    tail -2 "$T.live" | sed 's/^/    /' >&2
    rc=1
fi
rm -f "$T.live"

# Макет-репозиторий: поверхность novac + один отчёт охоты.
mkdir -p "$T/repo/novac/src" "$T/repo/docs/dev/hunts/novac" "$T/repo/docs/dev/hunts/oracle" \
         "$T/repo/docs/dev/hunts/guards" "$T/repo/docs/dev/hunts/spec" "$T/repo/docs/dev/hunts/vela" "$T/repo/spec/decisions"
git -C "$T/repo" init -q
git -C "$T/repo" config user.email selftest@example.com
git -C "$T/repo" config user.name selftest
git -C "$T/repo" config commit.gpgsign false
git -C "$T/repo" config core.autocrlf false
seq 1 10 | sed 's/^/line /' > "$T/repo/novac/src/a.nv"
printf 'KLETKA stub\n' > "$T/repo/docs/dev/hunts/novac/2026-01-01-parse-k1.md"
git -C "$T/repo" add novac/src/a.nv docs/dev/hunts/novac/2026-01-01-parse-k1.md
git -C "$T/repo" commit -qm "seed: surface and first hunt report"
ANCHOR=$(git -C "$T/repo" rev-parse HEAD)
printf 'budget_novac=5\nbudget_oracle=5\nbudget_guards=5\nbudget_spec=5\nbudget_vela=5\nanchor=%s\n' "$ANCHOR" > "$T/base"

# Здоровье: долг 0 при свежей охоте.
if ! NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o0" 2>&1; then
    echo "FAIL: макет с нулевым долгом красный:" >&2; tail -2 "$T.o0" | sed 's/^/    /' >&2
    rc=1
fi

# ── подделка 1: рост поверхности над бюджетом без новой охоты ───────────
seq 1 20 | sed 's/^/grown /' >> "$T/repo/novac/src/a.nv"
if NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o1" 2>&1; then
    echo "FAIL: долг 20 строк при бюджете 5 прошёл — триггер не принуждает" >&2
    rc=1
fi

# ── гашение: коммит роста + коммит НОВОГО отчёта → долг снова 0 ─────────
git -C "$T/repo" add novac/src/a.nv
git -C "$T/repo" commit -qm "grow surface"
printf 'KLETKA stub 2\n' > "$T/repo/docs/dev/hunts/novac/2026-02-02-lex-k2.md"
git -C "$T/repo" add docs/dev/hunts/novac/2026-02-02-lex-k2.md
git -C "$T/repo" commit -qm "second hunt report"
if ! NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o2" 2>&1; then
    echo "FAIL: свежий отчёт не погасил долг:" >&2; tail -2 "$T.o2" | sed 's/^/    /' >&2
    rc=1
fi

# ── подделка 2: свёртка (удаление отчёта) не смеет двигать часы ─────────
seq 1 20 | sed 's/^/more /' >> "$T/repo/novac/src/a.nv"
git -C "$T/repo" add novac/src/a.nv
git -C "$T/repo" commit -qm "grow again"
git -C "$T/repo" rm -q docs/dev/hunts/novac/2026-02-02-lex-k2.md
git -C "$T/repo" commit -qm "fold: remove report"
if NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o3" 2>&1; then
    echo "FAIL: удаление отчёта погасило долг — свёртка стала способом обойти охоту (дыра критиков)" >&2
    rc=1
fi

# ── подделка 3: якорь-мусор в базе ──────────────────────────────────────
printf 'budget_novac=5\nbudget_oracle=5\nbudget_guards=5\nbudget_spec=5\nbudget_vela=5\nanchor=deadbeef\n' > "$T/base2"
if NOVA_HUNTER_DEBT_BASELINE="$T/base2" sh "$GUARD" "$T/repo" >"$T.o4" 2>&1; then
    echo "FAIL: якорь-не-коммит прошёл — базу можно сломать молча" >&2
    rc=1
fi

# ── подделка 4: КОПИЯ прежнего отчёта под новым именем ──────────────────
# Дерево сейчас: долг красный (см. подделку 2). Копируем старый отчёт.
cp "$T/repo/docs/dev/hunts/novac/2026-01-01-parse-k1.md" \
   "$T/repo/docs/dev/hunts/novac/2026-03-03-copy-k1.md"
git -C "$T/repo" add docs/dev/hunts/novac/2026-03-03-copy-k1.md
git -C "$T/repo" commit -qm "copy of an old report"
if NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o5" 2>&1; then
    echo "FAIL: копия прежнего отчёта погасила долг — часы двигает содержимое, которое уже было" >&2
    rc=1
fi
git -C "$T/repo" rm -q docs/dev/hunts/novac/2026-03-03-copy-k1.md
git -C "$T/repo" commit -qm "drop the copy"

# ── подделка 5: ВОСКРЕШЕНИЕ удалённого отчёта тем же путём ──────────────
git -C "$T/repo" checkout HEAD~3 -- docs/dev/hunts/novac/2026-02-02-lex-k2.md 2>/dev/null \
    || git -C "$T/repo" checkout HEAD~2 -- docs/dev/hunts/novac/2026-02-02-lex-k2.md
git -C "$T/repo" add docs/dev/hunts/novac/2026-02-02-lex-k2.md
git -C "$T/repo" commit -qm "resurrect the folded report"
if NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o6" 2>&1; then
    echo "FAIL: возврат удалённого отчёта погасил долг — путь, добавленный дважды, стал часами" >&2
    rc=1
fi
git -C "$T/repo" rm -q docs/dev/hunts/novac/2026-02-02-lex-k2.md
git -C "$T/repo" commit -qm "drop it again"

# ── подделка 6: мусорный .md в ПОДКАТАЛОГЕ на «20» ──────────────────────
# git-глоб «20*.md» пересекает «/», и такой файл обнулял долг, оставаясь
# невидимым для mark-стража (его glob нерекурсивен).
mkdir -p "$T/repo/docs/dev/hunts/novac/2026-06-06-junk"
printf 'junk\n' > "$T/repo/docs/dev/hunts/novac/2026-06-06-junk/x.md"
git -C "$T/repo" add docs/dev/hunts/novac/2026-06-06-junk/x.md
git -C "$T/repo" commit -qm "junk md in a subdir"
if NOVA_HUNTER_DEBT_BASELINE="$T/base" sh "$GUARD" "$T/repo" >"$T.o7" 2>&1; then
    echo "FAIL: мусорный .md в подкаталоге погасил долг — часы берут путь глобом git, а не формой имени отчёта" >&2
    rc=1
fi

# ── подделка 7: дописанная вторая строка бюджета ────────────────────────
printf 'budget_novac=5\nbudget_oracle=5\nanchor=%s\nbudget_novac=999999\n' "$ANCHOR" > "$T/base3"
if NOVA_HUNTER_DEBT_BASELINE="$T/base3" sh "$GUARD" "$T/repo" >"$T.o8" 2>&1; then
    echo "FAIL: дописка budget_novac= в конец раскрутила бюджет молча (исходная строка осталась на виду)" >&2
    rc=1
fi

# ── трек spec (2026-10-01): поверхность — ДВА образа, spec/*.md и spec/decisions/*.md ──
# Своя база: в $T/base3 нет budget_guards/budget_spec, она судит только дописку.
printf 'budget_novac=999999\nbudget_guards=999999\nbudget_spec=5\nbudget_vela=5\nanchor=%s\n' "$(git -C "$T/repo" rev-parse HEAD)" > "$T/base4"
# S1: рост блока spec/decisions/ над бюджетом — красный, и красный называет трек spec;
seq 1 20 | sed 's/^/decision /' > "$T/repo/spec/decisions/02-types.md"
git -C "$T/repo" add spec/decisions/02-types.md   # новый файл в долге — только отслеживаемый
if NOVA_HUNTER_DEBT_BASELINE="$T/base4" sh "$GUARD" "$T/repo" >"$T.s1" 2>&1 || ! grep -q "трека spec" "$T.s1"; then
    echo "FAIL: рост spec/decisions/*.md над бюджетом не покраснел треком spec" >&2; tail -2 "$T.s1" | sed 's/^/    /' >&2
    rc=1
fi
# S2: рост обзорной spec/x.md — тоже поверхность (второй образ);
git -C "$T/repo" rm -q --cached spec/decisions/02-types.md; rm -f "$T/repo/spec/decisions/02-types.md"
seq 1 20 | sed 's/^/overview /' > "$T/repo/spec/syntax.md"
git -C "$T/repo" add spec/syntax.md
if NOVA_HUNTER_DEBT_BASELINE="$T/base4" sh "$GUARD" "$T/repo" >"$T.s2" 2>&1 || ! grep -q "трека spec" "$T.s2"; then
    echo "FAIL: рост spec/*.md над бюджетом не покраснел треком spec" >&2; tail -2 "$T.s2" | sed 's/^/    /' >&2
    rc=1
fi
# S3: .md вне spec/ поверхностью трека не является — зелёный;
git -C "$T/repo" rm -q --cached spec/syntax.md; rm -f "$T/repo/spec/syntax.md"; mkdir -p "$T/repo/docs/guide"
seq 1 20 | sed 's/^/guide /' > "$T/repo/docs/guide/x.md"
git -C "$T/repo" add docs/guide/x.md
if ! NOVA_HUNTER_DEBT_BASELINE="$T/base4" sh "$GUARD" "$T/repo" >"$T.s3" 2>&1; then
    echo "FAIL: docs/guide/*.md посчитан поверхностью трека spec:" >&2; tail -2 "$T.s3" | sed 's/^/    /' >&2
    rc=1
fi
# S4: коммит роста spec + НОВЫЙ отчёт трека spec гасит долг.
seq 1 20 | sed 's/^/decision /' > "$T/repo/spec/decisions/02-types.md"
git -C "$T/repo" add spec/decisions/02-types.md
git -C "$T/repo" commit -qm "grow spec"
printf 'KLETKA spec stub\n' > "$T/repo/docs/dev/hunts/spec/2026-10-01-topic-c2.md"
git -C "$T/repo" add docs/dev/hunts/spec/2026-10-01-topic-c2.md
git -C "$T/repo" commit -qm "spec hunt report"
if ! NOVA_HUNTER_DEBT_BASELINE="$T/base4" sh "$GUARD" "$T/repo" >"$T.s4" 2>&1; then
    echo "FAIL: свежий отчёт трека spec не погасил его долг:" >&2; tail -2 "$T.s4" | sed 's/^/    /' >&2
    rc=1
fi

[ "$rc" -eq 0 ] && echo "test-check-hunter-debt ok: семь подделок покраснели, гашение отчётом работает, трек spec судит оба образа поверхности и гасится своим отчётом, живая половина зелёная"
exit "$rc"
