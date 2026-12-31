#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Run from a clean Linux checkout with trusted outputs of one packaging run.
set -euo pipefail
tooling=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
out=$(realpath "${1:?directory of downloaded artifacts}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
version=$(awk -F'"' '/^version *=/ {print $2; exit}' nova-cli/Cargo.toml)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
prefix=nova-oracle-$version
head=$(git rev-parse HEAD)
echo "$head"
(cd "$out" && sha256sum "$prefix"-{linux-x86_64.tar.gz,windows-x86_64.zip,macos-arm64.tar.gz,macos-x86_64.tar.gz,src.tar.gz}) \
    > "$work/SHA256SUMS"
for platform in windows-x86_64 macos-arm64 macos-x86_64; do
    archive=$prefix-$platform.tar.gz
    [[ $platform != windows-* ]] || archive=$prefix-$platform.zip
    if [[ ! -f "$out/$archive.sha256" ]] ||
        [[ "$(tr -d '\r' < "$out/$archive.sha256")" != "$(cd "$out" && sha256sum "$archive")" ]]; then
        label=Windows
        [[ $platform != macos-* ]] || label=macOS
        echo "missing or invalid $label checksum: $archive.sha256" >&2
        exit 1
    fi
done
if cmp -s "$out/$prefix-macos-arm64.tar.gz" "$out/$prefix-macos-x86_64.tar.gz"; then
    echo "identical macOS archives for different architectures" >&2
    exit 1
fi
for platform in linux-x86_64 windows-x86_64 macos-arm64 macos-x86_64 src; do
    name=$prefix-$platform
    root=$work/$name
    archive=$name.tar.gz
    case $platform in
        windows-*) archive=$name.zip
            python3 -m zipfile -e "$out/$archive" "$work"
            cli=nova.exe
            arch='PE32\+ executable.*x86-64'
            required='setup-env.ps1 gc/lib/gc.lib nova-lsp.exe migrate_d43.exe nova_rt/libuv/src/win/core.c' ;;
        *) tar -xzf "$out/$archive" -C "$work"
            cli=nova
            arch='ELF 64-bit.*x86-64'
            case $platform in
                macos-arm64) arch='Mach-O 64-bit.*arm64' ;;
                macos-x86_64) arch='Mach-O 64-bit.*x86_64' ;;
            esac
            required='setup-env.sh gc/lib/libgc.a nova_rt/libuv/src/unix/core.c' ;;
    esac
    echo "$archive"
    # Windows checkout may use CRLF for Nova sources.
    if [[ $platform = windows-* ]]; then
        diff -ru --strip-trailing-cr std "$root/std"
    else
        diff -ru std "$root/std"
    fi
    if [[ $platform = src ]]; then
        python3 "$tooling/check-runtime-sources.py" "$platform" "$root/compiler-codegen/nova_rt"
        test "$(gzip -dc "$out/$archive" | (git get-tar-commit-id; cat >/dev/null))" = "$head" || {
            echo "source archive commit does not match HEAD" >&2
            exit 1
        }
        for module in gc libatomic_ops libuv; do
            test -s "$root/compiler-codegen/nova_rt/$module/README.md"
        done
        continue
    fi
    python3 "$tooling/check-runtime-sources.py" "$platform" "$root/nova_rt"
    file "$root/$cli" | grep -E "$arch"
    for path in $required gc/include/gc.h nova_rt/libuv/include/uv.h nova_rt/eventloop.c \
        nova_rt/runq.h nova_rt/vela_runq.h LICENSE-MIT LICENSE-APACHE THIRD_PARTY/go-LICENSE; do
        test -s "$root/$path" || { echo "missing $name/$path" >&2; exit 1; }
    done
done
cd "$out"
if [[ -f SHA256SUMS ]]; then
    cmp SHA256SUMS "$work/SHA256SUMS"
fi
sha256sum -c "$work/SHA256SUMS"
if [[ ! -f SHA256SUMS ]]; then
    cp "$work/SHA256SUMS" SHA256SUMS
fi
