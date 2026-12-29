# Machine: CarinaCycle

- machine: CarinaCycle
- revision: 18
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
| expected | str | "" | — |
| actual | str | "" | — |
| notice | str | "" | — |
| deferred | int | 0 | — |
| total | int | 0 | — |
| slot | int | 1 | — |
| attempt | int | 1 | — |
| wave | int | 1 | — |
| sol | str | "gpt-6.2-sol" | — |
| astra | str | "gpt-6.3-astra" | — |
| author_model | str | "" | — |
| cleanup | int | 0 | — |
| status | int | 0 | — |
| result_code | int | 2 | — |

## States

- Initial state: ReadPlan

### ReadPlan — operation

| Actions | To |
|---|---|
| deferred = cursor("deferred")<br>slot = cursor("slot")<br>wave = cursor("wave")<br>author_model = sol<br>total = task_count()<br>expected = input_text("expected")<br>actual = input_text("actual") | Validate |

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| expected != actual | notice = "Pilot: база серии и рабочая ревизия различаются. Задания не выданы." | RevisionMismatch |
| total < 1 | notice = "Программа ожидает от 1 до 25 задач." | InvalidPlan |
| total > 25 | notice = "Программа ожидает от 1 до 25 задач." | InvalidPlan |
| slot > 0 | status = perform("collect", slot, attempt, wave, author_model, "low") | Collected |
| else | slot = 1<br>wave = 1 | Dispatch |

### Dispatch — fork

| Condition | Actions | To |
|---|---|---|
| wave == 1 && actual != "" | status = perform("pin", slot, attempt, wave, "", "") | Pinned |
| else | status = perform("assign", slot, attempt, wave, sol, "low") | FanOut |

### Pinned — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось закрепить пример." | TransportFailure |
| else | status = perform("assign", slot, attempt, wave, sol, "low") | FanOut |

### FanOut — fork

| Condition | Actions | To |
|---|---|---|
| status == 21 && total == 1 && wave == 1 | attempt = 2 | BeforeRevision |
| status == 22 && total == 1 && wave == 1 | attempt = 3 | BeforeRevision |
| status == 23 && total == 1 && wave == 1 | attempt = 4 | BeforeRevision |
| status == 24 && total == 1 && wave == 1 | attempt = 5 | BeforeRevision |
| status == 25 && total == 1 && wave == 1 | attempt = 6 | BeforeRevision |
| status != 0 | notice = "Не удалось выдать задание исполнителю." | TransportFailure |
| slot < total && slot < 3 | slot = slot + 1<br>status = perform("assign", slot, attempt, wave, sol, "low") | FanOut |
| else | slot = 1<br>status = perform("collect", slot, attempt, wave, author_model, "low") | Collected |

### Collected — fork

| Condition | Actions | To |
|---|---|---|
| status == 14 | status = perform("scope", slot, attempt, wave, "", "") | ScopeResult |
| status == 12 | notice = "Исполнитель вернул отчёт без изменений." | NoDelta |
| status == 11 | status = perform("confirm", slot, attempt, wave, author_model, "low") | Confirmed |
| status == 13 | notice = "Проверка состава правок остановлена. Сверьте указанный файл со списком разрешённых путей. Изменения сохранены в копии исполнителя." | TransportFailure |
| status != 0 | notice = "Сбор результатов приостановлен. Pilot не смог подтвердить ответ автора. Перед ревью нужно сверить отчёт и изменения в рабочей копии. Партия пока не принята." | TransportFailure |
| else | status = perform("check", slot, attempt, wave, "", "") | Checked |

### Confirmed — fork

| Condition | Actions | To |
|---|---|---|
| status == 14 | status = perform("scope", slot, attempt, wave, "", "") | ScopeResult |
| status == 13 | notice = "Проверка состава правок остановлена. Сверьте указанный файл со списком разрешённых путей. Изменения сохранены в копии исполнителя." | TransportFailure |
| status != 0 | notice = "Не удалось сверить ответ автора с патчем." | TransportFailure |
| else | status = perform("check", slot, attempt, wave, "", "") | Checked |

### Checked — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | | SelectReviewer |
| status == 10 | cleanup = perform("retire", slot, attempt, wave, "", "") | Retired |
| else | notice = "Ошибка запуска целевой проверки. Сверьте журнал check.log." | TransportFailure |

### SelectReviewer — fork

| Condition | Actions | To |
|---|---|---|
| attempt >= 4 | status = perform("review", slot, attempt, wave, astra, "high") | Reviewed |
| attempt >= 2 | status = perform("review", slot, attempt, wave, astra, "low") | Reviewed |
| else | status = perform("review", slot, attempt, wave, sol, "low") | Reviewed |

### Reviewed — fork

