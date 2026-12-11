#!/usr/bin/env bash
# Проба «время марка»: доказательство условия умолчания «инкрементальный режим
# включается только на libgc без лимита времени марка»
# (_nova_gc_incremental_needs_no_protection, alloc_boehm.c).
#
# Нужна libgc с лимитом: bdw-gc v8.2.6 без PARALLEL_MARK (лимит по умолчанию
# 50 мс — alloc.c:200), собранная в скретче:
#   cmake -S <src> -B <build> -Denable_parallel_mark=OFF -Dbuild_cord=OFF \
#         -Dbuild_tests=OFF -Denable_cplusplus=OFF -Dbuild_docs=OFF ...
# и шим, снимающий лимит при той же библиотеке (контроль):
#   unlimit.so — конструктор зовёт GC_set_time_limit(GC_TIME_UNLIMITED).
#
# Четыре клетки, NOVA_GC_INCREMENTAL=auto (то есть решает проба libgc),
# носитель cancel-vs-handoff-segv, N прогонов, NOVA_MAXPROCS=2:
#   A — дерево как есть (условие есть), libgc с лимитом 50 мс;
#   B — условие снято (скретч-копия alloc_boehm.c), libgc с лимитом 50 мс;
#   C — условие снято, libgc с лимитом, лимит снят шимом (тот же билд libgc);
#   D — условие снято, libgc с лимитом, NOVA_GC_INCREMENTAL=0.
# Гипотеза (по строкам GC_stopped_mark): B падает, A, C, D чисты.
# Печать «режим»: одна строка журнала libgc (GC_VERBOSE) — есть ли частичные
# сборки. Дампы core выключены (ulimit -c 0).
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
S="${SCRATCH:?укажи временный каталог}"
L50="${X3_LIBGC_DIR:?укажи каталог с libgc.so лимитом 50 мс}"
UNL="${X3_UNLIMIT:?укажи путь к unlimit.so}"
MODE="${X3_MODE:?укажи путь к mode.so (печать режима libgc на выходе)}"
# Носитель по умолчанию — cancel-vs-handoff-segv (печать finished); второй —
# проба нити GC gc-static-root-last-page.nv (печать ok): 2 млн строк, марк длиннее.
CARRIER="${X3_CARRIER:-$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv}"
CHECK="${X3_CHECK:-finished}"
mkdir -p "$S/bin" "$S/tmp"; export TMPDIR="$S/tmp"
NOVA="$ROOT/nova-cli/target/release/nova"
AB="$ROOT/compiler-codegen/nova_rt/alloc_boehm.c"
N="${N:-30}"
build() { rm -rf "$ROOT/nova-cli/target/.nova-cache"; (cd "$ROOT" && NOVA_CACHE=0 "$NOVA" build "$1" -o "$S/bin/$2") >/dev/null 2>"$S/bin/$2.log" || { echo "проба: сборка не удалась ($2)"; tail -3 "$S/bin/$2.log"; return 1; }; }
cp "$AB" "$S/ab.keep.c"; trap 'cp "$S/ab.keep.c" "$AB"' EXIT
build "$CARRIER" T0 || exit 1
python3 - "$AB" "$S/ab_nocond.c" <<'EOF'
import sys
s=open(sys.argv[1],encoding='utf-8').read()
a="_exit(GC_get_time_limit() == GC_TIME_UNLIMITED ? 0 : 3);"
assert s.count(a)==1
open(sys.argv[2],'w',encoding='utf-8').write(s.replace(a,"_exit(0);"))
EOF
cp "$S/ab_nocond.c" "$AB"; build "$CARRIER" T1; cp "$S/ab.keep.c" "$AB"
[ -x "$S/bin/T1" ] || exit 1
mode() {  # argv: label bin [env...] — режим libgc и число сборок одного прогона
    local o
    o="$(cd "$S/tmp" && env NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL=auto NOVA_GC_MARK_PINS=0 \
        LD_LIBRARY_PATH="$L50" LD_PRELOAD="$MODE" "${@:3}" timeout 60 "$1" 2>&1 >/dev/null | grep X4MODE)"
    echo "   режим $2: ${o:-нет строки X4MODE}"
}
cell() {  # argv: label bin n [env...]
    local label=$1 bin=$2 n=$3 ok=0 segv=0 hang=0 bad=0 rc i; shift 3
    for i in $(seq 1 "$n"); do
        (cd "$S/tmp" && env NOVA_MAXPROCS=2 NOVA_GC_MARK_PINS=0 NOVA_GC_INCREMENTAL=auto \
            LD_LIBRARY_PATH="$L50" "$@" timeout 20 "$bin" >"$S/tmp/o" 2>/dev/null); rc=$?
        if [ $rc -eq 0 ] && grep -q "$CHECK" "$S/tmp/o"; then ok=$((ok+1)); else case $rc in
            139) segv=$((segv+1));; 0|124) hang=$((hang+1));; *) bad=$((bad+1));; esac; fi
        [ $((i % 10)) -eq 0 ] && echo "  $label $i/$n ok=$ok segv=$segv hang=$hang bad=$bad"
    done
    echo "RESULT $label ok=$ok SIGSEGV=$segv hang=$hang other=$bad of $n"
}
mode "$S/bin/T0" A
mode "$S/bin/T1" B
mode "$S/bin/T1" C LD_PRELOAD="$UNL"
mode "$S/bin/T1" E LD_PRELOAD="$X3_ZERO"
echo "RESULT клетка A — условие есть, libgc 50 мс:"; cell A "$S/bin/T0" "$N"
echo "RESULT клетка B — условие снято, libgc 50 мс:"; cell B "$S/bin/T1" "$N"
echo "RESULT клетка C — условие снято, лимит снят шимом:"; cell C "$S/bin/T1" "$N" LD_PRELOAD="$UNL"
echo "RESULT клетка D — условие снято, NOVA_GC_INCREMENTAL=0:"; cell D "$S/bin/T1" "$N" NOVA_GC_INCREMENTAL=0

if [ -n "${X3_ZERO:-}" ]; then
    # E — предел класса: лимит 0 мс, марк бросается сразу же, сборка всегда идёт при бегущем мутаторе.
    echo "RESULT клетка E — условие снято, libgc 50 мс, лимит 0 шимом:"; cell E "$S/bin/T1" "$N" LD_PRELOAD="$X3_ZERO"
fi
