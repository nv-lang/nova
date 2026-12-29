# Host registry

registry_version: 2
alula_version: 0.38
language: en

## Types

```alula
QueueRow { key str, outcome str, loss str, resolution str }
```

## Tools

```alula
queue_snapshot() volatile -> []QueueRow
input_text(key str) volatile -> str
measure(key str) volatile -> int
dispatch(job str) acting -> nothing
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| queue_snapshot | objects: reviewed queue snapshot | — |
| input_text | objects: immutable operator snapshot | — |
| measure | objects: immutable operator snapshot | — |
| dispatch | — | objects: one configured job |
