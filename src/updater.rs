//! User-triggered updates from this project's public GitHub releases. No startup polling or telemetry.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io::{Read, Write}, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc}, time::Duration};

pub const RELEASES: &str = "https://github.com/tlorne96/FerrumPaintDotNet/releases";
const API: &str = "https://api.github.com/repos/tlorne96/FerrumPaintDotNet/releases/latest";
const MAX_PACKAGE: u64 = 256 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub enum Platform { Windows, Ubuntu, Mac }
impl Platform {
    pub fn current() -> Result<Self, String> {
        if cfg!(target_os="windows") && cfg!(target_arch="x86_64") { Ok(Self::Windows) }
        else if cfg!(target_os="linux") && cfg!(target_arch="x86_64") { Ok(Self::Ubuntu) }
        else if cfg!(target_os="macos") && (cfg!(target_arch="x86_64") || cfg!(target_arch="aarch64")) { Ok(Self::Mac) }
        else { Err("No published update package for this platform. See the Releases page.".into()) }
    }
    fn matches(self, name: &str, version: &str) -> bool {
        match self {
            Self::Windows => name == format!("FerrumPaint-{version}-Setup.exe"),
            Self::Mac => name == format!("FerrumPaint-{version}-macOS.dmg"),
            Self::Ubuntu => name == format!("ferrum-paint_{version}-1_amd64.deb"),
        }
    }
}
#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct Asset { pub name: String, pub browser_download_url: String, pub size: u64, pub digest: Option<String>, pub state: String }
#[derive(Clone, Debug)]
pub struct Release { pub version: String, pub notes: String, pub page: String, pub asset: Asset }
#[derive(Deserialize)]
struct Metadata { tag_name: String, draft: bool, prerelease: bool, body: Option<String>, assets: Vec<Asset> }

pub fn parse_release(bytes: &[u8], installed: &str, platform: Platform) -> Result<Option<Release>, String> {
    let m: Metadata = serde_json::from_slice(bytes).map_err(|e| format!("Invalid release metadata: {e}"))?;
    if m.draft || m.prerelease { return Ok(None); }
    let version = m.tag_name.strip_prefix('v').unwrap_or(&m.tag_name);
    let latest = semver::Version::parse(version).map_err(|_| "The release has an invalid version")?;
    let current = semver::Version::parse(installed).map_err(|_| "The installed version is invalid")?;
    if !latest.pre.is_empty() || latest <= current { return Ok(None); }
    let assets: Vec<_> = m.assets.into_iter().filter(|a| platform.matches(&a.name, version) && a.state == "uploaded").collect();
    if assets.len() != 1 { return Err("The latest release does not yet contain exactly one installer for your platform. Try again later.".into()); }
    let asset = assets.into_iter().next().unwrap();
    validate_asset(&asset, version, platform)?;
    Ok(Some(Release { version: version.into(), notes: m.body.unwrap_or_default(), page: format!("{RELEASES}/tag/v{version}"), asset }))
}

pub fn validate_asset(a: &Asset, version: &str, platform: Platform) -> Result<(), String> {
    let parsed = semver::Version::parse(version).map_err(|_| "Invalid update version")?;
    if !parsed.pre.is_empty() { return Err("Only stable update versions are supported.".into()); }
    if !platform.matches(&a.name, version) || a.state != "uploaded" || a.size == 0 || a.size > MAX_PACKAGE {
        return Err("Invalid or unsupported update package.".into());
    }
    let expected = format!("{RELEASES}/download/v{version}/{}", a.name);
    if a.browser_download_url != expected { return Err("Update URL is not an official Ferrum Paint release asset.".into()); }
    let _ = expected_hash(a)?;
    Ok(())
}
fn expected_hash(a: &Asset) -> Result<&str, String> {
    let hash = a.digest.as_deref().and_then(|s| s.strip_prefix("sha256:")).ok_or("No SHA-256 digest supplied for the update. Installation is disabled.")?;
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) { return Err("Invalid update digest.".into()); }
    Ok(hash)
}
fn client(seconds: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("FerrumPaint/", env!("CARGO_PKG_VERSION")))
        .https_only(true).connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(seconds))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let u = attempt.url();
            let allowed = u.host_str().map(|h| h == "github.com" || h == "api.github.com" || h == "release-assets.githubusercontent.com" || h == "objects.githubusercontent.com").unwrap_or(false);
            if attempt.previous().len() >= 5 || !allowed || u.scheme() != "https" { attempt.error("Untrusted update redirect") } else { attempt.follow() }
        }))
        .build().map_err(|e| e.to_string())
}

