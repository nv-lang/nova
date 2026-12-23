#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Acting side and evidence adapter for CarinaFocus. Never dispatch a bb request here.
set -euo pipefail
case $1 in
    Keep)
        printf '%s\n' "$key" > "$root/focus.required"
        printf 'Продолжай %s (%s) до выдачи C. %s\n' "$key" "$file" "$cause" > "$root/focus.message"
        exit ;;
    Choose|Completed|Deferred)
        case $1 in
            Completed) echo "Выдача C подтверждена для $key ($file)." ;;
            Deferred) echo "Для $key подтверждена внешняя зависимость. $cause" ;;
        esac > "$root/focus.message"
        echo 'Выбери один ближайший к выдаче C актуализированный пример и закрепи его.' >> "$root/focus.message"
        exit ;;
    Fault) echo "Pilot: противоречивые данные о выбранном примере" >&2; exit 1 ;;
    snapshot) ;;
    *) exit 2 ;;
esac
export root key file cause
key= file= cause='Результат ещё не измерен.'
valid=1 pinned=0 emitted=0 external=0
ledger=$home/$thread.focus
if [[ -f $ledger ]]; then
    key=$(<"$ledger")
    pinned=1
    [[ $key =~ ^L[0-9]{3}$ ]] || exit 2
    file=$(awk -F '\t' -v k="$key" '$1==k { print $2 }' "$here/../carina-examples-118.tsv")
    [[ $file =~ ^examples/[a-zA-Z0-9_./-]+\.nv$ ]] || exit 2
fi
if [[ $previous == /* && -f $previous/focus.key ]]; then
    [[ $(<"$previous/focus.key") == "$key" ]] || exit 2
    out=$previous/verified
    log=$out/$key-current.log
    if [[ -s $out/results.tsv ]]; then
        row=$(awk -F '\t' -v k="$key" -v p="$file" '$1==k && $2==p && $7=="0" {print $4, $6}' "$out/results.tsv")
        repo=$(git rev-parse --show-toplevel)
        sha=$(sha256sum "$repo/$file" | cut -d' ' -f1)
        if [[ $row == "$sha C" && ! -e $previous/external.json && -s $out/$key-current.c ]] &&
            grep -qE '^/\* nova-effect-count:' "$out/$key-current.c"; then
            emitted=1
        elif [[ $row == "$sha reject" && -s $log ]]; then
            cause=$(jq -sr '.[0].message | strings' "$log" | tr -d '[:cntrl:]' | cut -c1-240)
            if [[ -s $previous/external.json ]]; then
                # Only a missing external import can be certified here. Subset debt stays pinned.
                digest=$(sha256sum "$log" | cut -d' ' -f1)
                if jq -e --arg key "$key" --arg digest "$digest" '
                    .key==$key and .log_sha256==$digest and
                    (.reason | type=="string" and test("\\S"))' "$previous/external.json" >/dev/null &&
                    jq -se 'length>0 and all(.[]; .message|test("^unknown import path `[^\u0060]+` \\(D29\\)"))' "$log" >/dev/null; then
                    external=1
                else
                    valid=0
                fi
            fi
        else
            valid=0
        fi
    fi
fi
printf 'pinned\t%s\nemitted\t%s\nexternal\t%s\nvalid\t%s\n' "$pinned" "$emitted" "$external" "$valid" > "$root/focus.facts"
"$pilot" --supervise "$here/machines/focus.alula.md" "$here/registry/series.md" \
    "$root/focus.facts" "$here/focus.sh" > "$root/focus.decision"
test -s "$root/focus.message"
printf "%s\n" "$thread" > "$root/focus.owner"
cat "$root/focus.message" >> "$root/operator.log"
