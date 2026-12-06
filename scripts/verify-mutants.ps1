# Windows native; requires cargo-mutants 27.1.0 on PATH (see docs/verification.md).
# Don't pass intentionally corrupted pixel buffers to Direct2D/GlobalLock tests.
# Those tests always run in the unmutated suite.
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
$oldSeed = $env:PROPTEST_RNG_SEED
try {
    $env:PROPTEST_RNG_SEED = '42'
    $scope = 'Region::between|Pixels::(new|crop|size|len_for|dib|bytes|info)|bitmap_info|Shortcuts::unpack|Shortcut::validate|Bindings(<R>)?::(mode|apply)'
    cargo mutants -f src/pixels.rs -f src/platform/capture.rs -f src/session/hotkeys.rs -F $scope `
        -j 3 -t 30 -C=--locked -o target/verification/mutation -- -- --skip editor::tests --skip platform::clipboard::tests
    $code = $LASTEXITCODE
} finally {
    $env:PROPTEST_RNG_SEED = $oldSeed
    Pop-Location
}
exit $code
