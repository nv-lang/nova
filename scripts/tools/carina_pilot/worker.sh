#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# One Alula acting call. Only explicit revision requests return 10; collect returns 11
# when the verified author's report carries no explicit DONE and asks for confirm.
set -euo pipefail
trap 'exit 2' ERR
api=$(cd "$(dirname "$0")" && pwd)
source "$api/read-bb.sh"
stage=$1 slot=$2 attempt=$3 wave=$4 model=$5 effort=$6
root=${PILOT_ROOT:?}
base=${PILOT_BASE:?}
batch=$root/wave-$wave
task=$batch/task-$slot
dir=$task/try-$attempt
plan=$root/plan
logs=("$root/progress")
if [[ -n ${PILOT_PARENT_LOG:-} ]]; then logs+=("$PILOT_PARENT_LOG"); fi
mkdir -p "$batch"
mkdir "$batch/$stage-$slot-$attempt.lock"
printf '%s\t%s\t%s\t%s\n' "$stage" "$slot" "$attempt" "$wave" >> "$root/events"

# The title is the task's first line, frozen and bounded by run-cycle.sh.
title() {
    local title
    IFS= read -r title < "$plan/$slot.title" || :
    printf '%s' "${title:-задача $slot}"
}

progress() {
    printf '[%s/%s · %s] %s\n' "$wave" "$slot" "$attempt" "$*" | pilot_log | tee -a "${logs[@]}" >&2
}

case "$stage" in
assign) if [[ ! -s $plan/history || $wave != 1 ]]; then progress "Выдаю задание $slot из $PILOT_COUNT: $(title)"; fi ;;
collect) progress "Жду результат автора: $(title)" ;;
confirm) progress "Подтверждаю квитанцию автора: $(title)" ;;
check) progress "Целевая проверка до ревью. $(title)" ;;
analyze) progress "Архитектурный разбор перед попыткой $attempt. $(title)" ;;
review) progress "Начинаю независимое ревью: $(title)" ;;
revise) progress "Возвращаю правку с замечаниями: $(title)" ;;
prepare) progress "Объединяю одобренные изменения" ;;
accept) progress "Запускаю общую проверку" ;;
esac

checkout() {
    git clone --quiet --shared --no-checkout -- "$PILOT_REPO" "$1"
    git -C "$1" checkout --quiet -b pilot-work "$base"
    git -C "$1" remote remove origin
}

submit() {
    local role=$1 tree=$2
    [[ -n $model && -n $effort ]]
    bb thread spawn --project "$PILOT_PROJECT" --machine selectel --environment "$tree" \
        --parent-self --parent-notifications stuck --provider acp-codex-davidanderson-selectel \
        --model "$model" --reasoning-level "$effort" \
        --title "Pilot $wave/$slot/$attempt $role" --prompt-file "$dir/$role.prompt" --json > "$dir/$role.json"
    jq -er '.id | select(test("^thr_[a-z0-9]+$"))' "$dir/$role.json" > "$dir/$role.id"
    progress "$role $(cat "$dir/$role.id"): $(title) [$model $effort]"
}

receive() {
    local role=$1 id
    [[ -n $model && -n $effort ]]
    id=$(cat "$dir/$role.id")
    pilot_read_bb "$root" "$PILOT_BIN" "$api" wait "$id" --status idle --timeout "${PILOT_TIMEOUT:-1200s}" --json > "$dir/$role.wait"
    jq -e --arg id "$id" '.matched and .threadId == $id' "$dir/$role.wait" >/dev/null
    local tree=$dir/work
    if [[ $role == reviewer ]]; then tree=$dir/review; fi
    if [[ $role == analyst ]]; then tree=$dir/analysis; fi
    pilot_read_bb "$root" "$PILOT_BIN" "$api" show "$id" --json | jq -e --arg id "$id" --arg path "$tree" --arg model "$model" --arg effort "$effort" '
        .thread.id == $id and .thread.status == "idle" and
        (.thread.runtime | has("failure")) and .thread.runtime.failure == null and
        .thread.queuedMessageCount == 0 and .environment.path == $path and
        .thread.providerId == "acp-codex-davidanderson-selectel" and
        .executionOptions.model == $model and
        .executionOptions.reasoningLevel == $effort
    ' > "$dir/$role.verified"
    pilot_read_bb "$root" "$PILOT_BIN" "$api" output "$id" --json | jq -er '.output | select(type=="string") | sub("[[:space:]]+$";"") | select(length>0)' > "$dir/$role.report"
}