| Condition | Actions | To |
|---|---|---|
| status == 14 | status = perform("scope", slot, attempt, wave, "", "") | ScopeResult |
| status == 0 | cleanup = perform("retire", slot, attempt, wave, "", "") | Retired |
| status == 10 | cleanup = perform("retire", slot, attempt, wave, "", "") | Retired |
| else | notice = "Не удалось проверить заключение рецензента." | TransportFailure |

### Retired — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 && attempt >= 6 | status = perform("handoff", slot, attempt, wave, "", "") | Deferred |
| status == 10 | attempt += 1 | BeforeRevision |
| status != 0 | notice = "Не удалось завершить обработку ревью." | TransportFailure |
| else | | Advance |

### ScopeResult — fork

| Condition | Actions | To |
|---|---|---|
| status == 16 && attempt < 6 | attempt += 1<br>status = perform("analyze", slot, attempt, wave, astra, "low") | Analyzed |
| status == 16 | status = perform("handoff", slot, attempt, wave, "", "") | Deferred |
| status == 15 && attempt < 6 | status = perform("grant", slot, attempt, wave, "", "") | Granted |
| status == 15 | status = perform("handoff", slot, attempt, wave, "", "") | Deferred |
| else | | Deferred |

### Granted — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | attempt += 1 | BeforeRevision |
| else | notice = "Не удалось закрепить дополнительные пути." | TransportFailure |

### Deferred — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось сохранить материалы разбора." | TransportFailure |
| else | deferred += 1 | Advance |

### Advance — fork

| Condition | Actions | To |
|---|---|---|
| slot + 3 <= total | status = perform("assign", slot + 3, 1, wave, sol, "low") | Refilled |
| slot < total | slot = slot + 1 | ContinueCycle |
| deferred > 0 | notice = "Независимые задачи обработаны. Координатор продолжает по очереди архитектурного разбора на том же SHA. Сборка закрыта."<br>result_code = 1 | Replan |
| else | status = perform("prepare", 0, 0, wave, "", "") | Prepared |

### Refilled — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось выдать задание исполнителю." | TransportFailure |
| else | slot = slot + 1 | ContinueCycle |

### BeforeRevision — fork

| Condition | Actions | To |
|---|---|---|
| attempt == 3 \|\| attempt == 4 | status = perform("compare", slot, attempt, wave, "", "") | Compared |
| attempt == 5 | status = perform("analyze", slot, attempt, wave, astra, "low") | Analyzed |
| else | | SelectAuthor |

### Compared — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | | SelectAuthor |
| status == 10 | status = perform("analyze", slot, attempt, wave, astra, "low") | Analyzed |
| else | notice = "Не удалось сопоставить причины возвратов." | TransportFailure |

### Analyzed — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | | SelectAuthor |
| status == 14 | status = perform("handoff", slot, attempt - 1, wave, "", "") | Deferred |
| else | notice = "Не удалось подтвердить архитектурный разбор." | TransportFailure |

### SelectAuthor — fork

| Condition | Actions | To |
|---|---|---|
| attempt >= 3 | author_model = astra<br>status = perform("revise", slot, attempt, wave, author_model, "low") | Returned |
| else | author_model = sol<br>status = perform("revise", slot, attempt, wave, author_model, "low") | Returned |

### Returned — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось вернуть задание на доработку." | TransportFailure |
| else | status = perform("collect", slot, attempt, wave, author_model, "low") | Collected |

### Prepared — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось подготовить копию для объединения." | TransportFailure |
| else | slot = 1<br>status = perform("apply", slot, 0, wave, "", "") | Applied |

### Applied — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 | | ReturnBatch |
| status != 0 | notice = "Не удалось применить одобренную правку." | TransportFailure |
| slot < total | slot = slot + 1<br>status = perform("apply", slot, 0, wave, "", "") | Applied |
| else | status = perform("seal", 0, 0, wave, "", "") | Merged |

### Merged — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось проверить объединённый патч." | TransportFailure |
| else | status = perform("accept", 0, 0, wave, "", "") | Verified |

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
| else | wave = wave + 1<br>slot = 1<br>attempt = 1<br>author_model = sol | Dispatch |

### ContinueCycle — end

### RevisionMismatch — end

### InvalidPlan — end

### Replan — end

### NoDelta — end

### TransportFailure — end

### BatchExhausted — end

### ReadyForIntegrator — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| ContinueCycle | true | Response("ContinueCycle") |
| RevisionMismatch | true | Response("RevisionMismatch") |
| InvalidPlan | true | Response("InvalidPlan") |
| Replan | true | Response("Replan") |
| NoDelta | true | Response("NoDelta") |
| TransportFailure | true | Response("TransportFailure") |
| BatchExhausted | true | Response("BatchExhausted") |
| ReadyForIntegrator | true | Response("ReadyForIntegrator") |
