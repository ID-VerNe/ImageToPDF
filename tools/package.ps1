# 打包绿色版目录：dist\ImageToPDF
# 用法：powershell -ExecutionPolicy Bypass -File tools\package.ps1
#      加 -SkipBuild 可复用已有 release 产物
param([switch]$SkipBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $SkipBuild) {
    cargo build --release -p img2pdf-cli -p img2pdf-gui
    if ($LASTEXITCODE -ne 0) { throw "cargo build 失败" }
}

$dist = Join-Path $root 'dist\ImageToPDF'
New-Item -ItemType Directory -Force -Path $dist | Out-Null

Copy-Item 'target\release\img2pdf.exe' $dist -Force
Copy-Item 'target\release\img2pdf-gui.exe' $dist -Force
Copy-Item 'packaging\使用说明.txt' $dist -Force

Get-ChildItem $dist | Select-Object Name, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 2) } } | Format-Table -AutoSize
Write-Host "输出目录：$dist"
