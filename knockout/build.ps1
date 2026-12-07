# build.ps1 — one-command rebuild of the knockout engine.
#   .\build.ps1            cargo build --release
#   .\build.ps1 -Install   ... and refresh the binary in the skill dir
[CmdletBinding()]
param(
    [switch]$Install,
    [string]$SkillDir = "C:\Users\Kai Yung\.orca\bots\comfyui\skills\visual-knockout"
)

$ErrorActionPreference = "Stop"
$root = $PSScriptRoot

Push-Location $root
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    if ($Install) {
        if (-not (Test-Path $SkillDir)) { throw "skill dir not found: $SkillDir" }
        Copy-Item "$root\target\release\knockout.exe" "$SkillDir\knockout.exe" -Force
        Write-Output "installed -> $SkillDir\knockout.exe"
    }
}
finally {
    Pop-Location
}