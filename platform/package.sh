#!/usr/bin/env bash
# One installable file per desktop system from a release build: Linux AppImage, macOS disk image, Windows installer.
# iOS: an unsigned app archive, signed by whoever installs it (AltStore, Sideloadly) until it goes out through TestFlight.
# Usage: package.sh linux|macos|windows|ios OUT_DIR. The app finds its samples and mappings where each layout puts them.
set -euo pipefail
os=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
res=(res/samples res/controllers)
work=$(mktemp -d)

case $os in
linux)
  app=$work/DJSugar.AppDir
  mkdir -p "$app/usr/bin" "$app/usr/share/djsugar"
  cp target/release/djsugar target/release/djsugar-signin "$app/usr/bin/"
  cp -r "${res[@]}" "$app/usr/share/djsugar/"
  cp res/icon/djsugar.icon/Assets/donut.svg "$app/djsugar.svg"
  # The AppImage's own icon must be a PNG; appimagetool would otherwise point it at the SVG.
  cp res/icon/djsugar-1024.png "$app/.DirIcon"
  ln -s usr/bin/djsugar "$app/AppRun"
  mkdir -p "$app/usr/share/applications" "$app/usr/share/metainfo"
  printf '[Desktop Entry]\nType=Application\nName=DJ Sugar\nExec=djsugar\nIcon=djsugar\nCategories=AudioVideo;Audio;\n' > "$app/usr/share/applications/io.github.winnerspiros.djsugar.desktop"
  ln -s usr/share/applications/io.github.winnerspiros.djsugar.desktop "$app/io.github.winnerspiros.djsugar.desktop"
  cp platform/linux/io.github.winnerspiros.djsugar.appdata.xml "$app/usr/share/metainfo/"
  arch=$(uname -m)
  curl -fsSL -o "$work/appimagetool" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$arch.AppImage"
  chmod +x "$work/appimagetool"
  ARCH=$arch "$work/appimagetool" --appimage-extract-and-run "$app" "$out/djsugar-linux-$arch.AppImage"
  ;;
macos)
  app="$work/DJ Sugar.app/Contents"
  mkdir -p "$app/MacOS" "$app/Resources"
  cp target/release/djsugar target/release/djsugar-signin "$app/MacOS/"
  # With an Intel build beside it, one universal app runs on both chips.
  chip=$(uname -m)
  if [ -x target/x86_64-apple-darwin/release/djsugar ]; then
    for b in djsugar djsugar-signin; do
      lipo -create target/release/$b target/x86_64-apple-darwin/release/$b -output "$app/MacOS/$b"
    done
    chip=universal
  fi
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
<key>LSApplicationCategoryType</key><string>public.app-category.music</string>
<key>LSSupportsGameMode</key><true/>
<key>GCSupportsGameMode</key><true/>
</dict></plist>
EOF
  ln -s /Applications "$work/Applications"
  hdiutil create -volname "DJ Sugar" -srcfolder "$work" -fs HFS+ -format UDZO -ov "$out/djsugar-macos-$chip.dmg"
  ;;
ios)
  app=$work/Payload/DJSugar.app
  mkdir -p "$app"
  cp target/aarch64-apple-ios/release/djsugar "$app/"
  cp -r "${res[@]}" "$app/"
  cat > "$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>DJ Sugar</string>
<key>CFBundleDisplayName</key><string>DJ Sugar</string>
<key>CFBundleIdentifier</key><string>app.djsugar</string>
<key>CFBundleExecutable</key><string>djsugar</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${VERSION:-0.1}</string>
<key>CFBundleVersion</key><string>${BUILD:-1}</string>
<key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
<key>MinimumOSVersion</key><string>16.0</string>
<key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
<key>UIRequiredDeviceCapabilities</key><array><string>arm64</string></array>
<key>UILaunchScreen</key><dict/>
<key>CADisableMinimumFrameDuration</key><true/>
<key>UIBackgroundModes</key><array><string>audio</string></array>
<key>UIFileSharingEnabled</key><true/>
<key>LSSupportsOpeningDocumentsInPlace</key><true/>
<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>
<key>UISupportedInterfaceOrientations~ipad</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationPortraitUpsideDown</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>
<key>NSMicrophoneUsageDescription</key><string>For recording a mix and for audio inputs.</string>
<key>NSMotionUsageDescription</key><string>Tilting the phone moves what in the player answers to it.</string>
<key>NSBluetoothAlwaysUsageDescription</key><string>For Bluetooth MIDI controllers.</string>
<key>NSAppleMusicUsageDescription</key><string>For playing songs from your music library.</string>
</dict></plist>
EOF
  (cd "$work" && zip -qr "$out/djsugar-ios.ipa" Payload)
  ;;
windows)
  w=$(cygpath -w "$PWD")
  case ${PROCESSOR_ARCHITECTURE:-AMD64} in ARM64) arch=aarch64 iss=arm64 ;; *) arch=x86_64 iss=x64compatible ;; esac
  cat > "$work/djsugar.iss" <<EOF
[Setup]
AppName=DJ Sugar
AppVersion=${VERSION:-0}
DefaultDirName={autopf}\\DJ Sugar
DefaultGroupName=DJ Sugar
OutputDir=$(cygpath -w "$out")
OutputBaseFilename=djsugar-windows-$arch-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=$iss
ArchitecturesInstallIn64BitMode=$iss
PrivilegesRequiredOverridesAllowed=dialog
[Files]
Source: "$w\\target\\release\\djsugar.exe"; DestDir: "{app}"
Source: "$w\\target\\release\\djsugar-signin.exe"; DestDir: "{app}"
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
*) echo "usage: $0 linux|macos|windows|ios OUT_DIR" >&2; exit 2 ;;
esac
rm -rf "$work"
ls -l "$out"
