#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
SDK=${ANDROID_HOME:-$HOME/android-sdk}
NDK=${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/* | sort -V | tail -1)}
BT=$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)
export PATH="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"
TARGET=${TARGET:-aarch64-linux-android}
ABI=${ABI:-arm64-v8a}
# cc-rs guesses arm-linux-androideabi-clang for armv7; name the NDK's own compilers.
CLANG=$( [ "$TARGET" = armv7-linux-androideabi ] && echo armv7a-linux-androideabi || echo "$TARGET")33-clang
T=${TARGET//-/_}
export "CC_$T=$CLANG" "CXX_$T=$CLANG++" "AR_$T=llvm-ar"
cargo build --release --target "$TARGET" -p djsugar --lib --no-default-features --features "${FEATURES:-blade,wgpu}"
OUT=target/android
rm -rf "$OUT" && mkdir -p "$OUT/lib/$ABI" "$OUT/assets"
cp -r res/samples "$OUT/assets/samples"
rm -f "$OUT/assets/samples/README.md"
# The controller mappings, and a mark of what they are, so the app unpacks them again only when they changed.
cp -r res/controllers "$OUT/assets/controllers"
(cd res/controllers && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 cat | sha256sum | cut -d' ' -f1) > "$OUT/assets/controllers.mark"
cp "target/$TARGET/release/libdjsugar.so" "$OUT/lib/$ABI/"
llvm-strip --strip-unneeded "$OUT/lib/$ABI/libdjsugar.so"
"$BT/aapt2" compile --dir platform/android/res -o "$OUT/res.zip"
# Each build newer than the last by its commit's minute: Android's self-update checks it, and so does the app.
VC=${VERSION_CODE:-$(( $(git log -1 --format=%ct 2>/dev/null || echo 60) / 60 ))}
"$BT/aapt2" link "$OUT/res.zip" -o "$OUT/base.apk" --version-code "$VC" --replace-version --manifest platform/android/AndroidManifest.xml -A "$OUT/assets" -I "$(ls -d "$SDK"/platforms/* | sort -V | tail -1)/android.jar"
# The one screen that is not drawn by the app itself: a service's sign-in page.
JAR=$(ls -d "$SDK"/platforms/* | sort -V | tail -1)/android.jar
mkdir -p "$OUT/classes"
javac -nowarn --release 11 -cp "$JAR" -d "$OUT/classes" platform/android/java/app/djsugar/*.java
find "$OUT/classes" -name '*.class' -print0 | xargs -0 "$BT/d8" --release --min-api 33 --lib "$JAR" --output "$OUT"
(cd "$OUT" && zip -q -9 base.apk classes.dex)
# Packed small: the download is about half, and the phone unpacks the library when it installs the app.
(cd "$OUT" && zip -q -9 base.apk "lib/$ABI/libdjsugar.so")
"$BT/zipalign" -f -P 16 4 "$OUT/base.apk" "$OUT/aligned.apk"
KS=${KEYSTORE:-$HOME/.android/debug.keystore}
[ -f "$KS" ] || { mkdir -p "$(dirname "$KS")"; keytool -genkeypair -keystore "$KS" -storepass android -keypass android -alias androiddebugkey -dname CN=debug -keyalg RSA -validity 10000; }
"$BT/apksigner" sign --ks "$KS" --ks-pass pass:android --out target/djsugar.apk "$OUT/aligned.apk"
echo target/djsugar.apk
