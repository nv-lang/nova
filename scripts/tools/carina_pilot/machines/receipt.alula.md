# Machine: CarinaReceipt

- machine: CarinaReceipt
- revision: 1
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
report_lines() volatile -> []str
first_word(line str) -> str
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| lines | []str | [] | — |
| expected | str | "" | — |
| phase | str | "" | — |
| size | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| lines = report_lines()<br>expected = input_text("marker")<br>phase = input_text("phase")<br>size = input_text("delta") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| phase != "collect" && phase != "confirm" | | Block |
| first_word(expected) != "DONE" \|\| size == "" | | Block |
| lines.all{\|s\| first_word(s) == ""} | | Block |
| lines.any{\|s\| first_word(s) == "DONE" && s != expected} | | Block |
| size == "0" && phase == "collect" | result_code = 12 | NoDelta |
| size == "0" | | Block |
| phase == "confirm" | result_code = 0 | Match |
| lines.fold("", \|prior, s\| s) == expected | result_code = 0 | Match |
| else | result_code = 11 | Confirm |

### Match — end

### Confirm — end

### NoDelta — end

### Block — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Match | true | Response("Match") |
| Confirm | true | Response("Confirm") |
| NoDelta | true | Response("NoDelta") |
| Block | true | Response("Block") |
