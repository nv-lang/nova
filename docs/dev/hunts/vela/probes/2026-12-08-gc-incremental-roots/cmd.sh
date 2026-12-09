#!/usr/bin/env bash
# Проба «gc-incremental-roots»: собрать полный носитель «cancel-vs-handoff-segv»
# из дерева $NOVA_REPO_ROOT и сравнить его при NOVA_MAXPROCS=2 в двух режимах
# сборщика, N прогонов на режим (timeout 20 с на прогон; чистый прогон — около 4 с):
#   1) NOVA_GC_INCREMENTAL=1 — инкрементальный режим включён явно (умолчание с
#      коммита 908f42516 — выключен);
#   2) NOVA_GC_INCREMENTAL=0 — полный сборщик.
# Считаются ok / SIGSEGV (код 139) / вис (код 124). Выход 0 — дефект жив: в
# режиме 1 есть хотя бы одно падение или вис, а в режиме 2 их нет. Выход 1 —
# режимы не различаются: дефект не воспроизводится (на дереве с смягчением
# alloc_boehm.c так и должно быть). Дерево без правки токена (до 9b43c2238)
# красно в обоих режимах — это другая запись реестра.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
cd "$ROOT"
N="${N:-30}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
count() { # $1 = режим сборщика; печатает «ok / SIGSEGV / вис», кладёт bad в LAST
    local segv=0 hang=0 ok=0 bad=0 rc out
    for i in $(seq 1 "$N"); do
        out="$(NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL="$1" timeout 20 "$BIN/probe" 2>/dev/null)"; rc=$?
        case "$rc" in
            139) segv=$((segv+1));;
            124) hang=$((hang+1));;
            0) if printf '%s' "$out" | grep -q finished; then ok=$((ok+1)); else bad=$((bad+1)); fi;;
            *) bad=$((bad+1));;
        esac
    done
    echo "проба: NOVA_GC_INCREMENTAL=$1 — ok=$ok SIGSEGV=$segv вис=$hang иных=$bad из $N (NOVA_MAXPROCS=2)"
    LAST=$((segv + hang + bad))
}
count 1; on="$LAST"
count 0; off="$LAST"
[ "$on" -gt 0 ] && [ "$off" -eq 0 ]
