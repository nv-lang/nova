#!/bin/sh
set -eu
# Run from the checkout root. Both arguments must be absolute.
nova=${1:?Pass the path to the Nova executable built from this checkout}
scratch=${2:?Pass an existing session scratch directory}
probe=$(mktemp -d "$scratch/d89.XXXXXX")
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
mkdir "$probe/tmp" "$probe/cache"
export TMPDIR="$probe/tmp" XDG_CACHE_HOME="$probe/cache"
export NOVA_DAEMON=0 NOVA_CACHE=0 NOVA_MULTI_TU_JOBS=2
for mode in 0 1; do
    export NOVA_MULTI_TU="$mode"
    for scenario in completes expires stdout_mismatch expected budget_only cli_default longer_override; do
        source="$probe/$scenario.nv"
        seconds=30
        case "$scenario" in
            completes) printf '%s\n' '// EXPECT_TIMEOUT_MS 5000' '// EXPECT_STDOUT finished' ;;
            expires) printf '%s\n' '// EXPECT_TIMEOUT_MS 200' '// EXPECT_STDOUT finished' ;;
            stdout_mismatch) printf '%s\n' '// EXPECT_TIMEOUT_MS 5000' '// EXPECT_STDOUT wrong' ;;
            expected) printf '%s\n' '// EXPECT_TIMEOUT_MS 200' '// EXPECT_TIMEOUT' ;;
            budget_only) printf '%s\n' '// EXPECT_TIMEOUT_MS 5000' ;;
            cli_default) seconds=2 ;;
            longer_override) seconds=2; printf '%s\n' '// EXPECT_TIMEOUT_MS 5000' ;;
        esac > "$source"
        case "$scenario" in
            cli_default|longer_override) sed 's/800.to_millis()/3200.to_millis()/' "$here/wait.nv.txt" ;;
            *) cat "$here/wait.nv.txt" ;;
        esac >> "$source"
        # Ensure the same small program takes the split path when enabled.
        awk 'BEGIN { for (i=0;i<250;i++) printf "export fn padding_%d() -> int { %d }\n",i,i }' >> "$source"
        lane=--positive
        want=0
        if [ "$scenario" = expected ]; then lane=--timeout-type; fi
        case "$scenario" in expires|stdout_mismatch|expected|cli_default) want=1 ;; esac
        printf '\nTU=%s %s %s\n' "$mode" "$scenario" "$lane"
        rc=0
        "$nova" test "$source" "$lane" --toolchain clang --jobs 1 --timeout "$seconds" --keep-artifacts --results-file "$probe/$mode-$scenario.json" -v --color never || rc=$?
        printf 'exit=%s\n' "$rc"
        [ "$rc" -eq "$want" ]
        if [ "$scenario" = cli_default ]; then
            python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["run_ms"] >= 2000' "$probe/$mode-$scenario.json"
        fi
    done
done
