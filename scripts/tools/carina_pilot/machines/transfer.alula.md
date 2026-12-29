# Machine: CarinaTransfer

- machine: CarinaTransfer
- revision: 1
- alula_version: 0.38
- language: en

## Tools

```
measure(key str) volatile -> int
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
| bound | int | -1 | — |
| frozen | int | -1 | — |
| pending | int | -1 | — |
| reserved | int | -1 | — |
| idle | int | -1 | — |
| compatible | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| bound = measure("bound")<br>frozen = measure("frozen")<br>pending = measure("pending")<br>reserved = measure("reserved")<br>idle = measure("idle")<br>compatible = measure("compatible") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| !bit(bound) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(frozen) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(pending) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(reserved) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(idle) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| !bit(compatible) | result_code = 2<br>notice = "Pilot: повреждена запись серии" | Fault |
| bound == 1 && frozen == 1 && pending == 1 && reserved == 0 && idle == 1 && compatible == 1 | | Transfer |
| else | result_code = 1<br>notice = "Pilot: перенос не разрешён условиями серии" | Hold |

### Fault — end

### Hold — end

### Transfer — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Fault | true | Response("Fault") |
| Hold | true | Response("Hold") |
| Transfer | true | Response("Transfer") |
