#!/usr/bin/env bash
# argv: label bin maxprocs_var('' = no limit) n
label=$1; bin=$2; mp=$3; n=${4:-30}
segv=0; hang=0; ok=0; bad=0
for i in $(seq 1 "$n"); do
    if [ -n "$mp" ]; then env NOVA_MAXPROCS="$mp" NOVA_GC_INCREMENTAL=1 NOVA_GC_MARK_PINS=0 timeout 20 "$bin" >"$bin.out" 2>"$bin.err.$i"; rc=$?
    else env -u NOVA_MAXPROCS NOVA_GC_INCREMENTAL=1 NOVA_GC_MARK_PINS=0 timeout 20 "$bin" >"$bin.out" 2>"$bin.err.$i"; rc=$?; fi
    if [ $rc -eq 0 ] && ! grep -q finished "$bin.out"; then rc=99; fi
    rm -f "$bin.out"
    case $rc in 139) segv=$((segv+1));; 0) ok=$((ok+1));; 124) hang=$((hang+1));; *) bad=$((bad+1));; esac
    rm -f "$bin.err.$i"
    [ $((i % 10)) -eq 0 ] && echo "  $label mp=${mp:-none} $i/$n ok=$ok segv=$segv hang=$hang bad=$bad"
done
echo "RESULT $label mp=${mp:-none} ok=$ok SIGSEGV=$segv hang=$hang other=$bad of $n"
