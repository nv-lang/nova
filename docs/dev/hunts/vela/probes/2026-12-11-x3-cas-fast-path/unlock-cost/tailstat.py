#!/usr/bin/env python3
"""Per-run statistics of a wait_tail.nv output (KIND heads, one timing per line).

usage: tailstat.py FILE [FILE...]              -- one line per run
       tailstat.py --summary FILE...             -- medians over runs, worst p99
       tailstat.py --summary DIR TAG             -- the same over DIR/TAG_*.out
"""
import glob
import statistics
import sys

KINDS = ('clock', 'mutex', 'semaphore', 'mutex4', 'semaphore4', 'park')
SLOW_NS = 3000  # an operation above this went through a park/wake


def load(path):
    data, kind, left = {}, None, 0
    for line in open(path):
        parts = line.split()
        if parts and parts[0] == 'KIND':
            kind, left = parts[1], int(parts[2])
            data[kind] = []
            continue
        if kind is None or left == 0 or len(parts) != 1:
            continue
        if parts[0].lstrip('-').isdigit():
            data[kind].append(int(parts[0]))
            left -= 1
    return data


def stats(values):
    s = sorted(values)
    n = len(s)
    return (statistics.median(s), s[min(n - 1, int(n * 0.99))], s[-1],
            sum(1 for x in s if x > SLOW_NS) / n)


def main():
    args = sys.argv[1:]
    summary = False
    if args and args[0] == '--summary':
        summary, args = True, args[1:]
    if len(args) == 2 and not args[0].endswith('.out'):
        args = sorted(glob.glob(f'{args[0]}/{args[1]}_*.out'))
    per = {}
    for path in args:
        data = load(path)
        cells = []
        for k in KINDS:
            if k in data and len(data[k]) > 1:
                med, p99, mx, frac = stats(data[k])
                per.setdefault(k, []).append((med, p99, frac))
                cells.append(f'{k} {med:7.0f} p99 {p99:8.0f} slow {frac:.2f}')
            elif k in data:
                cells.append(f'{k} {data[k][0]}')
        print(path.split('/')[-1] + ': ' + ' | '.join(cells))
    if not summary:
        return
    print('--- summary over %d runs: median of run medians / worst run p99 / mean slow fraction' % len(per.get('mutex', [])))
    for k in KINDS:
        if k not in per:
            continue
        rows = per[k]
        meds = [r[0] for r in rows]
        print(f'{k:11s} med {statistics.median(meds):8.0f} min {min(meds):8.0f} max {max(meds):8.0f}'
              f' | worst p99 {max(r[1] for r in rows):9.0f} | slow {statistics.mean(r[2] for r in rows):.3f}')


main()
