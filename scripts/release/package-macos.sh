#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# scripts/release/package-macos.sh -- the native macOS archive of an Oracle
# release, the sibling of docker/release/package-linux.sh:
#   nova-oracle-<version>-macos-<arch>.tar.gz (+ .sha256)
#   nova-oracle-<version>-macos-<arch>/
#     nova                      the compiler (native, a static Boehm GC)
#     setup-env.sh              NOVA_* for this package, by relative paths
#     std/  nova_rt/  gc/       what a program needs to compile on the user's machine
#     THIRD-PARTY/              the licences of what is linked into user programs
#
# Arguments: <version> <output directory> [arm64|x86_64]
# Environment: NOVA_BIN (default nova-cli/target/release/nova), GC_ROOT (the
# Boehm GC built from the pinned submodule: lib/libgc.a, include/).
# Run on the target Mac. The architecture defaults to uname -m. Verification:
# extracted into a scratch directory, its setup-env.sh sourced under a
# PATH that has no Homebrew and no cargo, a project built in both
# translation modes and run, the linked program inspected (native architecture,
# system libraries only, the collector inside, the deployment target).
# Exit 2: nothing was packaged (a tool is missing, the platform is wrong).
set -euo pipefail

version=$1
machine=$(uname -m)
arch=${3-$machine}
if [[ $(uname -s) != Darwin || $arch != "$machine" || ( $arch != arm64 && $arch != x86_64 ) ]]; then
    echo "package-macos: expected native macOS arm64 or x86_64, requested $arch on $(uname -s) $machine" >&2
    exit 2
fi
mkdir -p "$2"
output=$(cd "$2" && pwd)
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
binary=${NOVA_BIN:-$root/nova-cli/target/release/nova}
gc_root=${GC_ROOT:?GC_ROOT: the Boehm GC built from the pinned submodule (lib/libgc.a, include/)}
deployment=${MACOSX_DEPLOYMENT_TARGET:-12.0}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

# ── the tools, named before anything is packed ─────────────────────────────
missing=()
for tool in tar gzip shasum lipo otool nm codesign sed; do
    command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ "${#missing[@]}" -ne 0 ]; then
    echo "package-macos: the machine lacks: ${missing[*]} (Xcode Command Line Tools)" >&2
    exit 2
fi
[ -x "$binary" ] || { echo "package-macos: no compiler at $binary (NOVA_BIN)" >&2; exit 2; }
[ -f "$gc_root/lib/libgc.a" ] || { echo "package-macos: no static collector at $gc_root/lib/libgc.a" >&2; exit 2; }

name="nova-oracle-$version-macos-$arch"
package="$scratch/$name"
mkdir -p "$package/gc/lib" "$package/gc/include" "$output"

install "$binary" "$package/nova"
cp -R "$root/std" "$package/std"
cp -R "$root"/LICENSE "$root"/LICENSE-APACHE "$root"/LICENSE-MIT "$root"/THIRD_PARTY "$package/"
cp -R "$root/compiler-codegen/nova_rt" "$package/nova_rt"
# The runtime directory carries its pinned third-party sources (libuv is
# compiled into every program; the collector source is not needed at run
# time but is what nova_rt/gc is). Drop git's files of the submodules.
find "$package/std" "$package/nova_rt" -name .git -prune -exec rm -rf {} +
# The headers and the static library of the collector, as Windows has them.
cp "$gc_root/lib/libgc.a" "$package/gc/lib/libgc.a"
cp -R "$gc_root/include/." "$package/gc/include/"

# ── what a program of the user links: the licences travel with it ─────────
notices="$package/THIRD-PARTY"
mkdir -p "$notices"
cp "$root/compiler-codegen/nova_rt/gc/README.md" "$notices/bdwgc-README.md"
for file in LICENSE COPYING; do
    [ -f "$root/compiler-codegen/nova_rt/libatomic_ops/$file" ] &&
        cp "$root/compiler-codegen/nova_rt/libatomic_ops/$file" "$notices/libatomic_ops-$file"
done
for file in LICENSE README.md; do
    [ -f "$root/compiler-codegen/nova_rt/libuv/$file" ] && cp "$root/compiler-codegen/nova_rt/libuv/$file" "$notices/libuv-$file"
done
for notice in bdwgc-README.md libuv-LICENSE libatomic_ops-LICENSE libatomic_ops-COPYING; do
    [ -s "$notices/$notice" ] || { echo "package-macos: no $notice -- a program links it" >&2; exit 2; }
done

