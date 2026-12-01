<#
.SYNOPSIS
  Exercise windows.ps1 with a disposable Inno Setup installation and a unique AppId.
  No file associations, shortcuts, app launch, UAC or real Ferrum Paint registration.
#>
param(
    [Parameter(Mandatory=$true)][string]$Executable,
    [string]$Compiler = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
)
$ErrorActionPreference = 'Stop'
$version = (Get-Item -LiteralPath $Executable).VersionInfo.ProductVersion
if (-not $version) { throw 'The test executable needs ProductVersion metadata.' }
$root = Join-Path $env:LOCALAPPDATA ('ferrum-updater-test-' + [guid]::NewGuid().ToString('N'))
$install = Join-Path $root 'Installed copy with spaces'
$identity = '{' + [guid]::NewGuid().ToString().ToUpperInvariant() + '}'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\' + $identity + '_is1'
$utf8 = New-Object Text.UTF8Encoding($false)
New-Item -ItemType Directory -Path $root | Out-Null
$uninstaller = Join-Path $install 'unins000.exe'
try {
    foreach ($stage in @('before','after')) {
        $marker = Join-Path $root ($stage + '.txt')
        [IO.File]::WriteAllText($marker,$stage,$utf8)
        $iss = Join-Path $root ($stage + '.iss')
        $text = @"
[Setup]
AppId={$identity
AppName=Ferrum Updater Isolated Test
AppVersion=$version
DefaultDirName=$install
DefaultGroupName=Ferrum Updater Isolated Test
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=$root
OutputBaseFilename=$stage-Setup
Compression=lzma2
SolidCompression=yes
UninstallDisplayName=Ferrum Updater Isolated Test
CloseApplications=no
RestartApplications=no
[Files]
Source: "$Executable"; DestDir: "{app}"; DestName: "ferrum-paint.exe"; Flags: ignoreversion
Source: "$marker"; DestDir: "{app}"; DestName: "fixture.txt"; Flags: ignoreversion
"@
        [IO.File]::WriteAllText($iss,$text,$utf8)
        & $Compiler /Q $iss
        if ($LASTEXITCODE -ne 0) { throw ('Fixture compilation failed: ' + $stage) }
    }
    $baseline = Start-Process -FilePath (Join-Path $root 'before-Setup.exe') -ArgumentList @('/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/DIR="' + $install + '"')) -Wait -PassThru
    if ($baseline.ExitCode -ne 0) { throw 'Fixture baseline installation failed.' }
    $settings = Join-Path $install 'user-settings.txt'
    [IO.File]::WriteAllText($settings,'keep me',$utf8)
    if (-not (Test-Path -LiteralPath $uninstallKey)) { throw 'Missing isolated installer registration.' }
    & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'windows.ps1') -Installer (Join-Path $root 'after-Setup.exe') -Executable (Join-Path $install 'ferrum-paint.exe') -Version $version -AllUsers 0
    if ($LASTEXITCODE -ne 0) { throw 'The Windows updater script failed.' }
    if ([IO.File]::ReadAllText((Join-Path $install 'fixture.txt')) -ne 'after') { throw 'The new payload was not installed.' }
    if ([IO.File]::ReadAllText($settings) -ne 'keep me') { throw 'User settings were not preserved.' }
    $registered = (Get-ItemProperty -LiteralPath $uninstallKey).InstallLocation.TrimEnd('\')
    if ($registered -ne $install) { throw 'The installer changed its installation directory.' }
    # Deliberately wrong expected version must be reported as failure, not success.
    & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'windows.ps1') -Installer (Join-Path $root 'after-Setup.exe') -Executable (Join-Path $install 'ferrum-paint.exe') -Version '99.99.99' -AllUsers 0
    if ($LASTEXITCODE -eq 0) { throw 'A mismatched installed version was accepted.' }
    [IO.File]::WriteAllText((Join-Path $root 'result.txt'),'PASS: same directory, payload replaced, settings kept, version mismatch rejected; isolated current-user installation only.',$utf8)
    Write-Host ('PASS. Test log: ' + $root)
} finally {
    if (Test-Path -LiteralPath $uninstaller) {
        $removed = Start-Process -FilePath $uninstaller -ArgumentList @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART') -Wait -PassThru
        if ($removed.ExitCode -ne 0) { Write-Warning ('Isolated uninstaller returned ' + $removed.ExitCode) }
    }
    if (Test-Path -LiteralPath $install) { Remove-Item -LiteralPath $install -Recurse -Force }
    if (Test-Path -LiteralPath $uninstallKey) { Write-Warning ('Test registration remains at ' + $uninstallKey) }
}
