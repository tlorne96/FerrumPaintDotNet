//! Detached update helper. Runs from a private copy of the executable, never kills the editor.
use crate::updater::{Asset, Package, Platform};
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, process::{Command, Stdio}, time::{Duration, Instant}};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target { Windows { all_users: bool }, UbuntuPackage, LinuxUser, MacBundle { bundle: PathBuf } }
#[derive(Serialize, Deserialize)]
struct Plan { schema: u32, parent_pid: u32, executable: PathBuf, target: Target, asset: Asset, version: String, installer: PathBuf, session: PathBuf }
#[derive(Serialize, Deserialize)]
pub struct Outcome { pub success: bool, pub message: String }

fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x08000000); }
    #[cfg(unix)] { use std::os::unix::process::CommandExt; c.process_group(0); }
    c
}

pub fn detect_target() -> Result<Target, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    detect_at(&exe)
}
fn detect_at(exe: &Path) -> Result<Target, String> {
    let exe = std::fs::canonicalize(exe).map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("Missing installation directory")?;
    #[cfg(windows)] {
        if exe.file_name().and_then(|s|s.to_str()) != Some("ferrum-paint.exe") || !dir.join("unins000.exe").is_file() {
            return Err("This is a portable/development build. Install the packaged version once to enable in-place updates; no installation will be created elsewhere.".into());
        }
        for (root, all_users) in [("HKCU",false),("HKLM",true)] {
            let key = format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\Uninstall\{{6F3C2A51-8E2B-4C7D-9A0E-FE22A1D3B9C4}}_is1");
            let out = quiet(Command::new("reg.exe").args(["query", &key, "/v", "InstallLocation", "/reg:64"])).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(path) = text.lines().find_map(|l| l.split_once("REG_SZ").map(|(_,v)|v.trim())) {
                    if let Ok(registered) = std::fs::canonicalize(path) {
                        if registered.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy()) { return Ok(Target::Windows { all_users }); }
                    }
                }
            }
        }
        Err("The installer registration does not match this copy of Ferrum Paint. Run its standard installer once before using in-app updates.".into())
    }
    #[cfg(target_os="linux")] {
        if exe == Path::new("/usr/bin/ferrum-paint") {
            let out = Command::new("/usr/bin/dpkg-query").args(["-S", "/usr/bin/ferrum-paint"]).output().map_err(|e| e.to_string())?;
            let owner = String::from_utf8_lossy(&out.stdout);
            if !out.status.success() || !owner.lines().any(|l| l.starts_with("ferrum-paint:") || l.starts_with("ferrum-paint:amd64:")) { return Err("This binary is not owned by the Ferrum Paint Ubuntu package.".into()); }
            if !Path::new("/usr/bin/pkexec").is_file() { return Err("Install Ubuntu's pkexec package to enable the system update password prompt.".into()); }
            return Ok(Target::UbuntuPackage);
        }
        let home = std::env::var_os("HOME").ok_or("Cannot locate your home directory")?;
        if exe == PathBuf::from(home).join(".local/bin/ferrum-paint") { return Ok(Target::LinuxUser); }
        let _ = dir;
        Err("Install the Ubuntu .deb or use the per-user installer first. Development builds are not replaced automatically.".into())
    }
    #[cfg(target_os="macos")] {
        let bundle = exe.ancestors().find(|p| p.extension().and_then(|s|s.to_str()) == Some("app")).ok_or("This is not an installed app bundle. Move Ferrum Paint.app to Applications first.")?;
        if bundle.starts_with("/Volumes") || bundle.to_string_lossy().contains("/AppTranslocation/") { return Err("Move Ferrum Paint.app out of the disk image and into Applications before updating.".into()); }
        if exe != bundle.join("Contents/MacOS/ferrum-paint") { return Err("Unexpected app bundle layout.".into()); }
        let _ = dir;
        Ok(Target::MacBundle { bundle: bundle.to_path_buf() })
    }
    #[cfg(not(any(windows,target_os="linux",target_os="macos")))] { let _ = (exe,dir); Err("No in-place updater for this platform.".into()) }
}

