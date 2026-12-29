# Machine: CarinaEvidence

- machine: CarinaEvidence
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
| emitted | int | -1 | — |
| external | int | -1 | — |
| valid | int | -1 | — |
| measured | int | -1 | — |
| row | int | -1 | — |
| sha | int | -1 | — |
| current_c | int | -1 | — |
| current_reject | int | -1 | — |
| c_file | int | -1 | — |
| c_header | int | -1 | — |
| claim | int | -1 | — |
| claim_key | int | -1 | — |
| claim_digest | int | -1 | — |
| claim_reason | int | -1 | — |
| log_present | int | -1 | — |
| log_import | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| measured = measure("measured")<br>row = measure("row")<br>sha = measure("sha")<br>current_c = measure("current_c")<br>current_reject = measure("current_reject")<br>c_file = measure("c_file")<br>c_header = measure("c_header")<br>claim = measure("claim")<br>claim_key = measure("claim_key")<br>claim_digest = measure("claim_digest")<br>claim_reason = measure("claim_reason")<br>log_present = measure("log_present")<br>log_import = measure("log_import") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| !bit(measured) \|\| !bit(row) \|\| !bit(sha) \|\| !bit(current_c) \|\| !bit(current_reject) \|\| !bit(c_file) \|\| !bit(c_header) | emitted = 0<br>external = 0<br>valid = 0 | Fault |
| !bit(claim) \|\| !bit(claim_key) \|\| !bit(claim_digest) \|\| !bit(claim_reason) \|\| !bit(log_present) \|\| !bit(log_import) | emitted = 0<br>external = 0<br>valid = 0 | Fault |
| measured == 0 | emitted = 0<br>external = 0<br>valid = 1 | Hold |
| row != 1 \|\| sha != 1 | emitted = 0<br>external = 0<br>valid = 0 | Fault |
| current_c == 1 && current_reject == 1 | emitted = 0<br>external = 0<br>valid = 0 | Fault |
| current_c == 1 && claim == 0 && c_file == 1 && c_header == 1 | emitted = 1<br>external = 0<br>valid = 1 | Emitted |
| current_c == 1 | emitted = 0<br>external = 0<br>valid = 0 | Fault |
| current_reject == 1 && claim == 1 && claim_key == 1 && claim_digest == 1 && claim_reason == 1 && log_import == 1 | emitted = 0<br>external = 1<br>valid = 1 | External |
| current_reject == 1 && claim == 0 && log_present == 1 | emitted = 0<br>external = 0<br>valid = 1 | Hold |
| else | emitted = 0<br>external = 0<br>valid = 0 | Fault |

### Emitted — end

### External — end

### Hold — end

### Fault — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Emitted | true | Response("Emitted") |
| External | true | Response("External") |
| Hold | true | Response("Hold") |
| Fault | true | Response("Fault") |
