# Value Types vs Reference Types in Nova

**English** | [Русский](value-vs-reference.ru.md)

## Copying a value and sharing a record

Use `type X value { … }` if assignment should create an independent
value. A declaration with braces and without `value`, such as
`type X { … }`, defines a record with reference semantics.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_value_reference_example.nv -->

```nova
module standalone.spec_value_reference_example

type ValueCounter value { count int }
type SharedCounter { count int }

fn main() Io -> () {
    mut value = ValueCounter { count: 1 }
    mut copy = value
    copy.count = 2
    println("value: ${value.count} ${copy.count}")

    mut record = SharedCounter { count: 1 }
    mut second = record
    second.count = 2
    println("record: ${record.count} ${second.count}")
}
```

The program prints `value: 1 2` and `record: 2 2`. The assignment
`mut copy = value` copies the value, so changing `copy.count`
leaves `value.count` unchanged. The binding `second` refers to
the same record as `record`. Both bindings observe the change.

## Other value forms

Tuples with named fields, such as `type Point(x int, y int)`, have
value semantics. Create one with `Point(2, 3)` and access its fields
as `p.x` and `p.y`. Tuples with positional fields use `.0`, `.1`,
and so on. The tested version of Oracle has a build limitation for
their constructors.
[Value construction and examples](../../spec/syntax.md#constructing-values)

Value semantics describe what a program observes after copying.
Separate rules govern representation and passing at a call. See
[runtime semantics](../../spec/runtime.md#value-placement-and-passing)
for stack placement, copies, and pointers. When a reference crosses
a fiber boundary, [capture rules](../../spec/concurrency.md#fiber-boundaries)
apply.
