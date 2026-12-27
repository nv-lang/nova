# SPDX-License-Identifier: MIT OR Apache-2.0
# Buffer each observation separately so a broken tunnel cannot splice two replies.
pilot_read_bb() (
    local home=$1 binary=$2 api=$3 op=$4 tmp rc transient retries=0 delay
    shift 4
    case "$op" in show|wait|output|list) ;; *) return 2 ;; esac
    tmp=$(mktemp -d "$home/read.XXXXXXXX") || return 2
    trap 'rm -f -- "$tmp"/{out,err,facts,result}; rmdir "$tmp"' EXIT
    while true; do
        if bb thread "$op" "$@" >"$tmp/out" 2>"$tmp/err"; then
            cat "$tmp/err" >&2
            cat "$tmp/out"
            return
        else
            rc=$?
        fi
        transient=0
        if grep -Eq 'HTTP (502|503|504)\b|tunnel reconnected mid-request|ECONNRESET|ETIMEDOUT' "$tmp/err" ||
           jq -se 'length == 1 and (.[0] | .ok == false and (.error.code | IN("http_502","http_503","http_504")))' "$tmp/out" >/dev/null 2>&1; then
            transient=1
        fi
        printf 'transient\t%s\nretries\t%s\n' "$transient" "$retries" >"$tmp/facts"
        PILOT_QUEUE= "$binary" --supervise "$api/machines/read.alula.md" "$api/registry/observer.md" \
            "$tmp/facts" >"$tmp/result" || return 2
        if ! grep -Fxq $'next\tRetry' "$tmp/result"; then
            cat "$tmp/err" >&2
            cat "$tmp/out"
            return "$rc"
        fi
        delay=$(awk -F '\t' '$1=="delay"{print $2}' "$tmp/result")
        [[ $delay =~ ^[1-9][0-9]?$ ]] || return 2
        retries=$((retries + 1))
        echo "BB временно недоступен. Повтор чтения $op через $delay с. Попытка $retries." >&2
        sleep "$delay" || return 2
    done
)

# Timestamp human messages at the producer. Keep the Alula TSV stream intact.
pilot_log() (
    local line stamp='^\[([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\] '
    export TZ=Europe/Moscow
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $line =~ $stamp ]]; then
            # The rightmost consecutive prefix is the producer's timestamp.
            while [[ ${line:11} =~ $stamp ]]; do line=${line:11}; done
            printf '%s\n' "$line" || return 1
        else
            printf '[%(%H:%M:%S)T] %s\n' -1 "$line" || return 1
        fi
    done
)
