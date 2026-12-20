param(
    [switch]$RunGpu
)

$ErrorActionPreference = "Stop"
$root = "D:\Flare"
$env:CARGO_HOME = "$root\.toolchain\cargo"
$env:RUSTUP_HOME = "$root\.toolchain\rustup"
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
$env:TEMP = "$root\.tmp"
$env:TMP = "$root\.tmp"
$env:PYO3_PYTHON = "C:\Users\mirac\.rhinocode\py39-rh8\python.exe"
$env:FLARE_GLSLANG = "$root\.downloads\glslang-main-20261123\extracted\bin\glslang.exe"
$binutils = "$root\.downloads\msys2-binutils-20261123\extracted\mingw64\bin"
$zlib = "$root\.downloads\msys2-zlib-20261123\extracted\mingw64\bin"
$env:PATH = "$env:CARGO_HOME\bin;$binutils;$zlib;$env:PATH"
$cargo = "$env:CARGO_HOME\bin\cargo.exe"
$manifest = "$root\engine\Cargo.toml"

function Invoke-Cargo {
    & $cargo @args
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo failed with exit code $LASTEXITCODE"
    }
}

Invoke-Cargo test --manifest-path $manifest -p flare-core -j 1
if ($RunGpu) {
    $env:FLARE_VULKAN_TEST = "1"
    Invoke-Cargo test --manifest-path $manifest -p flare-vulkan --test reference_validation -j 1 "--" --nocapture --test-threads=1
} else {
    Invoke-Cargo build --manifest-path $manifest -p flare-vulkan -j 1
}
Invoke-Cargo build --manifest-path $manifest -p flare-python --release -j 1
# Every changed native binary gets a new module version (see MODULE_SUFFIX in
# flare\native.py); an existing one is a rollback point and stays as it is.
$module = "$root\dist\_flare_engine.v26.cp39-win_amd64.pyd"
if (Test-Path $module) {
    throw "$module already exists; build under a new module version instead of overwriting it"
}
Copy-Item "$root\engine\target\release\_flare_engine.dll" $module
Write-Host "Native build complete. GPU tests requested: $([bool]$RunGpu)"
