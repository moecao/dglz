#!/usr/bin/env bash
# Android 一键构建：初始化 Tauri Android 工程并产出 arm64-v8a / armeabi-v7a APK
set -euo pipefail
cd "$(dirname "$0")"

echo "== [1/7] 环境检查 =="
: "${ANDROID_HOME:?请先设置 ANDROID_HOME 指向 Android SDK}"
if [ -z "${NDK_HOME:-}" ]; then
  NDK_HOME="$ANDROID_HOME/ndk/$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -V | tail -1)"
fi
export ANDROID_HOME NDK_HOME
echo "ANDROID_HOME=$ANDROID_HOME"
echo "NDK_HOME=$NDK_HOME"

echo "== [2/7] 安装 Rust Android targets =="
rustup target add aarch64-linux-android armv7-linux-androideabi

echo "== [3/7] 安装 Tauri CLI 与 Android init 依赖 =="
npm install

echo "== [4/7] 初始化 Android 工程 =="
if [ ! -f src-tauri/gen/android/gradlew ]; then
  npx tauri android init
fi

echo "== [5/7] 覆盖 Android 定制文件 =="
cp -f android-overlay/app/src/main/AndroidManifest.xml src-tauri/gen/android/app/src/main/AndroidManifest.xml
mkdir -p src-tauri/gen/android/app/src/main/java/com/siyecao/tv
cp -f android-overlay/app/src/main/java/com/siyecao/tv/MainActivity.java src-tauri/gen/android/app/src/main/java/com/siyecao/tv/MainActivity.java
cp -f android-overlay/app/src/main/res/values/styles.xml src-tauri/gen/android/app/src/main/res/values/styles.xml

echo "== [6/7] 构建 APK =="
npx tauri android build --apk --target aarch64
npx tauri android build --apk --target armv7

echo "== [7/7] 产物 =="
find src-tauri/gen/android/app/build/outputs/apk -name '*.apk' -exec ls -lh {} \;
