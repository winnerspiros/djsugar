#!/usr/bin/env bash
# Builds the x86_64 APK Revyl's emulators run, marked debuggable as Revyl requires.
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v cargo >/dev/null || curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain beta
. "$HOME/.cargo/env"
rustup target add x86_64-linux-android
export ANDROID_HOME=${ANDROID_HOME:-$ANDROID_SDK_ROOT}
sed 's/aapt2" link /aapt2" link --debug-mode /' platform/android/build.sh > platform/android/revyl-build.sh
TARGET=x86_64-linux-android ABI=x86_64 bash platform/android/revyl-build.sh
rm platform/android/revyl-build.sh
