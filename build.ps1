param([switch]$DebugBuild)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$localCargo = Join-Path $PSScriptRoot '.tools\cargo\bin\cargo.exe'
if (Test-Path -LiteralPath $localCargo) {
    $env:CARGO_HOME = Join-Path $PSScriptRoot '.tools\cargo'
    $env:RUSTUP_HOME = Join-Path $PSScriptRoot '.tools\rustup'
    $cargo = $localCargo
} else {
    $cargo = (Get-Command cargo -ErrorAction Stop).Source
}
$arguments = @('build', '--locked')
$profile = 'debug'
if (-not $DebugBuild) {
    $arguments += '--release'
    $profile = 'release'
}
& $cargo @arguments
if ($LASTEXITCODE -ne 0) { throw 'Rust build failed.' }
$outputDirectory = Join-Path $PSScriptRoot 'dist'
New-Item -ItemType Directory -Path $outputDirectory -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot "target\$profile\menyoo-cn-installer.exe") -Destination (Join-Path $outputDirectory 'Menyoo-Installer.exe') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'LICENSE') -Destination $outputDirectory -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'vendor\LICENSE-Menyoo.txt') -Destination $outputDirectory -Force
Write-Host "Build complete: $outputDirectory"
