# build.ps1로 만든 whathis.exe와 문서를 ZIP으로 묶고 SHA-256 파일을 함께 만든다.
# 태그를 주면 Cargo.toml의 버전과 같은지 먼저 본다. 결과는 빌드 폴더의 dist에 놓인다.
param([string]$Tag)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$manifest = Join-Path $root 'Cargo.toml'
$about = cargo metadata --no-deps --locked --offline --format-version 1 --manifest-path $manifest | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Cargo.toml을 읽지 못했습니다.' }
$version = $about.packages[0].version
if ($Tag -and $Tag -cne "v$version") { throw "태그 $Tag 와 Cargo.toml의 버전 $version 이 다릅니다." }

$dist = Join-Path $about.target_directory 'dist'
if (Test-Path -LiteralPath $dist) { Remove-Item -LiteralPath $dist -Recurse -Force }
$null = New-Item -ItemType Directory $dist
$zip = Join-Path $dist "whathis-$version-windows-x64.zip"
$files = @(Join-Path $about.target_directory 'release\whathis.exe')
$files += 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'PRIVACY.md', 'README.md' | ForEach-Object { Join-Path $root $_ }
Compress-Archive -LiteralPath $files -DestinationPath $zip
& "$PSScriptRoot\check-paths.ps1" $files[0] $zip

# 정한 파일만 들어 있어야 한다. Microsoft 런타임 DLL 같은 다른 파일이 섞이면 실패한다.
$opened = [IO.Compression.ZipFile]::OpenRead($zip)
$inside = @($opened.Entries | ForEach-Object FullName | Sort-Object)
$opened.Dispose()
$expected = @($files | Split-Path -Leaf | Sort-Object)
if (($inside -join '|') -cne ($expected -join '|')) { throw "ZIP에 든 파일이 다릅니다: $($inside -join ', ')" }

$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText("$zip.sha256", "$hash  $(Split-Path $zip -Leaf)`n")
Write-Host "$hash  $zip"
