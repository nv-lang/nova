# Machine: CarinaSeries

- machine: CarinaSeries
- revision: 2
- alula_version: 0.35
- language: en

## Tools

```
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
bit(n int) -> bool => n == 0 || n == 1
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| initial | int | -1 | — |
| idle | int | -1 | — |
| failed | int | -1 | — |
| stop | int | -1 | — |
| once | int | -1 | — |
| observed | int | -1 | — |
| ready | int | -1 | — |
| advanced | int | -1 | — |
| ancestor | int | -1 | — |
| covered | int | -1 | — |
| receipt | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| initial = measure("initial")<br>idle = measure("idle")<br>failed = measure("failed")<br>stop = measure("stop")<br>once = measure("once")<br>observed = measure("observed")<br>ready = measure("ready")<br>advanced = measure("advanced")<br>ancestor = measure("ancestor")<br>covered = measure("covered")<br>receipt = measure("receipt") | Lifecycle |

### Lifecycle — fork

| Condition | Actions | To |
|---|---|---|
| stop == 1 | | Stop |
| !bit(initial) \|\| !bit(idle) \|\| !bit(failed) \|\| !bit(stop) \|\| !bit(once) \|\| !bit(observed) \|\| !bit(ready) \|\| !bit(advanced) \|\| !bit(ancestor) \|\| !bit(covered) \|\| !bit(receipt) | | Fault |
| failed == 1 | | Fault |
| initial == 1 && idle == 0 | | Busy |
| initial == 1 | | Start |
| idle == 0 \|\| observed == 0 | | Wait |
| once == 1 | | Finish |
| else | | Acceptance |

### Acceptance — fork

| Condition | Actions | To |
|---|---|---|
| ready == 0 | | Wait |
| receipt == 0 | | Wait |
| advanced == 0 | | Wait |
| ancestor == 0 | | Wait |
| covered == 0 | | Wait |
| else | | Next |

### Stop — end
- On entry: dispatch("Stop")

### Fault — end
- On entry: dispatch("Fault")

### Busy — end
- On entry: dispatch("Busy")

### Start — end
- On entry: dispatch("Start")

### Wait — end
- On entry: dispatch("Wait")

### Finish — end
- On entry: dispatch("Finish")

### Next — end
- On entry: dispatch("Next")

## Output

- Result: str

| end | when | response |
|---|---|---|
| Stop | true | Response("Stop") |
| Fault | true | Response("Fault") |
| Busy | true | Response("Busy") |
| Start | true | Response("Start") |
| Wait | true | Response("Wait") |
| Finish | true | Response("Finish") |
| Next | true | Response("Next") |
