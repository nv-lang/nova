#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Follow successive accepted batches. Never replay a failed request.
set -euo pipefail
umask 077
thread=${1:?operator thread id}
home=${2:?absolute session scratch directory}
here=$(cd "$(dirname "$0")" && pwd)
pilot=${3:-$here/target/pilot}
[[ $pilot == /* && -x $pilot ]] || { echo "Missing pilot binary: $pilot" >&2; exit 2; }
[[ $home == /* && -d $home && $thread =~ ^thr_[a-z0-9]+$ ]]
read_operator() {
    if ! operator=$(bb thread show "$thread" --json); then
        echo "Не удалось получить состояние $thread. Проверьте подключение к bb и BB_SERVER_URL." >&2
        return 2
    fi
    state=$(jq -er '.thread.status | strings | select(length > 0)' <<<"$operator") || return 2
}
exec 9>"$home/managed.lock"
flock -n 9 || { echo "Pilot уже работает в этом каталоге."; exit 1; }
mode=${PILOT_MODE:-continuous}
[[ $mode == once || $mode == continuous ]] || exit 2
trap 'echo "Pilot остановлен. Уже выданная работа продолжится в чате."; exit 0' INT TERM
previous="начальная партия"
run_batch() {
read_operator
if [[ $state != idle ]]; then
    echo "Поток $thread в состоянии $state. Вторую партию не запускаю."
    exit 1
fi
project=$(jq -er '.thread.projectId | select(test("^proj_[a-zA-Z0-9_-]+$"))' <<<"$operator")
base=$(git rev-parse HEAD)
root=$(mktemp -d "$home/managed.XXXXXXXX")
echo "Carina Pilot · $root"
bb thread tell "$thread" --mode auto --message-file - <<MSG
Старт Carina Pilot. Режим $mode. Выполни очередную партию для достижения 100/118 актуализированных примеров с C. Ты управляешь ей целиком.
Предыдущий запуск — $previous. Проверь последние измерения, выбери класс по канону, подготовь задания и общий тест.
Каталог запуска $root. Подготовь в нём plan и пиши краткие обновления в operator.log.
Выполни PILOT_PROJECT=$project bash "$here/run-cycle.sh" "$pilot" "$root/plan" "$root/run".
Лично проверь дельты и результаты, исправь замечания, коммить по задачам. Без push, публикации и тегов.
В этом чате показывай этапы, итог, измерения и остаток. Не отправляй новый сигнал запуска себе.
Архивируй завершённые дочерние потоки этой партии и освободи временные копии, сохранив дельты и отчёты.
После личной приёмки, успешной проверки и коммита, если цель ещё не достигнута,
выполни git rev-parse HEAD > "$root/accepted". Следующую партию запустит оболочка.
При достижении цели или указании владельца остановиться создай "$root/stop".
При блокировке опиши причину в operator.log и не подтверждай приёмку.
MSG
echo 'Запрос передан. Ctrl+C остановит цикл после текущего запроса.'
declare -A seen=()
flush() {
    for f in "$root/operator.log" "$root/run/progress" "$root/run/decision"; do
        [[ -f $f ]] || continue
        n=$(wc -l < "$f")
        old=${seen[$f]:-0}
        if ((n > old)); then sed -n "$((old+1)),${n}p" "$f"; seen[$f]=$n; fi
    done
}
started=0
reported=0
for ((poll=0; ;poll++)); do
    flush
    if [[ -e $root/stop ]]; then echo "Цикл завершён оператором."; exit 0; fi
    read_operator
    case $state in
        idle)
            if ((started)) || [[ -s $root/operator.log || -s $root/run/decision ]]; then
                if ((!reported)); then
                    bb thread output "$thread"
                    reported=1
                    if [[ $mode == once ]]; then exit 0; fi
                    if [[ ! -s $root/accepted ]]; then echo "Ожидаю подтверждения приёмки партии в $root/accepted"; fi
                fi
                if [[ -s $root/accepted ]] && grep -Fxq $'next\tReadyForIntegrator' "$root/run/decision"; then
                    head=$(git rev-parse HEAD)
                    if [[ $head != "$base" && $(<"$root/accepted") == "$head" ]] &&
                        git merge-base --is-ancestor "$base" "$head"; then
                        echo "Принята партия $head. Перехожу к следующей."
                        previous=$root
                        return 0
                    fi
                fi
                if ((poll == 10)); then echo "Жду совпадения решения Pilot и подтверждённого коммита."; fi
            elif ((poll == 10)); then
                echo "Запуск пока не подтверждён. Жду без повторной отправки."
            fi ;;
        error|interrupted|blocked) echo "Состояние потока $state"; exit 1 ;;
        *) started=1 ;;
    esac
    sleep 4
done
}
while true; do run_batch; done
