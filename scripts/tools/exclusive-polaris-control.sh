#!/usr/bin/env bash
# exclusive-polaris-control.sh — baseline control of Polaris examples on the
# Oracle compiler (plan 279, stream P3; section "Oracle — база проверки").
#
# Runs `nova check` on three Polaris entries, `nova build` on 03-json-api, and
# prints one table (plan 279 П29: one mode, the `NOVA_FIBER_INDIRECT` switch
# is gone):
#
#     input -> rc, PASS/FAIL, warnings, first diagnostic codes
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
# Every leg runs with NOVA_CACHE=0, so that a cached build answers for nothing.
#
# The exit code is 0 when every row except a known-blocked entry is PASS,
# else 1.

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
unset NOVAC_SELF_PATH NOVA_COMPAT_PATH
export TMPDIR="$scratch/tmp" NOVA_HOME="$scratch/nova-home" NOVA_STD_PATH="$repo/std/src"
export NO_COLOR=1

examples=(01-hello 03-json-api 09-graceful)

# Entries the plan lists as blocked for reasons independent of `Exclusive`
# (plan 279, "Блокеры Polaris на Oracle"): a FAIL there is expected today and
# does not make the script fail. Everything else must be PASS.
known_blocked=" 09-graceful "

summarize() { # <output file> -> warnings, codes
    warnings=$(grep -c -E '^[[:space:]]*warning:' "$1")
    codes=$(grep -o -E '\b[EW]_[A-Z0-9_]+\b' "$1" | awk '!seen[$0]++' | head -n 3 | paste -sd ' ' -)
}

verdict_of() { # <rc> -> PASS | FAIL | TIMEOUT
    # 124 is the limit taking the command down: nothing was judged, so it is
    # neither PASS nor FAIL and must not be filed as a FAIL.
    if [ "$1" -eq 0 ]; then printf 'PASS'
    elif [ "$1" -eq 124 ]; then printf 'TIMEOUT (снят пределом, вердикта нет)'
    else printf 'FAIL'; fi
}

# A FAIL of the default mode is a regression, unless the entry is known-blocked.
# A TIMEOUT is never green: the entry was not judged at all.
counts_for_exit() { # <entry> <verdict> -> 0 when it must stay green
    case "$2" in
        TIMEOUT*) return 0 ;;
        FAIL) ;;
        *) return 1 ;;
    esac
    case "$known_blocked" in *" $1 "*) return 1 ;; esac
    return 0
}

add_row() { # <input> <rc> <output file>
    summarize "$3"
    verdict=$(verdict_of "$2")
    counts_for_exit "$1" "$verdict" && green=0
    rows+=("$(printf '%s\t%s\t%s\t%s\t%s' "$1" "$2" "$verdict" "$warnings" "${codes:--}")")
}

printf 'Oracle tree : %s\n' "$repo"
printf 'Compiler    : %s\n' "$nova_bin"
printf 'Polaris     : %s (%s)\n' "$polaris" \
    "$(git -C "$polaris" rev-parse --short HEAD 2>/dev/null || echo 'no git')"
printf 'Scratch     : %s\n\n' "$scratch"

rows=()
green=1

for entry in "${examples[@]}"; do
    out="$scratch/logs/check-$entry.out"
    (cd "$repo" && NOVA_CACHE=0 timeout "$timeout_secs" "$nova_bin" \
        check "$polaris/examples/$entry/src/main.nv") >"$out" 2>&1
    rc=$?
    # rc 124: taken down by the limit, the entry was not judged (see verdict_of).
    add_row "$entry" "$rc" "$out"
done

if [ "$do_build" -eq 1 ]; then
    out="$scratch/logs/build-03-json-api.out"
    bin="$scratch/json-api"
    rm -f "$bin"
    (cd "$repo" && NOVA_CACHE=0 timeout "$timeout_secs" "$nova_bin" \
        build "$polaris/examples/03-json-api/src/main.nv" --toolchain clang -o "$bin") >"$out" 2>&1
    rc=$?
    # rc 124: taken down by the limit, the entry was not judged (see verdict_of).
    add_row "03-json-api(build)" "$rc" "$out"
    if [ -x "$bin" ]; then
        bin_note="$bin ($(du -h "$bin" | cut -f1), not started)"
    else
        bin_note="none"
    fi
fi

printf 'input | rc | verdict | warnings | first diagnostic codes\n\n'
for row in "${rows[@]}"; do
    printf '%s\n' "$row"
done
printf '\n'
printf 'check  logs and full output: %s/logs\n' "$scratch"
if [ "$do_build" -eq 1 ]; then
    printf 'build  binary: %s\n' "$bin_note"
fi
printf 'note   09-graceful is listed as blocked independently of `Exclusive` (plan 279):\n'
printf 'note   its FAIL does not fail the script\n'

if [ "$emit_json" -eq 1 ]; then
    printf '\n# tsv: input\trc\tverdict\twarnings\tcodes\n'
    for row in "${rows[@]}"; do
        printf '%s\n' "$row"
    done
fi

if [ "$green" -eq 1 ]; then
    printf 'note   ok\n'
    exit 0
fi
printf 'note   REGRESSION: a row that is not known-blocked failed\n'
exit 1
