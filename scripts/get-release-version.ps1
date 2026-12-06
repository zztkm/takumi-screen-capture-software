[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $PackageVersion,
    [string] $Tag
)

$expectedTag = "v$PackageVersion"
if ($PSBoundParameters.ContainsKey('Tag') -and $Tag -cne $expectedTag) {
    throw "Release tag '$Tag' does not match package version '$PackageVersion' (expected '$expectedTag')."
}

$pattern = '\A[1-9][0-9]{3}\.(?:[1-9]|1[0-2])\.(?<micro>0|[1-9][0-9]{0,4})(?<dev>-dev(?:\.[1-9][0-9]*)?)?\z'
# Windows file version resources store each numeric part in 16 bits.
if ($PackageVersion -cmatch $pattern -and [int]$Matches.micro -le [uint16]::MaxValue) {
    return [pscustomobject]@{
        Version = $PackageVersion
        Tag = $expectedTag
        IsPrerelease = $Matches.ContainsKey('dev')
    }
}
throw "Invalid TSCS CalVer version '$PackageVersion'. Expected YYYY.MM.MICRO or YYYY.MM.MICRO-dev[.N]."
