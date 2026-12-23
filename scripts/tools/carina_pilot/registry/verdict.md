# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
input_text(key str) volatile -> str
report_lines() volatile -> []str
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: verified delta digest | — |
| report_lines | objects: immutable review | — |
