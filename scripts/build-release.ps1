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

$procs = @(Get-CimInstance Win32_Process -Filter "Name = 'oled-veil.exe'" -ErrorAction SilentlyContinue)
if ($procs.Count -gt 0) {
    $mainProcs = @($procs | Where-Object { $_.CommandLine -notmatch '--watchdog' })
    $watchdogProcs = @($procs | Where-Object { $_.CommandLine -match '--watchdog' })

    if ($mainProcs.Count -gt 0) {
        Write-Host "Stopping running oled-veil process..." -ForegroundColor Yellow
        foreach ($p in $mainProcs) {
            Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
        }
        if ($watchdogProcs.Count -gt 0) {
            for ($i = 0; $i -lt 20; $i++) {
                $still = @(Get-Process -Name "oled-veil" -ErrorAction SilentlyContinue)
                if ($still.Count -eq 0) { break }
                Start-Sleep -Milliseconds 100
            }
        } else {
            Start-Sleep -Milliseconds 300
        }
    }
}

$remaining = @(Get-Process -Name "oled-veil" -ErrorAction SilentlyContinue)
if ($remaining.Count -gt 0) {
    Write-Host "Stopping remaining oled-veil process..." -ForegroundColor Yellow
    $remaining | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 200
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
