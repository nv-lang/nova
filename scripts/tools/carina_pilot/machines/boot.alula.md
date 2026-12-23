# Machine: CarinaBoot

- machine: CarinaBoot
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
| result_code | int | 0 | — |
| notice | str | "" | — |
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
| !bit(known) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(attached) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(reserved) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| known == 0 && attached == 1 | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| known == 0 && reserved == 1 | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| reserved == 1 | result_code = 1<br>notice = "Pilot: результат отправки неизвестен. Повтора не будет." | Blocked |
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
