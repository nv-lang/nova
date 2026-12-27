# Machine: CarinaArchitecture

- machine: CarinaArchitecture
- revision: 1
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
| wave | int | 1 | — |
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
| total != 1 \|\| expected == "" | notice = "Не удалось проверить план ревью." | InvalidPlan |
| expected != actual | notice = "База измерения изменилась." | RevisionMismatch |
| else | status = perform("freeze", 1, 1, wave, "", "") | Frozen |

### Frozen — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе freeze." | ReviewBlocked |
| else | status = perform("check", 1, 1, wave, "", "") | Checked |

### Checked — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе check." | ReviewBlocked |
| else | status = perform("review", 1, 1, wave, "gpt-6.3-astra", "high") | Reviewed |

### Reviewed — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 | status = perform("retire", 1, 1, wave, "", "") | Refused |
| status != 0 | notice = "Проверка остановлена на этапе review." | ReviewBlocked |
| else | status = perform("retire", 1, 1, wave, "", "") | Retired |

### Retired — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе retire." | ReviewBlocked |
| else | status = perform("prepare", 1, 1, wave, "", "") | Prepared |

### Prepared — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе prepare." | ReviewBlocked |
| else | status = perform("apply", 1, 1, wave, "", "") | Applied |

### Applied — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе apply." | ReviewBlocked |
| else | status = perform("seal", 1, 1, wave, "", "") | Sealed |

### Sealed — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе seal." | ReviewBlocked |
| else | status = perform("accept", 1, 1, wave, "", "") | Accepted |

### Accepted — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе accept." | ReviewBlocked |
| else | result_code = 0 | ReadyForIntegrator |

### InvalidPlan — end

### RevisionMismatch — end

### ReviewBlocked — end

### Refused — end

### ReadyForIntegrator — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| InvalidPlan | true | Response("InvalidPlan") |
| RevisionMismatch | true | Response("RevisionMismatch") |
| ReviewBlocked | true | Response("ReviewBlocked") |
| Refused | true | Response("Refused") |
| ReadyForIntegrator | true | Response("ReadyForIntegrator") |
