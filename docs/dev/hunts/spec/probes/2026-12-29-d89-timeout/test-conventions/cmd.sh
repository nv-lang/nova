#!/bin/sh
set -eu
grep -nF '| `--timeout`       | EXPECT_TIMEOUT tests' docs/dev/test-conventions.md
grep -nF '| `--timeout-type` | EXPECT_TIMEOUT тесты' spec/decisions/09-tooling.md
