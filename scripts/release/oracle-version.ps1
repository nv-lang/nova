# SPDX-License-Identifier: MIT OR Apache-2.0
param(
    [string]$ManifestPath = (Join-Path $PSScriptRoot "../../nova-cli/Cargo.toml"),
    [string]$GitRef = $env:GITHUB_REF,
    [string]$RequestedVersion
)

$ErrorActionPreference = "Stop"
$Manifest = Get-Content -LiteralPath $ManifestPath -Raw
$Package = [regex]::Match($Manifest, '(?m)^\[package\][ \t]*\r?$[\s\S]*?(?=^\[|\z)')
$Version = [regex]::Match($Package.Value, '(?m)^[ \t]*version[ \t]*=[ \t]*"([0-9]+\.[0-9]+\.[0-9]+)"[ \t]*(?:#[^\r\n]*)?\r?$')
if (-not $Version.Success) {
    throw "Oracle package version missing or invalid in '$ManifestPath'."
}

$CargoVersion = $Version.Groups[1].Value
if ($GitRef -clike 'refs/tags/*' -and $GitRef -cne "refs/tags/oracle-v$CargoVersion") {
    throw "Oracle tag mismatch: '$GitRef' does not match Cargo version '$CargoVersion' (expected 'refs/tags/oracle-v$CargoVersion')."
}
if ($PSBoundParameters.ContainsKey('RequestedVersion') -and $RequestedVersion -cne $CargoVersion) {
    throw "Oracle package version '$RequestedVersion' does not match Cargo version '$CargoVersion'."
}

$CargoVersion