# ── the environment of the package, by relative paths ──────────────────────
cat > "$package/setup-env.sh" <<'SETUP'
#!/usr/bin/env bash
# Nova Oracle <version> on macOS <arch>: needs the Xcode Command Line Tools
# (clang). Source this file:  source /path/to/nova-oracle-<version>-macos-<arch>/setup-env.sh
nova_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
export PATH="$nova_root:$PATH"
export NOVA_STD_PATH="$nova_root/std"
export NOVA_CG_INCLUDE="$nova_root"
export NOVA_RT_DIR="$nova_root/nova_rt"
export NOVA_GC_LIB_DIR="$nova_root/gc/lib"
export NOVA_GC_INCLUDE_DIR="$nova_root/gc/include"
unset nova_root
SETUP
sed -i.bak "s/<version>/$version/g; s/<arch>/$arch/g" "$package/setup-env.sh" && rm -f "$package/setup-env.sh.bak"
chmod +x "$package/setup-env.sh"

archive="$output/$name.tar.gz"
COPYFILE_DISABLE=1 tar -C "$scratch" -czf "$archive" "$name"
(cd "$output" && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256" &&
    shasum -a 256 -c "$name.tar.gz.sha256")

# ── the archive is judged, not trusted: from its bytes, on this machine ────
mkdir "$scratch/install" "$scratch/project"
tar -C "$scratch/install" -xzf "$archive"
[ -x "$scratch/install/$name/nova" ] || { echo "package-macos: the archive has no nova" >&2; exit 1; }
[ -s "$scratch/install/$name/gc/lib/libgc.a" ] || { echo "package-macos: the archive has no collector" >&2; exit 1; }
for notice in bdwgc-README.md libuv-LICENSE libatomic_ops-LICENSE libatomic_ops-COPYING; do
    [ -s "$scratch/install/$name/THIRD-PARTY/$notice" ] || { echo "package-macos: the archive has no $notice" >&2; exit 1; }
done
cd "$scratch/project"
cat > nova.toml <<'MANIFEST'
[package]
name = "hello"
version = "0.1.0"
MANIFEST
cat > hello.nv <<'NOVA'
module hello

fn main() Io {
    println("Hello, Nova!")
}
NOVA

export NOVA_CACHE=0
verify() {
    local nova=$1 out=$2
    test "$("$nova" --version)" = "nova $version"
    "$nova" build hello.nv -o "$out"
    lipo "$out" -verify_arch "$arch"
    test "$("./$out")" = "Hello, Nova!"
    # native architecture, and linked against the system alone: nothing of Homebrew,
    # nothing of the machine that packaged it.
    otool -L "$out" | tail -n +2 | grep -Ev '^[[:space:]]+/usr/lib/|^[[:space:]]+/System/' && {
        echo "package-macos: $out links outside the system" >&2; return 1; }
    otool -L "$out" | grep -E 'homebrew|libgc' && {
        echo "package-macos: $out links the collector dynamically or from Homebrew" >&2; return 1; }
    # The collector is inside the program (a static archive is linked in).
    # Mach-O prefixes C symbols with an underscore. Dead stripping may
    # remove unused version queries, so check the allocator actually used.
    nm "$out" | awk '$3 == "_GC_malloc" && $2 ~ /^[Tt]$/ {found=1} END {exit !found}'
    return 0
}
lipo "$scratch/install/$name/nova" -verify_arch "$arch"
lipo "$scratch/install/$name/gc/lib/libgc.a" -verify_arch "$arch"
otool -L "$scratch/install/$name/nova" | grep -E 'homebrew|libgc' && {
    echo "package-macos: the compiler links Homebrew or the collector dynamically" >&2; exit 1; }
# The Rust compiler drives the linker. Its output programs use the collector.
nm "$scratch/install/$name/gc/lib/libgc.a" | awk '$3 == "_GC_get_version" && $2 ~ /^[Tt]$/ {found=1} END {exit !found}'
# The compiler runs on every macOS from the deployment target up: the
# target of the build is the package's, not the runner's.
( vtool -show-build "$scratch/install/$name/nova" 2>/dev/null ||
  otool -l "$scratch/install/$name/nova" ) | grep -E "minos|version" | head -3
( vtool -show-build "$scratch/install/$name/nova" 2>/dev/null | grep -Eq "minos[[:space:]]+$deployment" ) ||
( otool -l "$scratch/install/$name/nova" | grep -A4 LC_BUILD_VERSION | grep -Eq "minos[[:space:]]+$deployment" )
codesign -v "$scratch/install/$name/nova"
# A clean machine: the system paths alone. No /opt/homebrew, no ~/.cargo.
clean_path="/usr/bin:/bin:/usr/sbin:/sbin"
unset NOVA_STD_PATH NOVA_RT_DIR NOVA_CG_INCLUDE NOVA_GC_LIB_DIR NOVA_GC_INCLUDE_DIR
( export PATH="$clean_path"; source "$scratch/install/$name/setup-env.sh"
  for mode in 0 1; do
      NOVA_MULTI_TU=$mode verify "$scratch/install/$name/nova" "hello-$mode"
  done )
echo "package-macos: $archive"
cat "$output/$name.tar.gz.sha256"
