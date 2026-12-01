# In-app updater: implementation and test status

The in-app updater was introduced in v0.1.9. This document records its initial Windows validation and the canonical-path failure found during the first real v0.1.9-to-v0.2.0 upgrade on 1 December 2026. Platform build/package results are available in [GitHub Actions](https://github.com/tlorne96/FerrumPaintDotNet/actions).

## User flow

**Help → Check for Updates… → Download update → Update and Restart** checks the latest stable release from the official FerrumPaintDotNet GitHub repository. The editor stays responsive while checking/downloading. The download must match the official asset name, HTTPS URL, SHA-256 digest and byte count. There are no automatic startup checks, scheduled checks or background installations.

Closing the update dialog does not discard a finished download. Reopening the menu retains it. Downloads have an explicit cancel button; a prepared download can also be discarded and checked again.

Before restart, all open documents are saved to verified native recovery snapshots, without overwriting their original files. Recovery includes layers, active layer, selections, document names/paths, clean or unsaved status, active document, zoom/pan, selected tool and primary/secondary colours. Existing persistent app settings are kept by the normal app settings mechanism. Pending edits are committed into the snapshot. Undo/redo history does not survive restart.

Windows updates the existing installer-managed directory and scope. Ubuntu package installs use the package manager and system authentication. Linux per-user installs replace the binary atomically with a rollback backup. macOS stages a new app bundle beside the existing app and retains a rollback bundle. Unsupported development/portable copies are not silently installed elsewhere.

## Tests completed

- `cargo test --offline --release`: **58 passed, 0 failed, 8 ignored**. The ignored tests include existing file/gallery/performance tests and the opt-in live updater test.
- `updater::tests::live_github_check_and_download`, run separately with `--ignored`: **1 passed**. Downloaded the current official Windows release and verified its digest/size. Did not execute its installer or change any real installation.
- Windows release executable built successfully. One pre-existing dead-code warning remains in `smart_clone.rs`.
- Update dialog launched with the explicit `FERRUM_CHECK_UPDATES=1` developer hook. An app-only PrintWindow screenshot confirmed the dialog layout and the real up-to-date response. No synthetic mouse driving was used.
- Windows updater script parsed successfully. Fixed PowerShell 5.1 incompatibility with `Split-Path -LiteralPath ... -Parent` by using .NET literal path parsing. Confirmed the release executable's ProductVersion is `0.1.9`; the isolated installer test also passed with this build.
- `packaging/updater/test-windows.ps1` passed using a disposable Inno Setup installation with a unique AppId, no shortcuts/file associations/app launch, and a directory containing spaces. Confirmed payload replacement, unchanged install directory, preserved user-settings file, and rejection of an intentionally incorrect expected version. The disposable installation was uninstalled afterward. The real Ferrum Paint registration/installation was not altered.
- Regression tests cover semantic version ordering, no downgrades, prerelease/untrusted/incomplete metadata rejection, missing checksum rejection, corruption/truncation/oversize/cancellation, preserving downloads on menu reopen, and recovery of multiple documents with editing state.
- Ubuntu package metadata validation tests reject wrong package names, architectures, versions and duplicate fields.
- macOS shell helper passed `bash -n` syntax validation.
- `git diff --check` found no whitespace errors.

## Windows canonical-path regression and repair

The installed v0.1.9 helper passed `std::fs::canonicalize`'s `\\?\C:\...` executable path into PowerShell 5.1. `Join-Path` rejected that extended namespace with **Cannot process argument because the value of argument "drive" is null**. The v0.2.0 installer never started; the old app reopened and recovery snapshots were retained. Both published Windows v0.1.9 and v0.2.0 contain this helper defect.

The local repair normalizes extended DOS and UNC paths to the equivalent standard Windows paths before using PowerShell or Inno Setup. It preserves the installation destination and scope, refuses unsupported device namespaces, and retains the no-force-close/no-reboot safeguards. Failure logs now include the failing script location.

Validation after the repair:

- The strengthened isolated installer test first reproduced the original error with canonical paths while normal paths succeeded.
- After the fix, both normal and canonical executable/installer paths passed real disposable Inno Setup upgrades. Payload replacement, unchanged install directory and preserved user settings were verified; an incorrect expected version was still rejected.
- Pure conversion checks cover DOS paths containing spaces/brackets, extended UNC paths (including lowercase `unc`) and rejection of unsupported device paths. These checks do not access network shares.
- All **79 Rust tests passed**, with 9 opt-in tests ignored, and the corrected app rebuilt successfully.
- The release workflow now runs the isolated Windows installer test after building the installer. This new CI step has not yet run remotely.
- The real installed editor, original documents and failed-update recovery files were not modified during these tests.

A build containing the repair must be installed **manually once** over an affected Windows installation. Merely publishing a newer installer cannot fix the old helper that runs before the new app is installed. Do not replace published v0.2.0 assets in place; ship the repair in a new release.

## Not yet tested end to end

The genuine installed v0.1.9-to-v0.2.0 attempt exposed the path error above; a complete detached-helper upgrade and recovery-session relaunch has not yet been repeated with the repair. Windows all-users UAC approval/cancellation was not exercised. Ubuntu installation/authentication/rollback and macOS mounting, administrator authentication and bundle replacement have not been run as in-app upgrades on their operating systems. These are separate from successful package/build CI checks and require real upgrade tests on those platforms.

## Repeating the isolated Windows installer test

Build the app and have Inno Setup 6 installed, then run:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File packaging\updater\test-windows.ps1 `
  -Executable "$env:LOCALAPPDATA\ferrum-paint-target\release\ferrum-paint.exe"
```

The deliberately incorrect version test prints an expected version-mismatch error before the overall PASS result. Test logs are retained under `%LOCALAPPDATA%\ferrum-updater-test-*`.

## Release rollout

Publish the updater-enabled release as a new version after platform validation. Users on older versions must install that release once because those versions do not contain the update menu. Subsequent releases can be installed from the menu. Portable Windows development builds can preview the checker but cannot update themselves in place. See [INSTALL.md](../INSTALL.md) for installation and recovery paths.
