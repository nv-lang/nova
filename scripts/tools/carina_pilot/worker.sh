#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# One Alula acting call. Only explicit revision requests return 10; collect returns 11
# when the verified author's report carries no explicit DONE and asks for confirm.
set -euo pipefail
trap 'exit 2' ERR
api=$(cd "$(dirname "$0")" && pwd)
source "$api/read-bb.sh"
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

# The title is the task's first line, frozen and bounded by run-cycle.sh.
title() {
    local title
    IFS= read -r title < "$plan/$slot.title" || :
    printf '%s' "${title:-задача $slot}"
}

progress() {
    printf '[%s/%s · %s] %s\n' "$wave" "$slot" "$attempt" "$*" | tee -a "$root/progress" >&2
}

case "$stage" in
assign) progress "Выдаю задание $slot из $PILOT_COUNT: $(title)" ;;
collect) progress "Жду результат автора: $(title)" ;;
confirm) progress "Подтверждаю квитанцию автора: $(title)" ;;
review) progress "Начинаю независимое ревью: $(title)" ;;
revise) progress "Возвращаю правку с замечаниями: $(title)" ;;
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
    progress "$role $(cat "$dir/$role.id"): $(title)"
}

receive() {
    local role=$1 id
    id=$(cat "$dir/$role.id")
    pilot_read_bb "$root" "$PILOT_BIN" "$api" wait "$id" --status idle --timeout "${PILOT_TIMEOUT:-1200s}" --json > "$dir/$role.wait"
    jq -e --arg id "$id" '.matched and .threadId == $id' "$dir/$role.wait" >/dev/null
    local tree=$dir/work
    if [[ $role == reviewer ]]; then tree=$dir/review; fi
    pilot_read_bb "$root" "$PILOT_BIN" "$api" show "$id" --json | jq -e --arg id "$id" --arg path "$tree" '
        .thread.id == $id and .thread.status == "idle" and
        (.thread.runtime | has("failure")) and .thread.runtime.failure == null and
        .thread.queuedMessageCount == 0 and .environment.path == $path and
        .thread.providerId == "acp-zcode-mikkovirtanen" and
        .executionOptions.model == "account:zai-individual-coding-plan\\GLM-5.4" and
        .executionOptions.reasoningLevel == "low"
    ' > "$dir/$role.verified"
    pilot_read_bb "$root" "$PILOT_BIN" "$api" output "$id" --json | jq -er '.output | select(type=="string") | sub("[[:space:]]+$";"") | select(length>0)' > "$dir/$role.report"
}

# Verify the author's clone and write its exact delta to $1. One implementation for
# collect and confirm: same base, only permitted paths, no whitespace damage, not empty.
gather() {
    local work=$dir/work path
    [[ $(git -C "$work" rev-parse HEAD) == "$base" ]]
    git -C "$work" ls-files --others --exclude-standard -z > "$dir/new"
    while IFS= read -r -d '' path; do
        grep -Fxq -- "$path" "$plan/$slot.paths"
        git -C "$work" add -N -- "$path"
    done < "$dir/new"
    git -C "$work" diff --no-renames --name-only -z HEAD > "$dir/changed"
    while IFS= read -r -d '' path; do
        grep -Fxq -- "$path" "$plan/$slot.paths"
    done < "$dir/changed"
    git -C "$work" diff --check HEAD
    git -C "$work" diff --binary HEAD > "$1"
}

# An explicit DONE must name this exact base, wave, slot and attempt. Succeeds when no
# line of the report is a wrong DONE, so a wrong one never reaches review or confirm.
check_done() {
    # No -q: with pipefail an early-exiting reader can SIGPIPE the first grep on a long report.
    ! grep -Ex 'DONE([[:space:]].*)?' "$dir/author.report" | grep -Fxv -- "DONE $base/$wave/$slot/$attempt" > /dev/null
}

# The author's first receipt: thread id and delta digest, taken by collect.
receipt() {
    printf '%s\t%s\n' "$(cat "$dir/author.id")" "$(sha256sum < "$1" | cut -d' ' -f1)"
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
pin)
    ledger=${PILOT_LEDGER:?}
    cp "$plan/focus" "$root/../focus.key"
    tmp=$(mktemp "$ledger.XXXXXXXX")
    cp "$plan/focus" "$tmp"
    mv -T "$tmp" "$ledger"
    ;;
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
        printf '\nОтчёт с результатом обязателен. Необязательный legacy-маркер: отдельной строкой DONE %s/%s/%s/%s.\n' \
            "$base" "$wave" "$slot" "$attempt"
    } > "$dir/author.prompt"
    submit author "$dir/work"
    ;;
collect)
    receive author
    gather "$dir/change.patch"
    check_done
    if [[ ! -s $dir/change.patch && -s $dir/author.report ]]; then exit 12; fi
    [[ -s $dir/change.patch ]]
    # No DONE at all leaves the receipt to confirm.
    expected="DONE $base/$wave/$slot/$attempt"
    receipt "$dir/change.patch" > "$dir/author.receipt"
    [[ $(tail -1 "$dir/author.report") == "$expected" ]] || exit 11
    ;;
confirm)
    # No new thread and no message to the author: the same author is verified again
    # and its delta must equal the first receipt byte for byte.
    [[ -s $dir/author.receipt && -s $dir/change.patch ]]
    receive author
    check_done
    gather "$dir/confirm.patch"
    [[ -s $dir/confirm.patch ]]
    cmp -- "$dir/change.patch" "$dir/confirm.patch"
    [[ $(receipt "$dir/confirm.patch") == "$(cat "$dir/author.receipt")" ]]
    cp "$dir/author.receipt" "$dir/confirmed"
    ;;
review)
    # The delta goes to an independent reviewer only as first received.
    [[ $(receipt "$dir/change.patch") == "$(cat "$dir/author.receipt")" ]]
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
    here=$(cd "$(dirname "$0")" && pwd)
    verdict=$("$PILOT_BIN" --review "$here/machines/verdict.alula.md" "$here/registry/verdict.md" \
        "$dir/reviewer.report" "$digest")
    if grep -Fxq $'next\tRevise' <<<"$verdict"; then progress "Рецензент запросил доработку"; exit 10; fi
    grep -Fxq $'next\tApprove' <<<"$verdict"
    progress "Правка одобрена"
    cp "$dir/change.patch" "$task/approved.patch"
    printf '%s  task-%s/approved.patch\n' "$digest" "$slot" >> "$batch/approved"
    ;;
retire)
    # Keep the verdict intact if bb or local storage is unavailable.
    if ! bash "$(dirname "$0")/retire.sh" "$dir" 2>> "$dir/retire.log" |
        tee -a "$root/progress" >&2; then
        progress "Не удалось завершить уборку, проверьте $dir/retire.log"
    fi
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
