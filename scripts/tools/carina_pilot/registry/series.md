# Host registry

registry_version: 2
alula_version: 0.34
language: en

## Tools

```alula
measure(key str) volatile -> int
dispatch(job str) acting -> nothing
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| measure | objects: immutable operator snapshot | — |
| dispatch | — | objects: one configured job |
