# Channels and `select` in Nova

**English** | [Русский](channels.ru.md)

Create a channel with space for one integer. Use the writer to send
`7` and the reader to receive it.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_basic_example.nv -->

```nova
module standalone.spec_channel_basic_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    assert(tx.send(7))
    tx.close()

    match rx.recv() {
        Some(value) => { println(value) }
        None => { assert(false) }
    }
    assert(rx.recv().is_none())
}
```

The program prints `7`. `Channel[int].new(1)` returns a writer `tx`
and a reader `rx`. Closing the writer leaves buffered values available.
After the buffer drains, `recv()` returns `None`.
[D79](../../spec/decisions/06-concurrency.md#current-d79) ·
[D91](../../spec/decisions/06-concurrency.md#current-d91)

The examples on this page use the built-in `Channel[T]` API from
D91. Its endpoint types are `ChanWriter[T]` and `ChanReader[T]`.
The `std.concurrency.nvchan` module provides a separate API with
`Chan[T]`, `ChanTx[T]`, and `ChanRx[T]`.

## Buffer capacity and nonblocking operations

Use `send(value)` to wait for space in a full buffer and `recv()` to
wait for data in an empty open channel. Use `try_send(value)` and
`try_recv()` when the current fiber must continue immediately.
A channel requires a positive capacity.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_buffer_example.nv -->

```nova
module standalone.spec_channel_buffer_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(2)
    assert(rx.capacity() == 2)
    assert(rx.try_recv().is_none())
    assert(!rx.is_closed())
    assert(tx.try_send(10))
    assert(tx.try_send(20))
    assert(rx.len() == 2)
    assert(!tx.try_send(30))

    tx.close()
    tx.close()
    assert(!tx.send(30))
    assert((rx.recv() ?? -1) == 10)
    assert((rx.recv() ?? -1) == 20)
    assert(rx.try_recv().is_none())
    assert(rx.is_closed())
    assert(rx.recv().is_none())
    println("drained")
}
```

The program prints `drained`. The third `try_send` returns `false`
because the buffer is full. After closing, `send` also returns
`false`. The reader receives `10` and `20` in send order.
An empty buffer makes `try_recv()` return `None` whether the channel
is open or closed. Use `rx.is_closed()` to distinguish those states.

## Two writers on one channel

Use `tx.share()` to open another writer over the same buffer.
Close each writer when its producer is done.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_fan_in_example.nv -->

```nova
module standalone.spec_channel_fan_in_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(2)
    ro other = tx.share()

    assert(tx.send(10))
    tx.close()
    assert(!rx.is_closed())
    assert(other.send(20))
    other.close()

    while Some(value) = rx.recv() {
        println(value)
    }
}
```

The program prints `10` and `20`. Closing the first writer leaves the
second able to send. Once both writers close, the receive loop drains
the buffer and then ends. [D91](../../spec/decisions/06-concurrency.md#current-d91)

## Receive with `select`

Use `select` when you need to wait for one of several operations.
Write the reader directly after `=`. A `Some(value)` arm receives
a value. A `None` arm matches a closed channel with an empty buffer.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_example.nv -->

```nova
module standalone.spec_channel_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    println(tx.send(7))
    tx.close()

    select {
        Some(value) = rx => { println(value) }
        None = rx => { println("closed too early") }
    }

    select {
        Some(_) = rx => { println("unexpected value") }
        None = rx => { println("closed") }
    }
}
```

The program prints `true`, `7`, then `closed`.
An arm written `_ = rx` matches either receive result.
[D94](../../spec/decisions/06-concurrency.md#current-d94) ·
[D414](../../spec/decisions/06-concurrency.md#current-d414)

### Continue immediately when no operation is ready

Add `_ => { ... }` to handle the case where no operation is ready.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_default_example.nv -->

```nova
module standalone.spec_channel_default_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    select {
        Some(_) = rx => { assert(false) }
        _ => { println("no data") }
    }

    assert(tx.send(7))
    select {
        Some(value) = rx => { println(value) }
        _ => { assert(false) }
    }
    tx.close()
}
```

The first `select` prints `no data` because the buffer is empty.
After the send, the ready receive arm prints `7`.

### Send and guard an arm

Write `tx.send(value) => { ... }` to send when the channel has room.
Use `if` before the arrow to enable an arm conditionally.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_send_guard_example.nv -->

```nova
module standalone.spec_channel_send_guard_example

fn main() Io -> () {
    ro (tx, rx) = Channel[int].new(1)
    select {
        tx.send(77) => { println("sent") }
        _ => { assert(false) }
    }

    ro enabled = false
    select {
        Some(_) = rx if enabled => { assert(false) }
        _ => { println("skipped") }
    }

    tx.close()
    println(rx.recv() ?? -1)
}
```

The program prints `sent`, `skipped`, then `77`. The false guard
leaves the buffered value available for the final `recv()`.

### Wait for data or a timer

Create a timer reader with `ChanReader.close_after(duration)` and
give it an arm in the same `select` as the data reader.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_timeout_example.nv -->

```nova
module standalone.spec_channel_timeout_example

import std.time.duration

fn main() Io -> () {
    supervised {
        spawn {
            ro (tx, rx) = Channel[int].new(1)
            tx.send(99)
            ro deadline = ChanReader.close_after(200.to_millis())
            select {
                Some(value) = rx => { println(value) }
                Some(_) = deadline => { assert(false) }
            }

            ro next_deadline = ChanReader.close_after(10.to_millis())
            select {
                Some(_) = rx => { assert(false) }
                Some(_) = next_deadline => { println("timeout") }
            }
            tx.close()
        }
    }
}
```

The first `select` has a buffered value ready and prints `99`.
The second starts with an empty buffer and prints `timeout` when
the timer fires. [Time and durations](time.md)

### Cancel a pending receive

Pass a token to `supervised(cancel: token)` and cancel it from a
child fiber. Keep the writer open so the channel has no ready result.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_channel_cancel_example.nv -->

```nova
module standalone.spec_channel_cancel_example

fn main() Io -> () {
    ro token = CancelToken.new()
    ro (tx, rx) = Channel[int].new(1)

    supervised(cancel: token) {
        defer { println("cleanup") }
        spawn { token.cancel() }
        select {
            Some(_) = rx => { assert(false) }
        }
        assert(false)
    }

    tx.close()
    println(token.is_cancelled())
}
```

The program prints `cleanup`, then `true`. Cancellation ends the
pending wait and runs the scope's deferred cleanup.
[D75](../../spec/decisions/06-concurrency.md#current-d75) ·
[Structured concurrency](structured-concurrency.md)

## `select` with `Chan[T]`

Use `Chan[T]` from `std.concurrency.nvchan` in an ordinary
`select`. Create a channel, send `7`, then receive it in a
receive arm.

<!-- nova-example: ../../spec_tests/conformance/standalone/spec_nvchan_select_example.nv -->

```nova
module standalone.spec_nvchan_select_example

import std.concurrency.nvchan.{Chan}

fn main() Io -> () {
    ro channel = Chan[int].new(1)
    assert(channel.tx.send(7))
    select {
        Some(value) = channel.rx => { println(value) }
        _ => { assert(false) }
    }
    channel.tx.close()
}
```

The program prints `7`. All channel arms in a given `select` must
belong to the same API. Mixing `ChanRx` or `ChanTx` with built-in
`Channel` endpoints produces `E_SELECT_CHANNEL_FAMILIES`. Use
`select` as a statement. Using it as a value produces `E_SELECT_VALUE`.

The compiler uses the endpoint type's declaration to identify its family
and follows transparent aliases. An unrelated type with the same name is
ineligible. The element type `T` may remain a type parameter.
[Channel and select rules](../../spec/concurrency.md#channels-and-select)
