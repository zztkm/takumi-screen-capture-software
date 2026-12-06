$ErrorActionPreference = 'Stop'
$validate = Join-Path $PSScriptRoot 'get-release-version.ps1'

foreach ($version in '2026.12.0-dev', '2026.12.0-dev.1', '2026.12.0-dev.10') {
    $info = & $validate -PackageVersion $version -Tag "v$version"
    if (-not $info.IsPrerelease -or $info.Tag -cne "v$version" -or $info.Version -cne $version) {
        throw "Expected a pre-release with its full version and tag for '$version'."
    }
}
$stable = & $validate -PackageVersion '2027.1.0' -Tag 'v2027.1.0'
if ($stable.IsPrerelease) { throw 'Expected a stable release without a suffix.' }

$untagged = & $validate -PackageVersion '2027.1.65535-dev'
if (-not $untagged.IsPrerelease -or $untagged.Tag -cne 'v2027.1.65535-dev') {
    throw 'Expected an untagged local pre-release build to be valid.'
}

function Assert-Rejected($packageVersion, $tag) {
    try { & $validate -PackageVersion $packageVersion -Tag $tag | Out-Null }
    catch { return }
    throw "Expected rejection: version '$packageVersion', tag '$tag'."
}

foreach ($invalid in '0.1.0', '2026.13.0', '2027.01.0', '2026.12.01', '2026.12.65536',
                     '2026.12.0-dev.0', '2026.12.0-dev.01', '2026.12.0-dev.x', '2026.12.0-DEV',
                     '2026.12.0-rc.1', '2026.12.0+build') {
    Assert-Rejected $invalid "v$invalid"
}
Assert-Rejected '2026.12.0-dev.1' 'v2026.12.0'
Assert-Rejected '2026.12.0-dev.1' '2026.12.0-dev.1'
Assert-Rejected '2026.12.0-dev.1' 'V2026.12.0-dev.1'

Write-Host 'Release version checks passed.'
