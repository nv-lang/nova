#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# One reviewed attempt. A failed cleanup never changes a review verdict.
set -euo pipefail
dir=$1
root=${PILOT_ROOT:?}
[[ $dir =~ ^(.+)/wave-[1-9][0-9]*/task-[1-9][0-9]*/try-[1-9][0-9]*$ ]]
[[ ${BASH_REMATCH[1]} == "$root" && $(realpath -- "$dir") == "$dir" ]]
base=$(cat "$root/base")
digest=$(sha256sum < "$dir/change.patch" | cut -d' ' -f1)
here=$(cd "$(dirname "$0")" && pwd)
source "$here/read-bb.sh"
pairs=(author:work reviewer:review)
if [[ ${2:-} == analyst ]]; then
    [[ -s $dir/analysis.json ]]
    pairs=(analyst:analysis)
elif [[ ${2:-} == scope && ! -e $dir/reviewer.id ]]; then
    grep -q '^NEEDS_PATH [^[:space:]]' "$dir/author.report"
    pairs=(author:work)
elif [[ -f $dir/failed ]]; then
    cmp "$dir/failed" "$dir/author.receipt"
    [[ -s $dir/feedback && ! -e $dir/reviewer.id && ! -e $dir/passed ]]
    pairs=(author:work)
else
    verdict=$("${PILOT_BIN:-$here/target/pilot}" --review "$here/machines/verdict.alula.md" \
        "$here/registry/verdict.md" "$dir/reviewer.report" "$digest")
    grep -Eq $'^next\t(Approve|Revise)$' <<<"$verdict"
fi
[[ $(cat "$dir/author.receipt") == "$(cat "$dir/author.id")"$'\t'"$digest" ]]
objects=$(git -C "${PILOT_REPO:?}" rev-parse --path-format=absolute --git-path objects)

retire() {
    local role=$1 tree=$dir/$2 id result=$dir/$1.archive.json
    [[ -d $tree && ! -L $tree && -d $tree/.git && ! -L $tree/.git ]]
    [[ -s $dir/$role.report && $(cat "$dir/$role.verified") == true ]]
    id=$(cat "$dir/$role.id")
    [[ $id =~ ^thr_[a-z0-9]+$ && $id != "${BB_THREAD_ID:?}" ]]
    jq -e --arg id "$id" '.id==$id' "$dir/$role.json" >/dev/null
    [[ $(git -C "$tree" rev-parse HEAD) == "$base" ]]
    [[ $(cat "$tree/.git/objects/info/alternates") == "$objects" ]]
    # Do not discard staged work, ignored files or edits beyond the retained patch.
    git -C "$tree" diff --cached --quiet HEAD
    (
        export GIT_INDEX_FILE="$dir/$role.retire.index"
        trap 'rm -f -- "$GIT_INDEX_FILE"' EXIT
        cd "$tree"
        git read-tree "$base"
        git apply --cached -- "$dir/change.patch"
        git update-index --refresh >/dev/null
        git diff-files --quiet
        git ls-files --others -z > "$dir/$role.extra"
        if [[ -s $dir/$role.extra ]]; then
            while IFS= read -r -d "" file; do
                case $file in
                    scripts/guards/__pycache__/*.pyc|target/libuv-cache/*|target/rt-archive-cache/*|target/last-test-results.json) ;;
                    *) exit 1 ;;
                esac
            done < "$dir/$role.extra"
            tar -czf "$dir/$role.extra.tgz" --null -T "$dir/$role.extra"
            tar -dzf "$dir/$role.extra.tgz"
        fi
    )
    pilot_read_bb "$root" "${PILOT_BIN:-$here/target/pilot}" "$here" list --parent-thread "$id" --json | jq -e 'type=="array" and length==0' >/dev/null
    pilot_read_bb "$root" "${PILOT_BIN:-$here/target/pilot}" "$here" show "$id" --json | jq -e --arg id "$id" --arg parent "$BB_THREAD_ID" --arg path "$tree" '
        .environment.path==$path and (.thread | .id==$id and .parentThreadId==$parent and
        .status=="idle" and .queuedMessageCount==0 and .activeBackgroundAgentCount==0 and
        .pinnedAt==null and .archivedAt==null and .runtime.failure==null)' >/dev/null
    bb thread archive "$id" --json > "$result"
    jq -e --arg id "$id" '.ok and .threadId==$id and .archivedThreadIds==[$id]' "$result" >/dev/null
    du -sk "$tree" > "$dir/$role.space"
    rm -r -- "$tree"
    echo "Архивирован $id, освобождено $(awk '{print $1}' "$dir/$role.space") КиБ"
}

for pair in "${pairs[@]}"; do
    [[ -e $dir/${pair#*:} ]] || continue
    set +e
    ( set -e; retire "${pair%:*}" "${pair#*:}" )
    rc=$?
    set -e
    if ((rc)); then echo "Копия сохранена для проверки — $dir/${pair#*:}"; fi
done
