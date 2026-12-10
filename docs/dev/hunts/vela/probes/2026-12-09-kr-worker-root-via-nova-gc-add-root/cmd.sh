#!/usr/bin/env bash
# Проба «kr-worker-root»: оба корня runtime.c (массив воркеров, область сирот)
# регистрируются через nova_gc_add_root и попадают в реестр alloc_boehm.c.
#
# Часть 1 (всегда): собрать носитель cancel-vs-handoff-segv из дерева
# NOVA_REPO_ROOT и прогнать его в трёх клетках — NOVA_MAXPROCS=2, 4 и без
# лимита, — по N прогонов, NOVA_GC_INCREMENTAL=1, NOVA_GC_MARK_PINS=0.
# Печатает ok / SIGSEGV / вис / иные. Выход 0 — ни одного не-ok.
#
# Часть 2 (KR_VARIANTS=1): пять бинарников рантайма из одного дерева, каждый
# своим бинарником (build_variants.sh меняет файлы дерева и возвращает их):
#   A — nova_gc_add_root, перехват GC_add_roots включён (правка в дереве);
#   C — nova_gc_add_root, перехват ВЫКЛЮЧЕН (mk_nointercept.py);
#   B — старые вызовы GC_add_roots, перехват выключен (RED-сторона класса);
#   BP — то же с печатью реестра: диапазона воркеров в нём нет;
#   D — база: старые вызовы, перехват включён.
# Нужна правка KR в рабочем дереве, не в коммите; файлы возвращаются.
#
# Часть 3 (KR_PRINT=1): печать реестра (mk_print.py) и печати на местах
# вызова runtime.c: KRSITE … должно совпасть с одной из строк KRROOT.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
N="${N:-30}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
CARRIER="$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv"
build() { rm -rf "$ROOT/nova-cli/target/.nova-cache"; (cd "$ROOT" && NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build "$1" -o "$BIN/$2") >/dev/null 2>&1 || { echo "проба: сборка не удалась ($2)"; exit 1; }; }
# Для A/B/C/BP/D правка KR должна лежать в дереве НЕЗАКОММИЧЕННОЙ; бинарники
# остаются в $SCRATCH/bin (по умолчанию — временный каталог пробы).
[ -z "${KR_VARIANTS:-}" ] || SCRATCH="${SCRATCH:-$BIN}" bash "$HERE/build_variants.sh" || exit 1

# Область сирот регистрируется лениво: её печатает фикстура с detach.
# Файлы возвращаются сохранённой копией: печать стоит вплотную к строкам
# правки KR, и `git apply -R` на таком дереве не накладывается.
[ -z "${KR_PRINT:-}" ] || {
    AB="$ROOT/compiler-codegen/nova_rt/alloc_boehm.c"; RT="$ROOT/compiler-codegen/nova_rt/runtime.c"
    git -C "$ROOT" diff --quiet -- "$AB" || { echo "KR_PRINT: alloc_boehm.c грязный"; exit 1; }
    [ -n "$(git -C "$ROOT" diff -- "$RT")" ] || { echo "KR_PRINT: правка KR не в дереве"; exit 1; }
    cp "$AB" "$BIN/ab.keep.c"; cp "$RT" "$BIN/rt.keep.c"
    python3 "$HERE/mk_print.py" "$AB" "$BIN/ab_print.c"
    python3 "$HERE/mk_site_print.py" "$RT" "$BIN/runtime_print.c"
    cp "$BIN/ab_print.c" "$AB"; cp "$BIN/runtime_print.c" "$RT"
    build "$CARRIER" p
    build "$ROOT/spec_tests/conformance/standalone/detach_mut_capture_eager_box.nv" orphan
    cp "$BIN/ab.keep.c" "$AB"; cp "$BIN/rt.keep.c" "$RT"
    echo "== носитель (KRSITE workers … = одна из строк KRROOT):"
    (cd /tmp && NOVA_MAXPROCS=4 NOVA_GC_INCREMENTAL=1 timeout 60 "$BIN/p" 2>&1 >/dev/null | grep -E "KRSITE|KRROOT" | tail -3)
    echo "== detach (KRSITE orphan … = последняя строка KRROOT):"
    (cd /tmp && NOVA_GC_INCREMENTAL=1 timeout 60 "$BIN/orphan" 2>&1 >/dev/null | grep -E "KRSITE|KRROOT" | tail -3)
}
build "$CARRIER" probe
rc=0
for mp in 2 4 ""; do
    out="$(bash "$HERE/run.sh" probe "$BIN/probe" "$mp" "$N" | grep ^RESULT)"
    echo "$out"; echo "$out" | grep -q "ok=$N " || rc=1
done
exit $rc
