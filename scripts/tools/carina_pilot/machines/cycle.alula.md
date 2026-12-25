# Machine: CarinaCycle

- machine: CarinaCycle
- revision: 10
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
task_count() volatile -> int
perform(stage str, slot int, attempt int, wave int) acting -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| expected | str | "" | — |
| actual | str | "" | — |
| notice | str | "" | — |
| total | int | 0 | — |
| slot | int | 1 | — |
| attempt | int | 1 | — |
| wave | int | 1 | — |
| cleanup | int | 0 | — |
| status | int | 0 | — |
| result_code | int | 2 | — |

## States

- Initial state: ReadPlan

### ReadPlan — operation

| Actions | To |
|---|---|
| total = task_count()<br>expected = input_text("expected")<br>actual = input_text("actual") | Validate |

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| expected != actual | notice = "Pilot: база серии и рабочая ревизия различаются. Задания не выданы." | RevisionMismatch |
| total < 1 | notice = "Программа ожидает от 1 до 25 задач." | InvalidPlan |
| total > 25 | notice = "Программа ожидает от 1 до 25 задач." | InvalidPlan |
| wave == 1 && actual != "" | status = perform("pin", slot, attempt, wave) | Pinned |
| else | status = perform("assign", slot, attempt, wave) | FanOut |

### Pinned — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось закрепить пример." | TransportFailure |
| else | status = perform("assign", slot, attempt, wave) | FanOut |

### FanOut — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось выдать задание исполнителю." | TransportFailure |
| slot < total && slot < 3 | slot = slot + 1<br>status = perform("assign", slot, attempt, wave) | FanOut |
| else | slot = 1<br>status = perform("collect", slot, attempt, wave) | Collected |

### Collected — fork

| Condition | Actions | To |
|---|---|---|
| status == 12 | notice = "Исполнитель вернул отчёт без изменений." | NoDelta |
| status == 11 | status = perform("confirm", slot, attempt, wave) | Confirmed |
| status == 13 | notice = "Проверка состава правок остановлена. Сверьте указанный файл со списком разрешённых путей. Изменения сохранены в копии исполнителя." | TransportFailure |
| status != 0 | notice = "Сбор результатов приостановлен. Pilot не смог подтвердить ответ автора. Перед ревью нужно сверить отчёт и изменения в рабочей копии. Партия пока не принята." | TransportFailure |
| else | status = perform("review", slot, attempt, wave) | Reviewed |

### Confirmed — fork

| Condition | Actions | To |
|---|---|---|
| status == 13 | notice = "Проверка состава правок остановлена. Сверьте указанный файл со списком разрешённых путей. Изменения сохранены в копии исполнителя." | TransportFailure |
| status != 0 | notice = "Не удалось сверить ответ автора с патчем." | TransportFailure |
| else | status = perform("review", slot, attempt, wave) | Reviewed |

### Reviewed — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | cleanup = perform("retire", slot, attempt, wave) | Retired |
| status == 10 | cleanup = perform("retire", slot, attempt, wave) | Retired |
| else | notice = "Не удалось проверить заключение рецензента." | TransportFailure |

### Retired — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 && attempt >= 3 | notice = "После трёх попыток рецензент не принял задачу."<br>result_code = 1 | ReviewExhausted |
| status == 10 | attempt = attempt + 1<br>status = perform("revise", slot, attempt, wave) | Returned |
| status != 0 | notice = "Не удалось завершить обработку ревью." | TransportFailure |
| slot + 3 <= total | status = perform("assign", slot + 3, 1, wave) | Refilled |
| slot < total | slot = slot + 1<br>attempt = 1<br>status = perform("collect", slot, attempt, wave) | Collected |
| else | status = perform("prepare", 0, 0, wave) | Prepared |

### Refilled — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось выдать задание исполнителю." | TransportFailure |
| else | slot = slot + 1<br>attempt = 1<br>status = perform("collect", slot, attempt, wave) | Collected |

### Returned — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось вернуть задание на доработку." | TransportFailure |
| else | status = perform("collect", slot, attempt, wave) | Collected |

### Prepared — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось подготовить копию для объединения." | TransportFailure |
| else | slot = 1<br>status = perform("apply", slot, 0, wave) | Applied |

### Applied — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 | | ReturnBatch |
| status != 0 | notice = "Не удалось применить одобренную правку." | TransportFailure |
| slot < total | slot = slot + 1<br>status = perform("apply", slot, 0, wave) | Applied |
| else | status = perform("seal", 0, 0, wave) | Merged |

### Merged — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось проверить объединённый патч." | TransportFailure |
| else | status = perform("accept", 0, 0, wave) | Verified |

### Verified — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 | | ReturnBatch |
| status != 0 | notice = "Общая проверка не прошла. Партия не принята. Подробности в файле feedback текущей волны." | TransportFailure |
| else | notice = "Общая проверка пройдена. Осталась личная приёмка интегратора."<br>result_code = 0 | ReadyForIntegrator |

### ReturnBatch — fork

| Condition | Actions | To |
|---|---|---|
| wave >= 2 | notice = "Обе попытки объединения партии исчерпаны."<br>result_code = 1 | BatchExhausted |
| else | wave = wave + 1<br>slot = 1<br>attempt = 1 | Validate |

### RevisionMismatch — end

### InvalidPlan — end

### NoDelta — end

### TransportFailure — end

### ReviewExhausted — end

### BatchExhausted — end

### ReadyForIntegrator — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| RevisionMismatch | true | Response("RevisionMismatch") |
| InvalidPlan | true | Response("InvalidPlan") |
| NoDelta | true | Response("NoDelta") |
| TransportFailure | true | Response("TransportFailure") |
| ReviewExhausted | true | Response("ReviewExhausted") |
| BatchExhausted | true | Response("BatchExhausted") |
| ReadyForIntegrator | true | Response("ReadyForIntegrator") |
