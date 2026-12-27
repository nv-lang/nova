#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Isolated decision tables, no host delivery.
set -euo pipefail
pilot=$(realpath "$1")
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir "$2"
cd "$2"
verify() {
    "$pilot" --supervise "$here/machines/$1.alula.md" "$here/registry/observer.md" "$PWD/facts" >result
    grep -Fxq $'next\t'"$2" result
}
while read -r action outcome code fresh occupied verified verdict; do
    printf 'input/action\t%s\ninput/outcome\t%s\ncode\t%s\nfresh\t%s\noccupied\t%s\nverified\t%s\n' \
        "$action" "$outcome" "$code" "$fresh" "$occupied" "$verified" >facts
    verify repair "$verdict"
done <"$here/tests/repair.alula.cases"
for baseline in D78 C 'other refusal'; do
    for modern in C reject; do
        for original in C D78 reject unexpected-D78 timeout error; do
            for current in C D78 reject timeout error; do
                printf 'input/baseline\t%s\ninput/modern\t%s\ninput/original\t%s\ninput/current\t%s\n' \
                    "$baseline" "$modern" "$original" "$current" >facts
                verdict=Regression
                if [[ $current == C || $current == reject ]] &&
                   [[ $original == C || $original == D78 || $original == reject ]] &&
                   [[ ($original == D78 && $baseline == D78) || ($original != D78 && $baseline != D78) ]] &&
                   [[ $baseline != C || $original == C ]] &&
                   [[ $current == C || ($modern != C && $original != C) ]]; then
                    verdict=Preserved
                fi
                verify example "$verdict"
            done
        done
    done
done
echo 'PASS 9 repair decisions and 180 example pairs'
# A private lock must stop the symlink entry before any external calls.
export HOME="$PWD/home" PILOT_THREAD=thr_mock
mkdir -p "$HOME/.bb-scratch/$PILOT_THREAD/reclaim/pilot" "$HOME/.local/bin"
printf '#!/bin/sh\ntouch "$HOME/unexpected"\nexit 1\n' > "$HOME/.local/bin/bb"
chmod +x "$HOME/.local/bin/bb"
ln -s "$pilot" go
unset TMUX_PANE
exec 8>"$HOME/.bb-scratch/$PILOT_THREAD/reclaim/pilot/managed.lock"
flock -n 8
rc=0
./go >notice 2>&1 || rc=$?
test "$rc" = 73
grep -Fq 'Pilot уже работает' notice
test ! -e "$HOME/unexpected"
echo 'PASS isolated native launcher honors the series lock'