pub fn check(installed: &str, platform: Platform) -> Result<Option<Release>, String> {
    let r = client(30)?.get(API).header("Accept", "application/vnd.github+json").send().map_err(|e| format!("Could not contact GitHub: {e}"))?;
    if r.status().as_u16() == 403 || r.status().as_u16() == 429 { return Err("GitHub's update-check limit was reached. Please try again later.".into()); }
    let r = r.error_for_status().map_err(|e| format!("Update check failed: {e}"))?;
    let mut bytes = Vec::new();
    r.take(2*1024*1024+1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 2*1024*1024 { return Err("Release metadata exceeds the safety limit.".into()); }
    parse_release(&bytes, installed, platform)
}

pub struct Package { pub release: Release, pub dir: tempfile::TempDir, pub path: PathBuf }
fn copy_verified(mut input: impl Read, mut output: impl Write, a: &Asset, progress: &AtomicU64, cancel: &AtomicBool) -> Result<(), String> {
    let mut hash = Sha256::new();
    let mut total = 0u64;
    let mut buf = [0u8; 64*1024];
    loop {
        if cancel.load(Ordering::Relaxed) { return Err("Download cancelled.".into()); }
        let n = input.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 { break; }
        total += n as u64;
        if total > a.size || total > MAX_PACKAGE { return Err("Update package exceeds its advertised size.".into()); }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n]).map_err(|e| format!("Cannot write update download: {e}"))?;
        progress.store(total, Ordering::Relaxed);
    }
    if total != a.size { return Err("Incomplete update download. No installation was performed.".into()); }
    let actual = format!("{:x}", hash.finalize());
    if !actual.eq_ignore_ascii_case(expected_hash(a)?) { return Err("Update checksum mismatch. The download was rejected; your installation is unchanged.".into()); }
    Ok(())
}

pub fn verify_file(path: &Path, asset: &Asset) -> Result<(), String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    copy_verified(f, std::io::sink(), asset, &AtomicU64::new(0), &AtomicBool::new(false))
}

fn download(release: Release, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Package, String> {
    let platform = Platform::current()?;
    validate_asset(&release.asset, &release.version, platform)?;
    let root = update_root()?;
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let dir = tempfile::Builder::new().prefix("ferrum-update-").tempdir_in(root).map_err(|e| e.to_string())?;
    let path = dir.path().join(&release.asset.name);
    let partial = dir.path().join("download.part");
    let response = client(300)?.get(&release.asset.browser_download_url).send().map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&partial).map_err(|e| e.to_string())?;
    copy_verified(response, &mut f, &release.asset, progress, cancel)?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(partial, &path).map_err(|e| e.to_string())?;
    Ok(Package { release, dir, path })
}

fn update_root() -> Result<PathBuf, String> {
    if cfg!(windows) {
        Ok(PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Cannot find local application data")?).join("ferrum-paint/updates"))
    } else if cfg!(target_os="macos") {
        Ok(PathBuf::from(std::env::var_os("HOME").ok_or("Cannot find home directory")?).join("Library/Application Support/Ferrum Paint/Updates"))
    } else {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).ok_or("Cannot find user application data")?;
        Ok(data.join("ferrum-paint/updates"))
    }
}

