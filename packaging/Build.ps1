#requires -Version 7.2
param([string]$InstallerPayload, [long]$PackageSize)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$originalPath = $env:PATH
$originalFlags = $env:CARGO_ENCODED_RUSTFLAGS
$originalPayload = $env:ORGANIZER_SETUP_PAYLOAD
$originalSize = $env:ORGANIZER_PACKAGE_SIZE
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
    if ($InstallerPayload) {
        $env:ORGANIZER_SETUP_PAYLOAD = $InstallerPayload
        $env:ORGANIZER_PACKAGE_SIZE = $PackageSize
        # 安装向导和它的原生依赖都需静态链接，以便在尚未安装 VC++ 运行库时启动。
        $env:CARGO_ENCODED_RUSTFLAGS = ($remap + '-Ctarget-feature=+crt-static') -join [char]31
        cargo build --locked --release --target x86_64-pc-windows-msvc --target-dir target --features installer --bin organizer-setup
    } else {
        cargo build --locked --release --target x86_64-pc-windows-msvc --target-dir target --bin desktop-organizer
    }
    if ($LASTEXITCODE -ne 0) { throw 'Windows x64 编译失败，已停止发布。' }
} finally {
    $env:PATH = $originalPath
    $env:CARGO_ENCODED_RUSTFLAGS = $originalFlags
    $env:ORGANIZER_SETUP_PAYLOAD = $originalPayload
    $env:ORGANIZER_PACKAGE_SIZE = $originalSize
    Pop-Location
}
