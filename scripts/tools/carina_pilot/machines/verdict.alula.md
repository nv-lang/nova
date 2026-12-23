# Machine: CarinaVerdict

- machine: CarinaVerdict
- revision: 1
- alula_version: 0.35
- language: en

## Tools

```
digest() volatile -> str
report_lines() volatile -> []str
final_line() volatile -> str
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| hash | str | "" | — |
| lines | []str | [] | — |
| closing | str | "" | — |
| result_code | int | 0 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| hash = digest()<br>lines = report_lines()<br>closing = final_line() | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| length(lines.filter{\|line\| line == concat("REVISE ", hash)}) > 0 | | Revise |
| closing == concat("APPROVE ", hash) | | Approve |
| else | result_code = 2 | Block |

### Approve — end

### Revise — end

### Block — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Approve | true | Response("Approve") |
| Revise | true | Response("Revise") |
| Block | true | Response("Block") |
