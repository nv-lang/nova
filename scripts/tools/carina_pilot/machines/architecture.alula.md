# Machine: CarinaArchitecture

- machine: CarinaArchitecture
- revision: 7
- alula_version: 0.38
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
| attempt | int | 1 | — |
| recovered | int | 0 | — |
| receipt | int | 0 | — |
| research | int | 0 | — |
| wave | int | 1 | — |
| total | int | -1 | — |
| status | int | -1 | — |
| result_code | int | 2 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| receipt = cursor("receipt")<br>recovered = cursor("failed_check")<br>total = task_count()<br>expected = input_text("expected")<br>actual = input_text("actual") | Validate |

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| total != 1 \|\| expected == "" | notice = "Не удалось проверить план ревью." | InvalidPlan |
| expected != actual | notice = "База измерения изменилась." | RevisionMismatch |
| receipt >= 2 && receipt <= 6 | attempt = receipt<br>status = perform("confirm", 1, receipt, wave, "gpt-6.3-astra", "low") | RepairVerified |
| recovered == 2 | attempt = 2<br>status = 10 | Checked |
| recovered == 3 | attempt = 2<br>status = 16 | ScopeResult |
| recovered >= 4 && recovered <= 6 | attempt = recovered - 1<br>status = perform("analyze", 1, recovered, wave, "gpt-6.3-astra", "low") | Diagnosed |
| else | status = perform("freeze", 1, attempt, wave, "", "") | Frozen |

### Frozen — fork

| Condition | Actions | To |
|---|---|---|
| status == 18 | status = perform("analyze", 1, 2, wave, "gpt-6.3-astra", "high") | Diagnosed |
| status != 0 | notice = "Проверка остановлена на этапе freeze." | ReviewBlocked |
| else | status = perform("check", 1, attempt, wave, "", "") | Checked |

### Checked — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 && attempt == 1 | status = perform("analyze", 1, 2, wave, "gpt-6.3-astra", "low") | Diagnosed |
| status == 10 | status = perform("retire", 1, attempt, wave, "", "") | FailedCheck |
| status != 0 | notice = "Проверка остановлена на этапе check." | ReviewBlocked |
| else | status = perform("review", 1, attempt, wave, "gpt-6.3-astra", "high") | Reviewed |

### FailedCheck — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не подтверждено завершение проверки. Сборка закрыта." | ReviewBlocked |
| attempt >= 6 | research = 1<br>notice = "Шесть попыток исчерпаны. Передаю результаты на архитектурный разбор." | ReviewBlocked |
| else | status = perform("compare", 1, attempt + 1, wave, "", "") | CompareCheck |

### CompareCheck — fork

| Condition | Actions | To |
|---|---|---|
| status == 17 | status = perform("analyze", 1, attempt + 1, wave, "gpt-6.3-astra", "low") | Diagnosed |
| status == 10 | research = 1<br>notice = "Повтор причины. Требуется другая стратегия." | ReviewBlocked |
| else | notice = "Не удалось сверить причины возврата." | ReviewBlocked |

### Reviewed — fork

| Condition | Actions | To |
|---|---|---|
| status == 14 | status = perform("scope", 1, attempt, wave, "", "") | ScopeResult |
| status == 10 | status = perform("retire", 1, attempt, wave, "", "") | Rejected |
| status != 0 | notice = "Проверка остановлена на этапе review." | ReviewBlocked |
| else | status = perform("retire", 1, attempt, wave, "", "") | Retired |

### ScopeResult — fork

| Condition | Actions | To |
|---|---|---|
| status == 16 && attempt < 6 | status = perform("analyze", 1, attempt + 1, wave, "gpt-6.3-astra", "low") | Diagnosed |
| status == 16 | status = perform("handoff", 1, attempt, wave, "", "") | Deferred |
| status == 15 && attempt < 6 | status = perform("grant", 1, attempt, wave, "", "") | Granted |
| status == 15 | status = perform("handoff", 1, attempt, wave, "", "") | Deferred |
| else | | Deferred |

### Granted — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | status = perform("analyze", 1, attempt + 1, wave, "gpt-6.3-astra", "low") | Diagnosed |
| else | notice = "Не удалось закрепить дополнительные пути." | ReviewBlocked |

### Rejected — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось завершить ревью. Проверьте retire.log." | ReviewBlocked |
| attempt == 1 | status = perform("analyze", 1, 2, wave, "gpt-6.3-astra", "low") | Diagnosed |
| attempt < 6 | status = perform("compare", 1, attempt + 1, wave, "", "") | CompareReview |
| else | research = 1<br>status = perform("handoff", 1, attempt, wave, "", "") | Deferred |

### CompareReview — fork

| Condition | Actions | To |
|---|---|---|
| status == 17 | status = perform("analyze", 1, attempt + 1, wave, "gpt-6.3-astra", "low") | Diagnosed |
| status == 10 | research = 1<br>status = perform("handoff", 1, attempt, wave, "", "") | Deferred |
| else | notice = "Не удалось сверить причины возврата." | ReviewBlocked |

### Diagnosed — fork

| Condition | Actions | To |
|---|---|---|
| status == 14 | status = perform("handoff", 1, attempt, wave, "", "") | Deferred |
| status != 0 | notice = "Не подтверждён разбор отказа. Сборка закрыта." | ReviewBlocked |
| else | attempt += 1<br>status = perform("revise", 1, attempt, wave, "gpt-6.3-astra", "low") | RepairIssued |

### RepairIssued — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не подтверждена выдача доработки." | ReviewBlocked |
| else | status = perform("collect", 1, attempt, wave, "gpt-6.3-astra", "low") | RepairReceived |

### RepairReceived — fork

| Condition | Actions | To |
|---|---|---|
| status == 11 | status = perform("confirm", 1, attempt, wave, "gpt-6.3-astra", "low") | RepairVerified |
| else | | RepairVerified |

### RepairVerified — fork

| Condition | Actions | To |
|---|---|---|
| status == 14 | status = perform("scope", 1, attempt, wave, "", "") | ScopeResult |
| status != 0 | notice = "Не подтверждена исправленная дельта." | ReviewBlocked |
| else | status = perform("check", 1, attempt, wave, "", "") | Checked |

### Deferred — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось сохранить задачу координатора. Сборка закрыта." | ReviewBlocked |
| else | notice = "Замечания переданы координатору. Нужна исправленная дельта и новое независимое ревью. Сборка закрыта." | Refused |

### Retired — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе retire." | ReviewBlocked |
| else | status = perform("prepare", 1, attempt, wave, "", "") | Prepared |

### Prepared — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе prepare." | ReviewBlocked |
| else | status = perform("apply", 1, attempt, wave, "", "") | Applied |

### Applied — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе apply." | ReviewBlocked |
| else | status = perform("seal", 1, attempt, wave, "", "") | Sealed |

### Sealed — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка остановлена на этапе seal." | ReviewBlocked |
| else | status = perform("accept", 1, attempt, wave, "", "") | Accepted |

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
