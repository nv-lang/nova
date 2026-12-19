#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
set -eu
cd novac/src/check
grep -nF 'if @qualified_call(e, kids) { return }' methods.nv
grep -nF 'if @qualified_value(e, kids) { return }' exprs.nv
# Both routes exclude a lexically shadowed module name.
for fn in qualified_call qualified_value; do
    sed -n "/^fn Checker mut @$fn(/,/^}/p" qualified.nv |
        grep -F 'if @scope.is_bound(prefix) { return false }'
done
# An existing target row and an unresolved prefix are different questions.
grep -nF 'handed_from == m.home' qualified.nv
grep -nF 'fd.handed_from == home && @ctx.fns.safety[raw_row(row)].exported' qualified.nv
grep -nF '@chan.record_callee(e.id_of(), CalleeTarget.CalleeFn(winner)' qualified.nv
