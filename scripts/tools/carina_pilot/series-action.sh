#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Acting tool for CarinaSeries. A failure never replays a submission.
set -euo pipefail
case "${1:?action}" in
    Wait) sleep 4; exit 0 ;;
    Busy|Fault) echo "Pilot: $1 ($thread, $state)" >&2; exit 1 ;;
    Stop|Finish) echo "Pilot: $1" >&2; exit 0 ;;
    Start|Next|Park) ;;
    *) exit 2 ;;
esac
if [[ -n ${thread:-} ]]; then exec 2>"$session/delivery.err"; fi
# Reserve one submission per predecessor before any irreversible I/O.
key=first
if [[ $1 != Start ]]; then key=$(basename "$previous"); fi
[[ ! -e $session/send-$key ]] || { echo "Pilot: send-$key already reserved" >&2; exit 1; }
base=$(git rev-parse HEAD)
root=$(mktemp -d "$home/managed.XXXXXXXX")
printf '%s\n' "$base" > "$root/base"
export root
if ! "$here/focus.sh" snapshot; then
    echo "Pilot: проверка цели не прошла. Запрос не отправлен. См. $root" >&2
    exit 2
fi
if [[ $1 == Park ]]; then grep -Fxq $'next\tDeferred' "$root/focus.decision" && test -s "$root/focus.required" || exit 2; fi
# Persist intent before contacting bb. A failed or interrupted delivery is ambiguous.
mkdir "$session/send-$key"
printf '%s\n' "$root" > "$session/send-$key/target"
printf "%s\n" "$session" > "$root/sending"
python3 -IB "$here/intent.py" freeze "$session" "$key" - <<MSG
Старт Carina Pilot. Режим $mode. Цель серии — проверенный кандидат Карины 0.2.5. Рубеж 100/118 по выдаче C промежуточный. Продолжай работу до готовности кандидата.
Предыдущий запуск — $previous. $(cat "$root/focus.message")
Запиши ключ выбранного или контрольного файла одной строкой в plan/focus. Решай препятствия по канону целыми классами. Проверь emit, сборку C в объект, линковку, запуск и ожидаемое поведение отдельно.
Сохрани замер carina-examples.py в $root/verified. При нативной приёмке повтори аудит всех результатов C, сравни с предыдущим проверенным отчётом через Pilot --native. До подтверждения исполнения сохраняй закрепление. После успеха запиши следующий проверенный ключ Repair или Regression в $home/$thread.native атомарно. При NativeGatePassed сними нативное закрепление и переходи к пакетам и остальным условиям выпуска.
Каталог запуска $root. Подготовь в нём plan и пиши краткие обновления в operator.log.
Для каждой записи используй source "$here/read-bb.sh" и printf '%s\n' "текст" | pilot_log >> "$root/operator.log". Время проставляет хост.
В plan/overview опиши для человека цель партии, почему выбраны эти задачи, влияние на релиз, критерий приёмки и остаток до цели.
Первая строка каждого N.task — короткое название и цель задачи: она показывается в progress вместо одного номера.
Выполни PILOT_PROJECT=$project bash "$here/run-cycle.sh" "$pilot" "$root/plan" "$root/run".
Перед решением о сборке подготовь комплект из корня репозитория через "$pilot" --prepare "$here/machines/archive.alula.md" "$here/registry/archive.md" ДЕРЕВО АРХИВ_ИСХОДНИКОВ_024 АРХИВ_LINUX_024 "$root/prepared". Используй абсолютные пути. Только Prepared допускает complete=1. Составь манифест по "$root/prepared/source" и "$root/prepared/seed.tgz" и используй именно их для сборки. При восстановлении используй prepared внутри нового каталога восстановления.
В plan/accept только быстрые общие проверки. До окончания ревью не запускай самосборку. После ReadyForIntegrator и личной проверки заполни $root/build.facts по README «Одна сборка после ревью». Выполни "$pilot" --publish "$here/machines/build.alula.md" "$here/registry/series.md" "$root/build.facts" inputs "$root/build.inputs" action "$root/build.action". Build — одна самосборка всей партии, Reuse — взять проверенный бинарник. Старую попытку не повторяй. После подтверждённого сбоя сборки (BuildFailed) или регрессии при проверке собранного компилятора (ChecksFailed) исправь причину без ожидания владельца. После ревью изменённого дерева выполни процедуру «Восстановление сборки» из README для каждого нового исправления. После BuildFailed под блокировкой серии выполни bash "$here/reserve-repair.sh" "$root" ДЕРЕВО, добавь выданный history.facts к новым build.facts. При отказе резервирования или неизвестном исходе сверь журнал и не запускай сборку. Обязательные замеры остаются.
При Build запускай только nova-heavy-slot --targeted "$pilot" --selfhost "$here/machines/selfhost.alula.md" "$here/registry/selfhost.md" "$root" с записью stdout и stderr в build.log. Для восстановления подставь новый каталог восстановления. Следуй README «Самосборка под управлением Алулы». Только код 0 и ReadyForPackages открывают замеры нового бинарника. Повторный запуск запрещён.
После допуска к замерам сравни отчёты 18 пакетов через "$pilot" --packages "$here/machines/packages.alula.md" "$here/registry/packages.md" "$here/packages-18.tsv" ПРЕЖНИЙ_ЗАМЕР НОВЫЙ_ЗАМЕР. Сохрани результат в "$root/packages.decision". Следуй README «Проверка внешних пакетов». Для Repair или Regression запиши код пакета и понятное название задачи в operator.log.
Лично проверь дельты и результаты, исправь замечания. Без публикации релиза и тегов.
После успешной проверки каждой задачи из корня репозитория запусти "$pilot" --checkpoint "$here/machines/checkpoint.alula.md" "$here/registry/checkpoint.md" save ВЕТКА БАЗА ФАЙЛ_СООБЩЕНИЯ ПУТИ. Подставь текущую ветку bb/, проверенный полный SHA до задачи, абсолютный файл английского сообщения и только проверенные имена файлов. Новые файлы предварительно добавь поимённо.
Pushed подтверждает push в origin. Если получен NoOrigin, укажи отложенную отправку в operator.log и продолжай. При иных ошибках проверь историю и удалённую ветку, не повторяй коммит вслепую.
В этом чате показывай этапы, итог, измерения и остаток. Не отправляй новый сигнал запуска себе.
Архивируй завершённые дочерние потоки этой партии и освободи временные копии, сохранив дельты и отчёты.
После личной приёмки, успешной проверки и коммита, если цель ещё не достигнута,
выполни git rev-parse HEAD > "$root/accepted". Следующую партию запустит оболочка.
Создай "$root/stop" только при указании владельца остановиться или после проверки кандидата (нативная приёмка, 18/18 нормативных исходов пакетов, стражи, отсутствие регрессий и ICE, самосборка без Oracle на Linux и Windows). Не останавливай серию по счётчику C.
При блокировке опиши причину в operator.log и не подтверждай приёмку.
MSG
if [[ -n ${PILOT_ALULA_HANDOFF:-} ]]; then
    [[ $PILOT_ALULA_HANDOFF == /* && -x $PILOT_ALULA_HANDOFF ]]
    mkdir -p "$session/alula-claims" "$session/alula-delivery"
    "$PILOT_ALULA_HANDOFF" deliver "$session" "$key" "$thread" "$(type -P bb)"
else
    bb thread tell "$thread" --mode auto --message-file - <"$session/send-$key/intent/body"
fi
mv -T "$root/sending" "$root/sent"
printf '%s\n' "$root" > "$session/current.tmp"
mv -T "$session/current.tmp" "$session/current"
