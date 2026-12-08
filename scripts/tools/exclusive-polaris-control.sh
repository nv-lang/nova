#!/usr/bin/env bash
# exclusive-polaris-control.sh — baseline control of Polaris examples on the
# Oracle compiler (plan 279, stream P3; section "Oracle — база проверки").
#
# Runs `nova check` on three Polaris entries in both NOVA_FIBER_INDIRECT modes,
# `nova build` on 03-json-api, and prints one table:
#
#     input x mode -> rc, PASS/FAIL, warnings, first diagnostic codes
#
# Usage (from anywhere; the script cds into the Oracle tree itself):
#   scripts/tools/exclusive-polaris-control.sh <polaris-checkout> [options]
#
# Options:
#   --repo <dir>     Nova tree (default: the tree this script lives in)
#   --nova <bin>     compiler binary (default: <repo>/nova-cli/target/release/nova)
#   --scratch <dir>  where NOVA_HOME, TMPDIR, logs and build outputs go
#                    (default: a fresh directory under $TMPDIR)
#   --timeout <secs> per command (default 120)
#   --no-build       skip the `nova build` legs
#   --json           print the table again as TSV after the notes
#
# The check runs FROM the Oracle tree: the generated C of an example must be
# compiled against that tree's runtime headers, and the example manifest
# resolves its dependencies only with NOVA_STD_PATH set (without it: import
# errors, not a verdict). The built binary is not started.
#
# Every leg runs with NOVA_CACHE=0: the key of the generated-C cache does
# not include NOVA_FIBER_INDIRECT (registry 221.1 No. 2156 class), so a cached
# build of the other mode would answer for this one.
#
# The exit code is 0 when every NOVA_FIBER_INDIRECT=0 row except a
# known-blocked entry is PASS, else 1.

set -u

usage() {
    sed -n '/^#!/,$p' "$0" | sed -n '2,/^$/p' | sed 's/^# \{0,1\}//'
}

polaris=""
repo=""
nova_bin=""
scratch=""
timeout_secs=120
do_build=1
emit_json=0

while [ $# -gt 0 ]; do
    case "$1" in
        --repo) repo=$2; shift 2 ;;
        --nova) nova_bin=$2; shift 2 ;;
        --scratch) scratch=$2; shift 2 ;;
        --timeout) timeout_secs=$2; shift 2 ;;
        --no-build) do_build=0; shift ;;
        --json) emit_json=1; shift ;;
        -h|--help) usage; exit 0 ;;
        -*)
            printf 'exclusive-polaris-control: unknown option %s\n\n' "$1" >&2
            usage >&2
            exit 2 ;;
        *)
            if [ -n "$polaris" ]; then
                printf 'exclusive-polaris-control: unexpected argument %s\n' "$1" >&2
                exit 2
            fi
            polaris=$1; shift ;;
    esac
done

if [ -z "$polaris" ]; then
    usage >&2
    printf 'exclusive-polaris-control: the Polaris checkout path is required\n' >&2
    exit 2
fi
if [ ! -d "$polaris/examples" ]; then
    printf 'exclusive-polaris-control: %s/examples not found (not a Polaris checkout?)\n' "$polaris" >&2
    exit 2
fi

script_dir=$(cd "$(dirname "$0")" && pwd)
repo=${repo:-$(cd "$script_dir/../.." && pwd)}
nova_bin=${nova_bin:-$repo/nova-cli/target/release/nova}
[ -x "$nova_bin" ] || nova_bin="$nova_bin.exe"
if [ ! -x "$nova_bin" ]; then
    printf 'exclusive-polaris-control: compiler not found: %s (build it: cd nova-cli && cargo build --release)\n' "$nova_bin" >&2
    exit 2
fi
if [ ! -d "$repo/std/src" ]; then
    printf 'exclusive-polaris-control: %s/std/src not found (not a Nova tree?)\n' "$repo" >&2
    exit 2
fi

scratch=${scratch:-$(mktemp -d "${TMPDIR:-/tmp}/exclusive-polaris-control.XXXXXX")}
mkdir -p "$scratch/nova-home" "$scratch/tmp" "$scratch/logs"
scratch=$(cd "$scratch" && pwd)

# The verdict must not depend on the caller's shell. Color off: the warning
# count is a line count of `warning:` headers.
unset NOVAC_SELF_PATH NOVA_COMPAT_PATH NOVA_FIBER_INDIRECT
export TMPDIR="$scratch/tmp" NOVA_HOME="$scratch/nova-home" NOVA_STD_PATH="$repo/std/src"
export NO_COLOR=1

