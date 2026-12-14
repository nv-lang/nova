<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Oracle 0.1.15: known limitations

These limitations remain unresolved in Oracle 0.1.15. Passing acceptance
tests does not establish that a historical incident is fixed. Historical
observations below are not new frequency measurements of 0.1.15.

## Shutdown and concurrency

- **Detached shutdown (2191):** a concurrent program can finish its tests but
  stall while draining remaining fibers or exit with code 70. There is no
  validated general workaround. The focused strict Linux child-completion
  check passes; the original reported failure remains unexplained.
- **Concurrent nvchan progress:** a residual investigation records a process
  stopping under concurrent send, receive and select workloads. Its cause
  remains unresolved; no validated general workaround is known. The typed
  select rewrite and passing acceptance tests do not establish that the
  historical incident is closed.
- **Layered channel cancellation (2159):** cancellation of a channel wait
  inside a resource layer can stop the wait before that layer finishes its
  cleanup protocol. There is no validated general workaround.
- **Main-thread timer investigation (2092):** an early return from a timed or
  cancelled scope has historically left the main thread waiting until the
  test deadline. The mechanism remains unresolved; no validated workaround
  is known. The late-deadline registration fix does not establish a cause for
  that historical incident.
- **Collector signal delivery (2091):** a Linux nested-scope test has
  historically aborted when Boehm GC could not deliver its stop-the-world
  signal. The cause remains unresolved; no validated workaround is known.

## Checking and diagnostics

- **Strict effects (2149):** a typed closure with an omitted or empty effect
  row can evade transitive checking under `--strict-effects`. No validated
  workaround makes that form fully checked.
- **Typed error display (692):** `!!` on a typed error can print `<typed err>`
  instead of retaining the payload type. There is no validated workaround
  for preserving the payload through this form.
- **Negative test matching (2153):** a negative fixture can pass without all
  expected diagnostic cells being checked. Inspect `nova check` diagnostics
  and each expected line directly when validating such a fixture.

## Source and build workarounds

- **MSVC process waits (2129):** the optional Windows/MSVC process suite
  can fail with `integer overflow: +` while waiting for a child or applying
  its timeout. The cause remains unresolved. Use the default clang toolchain;
  the same process suite passes with clang. This does not claim general
  MSVC process support.
- **Record spread (2154):** a call used directly as the source of a record
  spread can be rejected. Bind its result to a named local before spreading
  it.
- **Diagnostic field-cache switch (2156):** a warm
  `nova build --no-field-cache` can reuse cached generated C. Set
  `NOVA_CACHE=0` when using this diagnostic switch.
- **Cleanup scope (672):** D432 rev-2 automatic cleanup covers eligible
  non-container block-body forms with effect-free `@cleanup`. Do not infer
  that this rule covers consume receivers or every pattern-binding form.
  The remaining ownership obligations are still under review.
- **Idle diagnostics:** the coroutine-owned join diagnostic checks an active
  join when it runs. It does not provide a per-join tick for a coroutine that
  never resumes, or make arbitrary blocking native calls drive libuv timers.

- **Channel endpoint type spelling (2234–2236):** a generic import alias
  used as a function parameter, or a qualified endpoint annotation, can
  pass checking and then fail C compilation. A local alias over `ChanRx[T]`
  has passed a native receive test. Keep user-declared `ChanRx` types in
  a different module from code using the standard endpoint. A same-name
  collision can trigger a consume error in std before code generation.

## Evidence and scope

This summary accompanies [Oracle 0.1.15](https://github.com/nv-lang/nova/tree/oracle-v0.1.15).
The [committed defect registry (raw text)](https://raw.githubusercontent.com/nv-lang/nova/oracle-v0.1.15/docs/plans/221.1-bug-sweep.md)
contains the detailed histories; search for the issue number. GitHub does not
render that large file as HTML, so this page gives the readable limitation
summary. It is not a replacement for the full registry or its release routes.

The cancellation publication controls (2193) passed 400 runs for each of
four profiles on the ed0 0.1.15 package (1600 total); the strengthened
historical inverse controls remain separate evidence. Residual foreign-frame
investigations 2199/2200 remain open. Those successful controls do not close
every cancellation or shutdown mechanism in the registry.

For package migration (2197), the 0.1.15 CLI passed the positive checks for
released compress 0.2.3, Polaris 0.2.9, and Alula 0.33.3. Package acceptance
records the exact CLI, source and dependency locks rather than treating a
different package revision as equivalent. The Windows diagnostic-door fix
(2227), coroutine ownership fix (2228), and active deadline-chain fix (2229)
have their own acceptance evidence; they do not establish the cause of the
historical shutdown or DNS incidents. Historical Canopus issue 427 is a separate package incident and
must not be identified with Nova issue 427 or shutdown issue 2191.
