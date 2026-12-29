# Host registry

registry_version: 2
alula_version: 0.38
language: en

## Tools

```alula
input_text(key str) volatile -> str
report_lines() volatile -> []str
first_word(line str) -> str
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: attempt identity and patch size | — |
| report_lines | objects: immutable author report | — |
| first_word | — | — |
