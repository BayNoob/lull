# Rebuilds the browser playground runtime and copies it into docs/assets.
#
# Requires a Rust toolchain with the wasm32-unknown-unknown target:
#   rustup target add wasm32-unknown-unknown
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts/playground/build-playground.ps1

$ErrorActionPreference = "Stop"

$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Push-Location $root
try {
    $env:RUSTFLAGS = "-C strip=symbols"
    cargo build --release -p lull-wasm --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

    $built = Join-Path $root "target\wasm32-unknown-unknown\release\lull_wasm.wasm"
    $dest = Join-Path $root "docs\assets\lull-playground.wasm"
    Copy-Item $built $dest -Force
    $size = (Get-Item $dest).Length
    Write-Host ("wrote docs/assets/lull-playground.wasm ({0:N0} bytes)" -f $size)

    node (Join-Path $PSScriptRoot "test-playground.js")
    if ($LASTEXITCODE -ne 0) { throw "playground smoke test failed" }
} finally {
    Pop-Location
}
