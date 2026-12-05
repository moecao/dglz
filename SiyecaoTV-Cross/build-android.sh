#!/usr/bin/env bash
# Android 一键构建：初始化 Tauri Android 工程并产出 arm64-v8a / armeabi-v7a APK
set -euo pipefail
cd "$(dirname "$0")"

echo "== [1/8] 环境检查 =="
: "${ANDROID_HOME:?请先设置 ANDROID_HOME 指向 Android SDK}"
if [ -z "${NDK_HOME:-}" ]; then
  NDK_HOME="$ANDROID_HOME/ndk/$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -V | tail -1)"
fi
export ANDROID_HOME NDK_HOME
echo "ANDROID_HOME=$ANDROID_HOME"
echo "NDK_HOME=$NDK_HOME"

echo "== [2/8] 安装 Rust Android targets =="
rustup target add aarch64-linux-android armv7-linux-androideabi

echo "== [3/8] 安装 Tauri CLI 与 Android init 依赖 =="
npm install

echo "== [4/8] 初始化 Android 工程 =="
if [ ! -f src-tauri/gen/android/gradlew ]; then
  npx tauri android init
fi

echo "== [5/8] 覆盖 Android 定制文件 =="
cp -f android-overlay/app/src/main/AndroidManifest.xml src-tauri/gen/android/app/src/main/AndroidManifest.xml
cp -f android-overlay/app/src/main/res/values/styles.xml src-tauri/gen/android/app/src/main/res/values/styles.xml
mkdir -p src-tauri/gen/android/app/src/main/res/xml
cp -f android-overlay/app/src/main/res/xml/file_paths.xml src-tauri/gen/android/app/src/main/res/xml/file_paths.xml
mkdir -p src-tauri/gen/android/app/src/main/java/com/siyecao/tv
cp -f android-overlay/app/src/main/java/com/siyecao/tv/MainActivity.kt src-tauri/gen/android/app/src/main/java/com/siyecao/tv/MainActivity.kt

echo "== [6/8] 确保 release 签名配置 =="
# 根因：没有固定的 release 签名时，tauri android build 产出的 APK 要么是未签名/
# 临时签名，要么每次构建用不同证书签名——Android 安装器会直接拒绝未正确签名的包，
# 覆盖安装时证书不一致也会报“应用未安装”。这里固定复用同一把本机 keystore，
# 保证每次构建的签名证书一致；生产发布建议换成正式 keystore（见下方环境变量）。
KEYSTORE_DIR="${SIYECAO_ANDROID_KEYSTORE_DIR:-$HOME/.siyecao-tv}"
KEYSTORE_PATH="${SIYECAO_ANDROID_KEYSTORE:-$KEYSTORE_DIR/release.jks}"
KEY_ALIAS="${SIYECAO_ANDROID_KEY_ALIAS:-siyecaotv}"
KEY_PASSWORD="${SIYECAO_ANDROID_KEY_PASSWORD:-siyecaotv-release}"
mkdir -p "$KEYSTORE_DIR"
if [ ! -f "$KEYSTORE_PATH" ]; then
  echo "未找到签名 keystore，自动生成一个（仅用于保持多次构建签名一致，正式发布请替换为自己的 keystore）：$KEYSTORE_PATH"
  keytool -genkeypair -v -keystore "$KEYSTORE_PATH" -storetype PKCS12 \
    -keyalg RSA -keysize 2048 -validity 10000 -alias "$KEY_ALIAS" \
    -storepass "$KEY_PASSWORD" -keypass "$KEY_PASSWORD" \
    -dname "CN=SiyecaoTV, OU=Dev, O=SiyecaoTV, L=, S=, C=CN"
fi
# 同时写 Tauri 官方模板用到的 key 名（password/keyAlias/storeFile）与常见 Gradle 习惯用名
# （storePassword/keyPassword），兼容不同版本的 gen/android 模板，多余字段 Properties 解析时会被忽略。
GRADLE_KEYSTORE_PATH="$KEYSTORE_PATH"
if command -v cygpath >/dev/null 2>&1; then
  GRADLE_KEYSTORE_PATH="$(cygpath -m "$KEYSTORE_PATH")"
fi
cat > src-tauri/gen/android/keystore.properties <<EOF
password=$KEY_PASSWORD
storePassword=$KEY_PASSWORD
keyPassword=$KEY_PASSWORD
keyAlias=$KEY_ALIAS
storeFile=$GRADLE_KEYSTORE_PATH
EOF

echo "== [7/8] 构建 APK =="
npx tauri android build --apk --target aarch64
npx tauri android build --apk --target armv7

echo "== [8/8] 校验并兜底签名未签名 APK =="
bt=$(ls -d "$ANDROID_HOME"/build-tools/* 2>/dev/null | sort -V | tail -1 || true)
while IFS= read -r apk; do
  [ -n "$apk" ] || continue
  if [[ "$apk" == *-unsigned.apk ]] && [ -n "$bt" ] && [ -x "$bt/apksigner" ]; then
    signed="${apk%-unsigned.apk}-signed.apk"
    aligned="${apk%.apk}-aligned.apk"
    "$bt/zipalign" -f -p 4 "$apk" "$aligned"
    "$bt/apksigner" sign --ks "$KEYSTORE_PATH" --ks-pass "pass:$KEY_PASSWORD" --ks-key-alias "$KEY_ALIAS" --out "$signed" "$aligned"
    rm -f "$aligned"
    "$bt/apksigner" verify "$signed"
    echo "已签名: $signed"
  fi
done < <(find src-tauri/gen/android/app/build/outputs/apk -type f -name '*.apk')

find src-tauri/gen/android/app/build/outputs/apk -name '*.apk' -exec ls -lh {} \;
