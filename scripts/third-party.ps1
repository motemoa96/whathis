# THIRD_PARTY_NOTICES.md를 만든다. 의존성이나 Rust 버전을 바꾸면 다시 돌린다.
# -Check를 주면 파일을 고치지 않고, 지금 저장된 파일이 최신인지만 본다.
# 라이선스 글은 내려받은 크레이트와 설치된 Rust에 든 파일을 그대로 옮긴다.
param([switch]$Check)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$version = (rustc --version).Split(' ')[1]
$rust = Join-Path (rustc --print sysroot) 'share\doc\rust'

function Read-Text([string]$Path) {
    (([IO.File]::ReadAllText($Path) -replace "`r", '') -replace '(?m)[ \t]+$', '').Trim("`n")
}

function Get-Crates([string]$Edges) {
    $lines = cargo tree --locked --manifest-path (Join-Path $root 'Cargo.toml') -e $Edges --target $target --prefix none --format '{p}|{l}'
    if ($LASTEXITCODE) { throw '의존성을 읽지 못했습니다.' }
    $found = [ordered]@{}
    foreach ($line in $lines) {
        if ($line -match '^(\S+) v(\S+).*\|(.*?)( \(\*\))?$' -and $Matches[1] -ne 'whathis') {
            $found["$($Matches[1]) $($Matches[2])"] = $Matches[3]
        }
    }
    $found
}

# 같은 글은 한 번만 싣고, 그 글을 쓰는 이름을 위에 모아 적는다.
$texts = [ordered]@{}
function Add-Text([string]$Name, [string]$Text) {
    if (-not $texts.Contains($Text)) { $texts[$Text] = New-Object Collections.Generic.List[string] }
    if (-not $texts[$Text].Contains($Name)) { $texts[$Text].Add($Name) }
}

function Format-Table($Crates, [string[]]$Names) {
    '| 이름 | 버전 | 라이선스 |'
    '| --- | --- | --- |'
    foreach ($key in $Names) {
        $name, $number = $key.Split(' ')
        "| [$name](https://crates.io/crates/$name/$number) | $number | $($Crates[$key]) |"
    }
}

$inside = Get-Crates 'normal,no-proc-macro'
$build = Get-Crates 'normal,build'
$all = Get-Crates 'normal,build,dev'
$order = [StringComparer]::Ordinal
$insideNames = [string[]]@($inside.Keys); [Array]::Sort($insideNames, $order)
$buildNames = [string[]]@($build.Keys | Where-Object { -not $inside.Contains($_) }); [Array]::Sort($buildNames, $order)
$testNames = [string[]]@($all.Keys | Where-Object { -not $build.Contains($_) }); [Array]::Sort($testNames, $order)

foreach ($key in $insideNames) {
    $folder = Get-Item (Join-Path $cargo "registry\src\*\$($key.Replace(' ', '-'))") | Select-Object -First 1
    if (-not $folder) { throw "$key 의 소스가 없습니다. cargo fetch를 먼저 실행하세요." }
    $files = @(Get-ChildItem -LiteralPath $folder.FullName -File)
    # 고를 수 있으면 MIT를 따른다.
    $license = @($files | Where-Object Name -Match '^license-mit(\.md)?$')
    if (-not $license) { $license = @($files | Where-Object Name -Match '^license(\.md)?$') }
    if (-not $license) { throw "$key 의 라이선스 파일을 찾지 못했습니다." }
    Add-Text $key (Read-Text $license[0].FullName)
    $files | Where-Object Name -EQ 'COPYRIGHT' | ForEach-Object { Add-Text "$key (COPYRIGHT)" (Read-Text $_.FullName) }
}

