#!/usr/bin/env bash
# Run the cheap landing checks against a candidate and its landing base.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
guards="$root/scripts/guards"
die() { echo "pre-landing: $*" >&2; exit 1; }

mode=check
if [[ ${1:-} == --build ]]; then
    mode=build
    shift
fi
if [[ ($mode == check && $# != 1) || ($mode == build && $# != 0) ]]; then
    die "usage: pre-landing.sh BASE | pre-landing.sh --build"
fi

head=$(git rev-parse HEAD)
compiler_paths=(nova-cli compiler-codegen nova-driver-support .cargo rust-toolchain rust-toolchain.toml)
[[ -z $(git status --porcelain --ignore-submodules=none -- "${compiler_paths[@]}") ]] ||
    die "commit compiler inputs and initialize clean submodules before using the Oracle cache"
submodules=$(git submodule status --recursive)
if [[ $submodules =~ (^|$'\n')[-+U] ]]; then
    die "initialize the submodules at the recorded revisions"
fi
key=$( { git ls-tree "$head" -- "${compiler_paths[@]}"; rustc -vV; cargo -V; } | git hash-object --stdin)
target="$root/nova-cli/target/pre-landing"
cache="$target/oracles/$key"
oracle="$cache/nova"

if [[ $mode == build ]]; then
    mkdir -p "$cache"
    exec 9>"$target/build.lock"
    flock 9
    if [[ ! -x "$oracle" || ! -f "$cache/ready" ]]; then
        echo "pre-landing: building Oracle for $head ($key)"
        cargo build --locked --release --bin nova --manifest-path nova-cli/Cargo.toml --target-dir "$target"
        [[ $(git rev-parse HEAD) == "$head" && -x "$target/release/nova" ]] ||
            die "candidate moved or the build produced no Oracle"
        [[ -z $(git status --porcelain --ignore-submodules=none -- "${compiler_paths[@]}") ]] ||
            die "compiler inputs changed during the build"
        cp "$target/release/nova" "$cache/nova.new"
        mv "$cache/nova.new" "$oracle"
        printf '%s\n' "$head" > "$cache/ready"
    fi
    echo "pre-landing: Oracle ready at $oracle"
    exit
fi

base=$(git rev-parse --verify "$1^{commit}")
git merge-base --is-ancestor "$base" "$head" || die "BASE must be an ancestor of HEAD"
[[ -z $(git status --porcelain) ]] || die "commit the candidate before checking it"
[[ -n ${TMPDIR:-} ]] || die "set TMPDIR to your session scratch directory"
scratch=$(mktemp -d "$TMPDIR/pre-landing.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
export TMPDIR="$scratch"

echo "pre-landing: ${base:0:12}..${head:0:12}"
started=$SECONDS
shell_guards=(
    check-no-machine-paths check-commit-refs check-commit-language
    check-registry-entry-shape check-registry-routes check-registry-row-closed
    check-registry-single-verdict check-marker-registry-sync check-spec-retired-names
    check-nova-expect-ratchet
)
# Number allocation scans all local branches. Run it when the candidate
# touches decision files or the guard itself.
if git diff --quiet "$base" "$head" -- spec/decisions scripts/guards/check-dblock-numbers.sh; then
    echo "pre-landing: no decision or number guard changes"
else
    shell_guards+=(check-dblock-numbers)
fi
python_guards=(
    check-registry-closure-kept check-registry-past-tense-status
    check-registry-rows-intact check-registry-status-field
    check-spec-code-home check-spec-pair-dnums check-dead-anchors
    check-carina-seed-drift check-novac-time-ledger check-dblock-supersede-pointers
)
ids=()
for guard in "${python_guards[@]}"; do
    id=${#ids[@]}
    ids+=("$id")
    printf '%s\n' "$guards/$guard.py" > "$scratch/$id.cmd"
done
python3 "$guards/run-guards.py" "$root" "$scratch" "${ids[@]}" &
pids=("$!")
for guard in "${shell_guards[@]}"; do
    bash "$guards/$guard.sh" "$root" > "$scratch/$guard.out" 2>&1 &
    pids+=("$!")
done

failed=0
for pid in "${pids[@]}"; do
    wait "$pid" || failed=1
done
cat "$scratch"/*.out
echo "pre-landing: text checks in $((SECONDS - started))s"

git diff --name-only --no-renames --diff-filter=ACMRT -z "$base" "$head" -- '*.nv' > "$scratch/changed"
git diff --name-only --no-renames --diff-filter=A -z "$base" "$head" -- spec_tests/conformance > "$scratch/added"
lint=()
positive=()
negative=()
while IFS= read -r -d '' path; do
    case "$path" in
        */neg/*|*/*_neg/*|spec_tests/conformance/lint/conv_pos.nv) ;;
        spec_tests/*|std/*) lint+=("$path") ;;
    esac
done < "$scratch/changed"

while IFS= read -r -d '' path; do
    [[ $path == *.nv ]] || continue
    is_negative=0
    line_number=0
    while IFS= read -r line && (( ++line_number <= 30 )); do
        if [[ $line == *EXPECT_COMPILE_ERROR* ]]; then
            is_negative=1
            break
        fi
    done < "$path"
    if (( is_negative )); then
        negative+=("$path")
    else
        positive+=("$path")
    fi
done < "$scratch/added"

started=$SECONDS
printf 'pre-landing: %d lint inputs, %d new check inputs, %d new negative fixtures\n' \
    "${#lint[@]}" "${#positive[@]}" "${#negative[@]}"
if (( ${#lint[@]} + ${#positive[@]} + ${#negative[@]} > 0 )); then
    [[ -x "$oracle" && -s "$cache/ready" ]] ||
        die "missing Oracle for $key; run pre-landing.sh --build in this worktree"
    if (( ${#lint[@]} )); then
        if "$oracle" lint --deny "${lint[@]}" > "$scratch/lint.log" 2>&1; then
            grep -qF "lint: ${#lint[@]} file(s), 0 finding(s)" "$scratch/lint.log" || failed=1
        else
            failed=1
        fi
        cat "$scratch/lint.log"
    fi
    if (( ${#positive[@]} )); then
        "$oracle" check --color never "${positive[@]}" > "$scratch/positive.log" 2>&1 || failed=1
        grep -Eq "^PASS: ${#positive[@]}  FAIL: 0( |$)" "$scratch/positive.log" || failed=1
        cat "$scratch/positive.log"
    fi
    if (( ${#negative[@]} )); then
        "$oracle" test --color never --compile-error --results-file "$scratch/negative.json"             "${negative[@]}" > "$scratch/negative.log" 2>&1 || failed=1
        grep -Eq "^PASS: ${#negative[@]}  FAIL: 0( |$)" "$scratch/negative.log" || failed=1
        cat "$scratch/negative.log"
    fi
fi
echo "pre-landing: Oracle checks in $((SECONDS - started))s"
[[ $(git rev-parse HEAD) == "$head" && -z $(git status --porcelain) ]] ||
    die "candidate changed while checks were running"
(( failed == 0 )) || die "checks failed for $head"
echo "pre-landing: PASS $head"
