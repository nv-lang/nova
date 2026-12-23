# Machine: CarinaBoot

- machine: CarinaBoot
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
| known | int | -1 | — |
| attached | int | -1 | — |
| reserved | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| known = measure("known")<br>attached = measure("attached")<br>reserved = measure("reserved") | Recover |

### Recover — fork

| Condition | Actions | To |
|---|---|---|
| !bit(known) | | Fault |
| !bit(attached) | | Fault |
| !bit(reserved) | | Fault |
| known == 0 && attached == 1 | | Fault |
| known == 0 && reserved == 1 | | Fault |
| reserved == 1 | | Blocked |
| attached == 1 | | Attach |
| else | | Fresh |

### Fault — end
- On entry: dispatch("Fault")

### Blocked — end
- On entry: dispatch("Blocked")

### Attach — end
- On entry: dispatch("Attach")

### Fresh — end
- On entry: dispatch("Fresh")

## Output

- Result: str

| end | when | response |
|---|---|---|
| Fault | true | Response("Fault") |
| Blocked | true | Response("Blocked") |
| Attach | true | Response("Attach") |
| Fresh | true | Response("Fresh") |
