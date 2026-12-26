#requires -Version 7.2
# 使用当前用户的 Windows DPAPI 加密保管发布密钥。只有验证公钥属于公开源码。
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$publisherPath = Join-Path $env:LOCALAPPDATA 'RustDesktopOrganizer.Publisher'
$privateKeyFile = Join-Path $publisherPath 'updates-p256.dpapi'
$publicKeyFile = Join-Path $PSScriptRoot 'update-public-key.hex'

function Get-OrganizerPublicKey([Security.Cryptography.ECDsa]$Key) {
    $point = $Key.ExportParameters($false).Q
    return [Convert]::ToHexString([byte[]](@(4) + $point.X + $point.Y))
}

function New-OrganizerPublisher {
    if ((Test-Path -LiteralPath $privateKeyFile) -or (Test-Path -LiteralPath $publicKeyFile)) {
        throw '已有发布密钥或公钥。请保留首版签名身份，禁止覆盖。'
    }
    $key = [Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    try {
        $secretBytes = $key.ExportPkcs8PrivateKey()
        try {
            $cipher = [Security.Cryptography.ProtectedData]::Protect($secretBytes, $null, 'CurrentUser')
        } finally { [Array]::Clear($secretBytes, 0, $secretBytes.Length) }
        [void][IO.Directory]::CreateDirectory($publisherPath)
        $stream = [IO.File]::Open($privateKeyFile, 'CreateNew', 'Write', 'None')
        try { $stream.Write($cipher, 0, $cipher.Length) } finally { $stream.Dispose() }
        [IO.File]::WriteAllText($publicKeyFile, (Get-OrganizerPublicKey $key) + [Environment]::NewLine, [Text.Encoding]::ASCII)
    } finally { $key.Dispose() }
}

function Open-OrganizerPublisher {
    if (!(Test-Path -LiteralPath $privateKeyFile) -or !(Test-Path -LiteralPath $publicKeyFile)) {
        throw '缺少本机签名密钥或仓库公钥。不能以新密钥代替原发布者签署更新。'
    }
    $key = [Security.Cryptography.ECDsa]::Create()
    try {
        $secretBytes = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($privateKeyFile), $null, 'CurrentUser')
        try {
            $read = 0
            $key.ImportPkcs8PrivateKey($secretBytes, [ref]$read)
        } finally { [Array]::Clear($secretBytes, 0, $secretBytes.Length) }
        if ((Get-OrganizerPublicKey $key) -cne [IO.File]::ReadAllText($publicKeyFile).Trim()) {
            throw '发布密钥与应用内置公钥不一致，已停止打包。'
        }
        return $key
    } catch { $key.Dispose(); throw }
}
