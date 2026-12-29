# Host registry

registry_version: 2
alula_version: 0.38
language: en

## Types

```alula
Observation { baseline str, modern str, prior str, previous str, original str, current str, flag str, old_flag str, original_codes []str, current_codes []str }
```

## Tools

```alula
observations() volatile -> []Observation
measure(key str) volatile -> int
dispatch(job str) acting -> nothing
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| measure | objects: immutable batch evidence | — |
| dispatch | — | objects: one configured job |
| observations | objects: paired compiler outputs | — |
