[CmdletBinding()]
param(
    [string] $IsccPath,
    [string] $Tag
)

$ErrorActionPreference = 'Stop'

if (-not $IsccPath) {
    $compiler = Get-Command ISCC.exe -CommandType Application -ErrorAction SilentlyContinue
    if ($compiler) {
        $IsccPath = $compiler.Path
    } else {
        foreach ($directory in @(${env:ProgramFiles(x86)}, $env:ProgramFiles, "$env:LOCALAPPDATA\Programs")) {
            if (-not $directory) { continue }
            $candidate = Join-Path $directory 'Inno Setup 6\ISCC.exe'
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                $IsccPath = $candidate
                break
            }
        }
    }
}
if (-not $IsccPath -or -not (Test-Path -LiteralPath $IsccPath -PathType Leaf)) {
    throw 'Inno Setup 6.3 or newer is required. Install it or pass -IsccPath <path to ISCC.exe>.'
}
$IsccPath = (Resolve-Path -LiteralPath $IsccPath).Path

Push-Location (Join-Path $PSScriptRoot '..')
try {
    $metadataJson = cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed (exit code $LASTEXITCODE)." }
    $project = ($metadataJson | ConvertFrom-Json).packages | Where-Object { $_.name -eq 'tscs' }
    if (-not $project) { throw 'Could not find the TSCS package in Cargo metadata.' }

    $versionParams = @{ PackageVersion = $project.version }
    if ($PSBoundParameters.ContainsKey('Tag')) { $versionParams.Tag = $Tag }
    $version = & (Join-Path $PSScriptRoot 'get-release-version.ps1') @versionParams

    # Apply only to the installer payload, not to development builds or host tools.
    # The packaged EXE must run without a separately installed VC++ runtime.
    $previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $env:CARGO_ENCODED_RUSTFLAGS = "-C$([char]31)target-feature=+crt-static"
        cargo build --release --locked --bin tscs --target x86_64-pc-windows-msvc --target-dir target/installer-build
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)." }
    } finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    }

    & $IsccPath "/DAppVersion=$($version.Version)" installer\tscs.iss
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed (exit code $LASTEXITCODE)." }

    $channel = if ($version.IsPrerelease) { 'pre-release' } else { 'stable' }
    Write-Host "Installer: target\installer\TSCS-Setup-x64.exe ($($version.Tag), $channel)"
} finally {
    Pop-Location
}
