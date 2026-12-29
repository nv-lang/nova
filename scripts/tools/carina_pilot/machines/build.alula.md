# Machine: CarinaBuild

- machine: CarinaBuild
- revision: 7
- alula_version: 0.38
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
| total_classes | int | -1 | — |
| reviewed_classes | int | -1 | — |
| remaining_classes | int | -1 | — |
| available_classes | int | -1 | — |
| workload | str | "" | — |
| candidate | str | "" | — |
| reviewed | str | "" | — |
| inputs | str | "" | — |
| prior | str | "" | — |
| verified | int | -1 | — |
| release | int | -1 | — |
| attempted | int | -1 | — |
| complete | int | -1 | — |
| failures | int | -1 | — |
| fresh_source | int | -1 | — |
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
| workload = input_text("workload")<br>decision = input_text("decision")<br>candidate = input_text("candidate")<br>reviewed = input_text("reviewed")<br>inputs = input_text("inputs")<br>prior = input_text("prior")<br>verified = measure("verified")<br>release = measure("release")<br>attempted = measure("attempted")<br>complete = measure("complete")<br>failures = measure("failures")<br>fresh_source = measure("fresh_source")<br>failed_tree = input_text("failed_tree")<br>failed_inputs = input_text("failed_inputs")<br>outcome = input_text("outcome")<br>regression = input_text("regression")<br>previous_build = input_text("previous_build")<br>repaired = measure("repaired") | Admit |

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
| outcome == "BuildFailed" && (failures < 1 \|\| fresh_source != 1 \|\| workload != "Prepare") | notice = "Проверьте журнал попыток, изменение исходников компилятора и решение CarinaWorkload." | Hold |
| attempted == 1 && outcome == "BuildFailed" && failed_tree != "" && failed_tree != candidate && failed_inputs != "" && failed_inputs != inputs | action = "Build"<br>notice = "Исправленное дерево проверено. Отказов в журнале ${failures}. Одна сборка новых исходников в отдельном каталоге."<br>result_code = 0 | Build |
| attempted == 1 | notice = "Запуск уже зарегистрирован. Сверьте журнал и результат перед продолжением." | Hold |
| release == 1 | action = "Build"<br>notice = "Чистая самосборка для релизной приёмки."<br>result_code = 0 | Build |
| verified == 1 && inputs == prior | action = "Reuse"<br>notice = "Входы совпали. Используем проверенный компилятор, проверки партии остаются обязательными."<br>result_code = 0 | Reuse |
| else | total_classes = measure("total_classes")<br>reviewed_classes = measure("reviewed_classes")<br>remaining_classes = measure("remaining_classes")<br>available_classes = measure("available_classes") | CheckBatch |

### CheckBatch — fork

| Condition | Actions | To |
|---|---|---|
| workload != "Prepare" | notice = "Получите решение CarinaWorkload для общей партии." | Hold |
| reviewed_classes < 1 \|\| remaining_classes < 0 \|\| available_classes < 0 \|\| available_classes > remaining_classes \|\| reviewed_classes > total_classes \|\| total_classes - reviewed_classes != remaining_classes | notice = "Состав партии не сходится с полным портфелем. Проверьте снимок накопления." | Hold |
| reviewed_classes < 4 && available_classes > 0 | notice = "Партия слишком мала. Продолжайте добор на том же SHA." | Hold |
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
