#!/usr/bin/env python3
"""Symbolise a NOVA_RUNTIME_DUMP frame list against the binary that printed it.
Usage: sym.py <binary> <dump>
The dump prints each return address as a signed offset from nova_runtime_dump_state."""
import re, subprocess, sys
binpath, dump = sys.argv[1], sys.argv[2]
syms, base = [], None
for line in subprocess.run(["nm", "-n", binpath], capture_output=True, text=True).stdout.splitlines():
    m = re.match(r"([0-9a-f]+) (\w) (.+)", line)
    if not m: continue
    a, n = int(m.group(1), 16), m.group(3)
    if m.group(2) in "tTwW": syms.append((a, n))
    if n == "nova_runtime_dump_state": base = a
syms.sort()
def resolve(addr):
    name = ("?", 0)
    for a, n in syms:
        if a <= addr: name = (n, addr - a)
        else: break
    return name
sets = [re.findall(r"@0x([0-9a-f]+)", l) for l in open(dump) if l.startswith("      frames")]
for i, fs in enumerate(sets):
    print("fiber %d:" % (i + 1))
    for h in fs[:20]:
        off = int(h, 16)
        if off >= 1 << 63: off -= 1 << 64
        n, d = resolve(base + off)
        print("   %-58s +0x%x" % (n[:58], d))
