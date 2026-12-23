#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Build the host outside both checkouts. Source the Nova SDK environment first.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
alula=${1:?Alula 0.35 checkout}
out=${2:?new build directory under session scratch}
test "$(git -C "$alula" rev-parse HEAD)" = 95c67ca1801172f63e586dee3ad58e5f8179d65b
mkdir "$out"
git -C "$alula" archive HEAD src nova.toml nova.lock.toml | tar -xf - -C "$out"
cp "$here/pilot.nv" "$out/src/pilot.nv"
cd "$out"
NOVA_MAXPROCS=1 "${NOVA:-nova}" build src/pilot.nv -o pilot
