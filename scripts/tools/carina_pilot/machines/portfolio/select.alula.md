# Machine: CarinaPortfolio

- machine: CarinaPortfolio
- revision: 4
- alula_version: 0.38
- language: en

## Types

```alula
Cause { key str, examples []str, packages []str, external bool, evidence str, older int, prior int, remaining int, compatible bool, near []str, flat int }
```

## Input

| name | type | note |
|---|---|---|
| causes | []Cause | Verified causes, one row per class |

## Functions

```
inventory(keys []str) -> str => keys.fold("", |s,k| if s == "" { k } else { concat(concat(s, ", "), k) })
pair_label(k str) -> str => if k == "" { "Нет независимой задачи второй очереди." } else { concat(concat("Параллельная задача ", k), ".") }
unique(ids []str) -> bool => !ids.any{|k| k == "" || length(ids.filter{|x| x == k}) != 1}
stalled(c Cause) -> bool => c.flat >= 2 || (c.older >= 0 && c.prior >= c.older && c.remaining >= c.prior)
impact(c Cause) -> int => length(c.examples) + length(c.packages)
best(rows []Cause) -> int => rows.fold(0, |n,c| if impact(c) > n { impact(c) } else { n })
eligible(rows []Cause) -> []Cause => rows.filter{|c| length(c.near) == rows.fold(0, |n,x| if length(x.near) > n { length(x.near) } else { n })}
by_reach(rows []Cause) -> str => rows.filter{|c| impact(c) == best(rows)}.fold("", |k,c| if k == "" { c.key } else { k })
winner(rows []Cause) -> str => by_reach(eligible(rows))
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| causes | []Cause | input.causes | — |
| batch | []str | [] | — |
| portfolio | []str | [] | — |
| ready | []Cause | [] | — |
| available | []Cause | [] | — |
| dependencies | []str | [] | — |
| example_analysis | []str | [] | — |
| package_analysis | []str | [] | — |
| routing | str | "" | — |
| held | int | 0 | — |
| external | int | 0 | — |
| primary | str | "" | — |
| secondary | str | "" | — |
| reach | int | 0 | — |
| result_code | int | 2 | — |
| notice | str | "" | — |

## States

- Initial state: Validate

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| !unique(causes.map{\|c\| c.key}) | | Invalid |
| causes.any{\|c\| c.evidence == "" \|\| c.older < -1 \|\| c.prior < -1 \|\| (c.older >= 0 && c.prior < 0) \|\| c.flat < 0 \|\| !unique(c.near) \|\| c.near.any{\|id\| !(c.examples + c.packages).any{\|k\| k == id}} \|\| c.remaining <= 0 \|\| impact(c) == 0 \|\| !unique(c.examples + c.packages)} | | Invalid |
| else | | Preflight |

### Preflight — operation

| Actions | To |
|---|---|
| dependencies = causes.filter{\|c\| c.external}.map{\|c\| c.key}<br>example_analysis = causes.filter{\|c\| !c.external && stalled(c) && length(c.examples) > 0}.map{\|c\| c.key}<br>package_analysis = causes.filter{\|c\| !c.external && stalled(c) && length(c.examples) == 0}.map{\|c\| c.key}<br>routing = "До выдачи проверьте внешние причины [${inventory(dependencies)}]. Разберите без повторной выдачи на той же базе — примеры [${inventory(example_analysis)}], пакеты [${inventory(package_analysis)}]." | Rank |

### Rank — operation

| Actions | To |
|---|---|
| portfolio = causes.map{\|c\| c.key}<br>external = length(causes.filter{\|c\| c.external})<br>held = length(causes.filter{\|c\| !c.external && stalled(c)})<br>ready = causes.filter{\|c\| !c.external && !stalled(c)}<br>primary = winner(ready)<br>reach = best(eligible(ready))<br>available = ready.filter{\|c\| c.key != primary && c.compatible} | Pair |

### Pair — fork

| Condition | Actions | To |
|---|---|---|
| primary == "" | notice = "${routing} Зачёт запрещён." | Investigate |
| ready.any{\|c\| c.key == primary && length(c.packages) > 0} | secondary = winner(available.filter{\|c\| length(c.examples) > 0}) | Finish |
| else | secondary = winner(available.filter{\|c\| length(c.packages) > 0}) | Finish |

### Finish — operation

| Actions | To |
|---|---|
| batch = ready.filter{\|c\| c.key == primary \|\| c.compatible}.map{\|c\| c.key}<br>notice = "${routing} Основная задача ${primary}, охват ${reach}. ${pair_label(secondary)} Внешних причин ${external}, без прогресса ${held}. В одну партию — ${inventory(batch)}. Полная очередь для CarinaWorkload — ${inventory(portfolio)}."<br>result_code = 0 | Plan |

### Plan — end

### Investigate — end

### Invalid — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Plan | true | Response("Plan") |
| Investigate | true | Response("Investigate") |
| Invalid | true | Response("Invalid") |
