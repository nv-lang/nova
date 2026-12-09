#!/usr/bin/env bash
# Скрипт части 2 проба kr-worker-root: собрать бинарники носителя для четырёх
# вариантов рантайма (A, C, B, D — см. cmd.sh). Файлы дерева меняет и
# возвращает сохранёнными копиями; правка KR должна лежать в дереве
# НЕЗАКОММИЧЕННОЙ. Файл $SCRATCH/kr.patch — diff правки, снимается и
# накладывается обратно только пока дерево чистое от печатей. Выход: $SCRATCH/bin/{A,C,B,BP,D}.
set -euo pipefail
R="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
S="${SCRATCH:?}"; mkdir -p "$S"
P="$R/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv"
cd "$R"
AB=compiler-codegen/nova_rt/alloc_boehm.c; RT=compiler-codegen/nova_rt/runtime.c
[ -n "$(git diff -- "$RT")" ] || { echo "правка KR не в дереве"; exit 1; }
git diff -- "$RT" > "$S/kr.patch"
cp "$AB" "$S/ab.keep.c"; cp "$RT" "$S/rt.keep.c"
# Возврат — сохранённой копией: проверяется сравнением с ней.
restore() { cp "$S/rt.keep.c" "$RT"; cp "$S/ab.keep.c" "$AB"; }
trap restore EXIT
python3 "$HERE/mk_nointercept.py" "$AB" "$S/ab_nointercept.c"
build() { rm -rf nova-cli/target/.nova-cache; NOVA_CACHE=0 nova-cli/target/release/nova build "$P" -o "$S/bin/$1" >/dev/null 2>&1; }
mkdir -p "$S/bin"
build A
cp "$S/ab_nointercept.c" "$AB"; build C; cp "$S/ab.keep.c" "$AB"
git apply -R "$S/kr.patch"
cp "$S/ab_nointercept.c" "$AB"; build B; cp "$S/ab.keep.c" "$AB"
# BP — то же, что B, с печатью реестра (KRROOT …): показывает, что диапазона
# воркеров в реестре нет. stderr носителя под печатью:
#   NOVA_MAXPROCS=4 NOVA_GC_INCREMENTAL=1 "$S/bin/BP" 2>&1 >/dev/null | grep KRROOT
python3 "$HERE/mk_nointercept.py" "$AB" "$S/ab_nointercept_print.c" print
cp "$S/ab_nointercept_print.c" "$AB"; build BP; cp "$S/ab.keep.c" "$AB"
build D
