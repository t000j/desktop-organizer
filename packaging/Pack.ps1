#requires -Version 7.2
param([switch]$SkipBuild)

. (Join-Path $PSScriptRoot 'Publisher.ps1')
$root = Split-Path -Parent $PSScriptRoot
$appId = 'RustDesktopOrganizer.App'
$channel = 'win-x64'
$vpk = Join-Path $root '.tools\vpk\vpk.exe'
$binaryDir = Join-Path $root 'target\x86_64-pc-windows-msvc\release'
$exe = 'desktop-organizer.exe'

function Write-OrganizerNotices($Packages, [string]$File) {
    $text = [Text.StringBuilder]::new()
    [void]$text.AppendLine('Third-party software and notices for Rust Desktop Organizer (Windows x64)')
    foreach ($pkg in ($Packages | Sort-Object name, version)) {
        if ($pkg.name -eq 'desktop-organizer') { continue }
        [void]$text.AppendLine().AppendLine("===== $($pkg.name) $($pkg.version) | $($pkg['license']) =====")
        if ($pkg['repository']) { [void]$text.AppendLine($pkg['repository']) }
        $files = @(Get-ChildItem -LiteralPath (Split-Path -Parent $pkg.manifest_path) -File |
            Where-Object { $_.Name -match '^(license|licence|copying|notice|copyright)([-._]|$)' } | Sort-Object Name)
        if (!$files.Count) {
            if ($pkg.name -notin @('velopack', 'webview2-com', 'webview2-com-macros', 'webview2-com-sys')) {
                throw "需要补充第三方许可文件 $($pkg.name)"
            }
            [void]$text.AppendLine('See supplemental license texts below.')
        }
        foreach ($fileItem in $files) { [void]$text.AppendLine($fileItem.Name).AppendLine([IO.File]::ReadAllText($fileItem.FullName)) }
    }
    foreach ($extra in (Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'licenses') -File | Sort-Object Name)) {
        [void]$text.AppendLine().AppendLine("===== $($extra.Name) =====").AppendLine([IO.File]::ReadAllText($extra.FullName))
    }
    [IO.File]::WriteAllText($File, $text.ToString())
}

function New-OrganizerSignedIndex([string]$Feed) {
    $key = Open-OrganizerPublisher
    try {
        $hash = [Security.Cryptography.HashAlgorithmName]::SHA256
        $format = [Security.Cryptography.DSASignatureFormat]::IeeeP1363FixedFieldConcatenation
        $sig = $key.SignData([Text.Encoding]::UTF8.GetBytes($Feed), $hash, $format)
        $json = [ordered]@{ feed = $Feed; signature = [int[]]$sig } | ConvertTo-Json -Depth 6 -Compress
        $saved = $json | ConvertFrom-Json -AsHashtable
        if ([Text.Encoding]::UTF8.GetByteCount($json) -gt 524288 -or $saved.signature.Count -ne 64 -or
            !$key.VerifyData([Text.Encoding]::UTF8.GetBytes($saved.feed), [byte[]]$saved.signature, $hash, $format)) {
            throw '更新清单过大或签名校验失败，已停止发布。'
        }
        return $json
    } finally { $key.Dispose() }
}

