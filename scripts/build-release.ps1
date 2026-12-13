$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$UiDir = Join-Path $RepoRoot "ui"
$CargoManifest = Join-Path $RepoRoot "src-tauri\Cargo.toml"

function Find-VcVars64 {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null
        if ($installPath) {
            $candidate = Join-Path $installPath "VC\Auxiliary\Build\vcvars64.bat"
            if (Test-Path $candidate) { return $candidate }
        }
    }
    $fallbacks = @(
        "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
        "C:\Program Files\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
        "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
        "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
    )
    foreach ($path in $fallbacks) {
        if (Test-Path $path) { return $path }
    }
    return $null
}

$running = Get-Process -Name "oled-veil" -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "Stopping running oled-veil process..." -ForegroundColor Yellow
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 300
}

Write-Host "[1/2] Building frontend (ui)..." -ForegroundColor Cyan
Push-Location $UiDir
try {
    & npm run build
    if ($LASTEXITCODE -ne 0) {
        throw "Frontend build failed with exit code $LASTEXITCODE."
    }
} finally {
    Pop-Location
}

Write-Host "[2/2] Building Rust release binary..." -ForegroundColor Cyan
$vcvars = Find-VcVars64
if ($vcvars) {
    & cmd /c "`"$vcvars`" && cargo build --release --manifest-path `"$CargoManifest`""
} else {
    & cargo build --release --manifest-path $CargoManifest
}
if ($LASTEXITCODE -ne 0) {
    throw "Cargo release build failed with exit code $LASTEXITCODE."
}

$outExe = Join-Path $RepoRoot "target\release\oled-veil.exe"
Write-Host "Release build complete: $outExe" -ForegroundColor Green
