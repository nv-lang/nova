<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Pinned Carina bootstrap assets

These platform-specific JSON descriptors are metadata only and match the
caller-supplied schema for `scripts/tools/carina-gate.py verify-seed`. The
Windows descriptor pins the `carina-seed-v0.2.4.1` archive and source
revision `4eb1e1bcc40d76ddd2937cd7146360de795f4993`. The archive contains root-level
`novac.exe`, `SOURCE-SHA`, `SHA256SUMS` and `PROVENANCE.json`. Its ZIP SHA-256
is `9a01b74ba92ce26ec1a15145520f910e6180cb3344e42eda11961e141b8ceaaa`. The
Windows acceptance replay from the final archive produced identical C1, C2
and C3 and passed smoke. The managed Windows C verifier pins the observed
size and digest. The executable and local receipts are stored outside this
directory.

The Linux descriptor pins only the published Oracle 0.1.0 Linux archive as a
temporary stage A. GitHub's release API reports the pinned SHA-256. The archive
was not smoke-tested here, and this pin is not evidence of Linux Carina B or
B≡C. Verification requires `--allow-oracle-stage-a` and a nonempty reason;
downstream tested binaries must be Carina B/C.

The Windows descriptor does not activate the 0.3 gate or supply a Carina
build/test driver. Linux remains a separate future proof/release track. No
release asset is changed by these pins.

**Wine is not a supported host.** The published windows-x86_64 seed binaries
are verified on real Windows only (bare CLI door + the carina-native-build
smoke, byte-for-byte; re-verified 2026-11-30 for 0.2.1 and 0.2.2-135combined,
registry №2117). A SIGSEGV under Wine before any diagnostic is a Wine
limitation, not evidence of a broken seed; do not file seed defects from Wine
runs — reproduce on real Windows first.
