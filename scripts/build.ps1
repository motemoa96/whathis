# 빌드한 PC의 폴더 경로가 남지 않는 whathis.exe를 만든다. 인수는 cargo에 그대로 넘긴다(예: --offline).
# 그냥 `cargo build --release`로 만들면 라이브러리 소스의 전체 경로가 오류 위치로 들어간다.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rust = rustc --print sysroot
if ($LASTEXITCODE) { throw 'rustc를 실행하지 못했습니다.' }

# 겹치면 뒤에 적은 것이 쓰인다.
$names = @("$env:USERPROFILE=/home", "$rust=/rust", "$cargo=/cargo", "$root=/whathis")
$flags = $names | ForEach-Object { "--remap-path-prefix=$_" }

$before = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    cargo build --release --locked @args
    if ($LASTEXITCODE) { throw '빌드하지 못했습니다.' }
    $folder = (cargo metadata --no-deps --locked --offline --format-version 1 | ConvertFrom-Json).target_directory
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $before
    Pop-Location
}
& "$PSScriptRoot\check-paths.ps1" (Join-Path $folder 'release\whathis.exe')
