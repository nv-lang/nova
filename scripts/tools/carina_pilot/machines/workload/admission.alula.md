# Machine: CarinaWorkload

- machine: CarinaWorkload
- revision: 3
- alula_version: 0.35
- language: en

## Types

```alula
Task { key str, ready bool, compatible bool, needs_binary bool, flat int }
```

## Input

| name | type | note |
|---|---|---|
| queue | []Task | Remaining tasks in priority order |
| reviewed | bool | Combined review and fast checks passed |
| release | bool | Clean release qualification |
| repair | bool | Recovery of a failed build |
| elapsed_s | int | Since the first completed review, including rework |
| prior_build_s | int | Last successful build |
| prior_checks_s | int | Wall time of the parallel acceptance checks |

## Functions

```alula
batch_keys(keys []str) -> str => keys.fold("", |prior, k| if prior == "" { k } else { concat(concat(prior, ", "), k) })
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| queue | []Task | input.queue | — |
| reviewed | bool | input.reviewed | — |
| release | bool | input.release | — |
| repair | bool | input.repair | — |
| elapsed_s | int | input.elapsed_s | — |
| prior_build_s | int | input.prior_build_s | — |
| prior_checks_s | int | input.prior_checks_s | — |
| pending | []str | [] | — |
| notice | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Select

### Select — operation

| Actions | To |
|---|---|
| pending = queue.filter{\|t\| t.flat < 2 && t.ready && t.compatible && !t.needs_binary}.map{\|t\| t.key} | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| !reviewed | notice = "Завершите ревью и быстрые проверки общего дерева." | Hold |
| elapsed_s < 0 \|\| prior_build_s < 0 \|\| prior_checks_s < 0 | notice = "Проверьте длительности." | Hold |
| queue.any{\|t\| t.flat < 0 \|\| t.key == "" \|\| length(queue.filter{\|x\| x.key == t.key}) != 1} | notice = "Проверьте ключи задач и число попыток без продвижения." | Hold |
| repair \|\| release | notice = "Проверка выпуска или восстановление. Сверяем комплект без добора задач."<br>result_code = 0 | Prepare |
| length(pending) == 0 | notice = "Нет совместимых задач без зависимости от нового компилятора. Готовим один комплект."<br>result_code = 0 | Prepare |
| elapsed_s - prior_build_s >= prior_checks_s | notice = "Истекло время накопления. Передаём общее дерево на проверку комплекта."<br>result_code = 0 | Prepare |
| else | notice = "Добавить ${batch_keys(pending)}. Совместимых задач ${length(pending)}. Прошло ${elapsed_s} с, предыдущая сборка ${prior_build_s} с, проверки ${prior_checks_s} с."<br>result_code = 3 | Gather |

### Hold — end

### Prepare — end

### Gather — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Hold | true | Response("Hold") |
| Gather | true | Response("Gather") |
| Prepare | true | Response("Prepare") |
