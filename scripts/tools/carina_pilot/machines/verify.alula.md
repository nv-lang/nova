# Machine: CarinaVerify

- machine: CarinaVerify
- revision: 3
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
task_count() volatile -> int
cursor(key str) volatile -> int
perform(stage str, slot int, attempt int, wave int, model str, effort str) acting -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| notice | str | "" | — |
| expected | str | "" | — |
| actual | str | "" | — |
| total | int | -1 | — |
| status | int | -1 | — |
| result_code | int | 2 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| total = task_count()<br>expected = input_text("expected")<br>actual = input_text("actual") | Validate |

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| total != 0 \|\| expected == "" | notice = "Не удалось проверить план измерения." | InvalidPlan |
| expected != actual | notice = "База измерения изменилась." | RevisionMismatch |
| else | status = perform("verify", 0, 0, 1, "", "") | Check |

### Check — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | notice = "Замер подтверждён без выдачи новых задач."<br>result_code = 0 | MeasurementVerified |
| else | notice = "Проверка результатов не прошла." | VerificationFailed |

### InvalidPlan — end

### RevisionMismatch — end

### VerificationFailed — end

### MeasurementVerified — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| InvalidPlan | true | Response("InvalidPlan") |
| RevisionMismatch | true | Response("RevisionMismatch") |
| VerificationFailed | true | Response("VerificationFailed") |
| MeasurementVerified | true | Response("MeasurementVerified") |
