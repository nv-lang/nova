#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# A request for changes wins even before the findings. Approval must be final.
set -euo pipefail
report=$1 digest=$2
[[ $digest =~ ^[0-9a-f]{64}$ ]]
if grep -Fxq "REVISE $digest" "$report"; then
    echo "REVISE $digest"
elif [[ $(tail -1 "$report") == "APPROVE $digest" ]]; then
    echo "APPROVE $digest"
else
    exit 2
fi
