#!/usr/bin/env bash
# Проба «gcincremental-live-object»: собрать полный носитель
# «cancel-vs-handoff-segv» из дерева $NOVA_REPO_ROOT и сравнить число падений
# при NOVA_MAXPROCS=4 в трёх режимах сборщика, N прогонов на режим:
#   1) режим по умолчанию рантайма;
#   2) NOVA_GC_INCREMENTAL=0 (полный сборщик);
#   3) GC_DONT_GC=1 (сборщик выключен).
# Выход 0 — в режиме по умолчанию падений больше, чем в режимах 2 и 3, и там
# их ноль: живые объекты теряет инкрементальный сборщик, а не гонка. Выход 1 —
# режимы не различаются (на машине, где libgc отвечает GC_PROTECTS_NONE, но
# следит за записью, так и должно быть). Прямое доказательство — патч
# dlink.patch рядом: исчезающая ссылка Boehm на каждый выросший массив
# записей латча; применяется вручную (git apply dlink.patch), сборка и прогоны
# носителя печатают «DLINK MIDRUN … TAKEN by the collector», затем
# git apply -R dlink.patch. Патч меняет рантайм — только во временном дереве.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
# `nova build` ищет nova.toml от текущего каталога: собираем из корня.
cd "$ROOT"
N="${N:-30}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
NOVA="$ROOT/nova-cli/target/release/nova"
"$NOVA" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
count() { # $1 = режим для отчёта; остальное — окружение; печатает число падений
    local label="$1"; shift
    local bad=0 rc
    for i in $(seq 1 "$N"); do
        env NOVA_MAXPROCS=4 "$@" timeout 20 "$BIN/probe" >/dev/null 2>&1; rc=$?
        case "$rc" in 0|124) ;; *) bad=$((bad+1));; esac
    done
    echo "проба: $label — падений $bad из $N (NOVA_MAXPROCS=4)"
    LAST="$bad"
}
count "режим по умолчанию" NOVA_GC_INCREMENTAL=1; d="$LAST"
count "NOVA_GC_INCREMENTAL=0" NOVA_GC_INCREMENTAL=0; a="$LAST"
count "GC_DONT_GC=1" GC_DONT_GC=1; b="$LAST"
[ "$d" -gt "$a" ] && [ "$d" -gt "$b" ] && [ "$a" -eq 0 ] && [ "$b" -eq 0 ]
