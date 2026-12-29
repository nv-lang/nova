# Machine: CarinaRepair

- machine: CarinaRepair
- revision: 1
- alula_version: 0.38
- language: en

## Tools

```
measure(key str) volatile -> int
input_text(key str) volatile -> str
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| action | str | "" | — |
| outcome | str | "" | — |
| code | int | -1 | — |
| fresh | int | -1 | — |
| occupied | int | -1 | — |
| verified | int | -1 | — |

## States

- Initial state: Inspect

### Inspect — operation

| Actions | To |
|---|---|
| action = input_text("action")<br>outcome = input_text("outcome")<br>code = measure("code")<br>fresh = measure("fresh")<br>occupied = measure("occupied")<br>verified = measure("verified") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| verified != 1 | | Blocked |
| action != "Build" | | Blocked |
| outcome != "BuildFailed" | | Blocked |
| code != 2 | | Blocked |
| fresh != 1 | | Blocked |
| occupied == 1 | | InspectNext |
| occupied == 0 | | Reserve |
| else | | Blocked |

### Blocked — end

### InspectNext — end

### Reserve — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Blocked | true | Response("Blocked") |
| InspectNext | true | Response("InspectNext") |
| Reserve | true | Response("Reserve") |
