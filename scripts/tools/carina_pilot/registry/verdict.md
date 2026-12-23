# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
digest() volatile -> str
report_lines() volatile -> []str
final_line() volatile -> str
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| digest | objects: verified delta digest | — |
| report_lines | objects: immutable review | — |
| final_line | objects: immutable review | — |
