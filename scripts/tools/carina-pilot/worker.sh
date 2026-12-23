#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# One Alula acting call. Only explicit revision requests return 10.
set -euo pipefail
trap 'exit 2' ERR
stage=$1 slot=$2 attempt=$3 wave=$4
root=${PILOT_ROOT:?}
base=${PILOT_BASE:?}
batch=$root/wave-$wave
task=$batch/task-$slot
dir=$task/try-$attempt
plan=$root/plan
mkdir -p "$batch"
mkdir "$batch/$stage-$slot-$attempt.lock"
printf '%s\t%s\t%s\t%s\n' "$@" >> "$root/events"

progress() {
    printf '[%s/%s · %s] %s\n' "$wave" "$slot" "$attempt" "$*" | tee -a "$root/progress" >&2
}

case "$stage" in
assign) progress "Выдаю задание $slot из $PILOT_COUNT" ;;
collect) progress "Жду результат автора" ;;
review) progress "Начинаю независимое ревью" ;;
revise) progress "Возвращаю правку с замечаниями" ;;
merge) progress "Объединяю одобренные изменения" ;;
accept) progress "Запускаю общую проверку" ;;
esac

checkout() {
    git clone --quiet --shared --no-checkout -- "$PILOT_REPO" "$1"
    git -C "$1" checkout --quiet -b pilot-work "$base"
    git -C "$1" remote remove origin
}

submit() {
    local role=$1 tree=$2
    bb thread spawn --project "$PILOT_PROJECT" --machine selectel --environment "$tree" \
        --parent-self --parent-notifications off --provider acp-zcode-mikkovirtanen \
        --model 'account:zai-individual-coding-plan\GLM-5.4' --reasoning-level low \
        --title "Pilot $wave/$slot/$attempt $role" --prompt-file "$dir/$role.prompt" --json > "$dir/$role.json"
    jq -er '.id | select(test("^thr_[a-z0-9]+$"))' "$dir/$role.json" > "$dir/$role.id"
    progress "$role $(cat "$dir/$role.id")"
}

receive() {
    local role=$1 id
    id=$(cat "$dir/$role.id")
    bb thread wait "$id" --status idle --timeout "${PILOT_TIMEOUT:-1200s}" --json > "$dir/$role.wait"
    jq -e --arg id "$id" '.matched and .threadId == $id' "$dir/$role.wait" >/dev/null
    local tree=$dir/work
    if [[ $role == reviewer ]]; then tree=$dir/review; fi
    bb thread show "$id" --json | jq -e --arg id "$id" --arg path "$tree" '
        .thread.id == $id and .thread.status == "idle" and
        (.thread.runtime | has("failure")) and .thread.runtime.failure == null and
        .thread.queuedMessageCount == 0 and .environment.path == $path and
        .thread.providerId == "acp-zcode-mikkovirtanen" and
        .executionOptions.model == "account:zai-individual-coding-plan\\GLM-5.4" and
        .executionOptions.reasoningLevel == "low"
    ' > "$dir/$role.verified"
    bb thread output "$id" --json | jq -er '.output | select(type=="string") | sub("[[:space:]]+$";"") | select(length>0)' > "$dir/$role.report"
}

brief() {
    cat <<TEXT
Работай только в выделенной копии на $base. Партия $wave, задание $slot, попытка $attempt.
Сначала прочитай AGENTS.md, действующую норму и правила подсистемы. Не запускай дочерние потоки.
Без коммитов, публикации, ослабления проверок и правок baseline. Только целевые проверки, jobs <= 2.
Укажи результат, проверенные команды и остаточные риски. Не подменяй замер прогнозом.
Задание, план и критерии приёмки
TEXT
    cat "$plan/$slot.task"
    printf '\nРазрешённые пути для автора\n'
    cat "$plan/$slot.paths"
}

