# Modules

> The English and Russian editions carry equal authority.

## Module boundaries

A module can be a file or a directory of peer files. In a directory
module, peers share a namespace and declare the same module name.
For example, peer files in `app/admin/` declare `module app.admin`.
A module in a nested directory has its own namespace. Use an import
to reach members of that namespace. [D29](decisions/07-modules.md#current-d29)

Module import cycles are allowed. The resolver collects declarations
before resolving uses in bodies. [D29](decisions/07-modules.md#current-d29) → [D291](decisions/07-modules.md#current-d291)

Set `[lib] src` to `"."` for the package root or `"src"` for its
source directory. The compiler rejects other values. Files directly
in the root declare the module named after the root and can refer to
one another without imports. The module name omits the `src` segment.
If an application has no library name, use the name of the directory
that contains `src`. For example, in the `http_proxy_chain` directory,
`src/*.nv` declares `module http_proxy_chain` and `src/app/*.nv`
declares `module http_proxy_chain.app`.
[D78](decisions/07-modules.md#current-d78)

A file can carry the attribute `#forbid Net Fs` before its `module`
declaration. It forbids the listed effects in that file. Several effects
are separated by spaces, as in a `forbid` block; a comma is not a
separator. The list ends with the line of the attribute: the next
attribute or the declaration after it is not part of the list.
[D29](decisions/07-modules.md#current-d29)

[Nested module test](../spec_tests/conformance/standalone/nested_module_two_levels_pos.nv).

## Imports and re-exports

Use `import path.mod.{Item}` to bring a named public member into scope.
Use `import path.mod` to access members through `mod`. Use
`import path.mod as alias` to choose a different qualifier. A redundant
alias identical to the last path segment is rejected.
A selective import `import path.mod.{Item as Local}` introduces
`Local` only in the importing file. The declaration keeps its name
`Item` in the source module and other files. Wildcard imports such
as `import path.mod.*` are forbidden.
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
to the same declaration. Both spellings produce the same diagnostics
and failure text. The diagnostic names the first unresolved segment
and omits all subsequent segments.
[D479](decisions/07-modules.md#current-d479)

When selecting a function, the compiler first filters declarations by
the target OS. An inactive local function leaves active imported
candidates available. The filter applies to free, static and instance
functions. [D29](decisions/07-modules.md#current-d29) → [D495](decisions/07-modules.md#current-d495)

## Visibility

| Declaration | Where it is accessible |
|---|---|
| `priv(file)` | The same file |
| `priv` or no modifier | The same module |
| `priv(package)` | All modules in the same package |
| `export` | Importing modules |

Re-export does not widen visibility. A `priv(package)` declaration is
inaccessible to another package even through a public facade in the
same workspace.

In a public signature or field, refer only to types accessible to
code that uses the declaration. [D5](decisions/07-modules.md#current-d5) → [D47](decisions/07-modules.md#current-d47) ·
[D307](decisions/02-types.md#current-d307) · [D457](decisions/02-types.md#current-d457)

If neither the type nor the field sets field visibility, a field of
a public record is public. To restrict access, set visibility on the
field or set the default for fields on the type, as in
`type Job priv { … }`.
[D220](decisions/02-types.md#current-d220) · [D281](decisions/02-types.md#current-d281)

## Module value initialization

A module-level `ro` binding is evaluated once before `main`.
If its initializer reads another module binding, that binding is
evaluated first. An initialization cycle raises `E_MODULE_INIT_CYCLE`.
[D184](decisions/03-syntax.md#current-d184)

Use a qualified name such as `export ro Type.NAME …` for a public
module-level `ro`. A public declaration with an unqualified name
is rejected with `E_EXPORT_RO_UNQUALIFIED`. [D200](decisions/02-types.md#current-d200)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_module_init_example.nv -->

```nova
module standalone.spec_module_init_example

ro second = first + 1
ro first = initial()

fn initial() -> int => 41

fn main() Io -> () {
    println(second)
}
```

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

For a Git dependency, `pin` records the original requirement and
`commit` identifies the exact revision. An offline build from Git
(`NOVA_OFFLINE=1`) needs that revision in the local Git cache.
A root `[replace]` entry by package name applies to direct and transitive
dependencies. The replacement is never written to `nova.lock.toml`.

If a locked version no longer satisfies constraints from the root or
an already selected package, `sync` selects the highest compatible
version, updates `nova.lock.toml` and issues `W_LOCK_VERSION_DROPPED`.
If no version satisfies the constraints, the diagnostic shows the
constraint chain.
[D78](decisions/07-modules.md#current-d78) → [D420](decisions/09-tooling.md#current-d420)

If the consumer and the target do not share a Git repository, Oracle
rejects a direct `path` with `E_DEP_PATH_OUTSIDE_REPO`. For a local
substitution outside the repository, use the root package's
`nova.override.toml`. [D420](decisions/09-tooling.md#current-d420)

## C build output

With `NOVA_MULTI_TU=1`, `nova build` emits one deterministic C translation
unit per logical module and one shared header. The files of a folder module
belong to the same translation unit. Generic function and method instances
have C internal linkage in every consuming module.
[D506](decisions/09-tooling.md#current-d506)
