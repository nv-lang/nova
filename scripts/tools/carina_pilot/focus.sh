#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Acting side and fact adapter for CarinaFocus and CarinaEvidence. Never dispatch a bb request here.
set -euo pipefail
[[ $1 == snapshot ]] || exit 2
# The shell only observes: the classification of the evidence is CarinaEvidence's.
key= file= cause='Результат ещё не измерен.'
pinned=0
ledger=$home/$thread.focus
if [[ -f $ledger ]]; then
    key=$(<"$ledger")
    pinned=1
    [[ $key =~ ^L[0-9]{3}$ ]] || exit 2
    file=$(awk -F '\t' -v k="$key" '$1==k { print $2 }' "$here/../carina-examples-118.tsv")
    [[ $file =~ ^examples/[a-zA-Z0-9_./-]+\.nv$ ]] || exit 2
fi
log=
measured=0 row=0 sha=0 current_c=0 current_reject=0 c_file=0 c_header=0
claim=0 claim_key=0 claim_digest=0 claim_reason=0 log_present=0 log_import=0
if [[ $previous == /* && -f $previous/focus.key ]]; then
    [[ $(<"$previous/focus.key") == "$key" ]] || exit 2
    out=$previous/verified
    log=$out/$key-current.log
    c=$out/$key-current.c
    if [[ -s $out/results.tsv ]]; then
        measured=1
        repo=$(git rev-parse --show-toplevel)
        source_sha=$(sha256sum "$repo/$file" | cut -d' ' -f1)
        # Every row of the key counts: a duplicate, regressed or not, is not one measurement.
        read -r rows regressed sha_hits c_hits reject_hits < <(awk -F '\t' -v k="$key" -v p="$file" -v s="$source_sha" \
            '$1==k { n++; if ($2!=p || $7!="0") g++; else {
                if ($4==s) m++; if ($6=="C") c++; if ($6=="reject") r++ } }
             END { print n+0, g+0, m+0, c+0, r+0 }' "$out/results.tsv")
        row=$(( rows == 1 && regressed == 0 ))
        sha=$(( rows == 1 && sha_hits == 1 ))
        current_c=$(( rows == 1 && c_hits == 1 ))
        current_reject=$(( rows == 1 && reject_hits == 1 ))
        [[ -s $c ]] && c_file=1
        [[ -s $c ]] && grep -qE '^/\* nova-effect-count:' "$c" && c_header=1
        if [[ -e $previous/external.json ]]; then
            claim=1
            jq -e --arg key "$key" '.key==$key' "$previous/external.json" > /dev/null && claim_key=1
            jq -e '.reason | type=="string" and test("\\S")' "$previous/external.json" > /dev/null && claim_reason=1
        fi
    fi
fi
if [[ -s $log ]]; then
    log_present=1
    cause=$(jq -sr '.[0].message | strings' "$log" | tr -d '[:cntrl:]' | cut -c1-240) || exit 2
    # Only a missing external import is an external dependency. Any other or mixed error is not.
    jq -se 'length>0 and all(.[]; .message|test("^unknown import path `[^\u0060]+` \\(D29\\)"))' "$log" > /dev/null &&
        log_import=1
    if ((claim)); then
        jq -e --arg digest "$(sha256sum "$log" | cut -d' ' -f1)" '.log_sha256==$digest' "$previous/external.json" > /dev/null &&
            claim_digest=1
    fi
fi
for name in measured row sha current_c current_reject c_file c_header claim claim_key claim_digest claim_reason \
    log_present log_import; do
    printf '%s\t%d\n' "$name" "${!name}"
done > "$root/focus.evidence"
"$pilot" --supervise "$here/machines/evidence.alula.md" "$here/registry/series.md" \
    "$root/focus.evidence" > "$root/focus.verified"
# The classification is copied from the decision, never made here. A partial one is refused.
{ printf 'pinned\t%s\n' "$pinned"; grep -aE $'^(emitted|external|valid)\t[01]$' "$root/focus.verified"; } > "$root/focus.facts"
[[ $(wc -l < "$root/focus.facts") == 4 ]] || exit 2
for name in key file cause; do
    [[ -z ${!name} ]] || printf 'input/%s\t%s\n' "$name" "${!name}"
done >> "$root/focus.facts"
if [[ -e $home/$thread.native ]]; then
    native=$(<"$home/$thread.native")
    [[ $native =~ ^L[0-9]{3}$ ]] || exit 2
    path=$(awk -F "\t" -v k="$native" '$1==k { print $2 }' "$here/../carina-examples-118.tsv")
    [[ $path =~ ^examples/[a-zA-Z0-9_./-]+\.nv$ ]] || exit 2
    printf "input/native_key\t%s\ninput/native_path\t%s\n" "$native" "$path" >> "$root/focus.facts"
fi
if [[ $previous == /* && -s $previous/accepted && -s $previous/native.decision ]]; then
    awk -F "\t" '$1=="next" && NF==2 {print "input/native_gate\t" $2}' "$previous/native.decision" >> "$root/focus.facts"
    if [[ -e $previous/packages.decision ]]; then
        # Transfer evidence only. CarinaFocus chooses the next phase.
        awk -F '\t' '
            NR==FNR { if (FNR>1) paths[$1]=$2; next }
            $1=="next" && NF==2 && $2~/^[A-Za-z]+$/ { outcome=$2; decisions++ }
            NF==1 && /^P[0-9][0-9]$/ { id=$1; keys++ }
            $1=="qualified" && NF==2 && $2~/^[0-9]+$/ { count=$2; counts++ }
            END {
                if (decisions!=1 || counts!=1 || keys>1 || (keys && !(id in paths))) exit 2
                print "input/package_result\t" outcome
                print "package_count\t" count
                if (keys) {
                    print "input/package_key\t" id
                    print "input/package_path\t" paths[id]
                }
            }' "$here/packages-18.tsv" "$previous/packages.decision" >> "$root/focus.facts"
    fi
fi
printf 'input/owner\t%s\n' "$thread" >> "$root/focus.facts"
PILOT_QUEUE="${session:-}" "$pilot" --publish "$here/machines/focus.alula.md" "$here/registry/focus.md" "$root/focus.facts" \
    required "$root/focus.required" message "$root/focus.message" owner "$root/focus.owner" > "$root/focus.decision"
source "$here/read-bb.sh"
pilot_log < "$root/focus.message" >> "$root/operator.log"
