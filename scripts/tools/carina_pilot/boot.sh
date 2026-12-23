#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Session storage under the managed lock. CarinaBoot owns restart policy.
set -euo pipefail
if [[ $1 != snapshot ]]; then exec 2>"$session/start.err"; fi
case $1 in
    Fresh)
        git rev-parse --show-toplevel > "$session/repository"
        printf "%s\n" "$thread" > "$session/owner"
        printf '%s\n' "$session" > "$pointer.tmp"
        mv -T "$pointer.tmp" "$pointer"
        exit ;;
    Attach) exit 0 ;;
    Blocked)
        echo "Pilot: результат отправки неизвестен. Проверьте $saved/send-$key. Повтора не будет." >&2
        exit 1 ;;
    Fault) echo "Pilot: повреждена запись серии $pointer" >&2; exit 2 ;;
    snapshot) ;;
    *) exit 2 ;;
esac
export saved key
saved= key=first
known=0 current=0 reserved=0
if [[ -e $pointer ]]; then
    saved=$(<"$pointer")
    [[ $saved == "$home"/series.* && ${saved##*/} =~ ^series\.[a-zA-Z0-9]+$ && -d $saved && ! -L $saved ]]
    if [[ $(<"$saved/repository") != "$(git rev-parse --show-toplevel)" || $(<"$saved/owner") != "$thread" ]]; then
        echo "Pilot: сохранённая серия из другого дерева или потока" >&2
        exit 2
    fi
    known=1
    if [[ -e $saved/current ]]; then
        path=$(<"$saved/current")
        key=${path##*/}
        [[ $path == "$home/$key" && $key =~ ^managed\.[a-zA-Z0-9]+$ && -s $path/base && ! -L $path ]]
        [[ -s $path/sent && $(<"$path/sent") == "$saved" ]] || exit 2
        current=1
    fi
    if [[ -e $saved/send-$key ]]; then reserved=1; fi
fi
printf 'known\t%s\nattached\t%s\nreserved\t%s\n' "$known" "$current" "$reserved" > "$session/start.facts"
"$pilot" --supervise "$here/machines/boot.alula.md" "$here/registry/series.md" \
    "$session/start.facts" "$here/boot.sh" > "$session/start.result" || { cat "$session/start.err" "$session/start.result" >&2; exit 1; }