/// Launch only after the user clicks Update and Restart and all session snapshots verify.
pub fn launch(package: &Package, session: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e|e.to_string())?;
    let target = detect_at(&exe)?;
    let plan = Plan { schema: 1, parent_pid: std::process::id(), executable: std::fs::canonicalize(exe).map_err(|e| e.to_string())?, target, asset: package.release.asset.clone(), version: package.release.version.clone(), installer: package.path.clone(), session: session.to_path_buf() };
    let dir = package.dir.path();
    let path = dir.join("install-plan.json");
    if path.exists() { return Err("An update helper has already been prepared for this download. Check for updates again before retrying.".into()); }
    crate::update_session::write_json(&path,&plan)?;
    let helper = dir.join(if cfg!(windows) { "ferrum-update-helper.exe" } else { "ferrum-update-helper" });
    std::fs::copy(&plan.executable,&helper).map_err(|e|format!("Cannot prepare the update helper: {e}"))?;
    let log = std::fs::File::create(dir.join("helper.log")).map_err(|e|e.to_string())?;
    let mut command = Command::new(&helper);
    command.arg("--apply-update").arg(&path).stdin(Stdio::null()).stdout(Stdio::from(log.try_clone().map_err(|e|e.to_string())?)).stderr(Stdio::from(log));
    let mut child = quiet(&mut command).spawn().map_err(|e|format!("Cannot start the update helper: {e}"))?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        if dir.join("helper.ready").is_file() {
            std::fs::write(dir.join("install.approved"), b"approved").map_err(|e|e.to_string())?;
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(|e|e.to_string())? { return Err(format!("Update helper could not start ({status}). Your app remains open. See {}",dir.join("helper.log").display())); }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The helper won't install unless the editor exits. Aborting means it will time out, not kill us.
    Err("The update helper did not become ready. Update cancelled; the editor will stay open.".into())
}

pub fn run(plan_path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(plan_path).map_err(|e|e.to_string())?;
    if bytes.len() > 2*1024*1024 { return Err("Update plan is too large.".into()); }
    let plan: Plan = serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
    let dir = plan_path.parent().ok_or("Missing update directory")?;
    if plan.schema != 1 || plan.parent_pid == 0 || plan.parent_pid == std::process::id() { return Err("Invalid update plan.".into()); }
    if plan.installer.parent() != Some(dir) || plan.session != dir.join("session.json") { return Err("Update files must stay in their private staging directory.".into()); }
    crate::updater::validate_asset(&plan.asset,&plan.version,Platform::current()?)?;
    if semver::Version::parse(&plan.version).map_err(|e|e.to_string())? <= semver::Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e|e.to_string())? {
        return Err("The update helper refuses to reinstall or downgrade its current version.".into());
    }
    if detect_at(&plan.executable)? != plan.target { return Err("Installation changed since the update was prepared.".into()); }
    crate::updater::verify_file(&plan.installer,&plan.asset)?;
    let parent = Parent::open(plan.parent_pid)?;
    std::fs::write(dir.join("helper.ready"), b"ready").map_err(|e|e.to_string())?;
    parent.wait()?;
    if !dir.join("install.approved").is_file() { return Err("The editor did not approve the update hand-off. No installation performed.".into()); }
    // Recheck immediately before running a downloaded installer.
    let result = crate::updater::verify_file(&plan.installer,&plan.asset).and_then(|_|apply(&plan,dir));
    let outcome = Outcome { success: result.is_ok(), message: match &result { Ok(_) => format!("Updated to Ferrum Paint {}. Your open documents were restored.",plan.version), Err(e) => format!("Update failed or was cancelled: {e}\nYour recovery copies are in {}.",dir.display()) } };
    if let Err(e) = crate::update_session::write_json(&dir.join("result.json"),&outcome) { eprintln!("Could not record update outcome: {e}"); }
    // Keep recovery files even if relaunch is blocked by the OS. Never delete the user's backups.
    let mut relaunch = if cfg!(target_os="macos") {
        let mut c = Command::new("/usr/bin/open");
        if let Target::MacBundle { bundle } = &plan.target { c.arg("-n").arg(bundle).arg("--args"); }
        c
    } else { Command::new(&plan.executable) };
    relaunch.arg("--resume-update").arg(&plan.session).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    quiet(&mut relaunch).spawn().map_err(|e|format!("Cannot reopen Ferrum Paint: {e}. Recovery remains at {}",plan.session.display()))?;
    result
}

