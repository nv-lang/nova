# Machine: CarinaArchive

- machine: CarinaArchive
- revision: 1
- alula_version: 0.38
- language: en

## Tools

```
archive_step(id str) acting -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| notice | str | "" | — |
| status | int | -1 | — |
| result_code | int | 2 | — |

## States

- Initial state: Dopins

### Dopins — operation

| Actions | To |
|---|---|
| status = archive_step("pins") | Checkpins |

### Checkpins — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Ревизии зависимостей не совпали с архивом." | Hold |
| else | | Doreserve |

### Doreserve — operation

| Actions | To |
|---|---|
| status = archive_step("reserve") | Checkreserve |

### Checkreserve — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Каталог занят или недоступен." | Hold |
| else | | Doarchive |

### Doarchive — operation

| Actions | To |
|---|---|
| status = archive_step("archive") | Checkarchive |

### Checkarchive — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось подтвердить архив исходников." | Hold |
| else | | Doseed |

### Doseed — operation

| Actions | To |
|---|---|
| status = archive_step("seed") | Checkseed |

### Checkseed — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось подтвердить начальный компилятор." | Hold |
| else | | Doexport |

### Doexport — operation

| Actions | To |
|---|---|
| status = archive_step("export") | Checkexport |

### Checkexport — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось выгрузить дерево Git." | Hold |
| else | | Domkdir |

### Domkdir — operation

| Actions | To |
|---|---|
| status = archive_step("mkdir") | Checkmkdir |

### Checkmkdir — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось создать каталог исходников." | Hold |
| else | | Doextract |

### Doextract — operation

| Actions | To |
|---|---|
| status = archive_step("extract") | Checkextract |

### Checkextract — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось распаковать дерево." | Hold |
| else | | Dodeps |

### Dodeps — operation

| Actions | To |
|---|---|
| status = archive_step("deps") | Checkdeps |

### Checkdeps — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Не удалось извлечь зависимости." | Hold |
| else | | Doverify |

### Doverify — operation

| Actions | To |
|---|---|
| status = archive_step("verify") | Checkverify |

### Checkverify — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | notice = "Комплект исходников неполный." | Hold |
| else | result_code = 0<br>notice = "Исходники и начальный компилятор подготовлены." | Prepared |

### Hold — end

### Prepared — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Hold | true | Response("Hold") |
| Prepared | true | Response("Prepared") |
