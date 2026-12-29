# Machine: CarinaSelfhost

- machine: CarinaSelfhost
- revision: 1
- alula_version: 0.38
- language: en

## Tools

```
input_text(key str) volatile -> str
measure(key str) volatile -> int
build_step(id str) acting -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| notice | str | "" | — |
| action | str | "" | — |
| decision | str | "" | — |
| candidate | str | "" | — |
| reviewed | str | "" | — |
| tree | str | "" | — |
| inputs | str | "" | — |
| digest | str | "" | — |
| complete | int | -1 | — |
| status | int | -1 | — |
| generation | int | -1 | — |
| result_code | int | 2 | — |

## States

- Initial state: Collect

### Collect — operation

| Actions | To |
|---|---|
| action = input_text("action")<br>decision = input_text("decision")<br>candidate = input_text("candidate")<br>reviewed = input_text("reviewed")<br>tree = input_text("tree")<br>inputs = input_text("inputs")<br>digest = input_text("digest")<br>complete = measure("complete") | Admit |

### Admit — fork

| Condition | Actions | To |
|---|---|---|
| action != "Build" \|\| decision != "ReadyForIntegrator" \|\| complete != 1 | notice = "Нет разрешения на новую самосборку." | Hold |
| candidate == "" \|\| tree != candidate \|\| reviewed != tree \|\| inputs != digest | notice = "Дерево или состав сборки изменились после ревью." | Hold |
| else | status = build_step("manifest") | Reserve |

### Reserve — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Проверка состава сборки не прошла." | Hold |
| else | status = build_step("claim") | Launch |

### Launch — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось занять рабочий каталог. Проверьте предыдущий запуск." | Hold |
| else | status = build_step("run") | Inspect |

### Inspect — fork

| Condition | Actions | To |
|---|---|---|
| status >= 256 | notice = "Исход сборки неизвестен. Сверьте журнал и процессы." | Hold |
| status != 0 | notice = "Самосборка или нативная проверка не прошла." | BuildFailed |
| else | status = build_step("receipt") | Receipt |

### Receipt — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Нет отчёта о завершении самосборки." | Hold |
| else | status = build_step("early") | Early |

### Early — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | generation = 2 | Smoke |
| status == 1 | status = build_step("late") | Late |
| else | notice = "Не удалось сверить первые поколения C." | Hold |

### Late — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Совпадение второго и третьего поколений C не подтверждено." | Hold |
| else | generation = 3 | Smoke |

### Smoke — operation

| Actions | To |
|---|---|
| status = build_step("smoke") | Qualify |

### Qualify — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Отсутствует исполняемый файл нативной проверки." | Hold |
| else | result_code = 0<br>notice = "Самосборка подтверждена. Можно проверять примеры и пакеты." | ReadyForPackages |

### Hold — end

### BuildFailed — end

### ReadyForPackages — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Hold | true | Response("Hold") |
| BuildFailed | true | Response("BuildFailed") |
| ReadyForPackages | true | Response("ReadyForPackages") |
