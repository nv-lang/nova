# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Types

```alula
PackageRow { key str, expect str, emit str, codes []str, obj str, link str, status str, behavior str }
```

## Tools

```alula
package_snapshot() volatile -> []PackageRow
previous_snapshot() volatile -> []PackageRow
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| package_snapshot | objects: current package audit | — |
| previous_snapshot | objects: accepted package audit | — |
