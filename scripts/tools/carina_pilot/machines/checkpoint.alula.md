# Machine: CarinaCheckpoint

- machine: CarinaCheckpoint
- revision: 1
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
git_step(id str) acting -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| notice | str | "" | — |
| mode | str | "" | — |
| status | int | -1 | — |
| result_code | int | 1 | — |

## States

- Initial state: Inspect

### Inspect — operation

| Actions | To |
|---|---|
| mode = input_text("mode")<br>status = git_step("verify") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверьте режим, рабочую ветку и исходный SHA. Изменения не отправлены." | Refused |
| mode == "retry" | | Send |
| mode == "local" \|\| mode == "save" | status = git_step("commit") | Recorded |
| else | notice = "Проверьте режим, рабочую ветку и исходный SHA. Изменения не отправлены." | Refused |

### Recorded — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Коммит не подтверждён. Перед повтором сверьте журнал Git." | InspectHistory |
| mode == "local" | result_code = 0<br>notice = "Коммит сохранён локально." | Saved |
| else | | Send |

### Send — operation

| Actions | To |
|---|---|
| status = git_step("push") | Delivery |

### Delivery — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | result_code = 0<br>notice = "Проверенный коммит отправлен в рабочую ветку origin." | Pushed |
| status == 258 | result_code = 0<br>notice = "Коммит сохранён локально. Отправка отложена, origin не настроен." | NoOrigin |
| else | notice = "Отправка не подтверждена. Сверьте удалённую ветку перед повтором." | CheckRemote |

### Refused — end

### InspectHistory — end

### Saved — end

### CheckRemote — end

### NoOrigin — end

### Pushed — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Refused | true | Response("Refused") |
| InspectHistory | true | Response("InspectHistory") |
| Saved | true | Response("Saved") |
| CheckRemote | true | Response("CheckRemote") |
| Pushed | true | Response("Pushed") |
| NoOrigin | true | Response("NoOrigin") |
