#!/usr/bin/env bash
# One installable file per desktop system from a release build: Linux AppImage, macOS disk image, Windows installer.
# Usage: package.sh linux|macos|windows OUT_DIR. The app finds its samples and mappings where each layout puts them.
set -euo pipefail
os=$1 out=$(realpath -m "$2")
mkdir -p "$out"
res=(res/samples res/controllers)
work=$(mktemp -d)

case $os in
linux)
  app=$work/DJSugar.AppDir
  mkdir -p "$app/usr/bin" "$app/usr/share/djsugar"
  cp target/release/djsugar "$app/usr/bin/"
  cp -r "${res[@]}" "$app/usr/share/djsugar/"
  cp res/icon/djsugar.icon/Assets/donut.svg "$app/djsugar.svg"
  ln -s usr/bin/djsugar "$app/AppRun"
  printf '[Desktop Entry]\nType=Application\nName=DJ Sugar\nExec=djsugar\nIcon=djsugar\nCategories=AudioVideo;Audio;\n' > "$app/djsugar.desktop"
  curl -fsSL -o "$work/appimagetool" https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$work/appimagetool"
  ARCH=x86_64 "$work/appimagetool" --appimage-extract-and-run "$app" "$out/djsugar-linux-x86_64.AppImage"
  ;;
macos)
  app="$work/DJ Sugar.app/Contents"
  mkdir -p "$app/MacOS" "$app/Resources"
  cp target/release/djsugar "$app/MacOS/"
  cp -r "${res[@]}" "$app/Resources/"
  cat > "$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>DJ Sugar</string>
<key>CFBundleIdentifier</key><string>app.djsugar</string>
<key>CFBundleExecutable</key><string>djsugar</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${VERSION:-0}</string>
<key>NSMicrophoneUsageDescription</key><string>For recording a mix and for audio inputs.</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
  ln -s /Applications "$work/Applications"
  hdiutil create -volname "DJ Sugar" -srcfolder "$work" -fs HFS+ -format UDZO -ov "$out/djsugar-macos-x86_64.dmg"
  ;;
windows)
  w=$(cygpath -w "$PWD")
  cat > "$work/djsugar.iss" <<EOF
[Setup]
AppName=DJ Sugar
AppVersion=${VERSION:-0}
DefaultDirName={autopf}\\DJ Sugar
DefaultGroupName=DJ Sugar
OutputDir=$(cygpath -w "$out")
OutputBaseFilename=djsugar-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequiredOverridesAllowed=dialog
[Files]
Source: "$w\\target\\release\\djsugar.exe"; DestDir: "{app}"
Source: "$w\\res\\samples\\*"; DestDir: "{app}\\samples"; Flags: recursesubdirs
Source: "$w\\res\\controllers\\*"; DestDir: "{app}\\controllers"; Flags: recursesubdirs
[Icons]
Name: "{group}\\DJ Sugar"; Filename: "{app}\\djsugar.exe"
Name: "{autodesktop}\\DJ Sugar"; Filename: "{app}\\djsugar.exe"; Tasks: desktopicon
[Tasks]
Name: desktopicon; Description: "Desktop shortcut"
[Run]
Filename: "{app}\\djsugar.exe"; Description: "Start DJ Sugar"; Flags: nowait postinstall skipifsilent
EOF
  iscc=${ISCC:-"/c/Program Files (x86)/Inno Setup 6/ISCC.exe"}
  [ -x "$iscc" ] || choco install innosetup -y --no-progress > /dev/null
  "$iscc" -Q "$(cygpath -w "$work/djsugar.iss")"
  ;;
*) echo "usage: $0 linux|macos|windows OUT_DIR" >&2; exit 2 ;;
esac
rm -rf "$work"
ls -l "$out"