# Verify the author's clone and write its exact delta to $1. One implementation for
# collect and confirm: same base, only permitted paths, no whitespace damage, not empty.
check_path() {
    if ! grep -Fxq -- "$1" "$plan/$slot.paths" && ! { [[ -s $task/granted ]] && grep -Fxq -- "$1" "$task/granted"; }; then
        local display
        printf -v display '%q' "$1"
        progress "Файл вне задания — ${display:0:160}"
        exit 13
    fi
}

gather() {
    local work=$dir/work path
    [[ $(git -C "$work" rev-parse HEAD) == "$base" ]]
    git -C "$work" ls-files --others --exclude-standard -z > "$dir/new"
    while IFS= read -r -d '' path; do
        check_path "$path"
        git -C "$work" add -N -- "$path"
    done < "$dir/new"
    git -C "$work" diff --no-renames --name-only -z HEAD > "$dir/changed"
    while IFS= read -r -d '' path; do
        check_path "$path"
    done < "$dir/changed"
    git -C "$work" diff --check HEAD
    git -C "$work" diff --binary HEAD > "$1"
}

judge_receipt() {
    "$PILOT_BIN" --receipt "$api/machines/receipt.alula.md" "$api/registry/receipt.md" \
        "$dir/author.report" "DONE $base/$wave/$slot/$attempt" "$stage" "$(wc -c < "$1")" > "$dir/$stage.result" || exit $?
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
Решай технические вопросы самостоятельно. Не задавай вопросов владельцу и не вызывай request_user_input или другие интерактивные формы.
Сначала применяй действующие D-блоки Nova. Где они оставляют выбор, сравни проверенные отраслевые решения по корректности, стоимости и сопровождаемости. Обоснуй выбор проверяемым тестом или замером.
Если необходим файл вне списка, не меняй его. Заверши доступную часть и в отчёте дай отдельную строку NEEDS_PATH путь для каждого такого файла, затем объясни причину. Координатор сам проверит границы на том же SHA. Рецензент при таком препятствии выносит REVISE.
Задание, план и критерии приёмки
TEXT
    cat "$plan/$slot.task"
    printf '\nРазрешённые пути для автора\n'
    cat "$plan/$slot.paths"
    if [[ -s $task/granted ]]; then cat "$task/granted"; fi
}

case "$stage" in
pin)
    ledger=${PILOT_LEDGER:?}
    cp "$plan/focus" "$root/../focus.key"
    tmp=$(mktemp "$ledger.XXXXXXXX")
    cp "$plan/focus" "$tmp"
    mv -T "$tmp" "$ledger"
    ;;
freeze)
    mkdir -p "$dir"
    cp "$plan/1.patch" "$dir/change.patch"
    git apply --numstat -- "$dir/change.patch" > "$dir/paths"
    [[ -s $dir/paths ]]
    while IFS=$'\t' read -r added removed path; do check_path "$path"; done < "$dir/paths"
    printf '%s\n' "${BB_THREAD_ID:?}" > "$dir/author.id"
    receipt "$dir/change.patch" > "$dir/author.receipt"
    progress "Проверяю архитектурное решение координатора перед независимым ревью"
    ;;
