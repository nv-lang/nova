#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
set -eu
f=novac/src/pipeline/relative.nv
grep -nF 'for imp in file_decls(tree)' "$f"
grep -nF 'ro qualifier = leaf_text(parts[parts.len() - 1])' "$f"
grep -nF 'ro owner = module_dotted(decls[t])' "$f"
grep -nF 'ctx.fns.relative.push(RelativeModule { qualifier, home: owner })' "$f"
# The recursion guard keys on the ancestor tree, not the qualifier.
grep -nF 'if ancestor == t { active = true }' "$f"
grep -nF 'ro _ = stack.pop()' "$f"
# Print every access in the producer, including possible reads before append.
grep -nF '.relative' "$f"
