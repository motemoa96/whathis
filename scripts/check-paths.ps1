# 파일에 이 PC의 폴더 경로가 있으면 실패한다. ZIP이면 압축을 풀어 안의 파일을 하나씩 본다.
# 찾을 이름은 실행 환경에서 읽는다. UTF-8과 UTF-16으로 적힌 것을 대소문자와 구분선에 상관없이 찾는다.
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Path)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem

$folders = [ordered]@{
    '사용자 폴더'   = $env:USERPROFILE
    'cargo 폴더'    = $env:CARGO_HOME
    'rustup 폴더'   = $env:RUSTUP_HOME
    '소스 폴더'     = Split-Path $PSScriptRoot
    '빌드 폴더'     = $env:CARGO_TARGET_DIR
    '임시 폴더'     = $env:TEMP
    '사용자 이름'   = "\$env:USERNAME\"
    '모든 사용자 폴더' = ':\Users\'
    'cargo 보관함'  = '.cargo\registry'
    'rustup 도구'   = '.rustup\toolchains'
}
# 바이트 하나를 글자 하나로 읽어 어떤 파일이든 글처럼 찾는다.
$bytes = [Text.Encoding]::GetEncoding(28591)
$sought = foreach ($name in $folders.Keys) {
    $folder = $folders[$name]
    if (-not $folder -or $folder -eq '\\') { continue }
    foreach ($encoding in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
        [pscustomobject]@{
            Name = "$name, $($encoding.WebName)"
            Text = $bytes.GetString($encoding.GetBytes($folder)).Replace('/', '\')
        }
    }
}

$script:found = $false
function Find-Folder([string]$Label, [byte[]]$Contents) {
    # 찾는 글과 똑같이 바꿔 한 경로에 두 구분선이 섞여 있어도 찾는다.
    $all = $bytes.GetString($Contents).Replace('/', '\')
    foreach ($one in $sought) {
        $count = 0
        $at = $all.IndexOf($one.Text, [StringComparison]::OrdinalIgnoreCase)
        while ($at -ge 0) {
            $count++
            $at = $all.IndexOf($one.Text, $at + 1, [StringComparison]::OrdinalIgnoreCase)
        }
        if ($count) {
            Write-Host "${Label}: $($one.Name) ${count}개"
            $script:found = $true
        }
    }
}

foreach ($file in $Path) {
    $file = (Resolve-Path -LiteralPath $file).ProviderPath
    $name = Split-Path $file -Leaf
    Find-Folder $name ([IO.File]::ReadAllBytes($file))
    if ([IO.Path]::GetExtension($file) -ne '.zip') { continue }
    $zip = [IO.Compression.ZipFile]::OpenRead($file)
    try {
        foreach ($entry in $zip.Entries) {
            $copy = New-Object IO.MemoryStream
            $stream = $entry.Open()
            $stream.CopyTo($copy)
            $stream.Dispose()
            Find-Folder "$name > $($entry.FullName)" $copy.ToArray()
        }
    } finally {
        $zip.Dispose()
    }
}
if ($script:found) { throw '폴더 경로가 남아 있습니다.' }
Write-Host "폴더 경로 없음: $($Path -join ', ')"
