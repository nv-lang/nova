# Carriers of the #2047 residue: a shared mut capture (rows 2058, 2059)

Both programs are legal Nova and both give wrong results on Oracle 0.1.9
and on main, measured on Linux; Windows was not run. Found by the stand
that fixed #2047 (2026-11-29); the fix does not cover either form. Build with `nova build <file>.nv --toolchain
clang` in a package of its own (one `nova.toml` with a `[package]` name per
directory).

| file | row | expected | actual |
|---|---|---|---|
| `m15_plain_atomic_w.nv` | 2058 | `after n=44` | `after n=41` |
| `m14_vec_w_postinc.nv` | 2059 | not settled: the spec has no word on what the move of a handle means (row 2059) | late lengths, e.g. `d 3`, `d 4`, `d 4`, `d 4` |

## Why

A mutable outer variable referenced by a detached body is captured through
a lazy heap box allocated at the `detach` site, and every parent access is
redirected to that box by emission order. Accesses emitted before the site
keep the plain local. With a loop, reads and writes of one variable land on
two cells.

- `m15`: a plain `detach { ... }` (no consume binding). `fetch_add(1)` runs
  before the site, `fetch_add(10)` inside the detached body reads through
  the box: three of the four child updates are lost.
- `m14`: a `detach consume w = v { ... }` over a mutable handle. The child
  gets a copy of the pointer to the shared object and the parent keeps
  pushing, so the child sees the vector as it is when the child runs.
  Whether that is a defect is the spec's call (row 2059).

## What closes the class

Eager promotion: box the variable at its declaration, not at the `detach`
site, which needs a pass over the function body before emission (row 2058).
Row 2059 additionally needs the spec's word on what a move of a handle
means (a deep copy, closing the parent's access, or a documented share).
