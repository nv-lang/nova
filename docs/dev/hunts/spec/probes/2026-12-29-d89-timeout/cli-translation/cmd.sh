#!/bin/sh
set -eu
grep -nF 'Seconds per C compiler or linker invocation and per test program run.' docs/guide/nova-cli.md
grep -nF '| `--timeout` | `60` | Таймаут на тест (секунды) |' docs/guide/nova-cli.ru.md