examples=(01-hello 03-json-api 09-graceful)
modes=(0 1)

# Entries the plan lists as blocked for reasons independent of `Exclusive`
# (plan 279, "Блокеры Polaris на Oracle"): a FAIL there is expected today and
# does not make the script fail. Everything else must be PASS in mode 0.
known_blocked=" 09-graceful "

summarize() { # <output file> -> warnings, codes
    warnings=$(grep -c -E '^[[:space:]]*warning:' "$1")
    codes=$(grep -o -E '\b[EW]_[A-Z0-9_]+\b' "$1" | awk '!seen[$0]++' | head -n 3 | paste -sd ' ' -)
}

verdict_of() { # <rc> -> PASS | FAIL
    if [ "$1" -eq 0 ]; then printf 'PASS'; else printf 'FAIL'; fi
}

# A FAIL of the default mode is a regression, unless the entry is known-blocked.
counts_for_exit() { # <entry> <mode> <verdict> -> 0 when it must stay green
    [ "$2" = 0 ] || return 1
    [ "$3" = FAIL ] || return 1
    case "$known_blocked" in *" $1 "*) return 1 ;; esac
    return 0
}

add_row() { # <input> <mode> <rc> <output file>
    summarize "$4"
    verdict=$(verdict_of "$3")
    counts_for_exit "$1" "$2" "$verdict" && green=0
    rows+=("$(printf '%s\t%s\t%s\t%s\t%s\t%s' "$1" "$2" "$3" "$verdict" "$warnings" "${codes:--}")")
}

printf 'Oracle tree : %s\n' "$repo"
printf 'Compiler    : %s\n' "$nova_bin"
printf 'Polaris     : %s (%s)\n' "$polaris" \
    "$(git -C "$polaris" rev-parse --short HEAD 2>/dev/null || echo 'no git')"
printf 'Scratch     : %s\n\n' "$scratch"

rows=()
green=1

for entry in "${examples[@]}"; do
    for mode in "${modes[@]}"; do
        out="$scratch/logs/check-$entry-fiber$mode.out"
        # shellcheck disable=SC2086  # the mode is one digit by construction
        (cd "$repo" && NOVA_CACHE=0 NOVA_FIBER_INDIRECT=$mode timeout "$timeout_secs" "$nova_bin" \
            check "$polaris/examples/$entry/src/main.nv") >"$out" 2>&1
        add_row "$entry" "$mode" "$?" "$out"
    done
done

if [ "$do_build" -eq 1 ]; then
    for mode in "${modes[@]}"; do
        out="$scratch/logs/build-03-json-api-fiber$mode.out"
        bin="$scratch/json-api-fiber$mode"
        rm -f "$bin"
        # shellcheck disable=SC2086  # the mode is one digit by construction
        (cd "$repo" && NOVA_CACHE=0 NOVA_FIBER_INDIRECT=$mode timeout "$timeout_secs" "$nova_bin" \
            build "$polaris/examples/03-json-api/src/main.nv" --toolchain clang -o "$bin") >"$out" 2>&1
        add_row "03-json-api(build)" "$mode" "$?" "$out"
        if [ -x "$bin" ]; then
            bin_note="$bin ($(du -h "$bin" | cut -f1), not started)"
        else
            bin_note="none"
        fi
        build_note[$mode]="NOVA_FIBER_INDIRECT=$mode -> binary: $bin_note"
    done
fi

printf 'input | NOVA_FIBER_INDIRECT | rc | verdict | warnings | first diagnostic codes\n\n'
for row in "${rows[@]}"; do
    printf '%s\n' "$row"
done
printf '\n'
printf 'check  logs and full output: %s/logs\n' "$scratch"
if [ "$do_build" -eq 1 ]; then
    printf 'build  %s\n' "${build_note[0]}"
    printf 'build  %s\n' "${build_note[1]}"
fi
printf 'note   exit code counts NOVA_FIBER_INDIRECT=0 rows only; 09-graceful is listed as blocked\n'
printf 'note   independently of `Exclusive` (plan 279), its FAIL does not fail the script\n'

if [ "$emit_json" -eq 1 ]; then
    printf '\n# tsv: input\tflag\trc\tverdict\twarnings\tcodes\n'
    for row in "${rows[@]}"; do
        printf '%s\n' "$row"
    done
fi

if [ "$green" -eq 1 ]; then
    printf 'note   ok\n'
    exit 0
fi
printf 'note   REGRESSION: a NOVA_FIBER_INDIRECT=0 row that is not known-blocked failed\n'
exit 1
