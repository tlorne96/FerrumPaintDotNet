# Build the Windows installer: dist\FerrumPaint-<version>-Setup.exe
# Needs Rust and Inno Setup 6 (winget install JRSoftware.InnoSetup).
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $repo
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $repo 'target' }
cargo build --locked --release
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found. Install it with: winget install JRSoftware.InnoSetup' }
# Resource updates can fail inside synced/protected Documents folders. Stage beside Cargo's output.
$output = [IO.Path]::GetFullPath((Join-Path $env:CARGO_TARGET_DIR 'installer'))
New-Item -ItemType Directory -Force $output | Out-Null
& $iscc /Qp "/O$output" "/DAppVersion=$version" "/DExePath=$env:CARGO_TARGET_DIR\release\ferrum-paint.exe" packaging\windows\ferrum-paint.iss
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
New-Item -ItemType Directory -Force (Join-Path $repo 'dist') | Out-Null
Copy-Item -LiteralPath (Join-Path $output "FerrumPaint-$version-Setup.exe") -Destination (Join-Path $repo "dist\FerrumPaint-$version-Setup.exe") -Force
Write-Host "Built dist\FerrumPaint-$version-Setup.exe"
