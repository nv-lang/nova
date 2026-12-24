# Machine: CarinaBuild

- machine: CarinaBuild
- revision: 5
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
bit(n int) -> bool => n == 0 || n == 1
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| decision | str | "" | — |
| workload | str | "" | — |
| candidate | str | "" | — |
| reviewed | str | "" | — |
| inputs | str | "" | — |
| prior | str | "" | — |
| verified | int | -1 | — |
| release | int | -1 | — |
| attempted | int | -1 | — |
| complete | int | -1 | — |
| failed_tree | str | "" | — |
| failed_inputs | str | "" | — |
| outcome | str | "" | — |
| regression | str | "" | — |
| previous_build | str | "" | — |
| repaired | int | -1 | — |
| action | str | "" | — |
| notice | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Collect

### Collect — operation

| Actions | To |
|---|---|
| workload = input_text("workload")<br>decision = input_text("decision")<br>candidate = input_text("candidate")<br>reviewed = input_text("reviewed")<br>inputs = input_text("inputs")<br>prior = input_text("prior")<br>verified = measure("verified")<br>release = measure("release")<br>attempted = measure("attempted")<br>complete = measure("complete")<br>failed_tree = input_text("failed_tree")<br>failed_inputs = input_text("failed_inputs")<br>outcome = input_text("outcome")<br>regression = input_text("regression")<br>previous_build = input_text("previous_build")<br>repaired = measure("repaired") | Admit |

### Admit — fork

| Condition | Actions | To |
|---|---|---|
| decision != "ReadyForIntegrator" \|\| candidate == "" \|\| candidate != reviewed | notice = "Сначала завершите общую проверку и личное ревью текущего дерева." | Hold |
| inputs == "" \|\| !bit(verified) \|\| !bit(release) \|\| !bit(attempted) | notice = "Неполные данные для выбора сборки." | Hold |
| complete != 1 | notice = "Проверьте комплектность исходников, подмодулей и архива до резервирования сборки." | Hold |
| workload != "" && workload != "Prepare" | notice = "Накопление партии не завершено. Проверьте решение CarinaWorkload." | Hold |
| verified == 1 && prior == "" | notice = "В подтверждении отсутствует состав сборки." | Hold |
| outcome == "ChecksFailed" | | Recheck |
| regression != "" \|\| previous_build != "" \|\| repaired != -1 | notice = "Свидетельства регрессии требуют отдельной проверки." | Hold |
| attempted == 0 && (failed_tree != "" \|\| failed_inputs != "" \|\| outcome != "") | notice = "Противоречивые данные предыдущей попытки." | Hold |
| attempted == 1 && outcome == "BuildFailed" && failed_tree != "" && failed_tree != candidate && failed_inputs != "" && failed_inputs != inputs | action = "Build"<br>notice = "Исправленное дерево проверено. Одна сборка в отдельном каталоге восстановления."<br>result_code = 0 | Build |
| attempted == 1 | notice = "Запуск уже зарегистрирован. Сверьте журнал и результат перед продолжением." | Hold |
| release == 1 | action = "Build"<br>notice = "Чистая самосборка для релизной приёмки."<br>result_code = 0 | Build |
| verified == 1 && inputs == prior | action = "Reuse"<br>notice = "Входы совпали. Используем проверенный компилятор, проверки партии остаются обязательными."<br>result_code = 0 | Reuse |
| else | action = "Build"<br>notice = "Одна самосборка для всей проверенной партии."<br>result_code = 0 | Build |

### Recheck — fork

| Condition | Actions | To |
|---|---|---|
| attempted != 1 \|\| previous_build != "ReadyForPackages" \|\| verified != 1 \|\| prior != failed_inputs | notice = "Нет подтверждения исходной сборки и её состава." | Hold |
| regression == "" \|\| repaired != 1 \|\| workload != "Prepare" | notice = "Воспроизведите регрессию и проверьте исправление перед сборкой." | Hold |
| failed_tree == "" \|\| candidate == failed_tree \|\| inputs == failed_inputs | notice = "Исправление должно изменить дерево и входы сборки." | Hold |
| else | action = "Build"<br>notice = "Регрессия подтверждена. Проверяем исправленное дерево в build-repair без приёмки прежней версии."<br>result_code = 0 | Build |

### Hold — end

### Build — end

- On entry: dispatch("Build")

### Reuse — end

- On entry: dispatch("Reuse")

## Output

- Result: str

| end | when | response |
|---|---|---|
| Hold | true | Response("Hold") |
| Build | true | Response("Build") |
| Reuse | true | Response("Reuse") |
