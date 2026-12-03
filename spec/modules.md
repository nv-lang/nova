# Modules

> The English and Russian editions carry equal authority.

This chapter covers module boundaries, imports and name resolution.

## Module boundaries

A module can be a file or a directory of peer files. In a directory
module, peers share a namespace and declare the same module name.
For example, peer files in `app/admin/` declare `module app.admin`.
A module in a nested directory has its own namespace. Use an import
to reach members of that namespace. [D29](decisions/07-modules.md#current-d29)

Module import cycles are allowed. The resolver collects declarations
before resolving uses in bodies. [D29](decisions/07-modules.md#current-d29) → [D291](decisions/07-modules.md#current-d291)

[Nested module test](../spec_tests/conformance/standalone/nested_module_two_levels_pos.nv).

## Imports and re-exports

Use `import path.mod.{Item}` to bring a named public member into scope.
Use `import path.mod` to access members through `mod`. Use
`import path.mod as alias` to choose a different qualifier. A redundant
alias identical to the last path segment is rejected.
[D29](decisions/07-modules.md#current-d29) → [D289](decisions/07-modules.md#current-d289)

Relative paths beginning with `./` or `../` start from the importing
file's directory and stay within the package.
[D29](decisions/07-modules.md#current-d29)

Use `export import path.mod.{Item}` to re-export selected names.
A bare re-export of an entire module is rejected.
[D29](decisions/07-modules.md#current-d29) → [D288](decisions/07-modules.md#current-d288)

[Qualifier and alias test](../spec_tests/conformance/standalone/d289_import_last_segment.nv) ·
[Relative imports and aliases test](../spec_tests/conformance/standalone/p1419_import_alias_file_local/p1419_import_alias_file_local.nv).

## Name resolution

A selective import and a qualified path to the same member resolve
to the same declaration. On a failed lookup, the diagnostic identifies
the first unresolved segment. [D479](decisions/07-modules.md#current-d479)

When selecting a function, the compiler first filters declarations by
the target OS. An inactive local function leaves active imported
candidates available. The filter applies to free, static and instance
functions. [D29](decisions/07-modules.md#current-d29) → [D495](decisions/07-modules.md#current-d495)
