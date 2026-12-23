#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
cd -P "$(dirname "$0")"
mkdir -p target
NOVA_MAXPROCS=${NOVA_MAXPROCS:-1} "${NOVA:-nova}" build src/main.nv -o target/pilot
