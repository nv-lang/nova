# Consume-types in Nova

**English** | [Русский](consume-types.ru.md)

> User-facing guide to working with consume-types: bindings, ownership
> transfer, view-borrow, lifecycle.

## Transfer ownership and use a resource

The binding `consume first` owns the resource. The declaration
`consume second = first` transfers ownership to `second`. Use the
resource through the new binding. A method with a `consume`
receiver takes ownership.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_consume_transfer_example.nv -->

```nova
module standalone.spec_consume_transfer_example

type Token consume { id int }

fn Token consume @into_id() -> int => @id

fn main() Io -> () {
    consume first = Token { id: 7 }
    consume second = first
    println(second.into_id())
}
```

The method `into_id()` consumes `second` and returns the ID.
The program prints `7`. The original binding `first` is unavailable
after the transfer. If the type supports automatic cleanup, the
[runtime cleanup rules](../../spec/runtime.md#memory-and-resource-ownership)
apply.

## What is a consume-type?

A *consume-type* is a type whose values represent ownership of a
non-shareable resource — file handle, mutex guard, builder buffer,
network socket.  Values cannot be copied, aliased, or implicitly
dropped; the owner must explicitly consume them.

Declaration:

```nova
type Token consume {
    val int
}
```

The `consume` keyword on the type declaration marks all instances as
consume-obligated.

## Binding rules (D180)

### Rule 1 — `consume X = …` required for consume-RHS

```nova
ro t = Token.new(7)        // ✗ E_CONSUME_KEYWORD_MISSING
consume t = Token.new(7)    // ✓
```

The compiler statically detects when a binding receives a consume-type
value and requires the `consume` keyword.

### Rule 2 — `ro Y = consume_var` forbidden in function body

```nova
consume sb = StringBuilder.new()
ro view = sb                       // ✗ E_VIEW_BINDING_FORBIDDEN
```

Aliasing a consume-obligation would create a dangling reference once
`sb` is consumed; aliasing inside function bodies is forbidden.

### Rule 3 — `consume Y = X` moves ownership

```nova
consume a = Token.new(11)
consume b = a               // move — a dead, b owns
ro v = b.release()         // ✓
```

After the move, `a` is consumed; using it triggers a
`use-after-consume` diagnostic.

### Rule 3a — re-binding the same name is fine once the old value is consumed

```nova
consume conn = PlainConn { fd: 7 }
consume conn = conn.upgrade()      // ✓ upgrade is a consume method: old conn consumed first
ro fd = conn.close()

consume c = PlainConn { fd: 7 }
consume c = PlainConn { fd: 8 }    // ✗ E_REBIND_LIVE_CONSUME: the first c is still live
```

A new `consume`/`ro`/`mut` binding may reuse a name (D347), and its type may
differ. The only thing forbidden is hiding a live obligation — consume the old
value first (the right-hand side may do it, as `upgrade` does) or pick another
name.

### Rule 4 — view-borrow via function parameters only

```nova
fn snapshot(t Token) -> int => t.val

consume t = Token.new(7)
ro s = snapshot(t)         // ✓ view-borrow (bounded by call)
ro v = t.release()         // ✓ caller still owns; consume here
```

Function parameters of consume-type without the `consume` keyword
are *views* — bounded by the callee's scope, never escape.

## Consume operations

A consume-obligation is satisfied by any of:

1. **`consume X = X_old`** — move to new binding (Rule 3).
2. **`X.method(...)`** where method is a `consume @` method.
3. **`return X`** — return from function.
4. **Implicit return** — trailing expression of function body is `X`
   (or a fluent-chain rooted at `X`; see [M-73.1-fluent-return-
   implicit-consume]).
5. **Pass to consume-parameter** — `f(X)` where `f` takes `consume X`.

## Fluent-return chains (`-> @`)

A method declared with `-> @` return type returns the receiver itself
(Plan 77, D132).  Fluent chains compose mutators:

```nova
consume sb = StringBuilder.new()
ro s = sb.append("a").append("b").as_str()   // chain + consume
```

When such a chain is the trailing expression of a function body, the
chain root's consume-obligation is satisfied by the implicit return
(M3, Plan 73.1 V3).

## Diagnostics

| Code                              | Trigger                                     |
| --------------------------------- | ------------------------------------------- |
| `E_CONSUME_KEYWORD_MISSING`       | `ro X = ctor()` when ctor returns consume |
| `E_VIEW_BINDING_FORBIDDEN`        | `ro Y = consume_var` in function body     |
| `W_CONSUME_KEYWORD_UNNECESSARY`   | `consume X = …` when RHS is non-consume    |
| `D133-not-consumed`               | scope-exit with unsatisfied obligation     |
| `D133-use-after-consume`          | use of consumed binding                    |

All diagnostics carry machine-applicable suggestions (Plan 50 D102).

## References

- `spec/decisions/05-memory.md` — D131 (affine semantics), D180 (binding
  syntax)
- `docs/plans/73.1-consume-binding-syntax.md` — Plan 73.1 status
- `docs/dev/migration/d180-binding-syntax.md` — migration guide
