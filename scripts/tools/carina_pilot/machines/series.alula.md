# Machine: CarinaSeries

- machine: CarinaSeries
- revision: 1
- alula_version: 0.34
- language: en

## Tools

```
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
fn bit(n int) -> bool => n == 0 || n == 1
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
| accepted | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| initial = measure("initial")<br>idle = measure("idle")<br>failed = measure("failed")<br>stop = measure("stop")<br>once = measure("once")<br>observed = measure("observed")<br>ready = measure("ready")<br>accepted = measure("accepted") | Lifecycle |

### Lifecycle — fork

| Condition | Actions | To |
|---|---|---|
| stop == 1 | | Stop |
| !bit(initial) \|\| !bit(idle) \|\| !bit(failed) \|\| !bit(stop) \|\| !bit(once) \|\| !bit(observed) \|\| !bit(ready) \|\| !bit(accepted) | | Fault |
| failed == 1 | | Fault |
| initial == 1 && idle == 0 | | Busy |
| initial == 1 | | Start |
| idle == 0 \|\| observed == 0 | | Wait |
| once == 1 | | Finish |
| ready == 1 && accepted == 1 | | Next |
| else | | Wait |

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
