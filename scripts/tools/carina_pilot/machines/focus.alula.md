# Machine: CarinaFocus

- machine: CarinaFocus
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
| pinned | int | -1 | — |
| emitted | int | -1 | — |
| external | int | -1 | — |
| valid | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| pinned = measure("pinned")<br>emitted = measure("emitted")<br>external = measure("external")<br>valid = measure("valid") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| valid != 1 | | Fault |
| !bit(pinned) | | Fault |
| !bit(emitted) | | Fault |
| !bit(external) | | Fault |
| emitted == 1 && external == 1 | | Fault |
| pinned == 0 && emitted == 1 | | Fault |
| pinned == 0 && external == 1 | | Fault |
| pinned == 0 | | Choose |
| emitted == 1 | | Completed |
| external == 1 | | Deferred |
| else | | Keep |

### Choose — end
- On entry: dispatch("Choose")

### Keep — end
- On entry: dispatch("Keep")

### Completed — end
- On entry: dispatch("Completed")

### Deferred — end
- On entry: dispatch("Deferred")

### Fault — end
- On entry: dispatch("Fault")

## Output

- Result: str

| end | when | response |
|---|---|---|
| Choose | true | Response("Choose") |
| Keep | true | Response("Keep") |
| Completed | true | Response("Completed") |
| Deferred | true | Response("Deferred") |
| Fault | true | Response("Fault") |