assign|revise)
    if [[ $stage == assign && $wave == 1 && -s $plan/history ]]; then
        count=$(wc -l < "$plan/history")
        progress "Проверено прежних попыток: $count. Продолжаю с сохранённой правкой."
        exit "$((20+count))"
    fi
    mkdir -p "$dir"
    checkout "$dir/work"
    {
        brief
        echo 'Реализуй класс целиком. Оставь изменения в рабочем дереве. Не добавляй файлы в индекс.'
        if ((attempt > 1)); then
            prior=$task/try-$((attempt-1))
            if [[ -s $prior/change.patch ]]; then git -C "$dir/work" apply -- "$prior/change.patch"; fi
            echo 'Исправь причину возврата в уже применённой правке.'
            cat "$prior/feedback"
            if [[ -s $prior/solution.json ]]; then
                cp "$prior/solution.json" "$dir/solution.json"
                echo "Проверь решение аналитика по канону и реализуй с регрессионной проверкой."
                cat "$dir/solution.json"
            fi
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
    receipt "$dir/change.patch" > "$dir/author.receipt"
    if grep -q '^NEEDS_PATH [^[:space:]]' "$dir/author.report"; then exit 14; fi
    judge_receipt "$dir/change.patch"
    ;;
confirm)
    # No new thread and no message to the author: the same author is verified again
    # and its delta must equal the first receipt byte for byte.
    [[ -s $dir/author.receipt && -s $dir/change.patch ]]
    receive author
    gather "$dir/confirm.patch"
    cmp -- "$dir/change.patch" "$dir/confirm.patch"
    [[ $(receipt "$dir/confirm.patch") == "$(cat "$dir/author.receipt")" ]]
    if grep -q '^NEEDS_PATH [^[:space:]]' "$dir/author.report"; then exit 14; fi
    judge_receipt "$dir/confirm.patch"
    cp "$dir/author.receipt" "$dir/confirmed"
    ;;
check)
    [[ $(receipt "$dir/change.patch") == "$(cat "$dir/author.receipt")" ]]
    scratch=$(mktemp -d "$dir/check.XXXXXXXX")
    trap 'rm -r -- "$scratch"' EXIT
    checkout "$scratch"
    git -C "$scratch" apply --index -- "$dir/change.patch"
    index_tree=$(git -C "$scratch" write-tree)
    rc=0
    (cd "$scratch" && timeout 1200 bash -eu -o pipefail "$plan/$slot.check") > "$dir/check.log" 2>&1 || rc=$?
    [[ $(receipt "$dir/change.patch") == "$(cat "$dir/author.receipt")" ]]
    [[ $(git -C "$scratch" write-tree) == "$index_tree" && $(git -C "$scratch" rev-parse HEAD) == "$base" ]]
    git -C "$scratch" diff --quiet || exit 2
    case $rc in
        0) cp "$dir/author.receipt" "$dir/passed" ;;
        1|10)
            { echo "Целевая проверка не прошла (код $rc). Журнал $dir/check.log"
              tail -c 12000 "$dir/check.log"; } > "$dir/feedback"
            cp "$dir/author.receipt" "$dir/failed"
            progress "Проверка отклонила правку до ревью. $dir/check.log"
            exit 10 ;;
        *) exit 2 ;;
    esac
    ;;
compare)
    # Only explicit stable identifiers and named test failures are comparable.
    for i in "$((attempt-2))" "$((attempt-1))"; do
        prior=$task/try-$i
        [[ -s $prior/feedback ]]
        sed -nE 's/^BLOCKER ([a-zA-Z0-9._/-]+)$/key \1/p;s/^[[:space:]]*FAIL: (.+) — .+$/test \1/p' "$prior/feedback" |
            LC_ALL=C sort -u > "$prior/blockers"
    done
    LC_ALL=C comm -12 "$task/try-$((attempt-2))/blockers" "$prior/blockers" > "$prior/repeated"
    if [[ -s $prior/repeated ]]; then exit 10; fi
    ;;
grant)
    [[ -s $dir/requested ]]
    while IFS= read -r path; do grep -Fxq -- "$path" "$plan/$slot.reserve"; done < "$dir/requested"
    cat "$dir/requested" >> "$task/granted"
    progress "Проверенные пути добавлены. Продолжаю с сохранённой правкой в том же слоте."
    ;;
