#!/usr/bin/env bash
# Проба «gc-memory-soak»: растёт ли память из-за инкрементального режима
# сборщика (X4b). Носители -- минимальные программы и HTTP-пример агрегатора.
#
#   X4B_PART=build   собрать всё в $SCRATCH: шим gcstat.so (gcstat.c), sink.nv,
#                    phase_garbage, phase_keep, detachshare.nv, HTTP-пример
#                    aggregator с поднятым лимитом (aggregator-limit.patch).
#   X4B_PART=detach  захват значения в detach внутри тела spawn: 20 запросов
#                    к примерy aggregator КАК ЕСТЬ (лимит 16) -> после 15-го
#                    «пустой ответ» (curl 52); затем detachshare.nv.
#   X4B_PART=soak    профиль Канопуса (3 запроса / 5 с, новое соединение):
#                    aggregator в клетках =1 / =0 / =auto / =1 без нагрузки,
#                    X4B_MIN минут (по умолчанию 25); клетки идут параллельно.
#   X4B_PART=burst   профиль x10 без WebSocket: пачка 27 соединений, пауза
#                    50 мс; клетки =1 / =0 / =1 + полная сборка раз в 5 с.
#   X4B_PART=phase   одна длинная фаза выделений без парковок: 3,45 ГБ мусора
#                    (=1 / =0 / auto / GC_DONT_GC=1) и 25 млн живых строк
#                    (=1 / =0); в конце одна принудительная полная сборка.
# Нужны NOVA_REPO_ROOT и SCRATCH. Oracle-контроль: те же носители, собранные
# компилятором Oracle рядом (в задании -- 91266613e), бинарник подаётся вручную.
# Все числа -- с NOVA_CACHE=0; дампы core выключены.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
export SCRATCH="${SCRATCH:?укажи временный каталог}"
S="$SCRATCH"; mkdir -p "$S/shim" "$S/bin" "$S/tmp" "$S/out"
export TMPDIR="$S/tmp" NOVA_CACHE=0
export X4B_SHIM="$S/shim/gcstat.so"
NOVA="$ROOT/nova-cli/target/release/nova"
build() { rm -rf "$ROOT/nova-cli/target/.nova-cache"; (cd "$ROOT" && "$NOVA" build "$1" -o "$S/bin/$2") >/dev/null 2>"$S/out/build-$2.log" || { echo "сборка не удалась: $2"; tail -3 "$S/out/build-$2.log"; return 1; }; }
case "${X4B_PART:?}" in
build)
    gcc -shared -fPIC -O2 -DGC_THREADS "$HERE/gcstat.c" -o "$X4B_SHIM" -lgc -lpthread || exit 1
    build "$HERE/sink.nv" sink || exit 1
    build "$HERE/phase_garbage/main.nv" phase_garbage || exit 1
    build "$HERE/phase_keep/main.nv" phase_keep || exit 1
    build "$HERE/detachshare.nv" detachshare || exit 1
    # Форма «detach внутри тела spawn»: в дереве не компилируется (C-ошибка
    # `_nova_detach_N_box_c` необъявлен) -- это вторая находка, см. отчёт.
    build "$HERE/detachshare_spawn.nv" detachshare_spawn || grep -m1 "error:" "$S/out/build-detachshare_spawn.log" | cut -c1-160
    A="$ROOT/examples/flagship/aggregator/src"
    build "$A/main.nv" aggr_asis || exit 1
    # Копия примера с лимитом 1e9 живёт в дереве только на время сборки.
    # Копия примера (модуль maindbg, лимит 1e9) живёт в дереве только на время сборки.
    cp "$A/main.nv" "$S/main.keep.nv"
    trap 'cp "$S/main.keep.nv" "$A/main.nv"; rm -f "$A/maindbg.nv"' EXIT
    sed -e 's/^module main$/module maindbg/' -e 's/^const MAX_INFLIGHT_CONNS = 16$/const MAX_INFLIGHT_CONNS = 1000000000/' \
        "$A/main.nv" > "$A/maindbg.nv"
    build "$A/maindbg.nv" aggr_limit
    cp "$S/main.keep.nv" "$A/main.nv"; rm -f "$A/maindbg.nv"; trap - EXIT
    git -C "$ROOT" status --short -- "$A"
    ls -la "$S/bin" "$X4B_SHIM"
    ;;
detach)
    cd "$S/tmp"
    env AGGREGATOR_PORT=19101 "$S/bin/aggr_asis" > d.out 2>/dev/null & srv=$!
    sleep 3; ok=0; bad=0
    for i in $(seq 1 20); do curl -s -m 3 -o /dev/null http://127.0.0.1:19101/ && ok=$((ok+1)) || bad=$((bad+1)); done
    kill $srv 2>/dev/null
    echo "aggregator как есть: обслужено $ok, отброшено $bad из 20 (лимит MAX_INFLIGHT_CONNS = 16)"
    for i in 1 2 3; do "$S/bin/detachshare"; done
    ;;
soak)
    M="${X4B_MIN:-25}"
    bash "$HERE/soak2.sh" A_inc1 "$S/bin/aggr_limit" 19011 $M NOVA_GC_INCREMENTAL=1 &
    bash "$HERE/soak2.sh" A_inc0 "$S/bin/aggr_limit" 19012 $M NOVA_GC_INCREMENTAL=0 &
    bash "$HERE/soak2.sh" A_auto "$S/bin/aggr_limit" 19013 $M NOVA_GC_INCREMENTAL=auto &
    X4B_IDLE=1 bash "$HERE/soak2.sh" A_inc1idle "$S/bin/aggr_limit" 19015 $M NOVA_GC_INCREMENTAL=1 &
    wait
    for c in A_inc1 A_inc0 A_auto A_inc1idle; do echo "== $c"; cat "$S/out/$c.rss"; grep GCSTAT "$S/out/$c.err" | tail -1 | cut -c1-200; done
    ;;
burst)
    M="${X4B_MIN:-20}"
    bash "$HERE/soak3.sh" B_inc1 "$S/bin/aggr_limit" 19021 $M 27 NOVA_GC_INCREMENTAL=1 &
    bash "$HERE/soak3.sh" B_inc0 "$S/bin/aggr_limit" 19022 $M 27 NOVA_GC_INCREMENTAL=0 &
    bash "$HERE/soak3.sh" B_inc1gcol "$S/bin/aggr_limit" 19023 $M 27 NOVA_GC_INCREMENTAL=1 X4B_GCOLLECT=5 &
    wait
    for c in B_inc1 B_inc0 B_inc1gcol; do echo "== $c"; cat "$S/out/$c.rss"; grep GCSTAT "$S/out/$c.err" | tail -1 | cut -c1-200; done
    ;;
phase)
    for cell in "g_inc1 phase_garbage NOVA_GC_INCREMENTAL=1" "g_inc0 phase_garbage NOVA_GC_INCREMENTAL=0" \
                "g_auto phase_garbage NOVA_GC_INCREMENTAL=auto" "g_dont phase_garbage GC_DONT_GC=1 NOVA_GC_INCREMENTAL=1"; do
        set -- $cell; bash "$HERE/phase.sh" "$1" "$S/bin/$2" 24 "${@:3}"
    done
    for cell in "k_inc1 phase_keep NOVA_GC_INCREMENTAL=1" "k_inc0 phase_keep NOVA_GC_INCREMENTAL=0"; do
        set -- $cell; bash "$HERE/phase.sh" "$1" "$S/bin/$2" 60 "${@:3}"
    done
    ;;
*) echo "неизвестная X4B_PART"; exit 2;;
esac
