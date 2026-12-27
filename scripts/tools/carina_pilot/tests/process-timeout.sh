#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Build an isolated host with a blocking executable instead of Git.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir "${1:?new absolute test directory}"
cd "$1"
mkdir copy
cp -r "$here"/{nova.toml,nova.lock.toml,src,machines,registry} copy/
cat > blocker.c <<'C'
#include <stdio.h>
#include <unistd.h>
#include <signal.h>
int main(void) {
    signal(SIGTERM, SIG_IGN);
    FILE *p = fopen("pid", "w");
    if (!p) return 1;
    fprintf(p, "%ld\n", (long)getpid());
    fclose(p);
    for (;;) pause();
}
C
cc blocker.c -o blocker
[[ $PWD =~ ^/[a-zA-Z0-9._/-]+$ ]]
sed -i "s|/usr/bin/git|$PWD/blocker|" copy/src/process.nv
mv copy carina_pilot
(cd carina_pilot && mkdir -p target && "${NOVA:-nova}" build src/main.nv -o target/pilot)
printf '#!/bin/sh\necho "$1" >> delivered\n' > runner
chmod +x runner
printf 'initial\t0\nidle\t1\nfailed\t0\nstop\t0\nonce\t0\nobserved\t1\nready\t1\ncovered\t1\n' > facts
printf 'input/decision\tReadyForIntegrator\ninput/source\tgit\n' >> facts
printf 'input/base\t%040d\ninput/head\t%040d\ninput/accepted\t%040d\n' 1 2 2 >> facts
timeout 20 carina_pilot/target/pilot --supervise carina_pilot/machines/series.alula.md \
    carina_pilot/registry/observer.md facts "$PWD/runner" > result
grep -Fxq $'status\t256' result
printf 'Wait\n' | cmp - delivered
test -s pid
if kill -0 "$(cat pid)" 2>/dev/null; then exit 1; fi
echo 'PASS timeout with termination-resistant child, no survivor, no successor'
