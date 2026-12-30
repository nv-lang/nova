# Modules

> The English and Russian editions carry equal authority.

## Module boundaries

A module can be a file or a directory of peer files. In a directory
module, peers share a namespace and declare the same module name.
For example, peer files in `app/admin/` declare `module app.admin`.
A module in a nested directory has its own namespace. Use an import
to reach members of that namespace. [D29](decisions/07-modules.md#current-d29)

An optional `_module.nv` configures the whole directory (D100). Use the
same module name as in the other files. Put only module attributes and
the module declaration here. The test runner skips this file as a
standalone test. `#doc` contributes module documentation. Files inherit
the prelude choice unless they override it locally.

A module-level `#forbid` covers all peers and transitive imports.
A false `#cfg` excludes the entire directory.

> **Nova Oracle limitation.** On Linux the compiler can import a directory
> restricted to Windows. It can also accept a mismatched module name in
> `_module.nv`.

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

> **Nova Oracle limitation.** With `NOVA_MULTI_TU=1` a call inside `println` using
> the default qualifier can disappear during C generation. Use an explicit alias or
> a selective import.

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

> **Nova Oracle limitation.** Both spellings of an unresolved name can pass checking
> and produce different errors during C compilation.

When selecting a function, the compiler first filters declarations by
the target OS. An inactive local function leaves active imported
candidates available. The filter applies to free, static and instance
functions. [D29](decisions/07-modules.md#current-d29) → [D495](decisions/07-modules.md#current-d495)

An inactive function must still have valid syntax and a valid declaration.
Its body is neither checked semantically nor emitted. The function takes
no part in duplicate or coherence checks, shadowing or overload resolution.
Two active functions with identical signatures cause a duplicate definition
error. This rule does not apply to types or constants.

### Prelude imports

To request a prelude snapshot, set `edition` under `[package]` in
`nova.toml` (D366). Replace punctuation with underscores and prefix
a leading digit with `e` to obtain the module name. For example,
`"2026.05"` selects `std.prelude.e2026_05`. If the snapshot is missing
or the edition is omitted, the resolver uses the rolling prelude.

Place `#no_prelude` before `module` to disable automatic prelude imports.
To select groups, use a nonempty list such as `#prelude(core, runtime)`.
The available groups are `core`, `runtime`, `errors`, `collections`,
`protocols` and `effects`. Unknown names and combining the two forms in
one file are errors. A file inherits the choice from `_module.nv` unless
it makes its own selection. The intrinsics `panic` and
`assert` remain available in either case.

A local type that shadows an imported generic type of a different arity
does not inherit its methods. Placing `#allow(shadow)` before `module`
suppresses `W_PRELUDE_SHADOW` without changing name resolution.
D371 · [D13](decisions/08-runtime.md#current-d13)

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

The `consume` marker is part of an exported type's contract (D164).
It survives imports and re-exports, including across package boundaries.
The caller must consume the value. Each consuming method retains its own
visibility. Export a way to consume the value if a client needs one.

D164 also specifies a marker in the symbol name for binary compatibility
checks. Changing a published type's consumption requirement requires
a new major package version.

A client cannot call an unexported method, even when the method consumes
its receiver. For an unconsumed imported value, the diagnostic identifies
the defining package and its version when available. It suggests only
visible consuming methods, including when the type was re-exported.

Exported functions, methods, constants and protocols, as well as public
fields of exported records, cannot expose a type the module does not export. This
includes parameter, result and field types and generic arguments.
To resolve `E_PRIVATE_TYPE_IN_PUBLIC`, export the type or narrow the
declaration’s visibility. [D5](decisions/07-modules.md#current-d5) → [D47](decisions/07-modules.md#current-d47) ·
[D307](decisions/02-types.md#current-d307) · [D457](decisions/02-types.md#current-d457)

> **Nova Oracle limitation.** The compiler may miss a visibility violation in a
> parameter type.

The Nova Oracle parser rejects `priv(package)` and bare `priv` on top-level
functions with `E_PRIV_QUALIFIER`. Omit the modifier for module visibility.

If neither the type nor the field sets field visibility, a field of
a public record is public. To restrict access, set visibility on the
field or set the default for fields on the type, as in
`type Job priv { … }`.
[D220](decisions/02-types.md#current-d220) · [D281](decisions/02-types.md#current-d281)

For a record, `#test_access(Account, Vault)` before a function grants its
body access to private fields of the listed types for reading, writing,
construction and pattern matching. To grant access to one field, put
`#visible_to(Bank)` on that field. Only methods of the listed types
receive this additional access. Neither attribute makes the field public
or changes its mutability (D224).

## Module value initialization

A static function belongs to a type's namespace (D41). Even inside
`fn Box.read()`, call another static function as `Box.first()`.
A type has no mutable static fields or static initializer. Associate
module values with a type using `const Box.NAME` or `ro Box.NAME`
under [D184](decisions/03-syntax.md#current-d184). Use an effect handler for shared mutable state.

Under D518, module-level `mut` requires an initializer and main-thread or thread-local storage. Other module-level `mut` bindings and all module-level `consume` bindings are invalid. They raise
`E_MUT_AT_MODULE_LEVEL` and `E_CONSUME_AT_MODULE_LEVEL`, respectively.

Module-level `ro NAME` and `ro Type.NAME` bindings are evaluated once
before `main`. Both forms share one dependency graph. A binding read
directly by an initializer is evaluated first, regardless of declaration
order. Reads inside nested closures count. Parameters, local bindings
and names bound by patterns shadow module values of the same name.

A cycle, including a self-reference, raises `E_MODULE_INIT_CYCLE` at
the declaration that closes the cycle. The message shows the dependency
chain.

The dependency check does not follow reads through called functions.

Use a qualified name such as `export ro Type.NAME …` for a public
module-level `ro`. A public declaration with an unqualified name
is rejected with `E_EXPORT_RO_UNQUALIFIED`. [D200](decisions/02-types.md#current-d200)

Declare a compile-time value as `const Type.NAME`. Use `ro Type.NAME`
for a value computed at startup before `main`. Access both through
the type. Neither occupies space in an instance or can be supplied
in a record literal.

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

The program prints one line.

```text
42
```

## Methods across modules

A method declared in the module that defines its receiver type can be
called without a separate import of the method's module. For an extension
method declared elsewhere, explicitly import the declaring module.
Conflicting imported extension methods are ambiguous.
[D286](decisions/07-modules.md#current-d286) · [D287](decisions/07-modules.md#current-d287)

A missing required import calls for `E_EXTENSION_METHOD_NEEDS_IMPORT`.

> **Nova Oracle limitation.** The compiler can accept a `str` extension imported
> only indirectly.

You can add a method with a new name or a distinct overload. Repeating
a method from another module with the same receiver type and mode,
arity, parameter types and result type is an error
(`E_METHOD_REDEFINITION`). A local type that shadows the entire imported
type has its own methods. D267

When a static method of a generic type returns that same type, write
`Self` for the result. For a primitive receiver, spelling out the type
is also valid (D182).

A method declared on a type parameter with a protocol bound can apply
to any receiver that satisfies the bound. Normal module visibility
rules apply. A matching method on the concrete receiver takes priority.
A method on a different concrete type cannot hide the applicable
generic method. The bound is checked structurally. An explicit `#impl`
is not required for this selection. Two such generic methods with the same name on the
same protocol conflict (`E_BLANKET_CONFLICT`, D355, D285). D355 limits
the first version to one level of bounds and fully resolved result types.
A type cannot implement `Next[T]` for two different arguments
(`E_DUPLICATE_PROTOCOL_IMPL`).

Two modules may select different blanket declarations for the same
receiver and method name. For example, each module may see its own
`Widget.render()` through a different protocol. Each call uses the body
selected in its scope. Importing the same declaration through another
path preserves its identity (D355 §3).

The conflict rule in D355 §5 compares resolved protocols. Two aliases
of the same protocol refer to one declaration. Distinct protocols can
share a short name. For static methods on a type set, repeating the same
D84 signature on the same set in another module instead triggers
`E_METHOD_REDEFINITION` at the second declaration (D267).

Package sources are resolved before the D267 check. In the D420 example,
the root replacement merges the direct and transitive dependencies on
`tls` into one package node.

## Package dependencies

When importing a module from another package, declare that package
in `[dependencies]` in the importing package's `nova.toml`.
Workspace membership groups packages for builds. A dependency
declaration still controls cross-package imports. The standard library
`std` is available implicitly. [D369](decisions/07-modules.md#current-d369)

For a Git dependency, `version` takes a semantic version requirement
instead of `rev`, `tag` or `branch` (D139). A bare `1.2.3` means
`^1.2.3`. Both `1.2.3` and `v1.2.3` are valid tags. Resolution tries
the highest matching versions first and backtracks to find one version
per package that meets all constraints. Prereleases are excluded by
default. Conflicting requirements can prevent resolution.

D140 defines a package's effect surface as the union of effects declared
by exported functions. Inspect it with `nova info <package>` or compare
two versions with `nova info <new> --diff <old> --fail-on-new`.
A dependency entry with `forbid = ["Net", "Fs"]` rejects a dependency
whose public surface includes either effect. Private functions do not
contribute directly to that check.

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
The lock graph uses the declared sources. Replacement paths are relative
to the root package. A missing active replacement path stops the build
with `E_REPLACE_PATH_MISSING`. Replacements declared by dependencies
are ignored with `W_REPLACE_IN_DEPENDENCY`.

> **Nova Oracle limitation.** The compiler can issue `W_REPLACE_UNKNOWN_DEP` even
> when it applies a replacement to a transitive dependency.

If a locked version no longer satisfies constraints from the root or
an already selected package, the build selects the highest compatible
version, updates `nova.lock.toml` and issues `W_LOCK_VERSION_DROPPED`.
If no version satisfies the constraints, the diagnostic shows the
constraint chain.
[D78](decisions/07-modules.md#current-d78) → [D420](decisions/09-tooling.md#current-d420)

If the consumer and the target do not share a Git repository, Nova Oracle
rejects a direct `path` with `E_DEP_PATH_OUTSIDE_REPO`. For a local
substitution outside the repository, use the root package's
`nova.override.toml`. [D420](decisions/09-tooling.md#current-d420)

For a package that links a C++ library, set `cxx = true` in the
`[ffi]` section of `nova.toml`. The default is `false`. This selects
`clang++` or `g++` for linking in place of `clang` or `gcc` respectively.
A missing driver stops the build and the diagnostic names the driver.
MSVC is unaffected. C shims still compile as C. This setting does not
enable compilation of `.cpp` files. D471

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

Write `category.name`. The old form `key = "value"` is an error. [D99](decisions/07-modules.md#current-d99)

Nova Oracle suggests a replacement for the first obsolete condition. For example, use
`#cfg((os.linux || os.macos) && !feature.legacy)`.
The [migration tool](../scripts/tools/migrate-cfg-dotted.py) can update all
three conditions in one pass.

## C build output

With `NOVA_MULTI_TU=1`, `nova build` emits one deterministic C translation
unit per logical module and one shared header. The files of a folder module
belong to the same translation unit. Generic function and method instances
have C internal linkage in every consuming module.
[D506](decisions/09-tooling.md#current-d506)

Names resolve across the entire module graph. With the same inputs and
emission settings, the names and contents of the `.c` files and shared
header are byte-for-byte identical across builds. This guarantee covers
generated C sources. The builder rewrites a `.c` file only when its text
changes, compiles units in parallel and links them in one invocation.
Object reuse requires identical source, shared header, other C compiler
inputs, flags and toolchain version.