# Rust 표준 라이브러리가 이 대상에서 쓰는 바깥 크레이트
$notices = Read-Text (Join-Path $rust 'COPYRIGHT-library.html')
$standard = [ordered]@{}
foreach ($name in 'cfg-if', 'hashbrown', 'rustc-demangle', 'windows-link') {
    $entry = [regex]::Matches($notices, "(?s)<h3>\S+ $name-(\d[^<]*)</h3>(.*?)(?=<h3>|\z)") | Select-Object -Last 1
    if (-not $entry) { throw "Rust 표준 라이브러리의 고지에서 $name 을 찾지 못했습니다." }
    $license = [regex]::Match($entry.Groups[2].Value, '<b>License:</b> ([^<]*)').Groups[1].Value
    $text = [regex]::Match($entry.Groups[2].Value, '(?si)<code>license-mit</code></summary>\s*<pre>\n?(.*?)</pre>').Groups[1].Value
    if (-not $license -or -not $text) { throw "$name 의 라이선스 글을 찾지 못했습니다." }
    $key = "$name $($entry.Groups[1].Value)"
    $standard[$key] = $license
    Add-Text $key ([Net.WebUtility]::HtmlDecode($text).Trim("`n"))
}
# Rust의 MIT 글에는 저작권자 자리가 비어 있다. 같은 문서에 적힌 저작권자를 넣는다.
$mit = (Read-Text (Join-Path $rust 'licenses\MIT.txt')) -replace 'Copyright \(c\) <year> <copyright holders>', @'
Copyright (c) The Rust Project Developers (see https://thanks.rust-lang.org)
Copyright (c) 2014 Alex Crichton (library/backtrace)
Copyright (c) 2019 The Crossbeam Project Developers (library/std/src/sync/mpmc)
'@.Replace("`r", '')
Add-Text 'Rust 표준 라이브러리' $mit
Add-Text 'Rust 표준 라이브러리의 library/core/src/unicode' (Read-Text (Join-Path $rust 'licenses\Unicode-3.0.txt'))
$llvm = 'Rust 표준 라이브러리의 compiler-builtins (2003-2019 University of Illinois at Urbana-Champaign)'
Add-Text $llvm (Read-Text (Join-Path $rust 'licenses\Apache-2.0.txt'))
Add-Text $llvm (Read-Text (Join-Path $rust 'licenses\LLVM-exception.txt'))

$page = @(
    '# 다른 저작물 고지 (Third-party notices)'
    ''
    'whathis.exe에 들어가는 다른 사람의 코드와 그 라이선스입니다. whathis 자체의 라이선스는 `LICENSE`에 있습니다.'
    '여러 라이선스 가운데 고를 수 있는 것은 MIT를 따릅니다. 이 파일은 `scripts/third-party.ps1`이 만듭니다.'
    ''
    'This file lists the third-party code included in whathis.exe, followed by the full licence texts.'
    'Where a choice of licences is offered, whathis uses the MIT licence.'
    ''
    '## whathis.exe에 들어가는 라이브러리 (included in whathis.exe)'
    ''
    Format-Table $inside $insideNames
    ''
    "## Rust 표준 라이브러리 $version (included in whathis.exe)"
    ''
    '[Rust 프로젝트](https://github.com/rust-lang/rust)의 표준 라이브러리는 MIT 또는 Apache-2.0입니다. 예외는 다음과 같습니다.'
    ''
    '- `library/core/src/unicode`: Unicode-3.0, Copyright 1991-2024 Unicode, Inc'
    '- `compiler-builtins`: Apache-2.0 WITH LLVM-exception AND (Apache-2.0 OR MIT), Copyright 2003-2019 University of Illinois at Urbana-Champaign'
    ''
    '표준 라이브러리가 쓰는 크레이트:'
    ''
    Format-Table $standard @($standard.Keys)
    ''
    '## 그림'
    ''
    '`src/sample.png`은 [시험하기]에서 보내는 그림입니다. 이 프로젝트에서 직접 만든 합성 그림이며 다른 사람의 그림이나'
    '글꼴 파일은 들어 있지 않습니다. whathis와 같은 라이선스를 따릅니다.'
    ''
    '`assets/whathis.ico`와 `assets/icon.svg`는 앱 아이콘입니다. 이 프로젝트에서 도형으로 그렸으며 다른 사람의 그림이나'
    '글꼴 파일은 들어 있지 않습니다. whathis와 같은 라이선스를 따릅니다.'
    ''
    '## 빌드할 때만 쓰는 것 (build only, not in whathis.exe)'
    ''
    '코드를 만들어 주는 도구입니다. 도구 자체는 whathis.exe에 들어가지 않습니다.'
    ''
    Format-Table $build $buildNames
    ''
    '## 시험할 때만 쓰는 것 (tests only, not in whathis.exe)'
    ''
    Format-Table $all $testNames
    ''
    '## 라이선스 전문 (licence texts)'
    foreach ($text in $texts.Keys) {
        ''
        "### $($texts[$text] -join ', ')"
        ''
        '```text'
        $text
        '```'
    }
) -join "`n"
$page += "`n"

$file = Join-Path $root 'THIRD_PARTY_NOTICES.md'
if ($Check) {
    if (-not (Test-Path -LiteralPath $file) -or ([IO.File]::ReadAllText($file) -replace "`r", '') -cne $page) {
        throw 'THIRD_PARTY_NOTICES.md가 지금 의존성과 다릅니다. scripts/third-party.ps1을 돌리세요.'
    }
    Write-Host 'THIRD_PARTY_NOTICES.md가 최신입니다.'
} else {
    [IO.File]::WriteAllText($file, $page)
    Write-Host "$($insideNames.Count)개 라이브러리, $($texts.Count)개 라이선스 글: $file"
}