#[cfg(windows)]
struct Parent(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Parent {
    fn open(pid: u32) -> Result<Self,String> {
        let handle = unsafe { windows_sys::Win32::System::Threading::OpenProcess(0x00100000,0,pid) };
        if handle.is_null() { Err("Cannot monitor the editor process. No update performed.".into()) } else { Ok(Self(handle)) }
    }
    fn wait(self) -> Result<(),String> {
        let status = unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(self.0,120_000) };
        if status == 0 { Ok(()) } else { Err("The editor did not close in time. No update performed.".into()) }
    }
}
#[cfg(windows)]
impl Drop for Parent { fn drop(&mut self) { unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0); } } }
#[cfg(unix)]
struct Parent(u32);
#[cfg(unix)]
impl Parent {
    fn open(pid:u32) -> Result<Self,String> { Ok(Self(pid)) }
    fn wait(self) -> Result<(),String> {
        let start=Instant::now();
        while start.elapsed()<Duration::from_secs(120) {
            if unsafe { libc::kill(self.0 as i32,0) } != 0 && std::io::Error::last_os_error().raw_os_error()==Some(libc::ESRCH) { return Ok(()); }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err("The editor did not close in time. No update performed.".into())
    }
}
#[cfg(not(any(windows,unix)))]
struct Parent;
#[cfg(not(any(windows,unix)))]
impl Parent { fn open(_:u32)->Result<Self,String>{Err("Unsupported platform".into())} fn wait(self)->Result<(),String>{Err("Unsupported platform".into())} }

fn apply(plan: &Plan, dir: &Path) -> Result<(),String> {
    #[cfg(windows)] {
        let script = dir.join("upgrade.ps1");
        std::fs::write(&script,include_str!("../packaging/updater/windows.ps1")).map_err(|e|e.to_string())?;
        let all = matches!(plan.target,Target::Windows{all_users:true});
        let status = quiet(Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-File"]).arg(&script).arg("-Installer").arg(&plan.installer).arg("-Executable").arg(&plan.executable).arg("-Version").arg(&plan.version).arg("-AllUsers").arg(if all { "1" } else { "0" })).status().map_err(|e|e.to_string())?;
        if !status.success() { return Err(format!("Windows upgrade did not complete ({status}). See helper.log.")); }
        Ok(())
    }
    #[cfg(target_os="linux")] {
        let fields=Command::new("/usr/bin/dpkg-deb").arg("-f").arg(&plan.installer).args(["Package","Version","Architecture"]).output().map_err(|e|e.to_string())?;
        if !fields.status.success() { return Err("Cannot read the Ubuntu update package metadata.".into()); }
        validate_deb_fields(&String::from_utf8_lossy(&fields.stdout),&plan.version)?;
        match plan.target {
            Target::UbuntuPackage => {
                let status=Command::new("/usr/bin/pkexec").args(["--disable-internal-agent","/usr/bin/apt-get","-y","install"]).arg(&plan.installer).status().map_err(|e|e.to_string())?;
                if !status.success() { return Err(format!("Package update failed or authentication was cancelled ({status}).")); }
                verify_binary_version(&plan.executable,&plan.version)?;
            }
            Target::LinuxUser => {
                let staging=dir.join("deb-extracted");
                let status=Command::new("/usr/bin/dpkg-deb").arg("-x").arg(&plan.installer).arg(&staging).status().map_err(|e|e.to_string())?;
                if !status.success() { return Err("Cannot extract the Ubuntu update package.".into()); }
                let src=staging.join("usr/bin/ferrum-paint");
                let dst=plan.executable.with_file_name(format!("ferrum-paint.new-{}",plan.parent_pid));
                std::fs::copy(src,&dst).map_err(|e|e.to_string())?;
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dst,std::fs::Permissions::from_mode(0o755)).map_err(|e|e.to_string())?;
                if let Err(e)=verify_binary_version(&dst,&plan.version) { let _=std::fs::remove_file(&dst); return Err(e); }
                let backup=plan.executable.with_file_name(format!("ferrum-paint.backup-{}",plan.parent_pid));
                std::fs::copy(&plan.executable,&backup).map_err(|e|e.to_string())?;
                std::fs::rename(&dst,&plan.executable).map_err(|e|e.to_string())?;
                if let Err(e)=verify_binary_version(&plan.executable,&plan.version) {
                    // Stage the rollback beside the executable; keep the backup for recovery.
                    std::fs::copy(&backup,&dst).and_then(|_|std::fs::rename(&dst,&plan.executable))
                        .map_err(|rollback|format!("{e}; rollback failed: {rollback}. Backup: {}",backup.display()))?;
                    return Err(e);
                }
            }
            _=>return Err("Invalid Linux install target.".into())
        }
        Ok(())
    }
    #[cfg(target_os="macos")] {
        let Target::MacBundle{bundle}=&plan.target else { return Err("Invalid Mac update target.".into()) };
        let script=dir.join("upgrade-mac.sh");
        std::fs::write(&script,include_str!("../packaging/updater/macos.sh")).map_err(|e|e.to_string())?;
        let status=Command::new("/bin/bash").arg(&script).arg(&plan.installer).arg(bundle).arg(&plan.version).arg(dir).status().map_err(|e|e.to_string())?;
        if !status.success(){return Err(format!("Mac upgrade did not complete ({status}). The old app or its rollback copy remains."));}
        Ok(())
    }
    #[cfg(not(any(windows,target_os="linux",target_os="macos")))] {let _=(plan,dir);Err("Unsupported update target".into())}
}

