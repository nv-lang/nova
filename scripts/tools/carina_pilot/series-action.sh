#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Acting tool for CarinaSeries. A failure never replays a submission.
set -euo pipefail
case "${1:?action}" in
    Wait) sleep 4; exit 0 ;;
    Busy|Fault) echo "Pilot: $1 ($thread, $state)" >&2; exit 1 ;;
    Stop|Finish) echo "Pilot: $1" >&2; exit 0 ;;
    Start|Next) ;;
    *) exit 2 ;;
esac
# Reserve one submission per predecessor before any irreversible I/O.
key=first
if [[ $1 == Next ]]; then key=$(basename "$previous"); fi
mkdir "$session/send-$key"
base=$(git rev-parse HEAD)
root=$(mktemp -d "$home/managed.XXXXXXXX")
printf '%s\n' "$base" > "$root/base"
export root
"$here/focus.sh" snapshot
bb thread tell "$thread" --mode auto --message-file - <<MSG
Старт Carina Pilot. Режим $mode. Выполни очередную партию для достижения 100/118 актуализированных примеров с C. Ты управляешь ей целиком.
Предыдущий запуск — $previous. $(cat "$root/focus.message")
Запиши ключ выбранного файла (например L001) одной строкой в plan/focus. Весь план должен вести к выдаче C именно на этом файле. Решай препятствия по канону целыми классами. Покажи результат emit, отдельно линковку и запуск.
Сохрани замер carina-examples.py в $root/verified. Смена цели допускается после выдачи C или документированного внешнего препятствия по правилам README Pilot.
Каталог запуска $root. Подготовь в нём plan и пиши краткие обновления в operator.log.
В plan/overview опиши для человека цель партии, почему выбраны эти задачи, влияние на релиз, критерий приёмки и остаток до цели.
Первая строка каждого N.task — короткое название и цель задачи: она показывается в progress вместо одного номера.
Выполни PILOT_PROJECT=$project bash "$here/run-cycle.sh" "$pilot" "$root/plan" "$root/run".
Лично проверь дельты и результаты, исправь замечания, коммить по задачам. Без push, публикации и тегов.
В этом чате показывай этапы, итог, измерения и остаток. Не отправляй новый сигнал запуска себе.
Архивируй завершённые дочерние потоки этой партии и освободи временные копии, сохранив дельты и отчёты.
После личной приёмки, успешной проверки и коммита, если цель ещё не достигнута,
выполни git rev-parse HEAD > "$root/accepted". Следующую партию запустит оболочка.
При достижении цели или указании владельца остановиться создай "$root/stop".
При блокировке опиши причину в operator.log и не подтверждай приёмку.
MSG
printf '%s\n' "$root" > "$session/current"
