#!/bin/bash
set -e
cd "$(dirname "$0")"

APP_NAME="SiyecaoTV"
DISPLAY_NAME="四叶草TV"
BUILD_DIR="build"
APP="$BUILD_DIR/$DISPLAY_NAME.app"

# 新版 Command Line Tools 的 macOS 27 SDK 把 SwiftUI 属性包装器改成了宏，
# 但 CLT 不自带 SwiftUIMacros 插件，无法直接编译。
# 这里优先使用仍以属性包装器实现 SwiftUI 的 macOS 26.5 SDK。
SDK="/Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk"
if [ ! -d "$SDK" ]; then
  SDK=$(xcrun --show-sdk-path)
fi

echo "==> 使用 SDK: $SDK"

echo "==> 清理"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo "==> 编译 Swift"
# OPT 可用环境变量覆盖：OPT=-Onone 关闭优化（排查 -O 误编译导致的崩溃）
# TGT 可用环境变量覆盖部署目标，例如 TGT=arm64-apple-macosx27.0 直接使用系统原生并发实现
swiftc -parse-as-library \
  -target ${TGT:-arm64-apple-macosx14.0} \
  -sdk "$SDK" \
  ${OPT:--O} \
  -module-name SiyecaoTV \
  Sources/*.swift \
  -o "$APP/Contents/MacOS/$APP_NAME"

echo "==> 组装 App Bundle"
cp Resources/Info.plist "$APP/Contents/Info.plist"
cp Resources/donate_qr.png "$APP/Contents/Resources/donate_qr.png"
cp Resources/icon.icns "$APP/Contents/Resources/icon.icns"
cp Resources/douban_catalog.json "$APP/Contents/Resources/douban_catalog.json"

echo "==> 签名"
codesign --force --sign - --timestamp=none "$APP" >/dev/null 2>&1 || true

echo "==> 打包 DMG"
rm -f "$BUILD_DIR/$DISPLAY_NAME.dmg"
STAGE="$BUILD_DIR/dmg-stage"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "$DISPLAY_NAME" -srcfolder "$STAGE" -ov -format UDZO "$BUILD_DIR/$DISPLAY_NAME.dmg" >/dev/null
rm -rf "$STAGE"

echo "==> 完成"
echo "APP: $APP"
echo "DMG: $BUILD_DIR/$DISPLAY_NAME.dmg"
