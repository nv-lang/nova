#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
root=$(git rev-parse --show-toplevel)
rev=$(git rev-parse --verify HEAD)
work=$(mktemp -d "${RUNNER_TEMP:?}/carina.XXXXXXXX")
export CARINA_BOOTSTRAP_DIR="$work/bootstrap"
printf 'CARINA_BOOTSTRAP_DIR=%s\n' "$CARINA_BOOTSTRAP_DIR" >> "${GITHUB_ENV:?}"
archive=carina-4eb1e1bcc-linux-x86_64-b2.tar.gz
curl --fail --location --retry 3 --output "$work/$archive" \
    "https://github.com/nv-lang/nova/releases/download/carina-seed-v0.2.4.1/$archive"
python3 "$root/scripts/tools/carina-linux-bootstrap.py" build \
    --repo "$root" --revision "$rev" --seed "$work/$archive" --out "$CARINA_BOOTSTRAP_DIR"
source "$root/scripts/tools/carina-verify-b2.sh" "$root"
printf 'NOVAC=%s\nCARINA_BUILD_LOG=%s\n' "$NOVAC" "$CARINA_BUILD_LOG" >> "$GITHUB_ENV"
