#!/usr/bin/env bash
set -eu
cd "${NOVA_REPO_ROOT:?set the checkout root}"
: "${NOVA_ORACLE:?set the pinned Oracle executable}"
rg -n -F '"A\u{FFFD}"' spec/conversions.md spec/conversions.ru.md
"$NOVA_ORACLE" test spec_tests --filter spec_utf8_conversion_example --toolchain clang --timeout 20
