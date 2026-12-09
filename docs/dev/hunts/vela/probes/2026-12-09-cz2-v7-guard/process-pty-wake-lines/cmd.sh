#!/usr/bin/env bash
# Проба «process-pty-wake-lines» (правило В7, process.c, сайт _pty_notify_wake):
# машинная проверка доказательства по строкам — платформы (Windows PTY) нет,
# прогона носителя быть не может. Выход 0, когда в файле ровно один вызов
# uv_async_send(, он стоит в теле _pty_notify_wake, тело внутри
# `#ifdef _WIN32` … `#else`, а в POSIX-ветке после `#else` вызовов нет.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
F="$ROOT/compiler-codegen/nova_rt/process.c"
n=$(grep -cE 'uv_async_send\(' "$F")
[ "$n" -eq 1 ] || { echo "проба: uv_async_send( в process.c — $n, ожидался 1"; exit 1; }
ln=$(grep -nE 'uv_async_send\(' "$F" | cut -d: -f1)
fn=$(awk -v L="$ln" 'NR <= L && /^static [a-z_ ]+[ *]+_pty_notify_wake\(/ {f = NR} END {print f}' "$F")
[ -n "$fn" ] || { echo "проба: вызов (строка $ln) не внутри _pty_notify_wake"; exit 1; }
# Вложенность учитывается: ближайший `#ifdef _WIN32` выше вызова должен
# оставаться открытым (глубина 1, без своего `#else`/`#endif`) до строки вызова.
awk -v L="$ln" '
    NR == L { exit (a && d == 1) ? 0 : 1 }
    /^#if/ && !a && /^#ifdef _WIN32/ { a = NR; d = 1; next }
    a && /^#if/ { d++; next }
    a && /^#endif/ { d--; if (d == 0) a = 0; next }
    a && d == 1 && /^#(else|elif)/ { a = 0; next }' "$F" \
    || { echo "проба: вызов (строка $ln) не внутри открытого #ifdef _WIN32"; exit 1; }
else_ln=$(awk -v A="$ln" 'NR > A && /^#else/ {print NR; exit}' "$F")
# Конец POSIX-ветки — #endif, закрывающий именно этот #ifdef (вложенные
# #ifdef __linux__ внутри не считаются).
end_ln=$(awk -v S="$else_ln" 'NR > S { if (/^#if/) d++; else if (/^#endif/) { if (d == 0) { print NR; exit } d-- } }' "$F")
[ -n "$else_ln" ] && [ -n "$end_ln" ] && [ "$else_ln" -lt "$end_ln" ] || { echo "проба: POSIX-ветка (#else … #endif) не найдена"; exit 1; }
m=$(awk -v S="$else_ln" -v E="$end_ln" 'NR > S && NR < E && /uv_async_send\(/ {c++} END {print c + 0}' "$F")
[ "$m" -eq 0 ] || { echo "проба: в POSIX-ветке uv_async_send( — $m"; exit 1; }
echo "проба ok: сайт $ln внутри #ifdef _WIN32, POSIX-ветка $((else_ln + 1))–$((end_ln - 1)) без сайта сигнала"
