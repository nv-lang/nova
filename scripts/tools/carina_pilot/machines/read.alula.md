# Machine: CarinaRead

- machine: CarinaRead
- revision: 1
- alula_version: 0.35
- language: en

## Tools

```
measure(key str) volatile -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| transient | int | -1 | — |
| retries | int | -1 | — |
| delay | int | 0 | — |

## States

- Initial state: ReadFailure

### ReadFailure — operation

| Actions | To |
|---|---|
| transient = measure("transient")<br>retries = measure("retries") | Backoff |

### Backoff — fork

| Condition | Actions | To |
|---|---|---|
| transient != 1 | | Failed |
| retries < 0 | | Failed |
| retries >= 6 | | Failed |
| retries == 0 | delay = 1 | Retry |
| retries == 1 | delay = 2 | Retry |
| retries == 2 | delay = 4 | Retry |
| retries == 3 | delay = 8 | Retry |
| retries == 4 | delay = 16 | Retry |
| else | delay = 30 | Retry |

### Retry — end

### Failed — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Retry | true | Response("Retry") |
| Failed | true | Response("Failed") |
