# Runtime semantics

> The English and Russian editions carry equal authority.

## Memory and resource ownership

Nova manages memory by default. Resource ownership governs when a
value can be used and when cleanup runs.
[D6](decisions/05-memory.md#current-d6)

A function with a `consume` parameter, or a method with a `consume`
receiver, takes ownership. The source binding is unavailable after
the transfer. Introduce a local owned binding with `consume x = expr`.
[D131](decisions/05-memory.md#current-d131) · [D180](decisions/05-memory.md#current-d180)

For a `consume` type without `@cleanup`, every exit path must consume
or transfer the value. If the type declares `@cleanup`, the compiler
inserts cleanup on paths where the binding still owns the resource.
The inserted call contributes direct effects to the enclosing function.
[D133](decisions/02-types.md#current-d133) → [D432](decisions/02-types.md#current-d432)

## Scope cleanup

`defer { … }` registers a cleanup action for the enclosing scope.
Actions run in reverse registration order when control leaves the
scope, including on return, failure, panic or interruption.
Process exit through `exit` bypasses scope cleanup.
[D314](decisions/03-syntax.md#current-d314)

Use `consume x = expr { … }` to bind a resource for one scope, or
`consume x { … }` for an existing owned binding. On exit, the
resource is cleaned up once if the scope still owns it. A completed
ownership transfer moves the cleanup obligation to the new owner.
[D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_cleanup_order_example.nv -->

```nova
module standalone.spec_cleanup_order_example

fn work() Io -> int {
    defer { println("first cleanup") }
    defer { println("second cleanup") }
    println("body")
    return 7
}

fn main() Io -> () {
    ro result = work()
    println(result)
}
```

## Panic and process exit

`panic` and `assert` are available in every module. A failing
assertion raises a panic. Scope cleanup runs while panic unwinds.
[D13](decisions/08-runtime.md#current-d13) · [D314](decisions/03-syntax.md#current-d314)

[Panic and cleanup test](../spec_tests/conformance/standalone/p679_assert_message_survives_cleanup.nv).