#[cfg(any(target_os="linux",test))]
fn validate_deb_fields(text: &str, version: &str) -> Result<(),String> {
    for (key,expected) in [("Package","ferrum-paint".to_owned()),("Architecture","amd64".to_owned()),("Version",format!("{version}-1"))] {
        let values:Vec<_>=text.lines().filter_map(|l|l.split_once(':')).filter(|(k,_)|*k==key).map(|(_,v)|v.trim()).collect();
        if values.len()!=1 || values[0]!=expected { return Err(format!("Ubuntu package {key} did not match the official release.")); }
    }
    Ok(())
}

#[cfg(target_os="linux")]
fn verify_binary_version(executable: &Path, version: &str) -> Result<(),String> {
    let output=Command::new(executable).arg("--version").output().map_err(|e|format!("Cannot verify installed version: {e}"))?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim()!=version {
        return Err("The installed binary version did not match the update.".into());
    }
    Ok(())
}

pub fn read_outcome(session: &Path) -> Option<Outcome> {
    let path=session.parent()?.join("result.json");
    let bytes=std::fs::read(&path).ok()?;
    if bytes.len()>64*1024{return None;}
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ubuntu_package_identity_architecture_and_version_are_required() {
        let fields="Package: ferrum-paint\nVersion: 0.1.9-1\nArchitecture: amd64\n";
        assert!(validate_deb_fields(fields,"0.1.9").is_ok());
        assert!(validate_deb_fields(&fields.replace("ferrum-paint","other-app"),"0.1.9").is_err());
        assert!(validate_deb_fields(&fields.replace("amd64","arm64"),"0.1.9").is_err());
        assert!(validate_deb_fields(fields,"0.1.10").is_err());
        assert!(validate_deb_fields(&format!("{fields}Version: 0.1.9-1\n"),"0.1.9").is_err());
    }
    #[test]
    fn development_binary_is_not_an_update_target() {
        assert!(detect_target().is_err());
    }
}
