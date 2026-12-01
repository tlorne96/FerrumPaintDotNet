#!/bin/bash
# Private helper: positional arguments come from the verified update plan, never a shell string.
set -euo pipefail
DMG=$1
APP=$2
VERSION=$3
WORK=$4
MOUNT="$WORK/mounted-dmg"
mkdir -p "$MOUNT"
mounted=0
cleanup() { if [ "$mounted" = 1 ]; then /usr/bin/hdiutil detach "$MOUNT" >/dev/null 2>&1 || true; fi; }
trap cleanup EXIT
/usr/bin/hdiutil attach "$DMG" -readonly -nobrowse -mountpoint "$MOUNT" >/dev/null
mounted=1
SOURCE="$MOUNT/Ferrum Paint.app"
PLIST="$SOURCE/Contents/Info.plist"
[ -f "$PLIST" ] && [ -x "$SOURCE/Contents/MacOS/ferrum-paint" ]
[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$PLIST")" = 'io.github.tlorne96.ferrumpaint' ]
[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$PLIST")" = "$VERSION" ]
/usr/bin/codesign --verify --deep --strict "$SOURCE"
[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist")" = 'io.github.tlorne96.ferrumpaint' ]

# The replacement script has no interpolated paths: every pathname is an individual argument.
REPLACE="$WORK/replace-bundle.sh"
cat > "$REPLACE" <<'REPLACE_SCRIPT'
#!/bin/bash
set -euo pipefail
source=$1
app=$2
stage="${app}.update-stage-$$"
backup="${app}.rollback-$$"
committed=0
rollback() {
    if [ "$committed" = 0 ] && [ -d "$backup" ] && [ ! -e "$app" ]; then /bin/mv "$backup" "$app"; fi
    if [ -d "$stage" ]; then /bin/rm -rf "$stage"; fi
}
trap rollback EXIT
[ -d "$app" ] && [ ! -e "$stage" ] && [ ! -e "$backup" ]
/usr/bin/ditto "$source" "$stage"
/usr/bin/codesign --verify --deep --strict "$stage"
/bin/mv "$app" "$backup"
/bin/mv "$stage" "$app"
committed=1
# Keep the previous app as a rollback copy; do not delete it automatically.
REPLACE_SCRIPT
if [ -w "$(/usr/bin/dirname "$APP")" ] && [ -w "$APP" ]; then
    /bin/bash "$REPLACE" "$SOURCE" "$APP"
else
    # System-managed authentication. AppleScript's quoted form escapes each argument safely.
    /usr/bin/osascript - "$REPLACE" "$SOURCE" "$APP" <<'APPLESCRIPT'
on run argv
    set cmd to "/bin/bash " & quoted form of item 1 of argv & " " & quoted form of item 2 of argv & " " & quoted form of item 3 of argv
    do shell script cmd with administrator privileges
end run
APPLESCRIPT
fi
