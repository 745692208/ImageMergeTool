param([switch]$Test)

$ErrorActionPreference = 'Stop'
$previousPath = $env:PATH
$previousRustup = $env:RUSTUP_HOME
$previousCargo = $env:CARGO_HOME
Push-Location -LiteralPath $PSScriptRoot
try {
    # Prefer system Cargo, with a per-user portable toolchain as a fallback.
    if (-not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
        $kit = Join-Path $env:LOCALAPPDATA 'LS_ImageTool\rust-dev'
        if (-not (Test-Path -LiteralPath "$kit\cargo\bin\cargo.exe")) {
            throw 'Please install Rust stable and the Windows build tools outlined in README.md.'
        }
        $env:RUSTUP_HOME = "$kit\rustup"
        $env:CARGO_HOME = "$kit\cargo"
        $gnu = "$env:RUSTUP_HOME\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
        $env:PATH = "$kit\mingw64\bin;$gnu;$env:CARGO_HOME\bin;$previousPath"
    }
    if ($Test) {
        cargo test --release --locked
        if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }
    }
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $dist = New-Item -ItemType Directory -Path 'dist' -Force
    $out = Join-Path $dist.FullName 'LS 图像小工具.exe'
    Copy-Item -LiteralPath (Join-Path $target 'release\ls-image-tools.exe') -Destination $out -Force
    Get-Item -LiteralPath $out | Select-Object FullName, Length
} finally {
    Pop-Location
    $env:PATH = $previousPath
    $env:RUSTUP_HOME = $previousRustup
    $env:CARGO_HOME = $previousCargo
}
