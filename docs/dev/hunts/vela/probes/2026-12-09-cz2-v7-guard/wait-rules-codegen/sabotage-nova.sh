#!/usr/bin/env bash
# Саботажник сгенерированного C: настоящий компилятор ($NOVA_REAL_BIN) собирает
# носитель, затем правка $SAB_SED (sed -E) применяется к сохранённому C в
# $TMPDIR — тому самому тексту, который читает страж. emit_c.rs принадлежит
# другой нити, поэтому саботаж вносится в выход компилятора, а не в его код.
set -u
REAL="$NOVA_REAL_BIN"
unset NOVA_BIN
"$REAL" "$@"; rc=$?
if [ "$rc" -eq 0 ] && [ -n "${SAB_SED:-}" ]; then
    find "$TMPDIR" -type f -name '*.c' -exec sed -i -E -- "$SAB_SED" {} + 2>/dev/null
fi
exit $rc
