#!/usr/bin/env bash
set -euo pipefail

guard_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
python "$guard_dir/check-release-note-links.py" --self-test
