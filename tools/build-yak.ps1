param(
    [string]$Yak = "C:\Program Files\Rhino 8\System\Yak.exe",
    [string]$Gha = "D:\Flare\dist\FlareSolver.gha",
    [string]$Ffi = "D:\Flare\dist\flare_ffi.dll",
    [string]$Stage = "D:\Flare\.tmp\yak_stage",
    [string]$Out = "D:\Flare\dist"
)
# Builds the Yak package for Flare following the official layout
# (developer.rhino3d.com/guides/yak/the-anatomy-of-a-package):
#   manifest.yml + plugins (.gha) and their native/support DLLs at the top
#   level, docs in misc/.
# Yak installs the result into
#   %APPDATA%\McNeel\Rhinoceros\packages\<rhino>\<name>\<version>\
# where the .gha finds flare_ffi.dll next to itself (FlareNativeLoader).
$ErrorActionPreference = "Stop"
$root = "D:\Flare"

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Path $Stage | Out-Null
New-Item -ItemType Directory -Path (Join-Path $Stage "misc") | Out-Null

Copy-Item (Join-Path $root "yak\manifest.yml") $Stage
# Always ship the plugin as FlareSolver.gha: the package convention keeps one
# stable file name per platform and the DLL resolver looks next to it.
Copy-Item $Gha (Join-Path $Stage "FlareSolver.gha")
Copy-Item $Ffi $Stage
Copy-Item (Join-Path $root "dist\README.md") (Join-Path $Stage "misc")
Copy-Item (Join-Path $root "dist\THIRD_PARTY_NOTICES.md") (Join-Path $Stage "misc")
Copy-Item (Join-Path $root "dist\Foton-MIT.txt") (Join-Path $Stage "misc")
Copy-Item (Join-Path $root "INTERFACE.md") (Join-Path $Stage "misc")
# Chinese/English user guides and Agent manuals installed with the package.
$manuals = Join-Path $Stage "misc\manuals"
New-Item -ItemType Directory -Path $manuals | Out-Null
Copy-Item (Join-Path $root "docs\Flare_User_Guide_CN.md") (Join-Path $manuals "User_Guide_CN.md")
Copy-Item (Join-Path $root "docs\Flare_User_Guide_EN.md") (Join-Path $manuals "User_Guide_EN.md")
# Resolve the Chinese Agent manual by an ASCII wildcard so this script also runs
# correctly under Windows PowerShell 5.1 (which reads BOM-less UTF-8 as ANSI).
$manualCn = Get-ChildItem (Join-Path $root "docs") -Filter "Flare_1.12.7_*Agent*.md" |
    Where-Object { $_.Name -notlike "*_EN.md" } | Select-Object -First 1
if ($null -eq $manualCn) { throw "Chinese Agent manual not found in docs" }
Copy-Item $manualCn.FullName (Join-Path $manuals "Agent_Manual_CN.md") -ErrorAction Stop
Copy-Item (Join-Path $root "docs\Flare_1.12.7_Experiment_Invocation_Manual_Agent_EN.md") (Join-Path $manuals "Agent_Manual_EN.md") -ErrorAction Stop
# Yak package icon (manifest.yml: icon: flare-package-icon.png)
Copy-Item (Join-Path $root "yak/flare-package-icon.png") $Stage
# Grasshopper material Value List user objects. Yak installs .ghuser files
# into the package directory, which Grasshopper scans via UserObjectFolders.
$userObjects = Join-Path $root "dist\user_objects"
if (Test-Path $userObjects) {
    Copy-Item (Join-Path $userObjects "*.ghuser") $Stage
}
# Pre-wired .ghx/.gh workflows consumed by Flare Examples.
$templates = Join-Path $root "templates"
if (Test-Path $templates) {
    Copy-Item $templates $Stage -Recurse -Force
}

Push-Location $Stage
try {
    & $Yak build --platform win
    if ($LASTEXITCODE -ne 0) { throw "yak build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}

$package = Get-ChildItem $Stage -Filter "*.yak" | Select-Object -First 1
if ($null -eq $package) { throw "no .yak produced in $Stage" }
Copy-Item $package.FullName (Join-Path $Out $package.Name) -Force
Write-Output ("package: " + (Join-Path $Out $package.Name))
Write-Output ("contents: manifest.yml, FlareSolver.gha, flare_ffi.dll, *.ghuser, templates/, misc/")
