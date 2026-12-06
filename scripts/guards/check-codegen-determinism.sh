#!/usr/bin/env bash
# Plan 297 B.6. Usage: bash scripts/guards/check-codegen-determinism.sh [fixture ...]
# NOVA_BIN may point to a prebuilt nova. Fixtures must be self-contained examples.
# Exit 0: identical C; 1: different C; 2: could not complete the comparison.
set -u

unavailable() {
    printf 'check-codegen-determinism: no verdict: %s\n' "$*" >&2
    exit 2
}

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd) || exit 2
nova=${NOVA_BIN:-"$repo/nova-cli/target/release/nova"}
nova=$(command -v -- "$nova") || unavailable "build nova or set NOVA_BIN"
nova_dir=$(cd -- "$(dirname -- "$nova")" && pwd) || unavailable "cannot resolve NOVA_BIN"
nova="$nova_dir/${nova##*/}"

if (( $# == 0 )); then
    set -- examples/basics/records.nv examples/getting_started.nv
fi

scratch_base=$(cd -- "${BB_THREAD_STORAGE:-${TMPDIR:-${TEMP:-/tmp}}}" && pwd) ||
    unavailable "cannot locate scratch directory"
scratch=$(mktemp -d "$scratch_base/nova-codegen-determinism.XXXXXXXX") ||
    unavailable "cannot create scratch directory"
trap 'rm -rf -- "$scratch"' EXIT
cd -- "$scratch" || unavailable "cannot enter scratch directory"

# Keep fixture paths and the examples module layout. A local manifest avoids
# resolving the unrelated Git dependencies of the full examples package.
cat > nova.toml <<'MANIFEST' || unavailable "cannot write fixture manifest"
[package]
name = "nova_examples"
version = "0.1.0"
[lib]
src = "examples"
MANIFEST
mkdir tmp || unavailable "cannot create compiler scratch directory"
export TMPDIR="$scratch/tmp" TEMP="$scratch/tmp"
export NOVA_STD_PATH="$repo/std" NOVA_CG_INCLUDE="$repo/compiler-codegen"
export NOVA_RT_DIR="$repo/compiler-codegen/nova_rt"
export NOVA_CACHE=1 NOVA_DAEMON=0 NOVA_MULTI_TU=0 NOVA_RT_ARCHIVE=1
# Fail locally if a fixture ever starts requiring a network transport.
export GIT_ALLOW_PROTOCOL=file

shopt -s nullglob
for fixture in "$@"; do
    case "$fixture" in
        examples/*.nv) ;;
        *) unavailable "expected a repo-relative examples/*.nv path: $fixture" ;;
    esac
    case "/$fixture/" in
        */../*) unavailable "fixture must be inside examples/: $fixture" ;;
    esac
    mkdir -p -- "${fixture%/*}" && cp -- "$repo/$fixture" "$fixture" ||
        unavailable "cannot stage $fixture"

    for pass in 1 2; do
        printf 'check-codegen-determinism: %s (pass %s/2)\n' "$fixture" "$pass"
        "$nova" build "$fixture" --toolchain clang -o "$scratch/program" ||
            unavailable "nova build failed for $fixture (pass $pass)"
        files=(target/.nova-cache/*.c)
        if (( ${#files[@]} != 1 )) || [[ ! -s ${files[0]} ]]; then
            unavailable "expected one nonempty cached C file for $fixture (pass $pass)"
        fi
        mv -- target/.nova-cache "cache-$pass" ||
            unavailable "cannot save fresh cache for pass $pass"
    done

    first=(cache-1/*.c)
    second=(cache-2/*.c)
    cmp -s -- "${first[0]}" "${second[0]}"
    case $? in
        0) printf 'ok: %s produced byte-identical C in two fresh builds\n' "$fixture" ;;
        1) printf 'FAIL: generated C differs for %s\n' "$fixture" >&2; exit 1 ;;
        *) unavailable "cannot compare cached C for $fixture" ;;
    esac
    rm -rf -- cache-1 cache-2 || unavailable "cannot clear fixture caches"
done
exit 0
