#!/usr/bin/env bash
# Проба «gc-add-roots-intercept»: перехват GC_add_roots снят, все корни идут
# через nova_gc_add_root (реестр + пересылка коллектору).
#
# Часть 1 (всегда): носитель cancel-vs-handoff-segv из дерева NOVA_REPO_ROOT,
# три клетки — NOVA_MAXPROCS=2, 4 и без лимита, — по N прогонов,
# NOVA_GC_INCREMENTAL=1, NOVA_GC_MARK_PINS=0. Печатает ok / SIGSEGV / вис / иные.
# Выход 0 — ни одного не-ok.
#
# Часть 2 (X4_PRINT=1): печать реестра (mk_print.py, скретч-копия файла):
# диапазон `_workers` — запись, длина n × sizeof(NovaWorker).
#
# Часть 3 (X4_RED=1): RED-сторона — старые вызовы runtime.c (GC_add_roots
# напрямую коллектору) и перехват, снятый образцом mk_nointercept.py нити KR
# (здесь — mk_red.py): реестр без диапазона `_workers`, та же серия носителя.
# RED снимается откатом: файлы дерева меняются только на время сборки
# и возвращаются сохранёнными копиями.
#
# Часть 4 (X4_STATIC=1): линковка со статической libgc. В скретч-каталог
# кладётся одна libgc.a, он подаётся как NOVA_GC_LIB_DIR: пустая main.
# X4_STATIC_BASE=<файл alloc_boehm.c базы> — тот же прогон на базе: конфликт
# символов GC_add_roots (RED). Дампы core выключены (ulimit -c 0).
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
N="${N:-30}"
SCR="${SCRATCH:?укажи временный каталог}"
mkdir -p "$SCR/bin" "$SCR/tmp"
export TMPDIR="$SCR/tmp"
BIN="$SCR/bin"
NOVA="$ROOT/nova-cli/target/release/nova"
CARRIER="$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv"
RUN="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-kr-worker-root-via-nova-gc-add-root/run.sh"
AB="$ROOT/compiler-codegen/nova_rt/alloc_boehm.c"
RT="$ROOT/compiler-codegen/nova_rt/runtime.c"
build() { rm -rf "$ROOT/nova-cli/target/.nova-cache"; (cd "$ROOT" && NOVA_CACHE=0 "$NOVA" build "$1" -o "$BIN/$2") >"$BIN/$2.log" 2>&1 || { echo "проба: сборка не удалась ($2)"; tail -3 "$BIN/$2.log"; return 1; }; }
registry() {  # argv: label binary — печать реестра носителя в трёх клетках
    for mp in 2 4 ""; do
        echo "== $1 mp=${mp:-none}"
        if [ -n "$mp" ]; then env NOVA_MAXPROCS="$mp" NOVA_GC_INCREMENTAL=1 NOVA_GC_MARK_PINS=0 timeout 60 "$2" 2>&1 >/dev/null | grep KRROOT | tail -2
        else env -u NOVA_MAXPROCS NOVA_GC_INCREMENTAL=1 NOVA_GC_MARK_PINS=0 timeout 60 "$2" 2>&1 >/dev/null | grep KRROOT | tail -2; fi
    done
}
series() {  # argv: label binary
    local rc=0 out
    for mp in 2 4 ""; do
        out="$(bash "$RUN" "$1" "$2" "$mp" "$N" | grep ^RESULT)"
        echo "$out"; echo "$out" | grep -q "ok=$N " || rc=1
    done
    return $rc
}
swap() {  # argv: tree-file keep-copy new-file
    cp "$1" "$2"; cp "$3" "$1"; SWAP_RESTORE="${SWAP_RESTORE:+$SWAP_RESTORE }$2 $1"
}
restore() {  # по цепочке swap: копия -> дерево
    while [ -n "${SWAP_RESTORE:-}" ]; do
        set -- $SWAP_RESTORE; k=$1; t=$2; shift 2; SWAP_RESTORE="$*"; cp "$k" "$t"
    done
}
trap restore EXIT

build "$CARRIER" G || exit 1
rc=0
[ -z "${X4_PRINT:-}" ] || {
    python3 "$HERE/mk_print.py" "$AB" "$SCR/ab_print.c" || exit 1
    swap "$AB" "$SCR/ab.keep.c" "$SCR/ab_print.c"
    build "$CARRIER" GP || exit 1
    cp "$SCR/ab.keep.c" "$AB"
    registry G "$BIN/GP"
}
if [ -n "${X4_RED:-}" ]; then
    python3 "$HERE/mk_red.py" "${X4_RED_BASE:?нужен alloc_boehm.c базы: X4_RED_BASE}" "$SCR/ab_red.c" || exit 1
    sed 's/nova_gc_add_root(/GC_add_roots(/g' "$RT" > "$SCR/rt_old.c"
    swap "$AB" "$SCR/ab.keep2.c" "$SCR/ab_red.c"
    swap "$RT" "$SCR/rt.keep.c" "$SCR/rt_old.c"
    build "$CARRIER" R || exit 1
    registry R "$BIN/R"
    series R "$BIN/R" || rc=1
    restore; SWAP_RESTORE=""
fi
if [ -n "${X4_STATIC:-}" ]; then
    mkdir -p "$SCR/static" && cp "${X4_STATIC_LIB:-/usr/lib/x86_64-linux-gnu/libgc.a}" "$SCR/static/"
    printf '// SPDX-License-Identifier: MIT OR Apache-2.0\nfn main() -> () {}\n' > "$SCR/empty.nv"
    # Только на время этой части: линковка берёт libgc из одного этого каталога.
    NOVA_GC_LIB_DIR="$SCR/static"; export NOVA_GC_LIB_DIR
    if [ -n "${X4_STATIC_BASE:-}" ]; then
        swap "$AB" "$SCR/ab.keep3.c" "$X4_STATIC_BASE"
        echo "== статическая libgc, база (перехват):"
        build "$SCR/empty.nv" empty_base_static || { echo "RED:"; grep -E "multiple definition|first defined here|linker command" "$BIN/empty_base_static.log" | cut -c1-400; }
        restore; SWAP_RESTORE=""
    fi
    echo "== статическая libgc, перехват снят:"
    build "$SCR/empty.nv" empty_new_static && echo "линковка со статической libgc: ok"
    echo -n "динамических libgc в бинарнике (0 = статическая): "; ldd "$BIN/empty_new_static" | grep -c libgc
    build "$SCR/empty.nv" empty_new_shared && echo "линковка с разделяемой libgc: ok"
    for b in empty_new_static empty_new_shared; do [ -x "$BIN/$b" ] || continue; "$BIN/$b"; echo "пуск $b rc=$?"; done
    unset NOVA_GC_LIB_DIR
fi
series G "$BIN/G" || rc=1
exit $rc