pub enum Phase { Idle, Checking, Current, Available(Release), Downloading(Release), Ready(Package), Error(String) }
enum ResultMessage { Check(Result<Option<Release>, String>), Download(Result<Package, String>) }
pub struct State { pub phase: Phase, job: Option<mpsc::Receiver<ResultMessage>>, progress: Arc<AtomicU64>, cancel: Arc<AtomicBool>, target: Option<Result<crate::update_helper::Target, String>> }
impl Default for State {
    fn default() -> Self { Self { phase: Phase::Idle, job: None, progress: Arc::new(AtomicU64::new(0)), cancel: Arc::new(AtomicBool::new(false)), target: None } }
}
impl State {
    pub fn busy(&self) -> bool { matches!(self.phase, Phase::Checking | Phase::Downloading(_)) }
    pub fn start_check(&mut self, ctx: &egui::Context) {
        if self.busy() { return; }
        self.phase = Phase::Checking;
        self.target = None;
        let (tx, rx) = mpsc::channel(); self.job = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || { let result = Platform::current().and_then(|p| check(env!("CARGO_PKG_VERSION"), p)); let _ = tx.send(ResultMessage::Check(result)); ctx.request_repaint(); });
    }
    fn start_download(&mut self, release: Release, ctx: &egui::Context) {
        self.phase = Phase::Downloading(release.clone());
        self.cancel = Arc::new(AtomicBool::new(false)); self.progress = Arc::new(AtomicU64::new(0));
        let (tx,rx) = mpsc::channel(); self.job = Some(rx);
        let progress = self.progress.clone(); let cancel = self.cancel.clone(); let ctx = ctx.clone();
        std::thread::spawn(move || { let _ = tx.send(ResultMessage::Download(download(release, &progress, &cancel))); ctx.request_repaint(); });
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let result = self.job.as_ref().map(|r| r.try_recv());
        match result {
            Some(Ok(ResultMessage::Check(Ok(Some(r))))) => self.phase = Phase::Available(r),
            Some(Ok(ResultMessage::Check(Ok(None)))) => self.phase = Phase::Current,
            Some(Ok(ResultMessage::Download(Ok(p)))) => self.phase = Phase::Ready(p),
            Some(Ok(ResultMessage::Check(Err(e)))) | Some(Ok(ResultMessage::Download(Err(e)))) => self.phase = Phase::Error(e),
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.phase = Phase::Error("The update worker stopped unexpectedly. Try again.".into()),
            _ => { if self.busy() { ctx.request_repaint_after(Duration::from_millis(100)); } return; }
        }
        self.job = None;
    }
    pub fn take_package(&mut self) -> Option<Package> {
        let phase = std::mem::replace(&mut self.phase, Phase::Idle);
        if let Phase::Ready(p) = phase { Some(p) } else { self.phase = phase; None }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Action {
        let mut action = Action::None;
        let mut download = None;
        let mut retry = false;
        if matches!(self.phase, Phase::Ready(_)) && self.target.is_none() {
            self.target = Some(crate::update_helper::detect_target());
        }
        ui.heading("Check for Updates"); ui.separator();
        ui.label(format!("Installed version: {}", env!("CARGO_PKG_VERSION")));
        match &self.phase {
            Phase::Idle => { ui.label("Check the latest stable Ferrum Paint release."); retry = ui.button("Check now").clicked(); }
            Phase::Checking => { ui.horizontal(|ui| { ui.spinner(); ui.label("Checking GitHub releases…"); }); }
            Phase::Current => { ui.label("You're up to date. No newer stable version is available."); retry = ui.button("Check again").clicked(); }
            Phase::Available(r) => {
                ui.label(egui::RichText::new(format!("Ferrum Paint {} is available", r.version)).strong());
                ui.label(format!("Download: {:.1} MB", r.asset.size as f64 / 1048576.0));
                egui::ScrollArea::vertical().max_height(170.0).show(ui, |ui| { ui.label(&r.notes); });
                ui.hyperlink_to("Release notes on GitHub", &r.page);
                if ui.button("Download update").clicked() { download = Some(r.clone()); }
            }
            Phase::Downloading(r) => {
                let bytes = self.progress.load(Ordering::Relaxed);
                ui.label(format!("Downloading {}…", r.version));
                ui.add(egui::ProgressBar::new(bytes as f32 / r.asset.size as f32).text(format!("{:.1} / {:.1} MB", bytes as f64 /1048576.0, r.asset.size as f64 /1048576.0)));
                if ui.button("Cancel download").clicked() { self.cancel.store(true, Ordering::Relaxed); }
            }
            Phase::Ready(p) => {
                ui.label(format!("Version {} is downloaded and SHA-256 verified.", p.release.version));
                ui.label("Update in place and restart Ferrum Paint. Open documents, including unsaved layers, will be backed up and reopened. Undo history resets after restart.");
                match self.target.as_ref() {
                    Some(Ok(_)) => {
                        ui.label(platform_message());
                        if ui.button("Update and Restart").clicked() { action = Action::Install; }
                    }
                    Some(Err(e)) => { ui.label(e); ui.hyperlink_to("Download the packaged version", RELEASES); }
                    None => {}
                }
                retry = ui.button("Discard download and check again").clicked();
            }
            Phase::Error(e) => { ui.colored_label(ui.visuals().error_fg_color, e); retry = ui.button("Retry check").clicked(); ui.hyperlink_to("Open Releases page", RELEASES); }
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Updates are only checked when you ask. No automatic installation or telemetry.").small());
        if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) { action = Action::Close; }
        if retry { self.start_check(ui.ctx()); }
        if let Some(r) = download { self.start_download(r, ui.ctx()); }
        action
    }
}
impl Drop for State { fn drop(&mut self) { self.cancel.store(true, Ordering::Relaxed); } }
pub enum Action { None, Close, Install }
fn platform_message() -> &'static str {
    if cfg!(windows) { "Windows will upgrade the existing installation silently. An all-users installation may show a UAC prompt. The PC will not be rebooted." }
    else if cfg!(target_os="macos") { "The existing app bundle will be replaced, with a rollback copy retained. Protected Applications folders may require an administrator password." }
    else { "Ubuntu updates use the package manager; its system authentication dialog may request your administrator password." }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn metadata(version: &str, platform: Platform) -> Vec<u8> {
        let name = match platform { Platform::Windows => format!("FerrumPaint-{version}-Setup.exe"), Platform::Mac => format!("FerrumPaint-{version}-macOS.dmg"), Platform::Ubuntu => format!("ferrum-paint_{version}-1_amd64.deb") };
        serde_json::to_vec(&serde_json::json!({"tag_name":format!("v{version}"),"draft":false,"prerelease":false,"body":"notes","assets":[{"name":name,"state":"uploaded","size":3,"digest":format!("sha256:{:x}",Sha256::digest(b"abc")),"browser_download_url":format!("{RELEASES}/download/v{version}/{name}") }]})).unwrap()
    }
    #[test] fn version_checks_are_numeric_and_never_downgrade() {
        for p in [Platform::Windows,Platform::Ubuntu,Platform::Mac] {
            assert!(parse_release(&metadata("0.1.10",p),"0.1.9",p).unwrap().is_some());
            assert!(parse_release(&metadata("0.1.8",p),"0.1.8",p).unwrap().is_none());
            assert!(parse_release(&metadata("0.1.7",p),"0.1.8",p).unwrap().is_none());
        }
    }
    #[test] fn unstable_incomplete_and_untrusted_releases_are_rejected() {
        let mut m: serde_json::Value = serde_json::from_slice(&metadata("0.1.10",Platform::Windows)).unwrap();
        m["prerelease"] = true.into(); assert!(parse_release(&serde_json::to_vec(&m).unwrap(),"0.1.8",Platform::Windows).unwrap().is_none());
        m["prerelease"] = false.into(); m["assets"][0]["browser_download_url"] = "https://evil.example/update.exe".into();
        assert!(parse_release(&serde_json::to_vec(&m).unwrap(),"0.1.8",Platform::Windows).is_err());
        m["assets"] = serde_json::json!([]); assert!(parse_release(&serde_json::to_vec(&m).unwrap(),"0.1.8",Platform::Windows).is_err());
    }
    #[test] fn checksum_size_and_cancellation_are_enforced() {
        let r = parse_release(&metadata("0.1.10",Platform::Windows),"0.1.8",Platform::Windows).unwrap().unwrap();
        let progress = AtomicU64::new(0); let cancel = AtomicBool::new(false);
        assert!(copy_verified(&b"abc"[..],std::io::sink(),&r.asset,&progress,&cancel).is_ok());
        assert!(copy_verified(&b"abd"[..],std::io::sink(),&r.asset,&progress,&cancel).is_err());
        assert!(copy_verified(&b"ab"[..],std::io::sink(),&r.asset,&progress,&cancel).is_err());
        assert!(copy_verified(&b"abcd"[..],std::io::sink(),&r.asset,&progress,&cancel).is_err());
        cancel.store(true,Ordering::Relaxed); assert!(copy_verified(&b"abc"[..],std::io::sink(),&r.asset,&progress,&cancel).is_err());
    }
    #[test] fn malformed_versions_and_missing_digests_are_rejected() {
        let mut r = parse_release(&metadata("0.1.10",Platform::Windows),"0.1.8",Platform::Windows).unwrap().unwrap();
        assert!(validate_asset(&r.asset,"../0.1.10",Platform::Windows).is_err());
        assert!(validate_asset(&r.asset,"0.1.10-beta.1",Platform::Windows).is_err());
        r.asset.digest = None;
        assert!(validate_asset(&r.asset,&r.version,Platform::Windows).is_err());
    }
    #[test] fn reopening_the_menu_preserves_a_verified_download() {
        let release = parse_release(&metadata("0.1.10",Platform::Windows),"0.1.8",Platform::Windows).unwrap().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&release.asset.name);
        let mut app = crate::app::App::with_files(vec![]);
        app.updater.phase = Phase::Ready(Package { release, dir, path: path.clone() });
        app.run(&egui::Context::default(),crate::app::Cmd::CheckUpdates);
        assert!(matches!(app.dialog,Some(crate::dialogs::Dialog::Updates)));
        assert!(matches!(&app.updater.phase,Phase::Ready(p) if p.path==path));
        assert!(app.updater.job.is_none());
    }
    #[test] #[ignore] fn live_github_check_and_download() {
        let r = check("0.0.0",Platform::current().unwrap()).unwrap().unwrap();
        let p = download(r,&AtomicU64::new(0),&AtomicBool::new(false)).unwrap();
        verify_file(&p.path,&p.release.asset).unwrap();
    }
}
