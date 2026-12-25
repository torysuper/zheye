$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    Write-Host "==> Running Windows Release tests..."
    cargo test --locked --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "==> Building Windows Release binary (static CRT + embedded icon)..."
    cargo build --locked --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $srcExe = Join-Path $repoRoot "target\release\zheye.exe"
    if (-not (Test-Path -LiteralPath $srcExe)) {
        throw "Expected binary not found: $srcExe"
    }

    $distDir = Join-Path $repoRoot "target\dist"
    if (Test-Path -LiteralPath $distDir) {
        Remove-Item -LiteralPath $distDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $distDir | Out-Null

    $standaloneExe = Join-Path $distDir "zheye-windows-x64.exe"
    $portableZip = Join-Path $distDir "zheye-windows-x64.zip"

    Copy-Item -LiteralPath $srcExe -Destination $standaloneExe -Force

    # Stage clean zip containing only zheye.exe (never bundles local ocr/ runtime DLLs).
    $stageDir = Join-Path $distDir "stage"
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    Copy-Item -LiteralPath $srcExe -Destination (Join-Path $stageDir "zheye.exe") -Force
    Compress-Archive -Path (Join-Path $stageDir "zheye.exe") -DestinationPath $portableZip -Force
    Remove-Item -LiteralPath $stageDir -Recurse -Force

    $sumsFile = Join-Path $distDir "SHA256SUMS.txt"
    $lines = foreach ($f in @($standaloneExe, $portableZip)) {
        $h = (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant()
        $name = Split-Path -Leaf $f
        "$h  $name"
    }
    [System.IO.File]::WriteAllLines($sumsFile, $lines, (New-Object System.Text.UTF8Encoding $false))

    Write-Host "==> Packaged artifacts in ${distDir}:"
    Get-Content -LiteralPath $sumsFile
} finally {
    Pop-Location
}
