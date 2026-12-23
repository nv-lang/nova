# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
input_text(key str) volatile -> str
measure(key str) volatile -> int
dispatch(job str) acting -> nothing
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: immutable operator snapshot | — |
| measure | objects: immutable operator snapshot | — |
| dispatch | — | objects: one configured job |
