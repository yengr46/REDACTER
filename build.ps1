# Builds redacter.exe and copies it to this folder.
#
#   .\build.ps1          Small, fully optimised exe. The last step is slow.
#   .\build.ps1 -Quick   Faster build for testing. Bigger exe, just as fast to use.
#
# The FIRST build also compiles the MuPDF C library from source: allow 10-20 minutes.
# Later builds reuse it and take a minute or two.
#
# Needs (one-off):
#   - Visual Studio Build Tools with "Desktop development with C++" (MSVC + MSBuild)
#   - LLVM, for libclang:   winget install LLVM.LLVM
#
# Build files go on this PC's local drive (%LOCALAPPDATA%\redacter-target), not on the
# network share, which is slow to build on.
param([switch]$Quick, [int]$Jobs = 0)

# MuPDF's build needs libclang. Find it if LIBCLANG_PATH isn't already set.
if (-not $env:LIBCLANG_PATH) {
    foreach ($d in @("$env:ProgramFiles\LLVM\bin", "${env:ProgramFiles(x86)}\LLVM\bin")) {
        if (Test-Path (Join-Path $d 'libclang.dll')) { $env:LIBCLANG_PATH = $d; break }
    }
}
if (-not $env:LIBCLANG_PATH) {
    Write-Host "libclang.dll not found. Install LLVM once with:  winget install LLVM.LLVM" -ForegroundColor Red
    Write-Host "then open a new PowerShell window and run this script again."
    exit 1
}

$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'redacter-target'
$buildProfile = if ($Quick) { 'quick' } else { 'release' }
$cargoArgs = @('build', '--profile', $buildProfile)
if ($Jobs -gt 0) { $cargoArgs += @('-j', $Jobs) }

$start = Get-Date
# Build this project, whatever folder the script was run from.
Push-Location $PSScriptRoot
try { cargo @cargoArgs } finally { Pop-Location }
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$exe = Join-Path $env:CARGO_TARGET_DIR "$buildProfile\redacter.exe"
$dest = Join-Path $PSScriptRoot 'redacter.exe'
try {
    Copy-Item $exe $dest -Force -ErrorAction Stop
} catch {
    Write-Host "Built OK, but could not replace $dest - is REDACTER still open? Close it and run this again." -ForegroundColor Red
    Write-Host "The new exe is here meanwhile: $exe"
    exit 1
}
$kb = [int]((Get-Item $dest).Length / 1KB)
$secs = [int]((Get-Date) - $start).TotalSeconds
Write-Host "Copied $buildProfile redacter.exe ($kb KB) to $PSScriptRoot in $secs s"
