#!/usr/bin/env bash
# Replay the real double baseline and the two denied lints from the 0.1.10 stack.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
tool="$root/scripts/guards/pre-landing.sh"
: "${TMPDIR:?Set TMPDIR to the session scratch directory}"
scratch=$(mktemp -d "$TMPDIR/pre-landing-selftest.XXXXXXXX")

base=bd17e7856
red=cba167f81
green=de30c3b91
git clone --shared --no-checkout "$root" "$scratch/tree"
cd "$scratch/tree"
# Mirror the source clone's remote-tracking refs for check-commit-refs.
git fetch --quiet --no-tags "$root" '+refs/remotes/*:refs/remotes/*'
git remote set-url origin "$(git -C "$root" remote get-url origin)"
git switch --detach "$red"
git submodule update --init --recursive
if [[ -d $root/nova-cli/target/pre-landing/oracles ]]; then
    mkdir -p nova-cli/target/pre-landing
    cp -a "$root/nova-cli/target/pre-landing/oracles" nova-cli/target/pre-landing/
fi
bash "$tool" --build
if bash "$tool" "$base" > "$scratch/red.log" 2>&1; then
    cat "$scratch/red.log"
    echo "Expected the historical candidate to fail" >&2
    exit 1
fi
grep -F 'W_STR_EMPTY_BY_LEN' "$scratch/red.log"
grep -F 'W_MANUAL_COALESCE' "$scratch/red.log"
grep -E 'check-no-machine-paths: FAIL|машинных путей стало БОЛЬШЕ' "$scratch/red.log"
git switch --detach "$green"
bash "$tool" "$base" > "$scratch/green.log" 2>&1 || { cat "$scratch/green.log"; exit 1; }
grep -E '^pre-landing: (text checks|Oracle checks|PASS)' "$scratch/green.log"
echo "pre-landing self-test logs: $scratch"
