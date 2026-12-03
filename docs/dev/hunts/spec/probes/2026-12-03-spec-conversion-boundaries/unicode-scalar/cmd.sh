#!/usr/bin/env bash
set -eu
cd "${NOVA_REPO_ROOT:?set the checkout root}"
: "${NOVA_ORACLE:?set the pinned Oracle executable}"
rg -n -F "0xD800.to_char()" spec/conversions.md spec/conversions.ru.md
"$NOVA_ORACLE" test spec_tests --filter spec_conversions_example --toolchain clang --timeout 20
