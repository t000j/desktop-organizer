#requires -Version 7.2
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$originalPath = $env:PATH
$originalFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath $root
try {
    if (!(Get-Command cmake -ErrorAction SilentlyContinue)) {
        $finder = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
        if (Test-Path -LiteralPath $finder) {
            $cmake = & $finder -latest -products '*' -find 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe' | Select-Object -First 1
            if ($cmake) { $env:PATH = (Split-Path -Parent $cmake) + ';' + $env:PATH }
        }
    }
    $remap = @("--remap-path-prefix=$root=.", "--remap-path-prefix=$env:USERPROFILE=/builder")
    if ($originalFlags) { $remap = @($originalFlags) + $remap }
    $env:CARGO_ENCODED_RUSTFLAGS = $remap -join [char]31
    cargo build --locked --release --target x86_64-pc-windows-msvc --target-dir target
    if ($LASTEXITCODE -ne 0) { throw 'Windows x64 编译失败，已停止发布。' }
} finally {
    $env:PATH = $originalPath
    $env:CARGO_ENCODED_RUSTFLAGS = $originalFlags
    Pop-Location
}
