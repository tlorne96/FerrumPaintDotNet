param(
    [Parameter(Mandatory=$true)][string]$Installer,
    [Parameter(Mandatory=$true)][string]$Executable,
    [Parameter(Mandatory=$true)][string]$Version,
    [Parameter(Mandatory=$true)][ValidateSet('0','1')][string]$AllUsers
)
$ErrorActionPreference = 'Stop'
function ConvertTo-InstallerPath([string]$Path) {
    # Rust canonical paths use the Win32 extended namespace, which PowerShell
    # 5.1's filesystem provider cannot reliably handle (Join-Path: null drive).
    if ($Path.StartsWith('\\?\UNC\', [StringComparison]::OrdinalIgnoreCase)) {
        return '\\' + $Path.Substring(8)
    }
    if ($Path.StartsWith('\\?\', [StringComparison]::Ordinal)) {
        $normal = $Path.Substring(4)
        if ($normal -notmatch '^[A-Za-z]:\\') { throw 'Unsupported Windows device path. No installation performed.' }
        return $normal
    }
    if ($Path.StartsWith('\\.\', [StringComparison]::Ordinal)) { throw 'Unsupported Windows device path. No installation performed.' }
    return $Path
}
try {
    $Installer = ConvertTo-InstallerPath $Installer
    $Executable = ConvertTo-InstallerPath $Executable
    $dir = [IO.Path]::GetDirectoryName($Executable)
    if (-not (Test-Path -LiteralPath (Join-Path $dir 'unins000.exe'))) { throw 'Missing existing installation. Refusing to install elsewhere.' }
    $scope = if ($AllUsers -eq '1') { '/ALLUSERS' } else { '/CURRENTUSER' }
    $arguments = @('/SP-', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOCLOSEAPPLICATIONS', '/NOFORCECLOSEAPPLICATIONS', '/NORESTARTAPPLICATIONS', '/RESTARTEXITCODE=3010', $scope, ('/DIR="' + $dir + '"'), ('/LOG="' + (Join-Path ([IO.Path]::GetDirectoryName($Installer)) 'installer.log') + '"'))
    if ($AllUsers -eq '1') {
        # UAC is the system prompt. The app never asks for or stores administrator credentials.
        $p = Start-Process -FilePath $Installer -ArgumentList $arguments -Verb RunAs -Wait -PassThru
    } else {
        $p = Start-Process -FilePath $Installer -ArgumentList $arguments -Wait -PassThru
    }
    if ($p.ExitCode -eq 3010) { throw 'Windows requires a restart to finish the upgrade. The updater will not reboot your PC.' }
    if ($p.ExitCode -ne 0) { throw ('Installer failed or was cancelled (exit code ' + $p.ExitCode + ').') }
    $actual = (Get-Item -LiteralPath $Executable).VersionInfo.ProductVersion
    if ($actual -ne $Version) { throw ('Installed version did not match the downloaded release: ' + $actual) }
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    [Console]::Error.WriteLine($_.InvocationInfo.PositionMessage)
    exit 1
}