scope|handoff)
    [[ $(receipt "$dir/change.patch") == "$(cat "$dir/author.receipt")" ]]
    if [[ $stage == scope ]]; then
        bash "$api/retire.sh" "$dir" scope | pilot_log | tee -a "${logs[@]}" >&2
        report=$dir/author.report
        if [[ -s $dir/reviewer.report ]]; then report=$dir/reviewer.report; fi
        sed -nE 's/^NEEDS_PATH (.*[^[:space:]])[[:space:]]*$/\1/p' "$report" | LC_ALL=C sort -u > "$dir/requested"
        eligible=1
        while IFS= read -r path; do
            printf -v display '%q' "$path"
            progress "Запрошен путь ${display:0:160}"
            if [[ ! -s $plan/$slot.reserve ]] || ! grep -Fxq -- "$path" "$plan/$slot.reserve" ||
               { [[ -s $task/granted ]] && grep -Fxq -- "$path" "$task/granted"; }; then eligible=0; fi
        done < "$dir/requested"
        if [[ $eligible == 1 && -s $dir/requested ]]; then
            cp "$report" "$dir/feedback"
            exit 15
        fi
    fi
    digest=$(sha256sum < "$dir/change.patch" | cut -d' ' -f1)
    printf '%s\t%s\t%s\t%s\t%s\n' "$base" "$slot" "$attempt" "$stage" "$digest" > "$task/deferred.tsv"
    progress "Передаю координатору $task/deferred.tsv. Продолжаю независимые задачи."
    ;;
analyze)
    dir=$task/try-$((attempt-1))
    [[ $(receipt "$dir/change.patch") == "$(cat "$dir/author.receipt")" ]]
    if [[ -s $dir/recovered.report ]]; then
        digest=$(sha256sum < "$dir/change.patch" | cut -d' ' -f1)
        cp "$dir/recovered.report" "$dir/analyst.report"
        progress "Проверяю сохранённое заключение без повторной выдачи аналитику."
    else
    checkout "$dir/analysis"
    git -C "$dir/analysis" apply -- "$dir/change.patch"
    digest=$(sha256sum < "$dir/change.patch" | cut -d' ' -f1)
    {
        brief
        echo "Независимый анализ перед следующей попыткой. Файлы не меняй. Изучи все возвраты и патчи."
        for ((i=1; i<attempt; i++)); do
            echo "Попытка $i, материалы $task/try-$i"
            cat "$task/try-$i/feedback"
            echo
        done
        echo "Выяви блокеры, причину повторений и общий способ исправления. Сверь D-блоки и первичные отраслевые источники. Укажи измеримое преимущество, позитив, негатив и мутацию. Не выдумывай источники. Не выдавай одобрение."
        echo "Вместо отдельной строки NEEDS_PATH укажи недостающие пути в blockers и выбери REPLAN. Верни только один JSON-объект без Markdown. digest=$digest. Обязательные непустые строки: digest, blockers, cause, canon, industry, recommendations, verdict. Если есть решение в границах, verdict=SOLUTION и обязательны строки solution, test, negative, mutation, advantage. В canon укажи D-блоки, в industry назови источники. Иначе verdict=REPLAN."
    } > "$dir/analyst.prompt"
    submit analyst "$dir/analysis"
    id=$(cat "$dir/analyst.id")
    for prior in "$task"/try-*/{author,reviewer}.id; do
        [[ ! -f $prior || $(cat "$prior") != "$id" ]]
    done
    receive analyst
    fi
    [[ $(sha256sum < "$dir/change.patch" | cut -d' ' -f1) == "$digest" ]]
    jq -es --arg digest "$digest" '
        def filled: type == "string" and test("[^[:space:]]");
        select(length == 1) | .[0] | select(.digest == $digest)
        | select(all(.blockers,.cause,.canon,.industry,.recommendations; filled))
        | select(.verdict == "REPLAN" or (.verdict == "SOLUTION" and all(.solution,.test,.negative,.mutation,.advantage; filled)))
    ' "$dir/analyst.report" > "$dir/analysis.json"
    if [[ ! -s $dir/recovered.report ]]; then
        bash "$api/retire.sh" "$dir" analyst | pilot_log | tee -a "${logs[@]}" >&2
    fi
    if jq -e '.verdict == "REPLAN"' "$dir/analysis.json" >/dev/null; then exit 14; fi
    cp "$dir/analysis.json" "$dir/solution.json"
    progress "План исправления получен. Попытка $attempt пройдёт проверку и независимое ревью."
    ;;
