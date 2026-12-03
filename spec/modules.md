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

## Visibility

Use `export` to make a declaration public across module boundaries.
An unmarked declaration is visible within its module, including peer
files. Record and tuple fields are public by default. Use `priv`
to restrict access to a field. [D5](decisions/07-modules.md#current-d5) → [D47](decisions/07-modules.md#current-d47)

## Methods across modules

A method declared in the module that defines its receiver type can be
called without a separate import of the method's module. For an extension
method declared elsewhere, explicitly import the declaring module.
Conflicting imported extension methods are ambiguous.
[D286](decisions/07-modules.md#current-d286) · [D287](decisions/07-modules.md#current-d287)

## Package dependencies

When importing a module from another package, declare that package
in `[dependencies]` in the importing package's `nova.toml`.
Workspace membership groups packages for builds. A dependency
declaration still controls cross-package imports. The standard library
`std` is available implicitly. [D369](decisions/07-modules.md#current-d369)

Use the package manifest to declare the dependency and its release
source. A Git dependency can specify a version requirement.
`nova.lock.toml` records the selected revision. For a local checkout
of a declared dependency, put `[replace]` in the root package's
`nova.override.toml`. A path to another package in the same Git
repository can appear directly in `[dependencies]`.
[D78](decisions/07-modules.md#current-d78) → [D420](decisions/09-tooling.md#current-d420)

Oracle rejects a direct path outside the repository. The diagnostic
and the wording in D420 are recorded in
[finding 22](../docs/plans/296-spec-findings.md#22-внешняя-path-зависимость).
