# Machine: CarinaExample

- machine: CarinaExample
- revision: 1
- alula_version: 0.38
- language: en

## Tools

```
input_text(key str) volatile -> str
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| baseline | str | "" | — |
| modern | str | "" | — |
| original | str | "" | — |
| current | str | "" | — |

## States

- Initial state: Observe

### Observe — operation

| Actions | To |
|---|---|
| baseline = input_text("baseline")<br>modern = input_text("modern")<br>original = input_text("original")<br>current = input_text("current") | Compare |

### Compare — fork

| Condition | Actions | To |
|---|---|---|
| current != "C" && current != "reject" | | Regression |
| original != "C" && original != "reject" && original != "D78" | | Regression |
| baseline == "D78" && original != "D78" | | Regression |
| original == "D78" && baseline != "D78" | | Regression |
| baseline == "C" && original != "C" | | Regression |
| modern == "C" && current != "C" | | Regression |
| original == "C" && current != "C" | | Regression |
| else | | Preserved |

### Regression — end

### Preserved — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Regression | true | Response("Regression") |
| Preserved | true | Response("Preserved") |
