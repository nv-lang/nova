# SPDX-License-Identifier: MIT OR Apache-2.0
$ErrorActionPreference = 'Stop'
$Root = Join-Path $PSScriptRoot '../../..'
$ResolveVersion = Join-Path $Root 'scripts/release/oracle-version.ps1'
$Packager = Join-Path $Root 'scripts/package-release.ps1'
$PreviewRef = 'refs/heads/integrate/oracle-0.1.20'
$CargoVersion = & $ResolveVersion -GitRef $PreviewRef
$Tag = "refs/tags/oracle-v$CargoVersion"
$WrongVersion = if ($CargoVersion -ceq "99.0.0") { "99.0.1" } else { "99.0.0" }
$WrongTag = "refs/tags/oracle-v$WrongVersion"
if ((& $ResolveVersion -GitRef $Tag -RequestedVersion $CargoVersion) -cne $CargoVersion) {
    throw 'Matching tag and explicit version did not resolve to Cargo version.'
}

function Assert-Rejected {
    param([string]$Message, [scriptblock]$Action)
    try {
        & $Action
    } catch {
        if ($_.Exception.Message -like $Message) {
            Write-Host "Rejected: $($_.Exception.Message)"
            return
        }
        throw
    }
    throw "Expected rejection: $Message"
}

Assert-Rejected 'Oracle tag mismatch:*' {
    & $ResolveVersion -GitRef $WrongTag
}

# Stop after the packager computes the archive path, before it touches outputs
# or toolchains. This exercises the real entry point on Linux as well.
function Test-Path {
    param([string]$Path)
    throw "Archive preflight: $([IO.Path]::GetFileName($Path))"
}

$SavedRef = $env:GITHUB_REF
try {
    $env:GITHUB_REF = $PreviewRef
    Assert-Rejected "Archive preflight: nova-oracle-$CargoVersion-windows-x86_64.zip" {
        & $Packager
    }
    $env:GITHUB_REF = $Tag
    Assert-Rejected "Archive preflight: nova-oracle-$CargoVersion-windows-x86_64.zip" {
        & $Packager -ProductName nova-oracle -Version $CargoVersion
    }
    Assert-Rejected 'Oracle package version * does not match Cargo version *' {
        & $Packager -Version $WrongVersion
    }
    $env:GITHUB_REF = $WrongTag
    Assert-Rejected 'Oracle tag mismatch:*' {
        & $Packager
    }
    Assert-Rejected 'Archive preflight: custom-3.2.1-windows-x86_64.zip' {
        & $Packager -ProductName custom -Version '3.2.1'
    }
    Assert-Rejected 'Archive preflight: custom-0.1.0-windows-x86_64.zip' {
        & $Packager -ProductName custom
    }
} finally {
    $env:GITHUB_REF = $SavedRef
}
Write-Host 'Windows Oracle version controls passed.'