case "$stage" in
assign|revise)
    mkdir -p "$dir"
    checkout "$dir/work"
    {
        brief
        echo 'Реализуй класс целиком. Оставь изменения в рабочем дереве. Не добавляй файлы в индекс.'
        if ((attempt > 1)); then
            prior=$task/try-$((attempt-1))
            git -C "$dir/work" apply -- "$prior/change.patch"
            echo 'Исправь замечания рецензента к уже применённой правке.'
            cat "$prior/reviewer.report"
        elif ((wave > 1)); then
            last=$root/wave-$((wave-1))
            git -C "$dir/work" apply -- "$last/task-$slot/approved.patch"
            echo 'Общая приёмка потребовала доработки. Прежняя правка применена. Устрани причину в своей области.'
            cat "$last/feedback"
        fi
        printf '\nПри успехе заверши отдельной строкой DONE %s/%s/%s/%s\n' "$base" "$wave" "$slot" "$attempt"
    } > "$dir/author.prompt"
    submit author "$dir/work"
    ;;
collect)
    receive author
    [[ $(tail -1 "$dir/author.report") == "DONE $base/$wave/$slot/$attempt" ]]
    [[ $(git -C "$dir/work" rev-parse HEAD) == "$base" ]]
    cd "$dir/work"
    git ls-files --others --exclude-standard -z > "$dir/new"
    while IFS= read -r -d '' path; do
        grep -Fxq -- "$path" "$plan/$slot.paths"
        git add -N -- "$path"
    done < "$dir/new"
    git diff --no-renames --name-only -z HEAD > "$dir/changed"
    while IFS= read -r -d '' path; do
        grep -Fxq -- "$path" "$plan/$slot.paths"
    done < "$dir/changed"
    git diff --check HEAD
    git diff --binary HEAD > "$dir/change.patch"
    [[ -s $dir/change.patch ]]
    ;;
review)
    checkout "$dir/review"
    git -C "$dir/review" apply -- "$dir/change.patch"
    digest=$(sha256sum < "$dir/change.patch" | cut -d' ' -f1)
    {
        brief
        echo 'Независимое ревью. Не меняй файлы. Сверь исходники с требованиями и проверь позитивы, негативы и мутации.'
        echo "Точная дельта с новыми файлами лежит в $dir/change.patch. Дай замечания с путями и строками."
        echo "Закончить отдельной строкой APPROVE $digest либо REVISE $digest."
    } > "$dir/reviewer.prompt"
    submit reviewer "$dir/review"
    [[ $(cat "$dir/author.id") != "$(cat "$dir/reviewer.id")" ]]
    receive reviewer
    [[ $(sha256sum < "$dir/change.patch" | cut -d' ' -f1) == "$digest" ]]
    verdict=$(tail -1 "$dir/reviewer.report")
    if [[ $verdict == "REVISE $digest" ]]; then progress "Рецензент запросил доработку"; exit 10; fi
    [[ $verdict == "APPROVE $digest" ]]
    progress "Правка одобрена"
    cp "$dir/change.patch" "$task/approved.patch"
    printf '%s  task-%s/approved.patch\n' "$digest" "$slot" >> "$batch/approved"
    ;;
merge)
    cd "$batch"
    sha256sum --check approved
    checkout "$batch/candidate"
    for ((i=1; i<=PILOT_COUNT; i++)); do
        file=$batch/task-$i/approved.patch
        [[ -s $file ]]
        if ! git -C candidate apply --index --whitespace=error-all -- "$file" >> feedback 2>&1; then
            echo "Conflict applying task $i" >> feedback
            exit 10
        fi
    done
    git -C candidate diff --cached --check
    git -C candidate diff --cached --binary > candidate.patch
    git -C candidate write-tree > tree
    ;;
accept)
    cd "$batch/candidate"
    [[ $(git write-tree) == "$(cat ../tree)" && $(git rev-parse HEAD) == "$base" ]]
    git diff --quiet
    rc=0
    "$plan/accept" > ../feedback 2>&1 || rc=$?
    [[ $(git write-tree) == "$(cat ../tree)" && $(git rev-parse HEAD) == "$base" ]]
    git diff --quiet
    progress "Общая проверка завершилась с кодом $rc"
    if ((rc == 10)); then exit 10; fi
    [[ $rc == 0 ]]
    ;;
*) exit 2 ;;
esac
