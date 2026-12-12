#!/usr/bin/env bash
# Проба «gdb-address»: адресный снимок падения полного носителя под gdb.
# Собирает «cancel-vs-handoff-segv» из дерева $NOVA_REPO_ROOT, запускает под
# gdb (NOVA_MAXPROCS=2, NOVA_GC_INCREMENTAL=1, NOVA_GC_MARK_PINS=0 — реестр
# смягчения выключен, чтобы падение было и на дереве с ним) до первого SIGSEGV (не более
# RUNS запусков; прогон без падения обрывается через 12 с) и печатает для
# кадра nova_sched_wait_interrupted: владельца массива записей (смещение от
# _workers), ожидаемый размер (cap × sizeof(NovaPreCancel) = cap × 24) и
# фактические GC_base / GC_size
# этого адреса. Расхождение = блок перекроен под чужой объект. Сам gdb в конце
# падает (известный дефект пакетного режима).
# Выход 0 — SIGSEGV пойман и снимок напечатан; 1 — не пойман за RUNS.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
cd "$ROOT"
RUNS="${RUNS:-20}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
CMDS="$BIN/cmds.gdb"
cat > "$CMDS" <<'G'
set debuginfod enabled off
set pagination off
set confirm off
set environment NOVA_MAXPROCS 2
set environment NOVA_GC_INCREMENTAL 1
set environment NOVA_GC_MARK_PINS 0
handle SIGPWR nostop noprint pass
handle SIGXCPU nostop noprint pass
set startup-with-shell off
python import gdb,threading; threading.Timer(12.0, lambda: gdb.post_event(lambda: gdb.execute("interrupt"))).start()
run > /dev/null 2>&1
frame 1
p (long)scope - (long)&_workers[0]
p scope->pre_cancel_cap
p scope->pre_cancel_count
p scope->pre_cancels
p (long)scope->pre_cancel_cap * sizeof(NovaPreCancel)
p (void*)GC_base(scope->pre_cancels)
p (unsigned long)GC_size(scope->pre_cancels)
p rec->dl_block
p/x $_siginfo._sifields._sigfault.si_addr
G
for i in $(seq 1 "$RUNS"); do
    LOG="$BIN/gdb-$i.log"
    # The "Segmentation fault" the shell prints is gdb itself dying at the end
    # of a batch run: kept out of the output.
    { timeout 40 gdb -q -batch -x "$CMDS" "$BIN/probe" > "$LOG" 2>&1; } 2>/dev/null
    if grep -q 'signal SIGSEGV' "$LOG"; then
        echo "run $i: SIGSEGV"
        sed -n '/received signal SIGSEGV/,/^\$12=/p' "$LOG" | cut -c1-200
        exit 0
    fi
    echo "run $i: без падения"
done
exit 1
