#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Start the operator thread on demand and follow its batch. No automatic retries.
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
read_operator
if [[ $state != idle ]]; then
    echo "Поток $thread в состоянии $state. Вторую партию не запускаю."
    exit 1
fi
project=$(jq -er '.thread.projectId | select(test("^proj_[a-zA-Z0-9_-]+$"))' <<<"$operator")
root=$(mktemp -d "$home/managed.XXXXXXXX")
echo "Carina Pilot · $root"
bb thread tell "$thread" --mode auto --message-file - <<MSG
Старт Carina Pilot. Я владелец, запускаю одну рабочую партию. Ты управляешь ей целиком.
Проверь последние измерения, выбери класс по канону, подготовь задания и общий тест.
Каталог запуска $root. Подготовь в нём plan и пиши краткие обновления в operator.log.
Выполни PILOT_PROJECT=$project bash "$here/run-cycle.sh" "$pilot" "$root/plan" "$root/run".
Лично проверь дельты и результаты, исправь замечания, коммить по задачам. Без push, публикации и тегов.
В этом чате показывай этапы, итог, измерения и остаток. Не отправляй новый сигнал запуска себе.
MSG
echo 'Запрос передан. Ctrl+C отключает просмотр, работа в чате продолжится.'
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
for ((poll=0; ;poll++)); do
    flush
    read_operator
    case $state in
        idle)
            if ((started)) || [[ -s $root/operator.log || -s $root/run/decision ]]; then break; fi
            if ((poll >= 10)); then echo "Запуск не подтверждён. Проверь чат."; exit 1; fi ;;
        error|interrupted|blocked) echo "Состояние потока $state"; exit 1 ;;
        *) started=1 ;;
    esac
    sleep 4
done
flush
bb thread output "$thread"
