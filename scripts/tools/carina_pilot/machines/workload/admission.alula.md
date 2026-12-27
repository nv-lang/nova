# Machine: CarinaWorkload

- machine: CarinaWorkload
- revision: 6
- alula_version: 0.35
- language: en

## Types

```alula
Task { key str, ready bool, compatible bool, needs_binary bool, flat int }
```

## Input

| name | type | note |
|---|---|---|
| portfolio | []str | Full inventory of class keys from CarinaPortfolio |
| included | []str | Reviewed classes in the candidate tree |
| queue | []Task | Remaining tasks in priority order |
| reviewed | bool | Combined review and fast checks passed |
| release | bool | Clean release qualification |
| repair | bool | Recovery of a failed build |
| elapsed_s | int | Since the first completed review, including rework |
| prior_build_s | int | Last successful build |
| prior_checks_s | int | Wall time of the parallel acceptance checks |

## Functions

```alula
distinct_keys(keys []str) -> bool => !keys.any{|k| k == "" || length(keys.filter{|x| x == k}) != 1}
covered(all_keys []str, assigned []str) -> bool => distinct_keys(all_keys) && distinct_keys(assigned) && length(all_keys) == length(assigned) && !all_keys.any{|k| !assigned.any{|x| x == k}}
batch_keys(keys []str) -> str => keys.fold("", |prior, k| if prior == "" { k } else { concat(concat(prior, ", "), k) })
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| portfolio | []str | input.portfolio | — |
| included | []str | input.included | — |
| queue | []Task | input.queue | — |
| reviewed | bool | input.reviewed | — |
| release | bool | input.release | — |
| repair | bool | input.repair | — |
| elapsed_s | int | input.elapsed_s | — |
| prior_build_s | int | input.prior_build_s | — |
| prior_checks_s | int | input.prior_checks_s | — |
| total_classes | int | 0 | — |
| reviewed_classes | int | 0 | — |
| remaining_classes | int | 0 | — |
| available_classes | int | 0 | — |
| pending | []str | [] | — |
| parallel | []str | [] | — |
| notice | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Select

### Select — operation

| Actions | To |
|---|---|
| pending = queue.filter{\|t\| t.flat < 2 && t.ready && t.compatible && !t.needs_binary}.map{\|t\| t.key}<br>total_classes = length(portfolio)<br>reviewed_classes = length(included)<br>remaining_classes = length(queue)<br>available_classes = length(pending) | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| elapsed_s < 0 \|\| prior_build_s < 0 \|\| prior_checks_s < 0 | notice = "Проверьте длительности." | Hold |
| queue.any{\|t\| t.flat < 0 \|\| t.key == "" \|\| length(queue.filter{\|x\| x.key == t.key}) != 1} | notice = "Проверьте ключи задач и число попыток без продвижения." | Hold |
| !reviewed | | ReviewQueue |
| repair \|\| release | notice = "Проверка выпуска или восстановление. Сверяем комплект без добора задач."<br>result_code = 0 | Prepare |
| length(included) == 0 | notice = "В дереве нет проверенных классов. Сначала соберите партию." | Hold |
| !covered(portfolio, included + queue.map{\|t\| t.key}) | notice = "Сверьте все ключи портфеля с проверенными классами и остатком. Пропуски и повторы запрещены." | Hold |
| length(pending) == 0 | notice = "Нет совместимых задач без зависимости от нового компилятора. Готовим один комплект."<br>result_code = 0 | Prepare |
| length(included) >= 4 && elapsed_s - prior_build_s >= prior_checks_s | parallel = pending<br>notice = "Передаём проверенное дерево на подготовку комплекта. Пока идёт сборка, готовьте отдельно ${batch_keys(parallel)}. После замеров пересчитайте обе очереди."<br>result_code = 0 | Prepare |
| else | notice = "Добавить ${batch_keys(pending)}. Совместимых задач ${length(pending)}. Прошло ${elapsed_s} с, предыдущая сборка ${prior_build_s} с, проверки ${prior_checks_s} с."<br>result_code = 3 | Gather |

### ReviewQueue — fork

| Condition | Actions | To |
|---|---|---|
| release \|\| repair \|\| length(included) == 0 \|\| !covered(portfolio, included + queue.map{\|t\| t.key}) | notice = "Проверьте состав партии и завершите ревью. Добор и сборка закрыты." | Hold |
| length(pending) == 0 | notice = "Завершите ревью. Независимых задач для подготовки нет. Сборка закрыта." | Hold |
| else | parallel = pending<br>notice = "Во время ревью готовьте на той же базе ${batch_keys(parallel)}. Дерево ревью неизменно. Сборка закрыта." | Hold |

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
