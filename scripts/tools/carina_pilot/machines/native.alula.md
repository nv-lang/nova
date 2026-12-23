# Machine: CarinaNative

- machine: CarinaNative
- revision: 1
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
measure(key str) volatile -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| object_ok | int | -1 | — |
| link_ok | int | -1 | — |
| entry | int | -1 | — |
| status | int | -1 | — |
| diagnosis | str | "" | — |
| expected | str | "" | — |
| actual | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| object_ok = measure("object_ok")<br>link_ok = measure("link_ok")<br>entry = measure("entry")<br>status = measure("exit")<br>diagnosis = input_text("link_error")<br>expected = input_text("expected_panic")<br>actual = input_text("stderr") | Validate |

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| entry != 0 && entry != 1 | | Invalid |
| link_ok != 1 && (status != -1 \|\| actual != "") | | Invalid |
| link_ok != 0 && diagnosis != "" | | Invalid |
| object_ok == 0 && link_ok == -1 | | CompileFailure |
| object_ok != 1 | | Invalid |
| link_ok == 0 && entry == 0 && diagnosis == "missing_main" && expected == "" | result_code = 0 | NeedsDriver |
| link_ok == 0 | | LinkFailure |
| link_ok != 1 \|\| status < 0 \|\| status > 255 | | Invalid |
| status == 101 && expected != "" && actual == expected | result_code = 0 | ExpectedPanic |
| status == 0 && expected == "" && actual == "" | result_code = 0 | ExitedZero |
| else | | RunFailure |

### Invalid — end

### CompileFailure — end

### NeedsDriver — end

### LinkFailure — end

### ExpectedPanic — end

### ExitedZero — end

### RunFailure — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Invalid | true | Response("Invalid") |
| CompileFailure | true | Response("CompileFailure") |
| NeedsDriver | true | Response("NeedsDriver") |
| LinkFailure | true | Response("LinkFailure") |
| ExpectedPanic | true | Response("ExpectedPanic") |
| ExitedZero | true | Response("ExitedZero") |
| RunFailure | true | Response("RunFailure") |
