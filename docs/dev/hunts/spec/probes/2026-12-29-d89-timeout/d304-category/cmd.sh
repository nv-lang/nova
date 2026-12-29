#!/bin/sh
set -eu
grep -nF 'positive = нет маркера' spec/decisions/09-tooling.md
grep -nF 'категорию теста. Ожидаемое истечение времени задаёт `EXPECT_TIMEOUT`.' spec/decisions/09-tooling.md
