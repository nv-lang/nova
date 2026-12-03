#!/usr/bin/env bash
set -eu
cd "${NOVA_REPO_ROOT:?set the checkout root}"
python3 scripts/guards/selftest/test-check-spec-current.py SpecCurrentTest.test_contents_requires_visible_link
