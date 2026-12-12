# Общая часть проб gc-memory-soak: SCRATCH (временный каталог) обязателен.
# X4B_SHIM — gcstat.so шима статистики (собирает cmd.sh в $SCRATCH/shim).
ulimit -c 0
S="${SCRATCH:?укажи временный каталог}"
X4B_SHIM="${X4B_SHIM:-$S/shim/gcstat.so}"
export TMPDIR="${TMPDIR:-$S/tmp}"
mkdir -p "$S/tmp" "$S/out"
cd "$S/tmp"
measure() {  # argv: label pid -> строка RSS/fd/потоки в $S/out/<label>.rss
    local label=$1 pid=$2 rss fds thr
    rss=$(awk '/VmRSS/{print $2}' /proc/$pid/status 2>/dev/null)
    fds=$(ls /proc/$pid/fd 2>/dev/null | wc -l); thr=$(ls /proc/$pid/task 2>/dev/null | wc -l)
    echo "t=$((SECONDS / 60))m rss_kib=${rss:-0} fd=$fds threads=$thr" >> "$S/out/$label.rss"
}
