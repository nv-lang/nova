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

| Declaration | Where it is accessible |
|---|---|
| `priv(file)` | The same file |
| `priv` or no modifier | The same module |
| `priv(package)` | All modules in the same package |
| `export` | Importing modules |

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

If the consumer and the target do not share a Git repository, Oracle
rejects a direct `path` with `E_DEP_PATH_OUTSIDE_REPO`. For a local
substitution outside the repository, use the root package's
`nova.override.toml`. [D420](decisions/09-tooling.md#current-d420)

## Conditional compilation

Place a `#cfg` attribute before a `module` declaration or before an item to
make the file or the item depend on the build configuration: the target OS
and the enabled feature set. A peer file or a standalone test can also
select its platform by a filename suffix: `_windows`, `_linux`, `_macos`,
`_unix` and `_posix`. Without a suffix, only the file’s `#cfg` conditions apply.
[D99](decisions/07-modules.md#current-d99)

Write a condition from atoms combined with `||`, `&&`, `!` and parentheses.
An atom is a category and a name: `os.linux`, `os.unix`, `feature.tls`.

```text
cfg      := cfg_or
cfg_or   := cfg_and ('||' cfg_and)*
cfg_and  := cfg_not ('&&' cfg_not)*
cfg_not  := '!' cfg_not | cfg_atom
cfg_atom := '(' cfg_or ')' | 'os' '.' identifier | 'feature' '.' feature_name
feature_name := identifier | string
```

`!` binds tighter than `&&`, and `&&` binds tighter than `||`. Parentheses
group a condition. [D99](decisions/07-modules.md#current-d99)

| Atom | True when the target OS is |
| --- | --- |
| `os.windows`, `os.linux`, `os.macos` | the same OS |
| `os.unix`, `os.posix` | `linux` or `macos` |
| `feature.<name>` | any OS, when `<name>` is in the enabled feature set |

The names of OSes and categories are closed: any other name after `os.` and
any category other than `os` or `feature` is an error. OS and category names are
case-sensitive and lowercase. The feature set is open: a feature that is not
enabled has the value `false`, and its name is never an error. Write a
feature name that is not an identifier, or that is a keyword, as a Nova
string: `feature."http-2"`. The compiler compares feature names byte for
byte and does not turn a hyphen into an underscore.
[D99](decisions/07-modules.md#current-d99)

Before the compiler evaluates a condition, it checks every atom of every
`#cfg` attribute of the declaration. An unknown OS name is an error under
`!`, in a false operand of `&&`, in the right operand of a true `||`, and in
a condition that is false for the current configuration. Whitespace, line
breaks and comments may separate tokens, but not the parts of an atom. The
compiler must consume the whole condition; an empty part, a missing
parenthesis, a single `&` or `|`, a trailing dot or text after an atom is an
error. [D99](decisions/07-modules.md#current-d99)

Several `#cfg` attributes before one declaration are joined with AND: the
declaration is active when every condition is true.
[D99](decisions/07-modules.md#current-d99)

A disabled file and an inactive function differ:

* When a `#cfg` attribute before `module` is false, the file is disabled. The
  compiler does not parse its body, register its items or load its imports.
  The attributes that follow `module` in a disabled file are not read.
* When a `#cfg` attribute before a function is false, the function is
  inactive. Its declaration and body stay syntactically valid, but its body
  is not checked semantically, and the function takes no part in duplicate
  checks, shadowing, overload resolution or emission.
  [D99](decisions/07-modules.md#current-d99)
  [D495](decisions/07-modules.md#current-d495)

The target OS comes from `novac emit --target-os`, then from
`NOVA_TARGET_OS`, then from the host OS. The explicit flag takes precedence
over the environment variable. Only `windows`, `linux` and `macos` are
supported values. The feature set comes from an explicit `--features`, then
from `NOVA_FEATURES`, and is empty when neither is given. An explicit
`--features` replaces the environment variable instead of adding to it:
`NOVA_FEATURES=a` with `--features b` enables only `b`. Both sources hold a
comma-separated list of names. These features are unrelated to the Cargo
features of the compiler and to the `[features]` section of `nova.toml`.
The configuration selects source code only; it does not select or run a C
toolchain. [D99](decisions/07-modules.md#current-d99)

The `category.name` notation replaced `key = "value"` in 0.1.18 at the same
time as the source migrator was released; the old notation is an error from
that release on. [D99](decisions/07-modules.md#current-d99)

## C build output

With `NOVA_MULTI_TU=1`, `nova build` emits one deterministic C translation
unit per logical module and one shared header. The files of a folder module
belong to the same translation unit. Generic function and method instances
have C internal linkage in every consuming module.
[D506](decisions/09-tooling.md#current-d506)
