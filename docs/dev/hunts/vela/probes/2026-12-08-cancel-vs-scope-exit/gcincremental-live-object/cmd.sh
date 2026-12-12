#!/usr/bin/env bash
# Проба «gcincremental-live-object»: собрать полный носитель
# «cancel-vs-handoff-segv» из дерева $NOVA_REPO_ROOT и сравнить его при
# NOVA_MAXPROCS=2 в режимах сборщика NOVA_GC_INCREMENTAL=1 (инкрементальный
# включён явно) и =0 (полный), N прогонов на режим. Считаются падения (код 139)
# и висения (код 124). Выход 0 — дефект жив: при =1 есть падение или вис, при
# =0 их нет. Выход 1 — режимы не различаются: на дереве со смягчением
# alloc_boehm.c так и должно быть, а на дереве без исправления гонки токена
# (до 9b43c2238) носитель красен в обоих режимах (другая запись реестра).
#
# История: первая версия считала только падения при NOVA_MAXPROCS=4 и была
# слабым носителем (0 из 12 у координатора в трёх режимах); с NOVA_MAXPROCS=2
# нить WG сняла 22 ok / 3 SIGSEGV / 5 висов из 30 при =1 и 30 / 0 / 0 при =0.
# Та же проба в каталоге hunts/vela/probes/2026-12-08-gc-incremental-roots/
# (cmd.sh) — носитель записи о SIGSEGV, зависящем от инкрементального режима.
#
# Прямое доказательство утраты — патч dlink.patch рядом: исчезающая ссылка
# Boehm на каждый выросший массив записей латча; применяется вручную
# (git apply dlink.patch), сборка и прогоны носителя печатают «DLINK MIDRUN …
# TAKEN by the collector», затем git apply -R dlink.patch. Патч меняет
# рантайм — только во временном дереве.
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
count() { # $1 = режим для отчёта; $2 = NOVA_GC_INCREMENTAL; печатает число отказов
    local label="$1" bad=0 rc
    for i in $(seq 1 "$N"); do
        env NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL="$2" timeout 20 "$BIN/probe" >/dev/null 2>&1; rc=$?
        case "$rc" in 139|124) bad=$((bad+1));; esac
    done
    echo "проба: $label — падений и висов $bad из $N (NOVA_MAXPROCS=2)"
    LAST="$bad"
}
count "NOVA_GC_INCREMENTAL=1" 1; d="$LAST"
count "NOVA_GC_INCREMENTAL=0" 0; a="$LAST"
[ "$d" -gt 0 ] && [ "$a" -eq 0 ]