Push-Location -LiteralPath $root
try {
    if (!(Test-Path -LiteralPath $vpk)) { throw '请按发布文档安装 vpk 1.2.161 到 .tools\vpk。' }
    if (!$SkipBuild) { & (Join-Path $PSScriptRoot 'Build.ps1') }
    $metadata = cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw '无法确定当前版本及依赖许可。' }
    $packages = ($metadata | ConvertFrom-Json -AsHashtable).packages
    $version = ($packages | Where-Object { $_.name -eq 'desktop-organizer' }).version
    if ($version -cnotmatch '^\d+\.\d+\.\d+$') { throw '仅允许打包三段式稳定版本。' }
    $notes = Join-Path $PSScriptRoot "notes\$version.md"
    $final = Join-Path $root "Releases\v$version"
    if (!(Test-Path -LiteralPath $notes)) { throw "请先填写版本说明 $notes" }
    if (Test-Path -LiteralPath $final) { throw "发布目录已存在，不覆盖 $final" }
    $binary = Get-Item -LiteralPath (Join-Path $binaryDir $exe)
    if ($binary.VersionInfo.ProductVersion -cne $version) { throw "程序与 Cargo 版本不一致，请重新编译。实际版本 $($binary.VersionInfo.ProductVersion)" }
    $icon = Get-ChildItem -Path (Join-Path $binaryDir 'build\desktop-organizer-*\out\desktop-organizer.ico') -File |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    $temp = Join-Path $root ('target\package\' + [guid]::NewGuid().ToString('N'))
    $app = [IO.Directory]::CreateDirectory((Join-Path $temp 'app')).FullName
    $out = [IO.Directory]::CreateDirectory((Join-Path $temp 'out')).FullName
    Copy-Item -LiteralPath $binary.FullName -Destination $app
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $app 'LICENSE.txt')
    Write-OrganizerNotices $packages (Join-Path $app 'THIRD-PARTY-NOTICES.txt')

    & $vpk pack --packId $appId --packVersion $version --packDir $app --mainExe $exe --channel $channel --runtime win-x64 `
        --packTitle 'Rust 桌面整理器' --packAuthors 't000j' --icon $icon.FullName --framework 'webview2,vcredist143-x64' `
        --shortcuts StartMenuRoot --delta None --outputDir $out --releaseNotes $notes
    if ($LASTEXITCODE -ne 0) { throw 'Velopack 打包失败。' }
    $indexName = "releases.$channel.json"
    $feed = [IO.File]::ReadAllText((Join-Path $out $indexName))
    $assets = ($feed | ConvertFrom-Json -AsHashtable).Assets
    $asset = $assets[0]
    if ($assets.Count -ne 1 -or $asset.Type -ne 'Full' -or $asset.PackageId -cne $appId -or $asset.Version -cne $version -or
        $asset.FileName -cnotin @("$appId-$version-full.nupkg", "$appId-$version-$channel-full.nupkg")) {
        throw '生成的更新清单不符合客户端的发布通道或文件名要求。'
    }
    $package = Get-Item -LiteralPath (Join-Path $out $asset.FileName)
    $setup = @(Get-ChildItem -LiteralPath $out -Filter '*-Setup.exe' -File)
    if ($setup.Count -ne 1 -or $package.Length -ne $asset.Size -or $package.Length -gt 256MB -or
        (Get-FileHash -LiteralPath $package.FullName -Algorithm SHA256).Hash -ne $asset.SHA256) {
        throw '安装包或更新包校验失败。'
    }
    # 此版本 Velopack 将完整包附在 Setup.exe 末尾。向导复用同一份字节进行离线升级，格式变化时拒绝发布。
    $payload = [IO.File]::ReadAllBytes($setup[0].FullName)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        if ($payload.Length -le $package.Length -or
            [Convert]::ToHexString($sha.ComputeHash($payload, ($payload.Length - $package.Length), $package.Length)) -ne $asset.SHA256) {
            throw 'Velopack 安装器中的完整包与更新包不一致。'
        }
    } finally { $sha.Dispose() }
    & (Join-Path $PSScriptRoot 'Build.ps1') -InstallerPayload $setup[0].FullName -PackageSize $package.Length
    $wizard = Get-Item -LiteralPath (Join-Path $binaryDir 'organizer-setup.exe')
    if ($wizard.VersionInfo.ProductVersion -cne $version -or $wizard.Length -le $payload.Length) { throw '安装向导版本或大小不正确。' }
    $signed = New-OrganizerSignedIndex $feed
    $bundle = [IO.Directory]::CreateDirectory((Join-Path $temp 'publish')).FullName
    Copy-Item -LiteralPath $wizard.FullName -Destination (Join-Path $bundle 'Desktop-Organizer-Setup.exe')
    Copy-Item -LiteralPath $package.FullName -Destination $bundle
    [IO.File]::WriteAllText((Join-Path $bundle $indexName), $feed)
    [IO.File]::WriteAllText((Join-Path $bundle "updates.$channel.json"), $signed)
    $sums = foreach ($file in (Get-ChildItem -LiteralPath $bundle -File | Sort-Object Name)) {
        (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant() + '  ' + $file.Name
    }
    [IO.File]::WriteAllLines((Join-Path $bundle 'SHA256SUMS.txt'), [string[]]$sums)
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $final))
    [IO.Directory]::Move($bundle, $final)
    Write-Host "请将以下文件一同发布到 v$version 正式版"
    Get-ChildItem -LiteralPath $final -File | Select-Object Name, Length
} finally { Pop-Location }