review)
    # The delta goes to an independent reviewer only as first received.
    [[ $(receipt "$dir/change.patch") == "$(cat "$dir/author.receipt")" ]]
    cmp "$dir/author.receipt" "$dir/passed"
    checkout "$dir/review"
    git -C "$dir/review" apply -- "$dir/change.patch"
    digest=$(sha256sum < "$dir/change.patch" | cut -d' ' -f1)
    {
        brief
        echo 'При REVISE дай на каждую причину строку BLOCKER Dномер.правило.дефект латиницей. Сохраняй ключ при повторе той же причины. Не используй общий ключ всего D-блока.'
        if ((attempt > 1)); then echo "Прежние причины для сверки: $task/try-$((attempt-1))/feedback"; fi
        echo 'Независимое ревью. Не меняй файлы. Сверь исходники с требованиями и проверь позитивы, негативы и мутации.'
        if [[ -s $plan/rationale ]]; then
            echo "Сверь изменение подхода с причиной исходного отказа. Косметические изменения отклони."
            cat "$plan/rationale"
        fi
        echo "Журнал целевой проверки $dir/check.log"
        if [[ -s $dir/solution.json ]]; then cat "$dir/solution.json"; fi
        echo "Точная дельта с новыми файлами лежит в $dir/change.patch. Дай замечания с путями и строками."
        echo "Закончить отдельной строкой APPROVE $digest либо REVISE $digest."
    } > "$dir/reviewer.prompt"
    submit reviewer "$dir/review"
    [[ $(cat "$dir/author.id") != "$(cat "$dir/reviewer.id")" ]]
    receive reviewer
    [[ $(sha256sum < "$dir/change.patch" | cut -d' ' -f1) == "$digest" ]]
    verdict=$("$PILOT_BIN" --review "$api/machines/verdict.alula.md" "$api/registry/verdict.md" \
        "$dir/reviewer.report" "$digest")
    if grep -q '^NEEDS_PATH [^[:space:]]' "$dir/reviewer.report"; then
        grep -Fxq $'next\tRevise' <<<"$verdict" || exit 2
        exit 14
    fi
    if grep -Fxq $'next\tRevise' <<<"$verdict"; then cp "$dir/reviewer.report" "$dir/feedback"; progress "Рецензент запросил доработку"; exit 10; fi
    grep -Fxq $'next\tApprove' <<<"$verdict"
    progress "Правка одобрена"
    cp "$dir/change.patch" "$task/approved.patch"
    printf '%s  task-%s/approved.patch\n' "$digest" "$slot" >> "$batch/approved"
    ;;
retire)
    # Keep the verdict intact if bb or local storage is unavailable.
    if ! bash "$api/retire.sh" "$dir" 2>> "$dir/retire.log" |
        pilot_log | tee -a "${logs[@]}" >&2; then
        progress "Не удалось завершить уборку, проверьте $dir/retire.log"
    fi
    ;;
prepare)
    cd "$batch"
    # A stale runner must never lose a deferred slot at a continuation.
    for marker in task-*/deferred.tsv; do [[ ! -e $marker ]] || exit 2; done
    sha256sum --check approved
    checkout "$batch/candidate"
    ;;
apply)
    file=$task/approved.patch
    [[ -s $file ]]
    git -C "$batch/candidate" apply --index --whitespace=error-all -- "$file" >> "$batch/feedback" 2>&1 || {
        echo "Conflict applying task $slot" >> "$batch/feedback"; exit 10
    }
    ;;
seal)
    cd "$batch"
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
    if ((rc)); then progress "Ошибка проверки (код $rc). Журнал $batch/feedback"; else progress "Общая проверка пройдена"; fi
    exit "$rc"
    ;;
*) exit 2 ;;
esac
