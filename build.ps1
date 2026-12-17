param(
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path

# Auto-locate MinGW/w64devkit if windres.exe / dlltool.exe are not already on PATH
if (-not (Get-Command dlltool.exe -ErrorAction SilentlyContinue)) {
    $candidates = @(
        "E:\Tools\WinLibs\mingw64\bin",
        "E:\Tools\w64devkit\bin",
        "C:\w64devkit\bin",
        "C:\msys64\mingw64\bin",
        "C:\Users\Dawg 3\.gemini\antigravity\brain\94332365-9153-4e27-8323-6052a928d90f\scratch\w64devkit\bin"
    )
    foreach ($dir in $candidates) {
        if (Test-Path (Join-Path $dir "dlltool.exe")) {
            $env:PATH = "$dir;$env:PATH"
            Write-Host "Using MinGW toolchain at: $dir"
            break
        }
    }
}

if (-not $SkipTests) {
    Write-Host "Running Cargo test suite..."
    cargo test --manifest-path "$Root\Cargo.toml"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "Building optimized release binary..."
cargo build --release --manifest-path "$Root\Cargo.toml"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$Dist = Join-Path $Root "dist"
New-Item -ItemType Directory -Force $Dist | Out-Null
Copy-Item "$Root\target\release\osu-wave.exe" "$Dist\osu-wave.exe" -Force
if (Test-Path "$Root\target\release\WebView2Loader.dll") {
    Copy-Item "$Root\target\release\WebView2Loader.dll" "$Dist\WebView2Loader.dll" -Force
}

$exe = Get-Item "$Dist\osu-wave.exe"
Write-Host ("Packaged dist\osu-wave.exe ({0:N2} MB)" -f ($exe.Length / 1MB))
