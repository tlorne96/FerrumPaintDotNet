# Installing Ferrum Paint

## Windows 10 / 11

1. Go to the [Releases page](https://github.com/tlorne96/FerrumPaintDotNet/releases) and download `FerrumPaint-<version>-Setup.exe` from the latest release.
2. Run it. The installer isn't code-signed yet, so Windows SmartScreen may say "Windows protected your PC". Click **More info**, then **Run anyway**.
3. Click through the installer. By default it installs for your user only (no admin needed) into `%LOCALAPPDATA%\Programs\Ferrum Paint`. Choose "Install for all users" if you want it in Program Files instead. You can also add a desktop icon and make `.ferrum` files open in Ferrum Paint.

You get a Start Menu entry, "Open with → Ferrum Paint" for images and `.pdn` files, and a normal uninstaller under **Settings → Apps → Installed apps**. Installing a newer version over the top upgrades it.

## macOS 11 or newer (Apple Silicon and Intel)

1. Download `FerrumPaint-<version>-macOS.dmg` from the Releases page and open it.
2. Drag **Ferrum Paint** onto the **Applications** shortcut.
3. The app isn't notarised by Apple, so the first launch is blocked. Right-click (or Ctrl+click) **Ferrum Paint** in Applications, choose **Open**, then **Open** again. On macOS 15 and later, if there is no Open button, go to **System Settings -> Privacy & Security**, scroll down and click **Open Anyway** next to Ferrum Paint.
4. Shortcuts use **Cmd** where Windows and Ubuntu use Ctrl (Cmd+S, Cmd+Z, and Cmd+click for tool modifiers such as the clone source).

## Ubuntu 26.04 (and other recent Ubuntu/Debian, 64-bit)

1. Download `ferrum-paint_<version>-1_amd64.deb` from the [Releases page](https://github.com/tlorne96/FerrumPaintDotNet/releases).
2. Install it from a terminal in your Downloads folder:

   ```bash
   sudo apt install ./ferrum-paint_*_amd64.deb
   ```

   Using `apt install ./file.deb` (not `dpkg -i`) pulls in the few libraries it needs automatically.
3. Launch **Ferrum Paint** from the app grid, or run `ferrum-paint`. `.ferrum` files open in it when double-clicked.

To uninstall: `sudo apt remove ferrum-paint`.

## Updating from inside Ferrum Paint

Choose **Help → Check for Updates…**. The app checks the latest stable GitHub release only when requested. If a newer version is available, choose **Download update**, then **Update and Restart**. Downloads use validated HTTPS and must match the release asset's SHA-256 digest and advertised size before they can run. Failed or cancelled downloads do not alter the installation.

**Windows v0.1.9 / v0.2.0 users:** these releases contain a path-handling bug in the installed updater helper. Save your work, close Ferrum Paint, and run **`FerrumPaint-0.2.1-Setup.exe` manually once** over the existing installation, keeping the same directory and user/all-users scope. Do not uninstall first. This installs the corrected helper for future menu-based upgrades. If you already attempted the broken update, keep the recovery files under `%LOCALAPPDATA%\ferrum-paint\updates`; the installer does not delete them.

Windows upgrades the existing installer-managed copy silently, keeping the same install directory, user/all-users scope, shortcuts and settings. There is no uninstall or forced PC reboot; all-users installs may show Windows' UAC prompt. Ubuntu `.deb` installs update through `apt-get` using the system's `pkexec` authentication dialog. Per-user `~/.local/bin` installs replace their binary in place and keep a backup. macOS replaces the installed app bundle and retains the previous bundle as a rollback copy; protected Applications folders may request system administrator authentication.

Before the app closes, it creates and verifies native recovery copies of every open document, including unsaved layers and selections. The updated app reopens them with their original names, paths and unsaved status. Your original image/project files are not overwritten by updating. Undo/redo history is reset by the restart. If installation fails or authentication is cancelled, the helper attempts to reopen the existing app with the same recovery session. Recovery files are retained in a private `ferrum-update-*` directory under your application data, not the OS temporary folder: `%LOCALAPPDATA%\ferrum-paint\updates` on Windows, `~/.local/share/ferrum-paint/updates` (or `$XDG_DATA_HOME/ferrum-paint/updates`) on Ubuntu, and `~/Library/Application Support/Ferrum Paint/Updates` on Mac.

The updater must first be installed once using a release containing this feature; older releases cannot add a menu to themselves. Portable/development Windows builds and macOS apps running from a mounted DMG are not silently converted into installed copies. Install or move the packaged app once, then use the menu for subsequent upgrades. The app does not check periodically or install automatically in the background.

## Opening your Paint.NET files

**File → Open** (Ctrl+O) opens `.pdn` files saved by Paint.NET 3.x to 5.x, with all layers, names, visibility, opacity and blend modes kept. **Save** (Ctrl+S) writes it back as a `.pdn` that Paint.NET opens, so you can move between the two programs. **Save As** also offers `.ferrum` and flat formats, and **File → Export** gives you a flat PNG or JPEG.

## Building from source

If you'd rather build it yourself, or you're on a platform without a prebuilt package:

1. Install Rust from <https://rustup.rs>.
2. Ubuntu only, install the build dependencies:

   ```bash
   sudo apt install build-essential pkg-config libxkbcommon-dev libgl1-mesa-dev \
       libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
       xdg-desktop-portal xdg-desktop-portal-gtk
   ```
3. Get the code and build it:

   ```bash
   git clone https://github.com/tlorne96/FerrumPaintDotNet.git
   cd FerrumPaintDotNet
   cargo build --release
   ```
4. Install it with a menu entry and file type. Pick one:
   - Make your own installer: `cargo install cargo-deb && cargo deb` (Ubuntu), or `packaging\windows\build-installer.ps1` with Inno Setup 6 (Windows).
   - Use the per-user script installers: `bash packaging/install-linux.sh` (remove with `packaging/uninstall-linux.sh`), or `powershell -ExecutionPolicy Bypass -File packaging\install-windows.ps1` (remove with `packaging\uninstall-windows.ps1`).

If the Windows build fails with `output path is not a writable directory`, your Documents folder is probably protected by Controlled Folder Access or OneDrive. Set `$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\ferrum-paint-target"` and build again.
