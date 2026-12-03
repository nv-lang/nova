#!/usr/bin/env bash
set -eu
cd "${NOVA_REPO_ROOT:?set the checkout root}"
: "${NOVA_ORACLE:?set the pinned Oracle executable}"
rg -n -F "ro rounded f32 = 0.1" spec/syntax.md spec/syntax.ru.md
"$NOVA_ORACLE" test spec_tests --filter spec_numeric_literal_example --toolchain clang --timeout 20
