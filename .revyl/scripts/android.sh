#!/usr/bin/env bash
# Builds the x86_64 APK Revyl's emulators run, marked debuggable as Revyl requires.
# DJS_ARCH=arm64 builds the phone's APK instead, as it ships: for timing on a real phone.
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v cargo >/dev/null || curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain beta
. "$HOME/.cargo/env"
export ANDROID_HOME=${ANDROID_HOME:-$ANDROID_SDK_ROOT}
if [ "${DJS_ARCH:-x86_64}" = arm64 ]; then
    rustup target add aarch64-linux-android
    cargo xtask android
    exit
fi
rustup target add x86_64-linux-android
TARGET=x86_64-linux-android ABI=x86_64 cargo xtask android --debug-mode
