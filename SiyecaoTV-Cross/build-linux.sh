#!/usr/bin/env bash
# Linux 一键构建：deb + AppImage
set -euo pipefail
cd "$(dirname "$0")"

echo "== [1/5] 检查/安装系统依赖 =="
# 注意：WebKitGTK 的 <video> 走系统 GStreamer 管线，缺插件时点播放会无限缓冲（autoaudiosink/hlsdemux 等 not found），
# 因此除编译依赖外还安装各发行版的 GStreamer 插件与解码器（构建机能播了，产物运行时仍依赖目标机插件）。
if command -v apt-get >/dev/null; then
  sudo apt-get update
  sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf \
    gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav
elif command -v dnf >/dev/null; then
  sudo dnf install -y webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel librsvg2-devel patchelf \
    gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugins-ugly gstreamer1-libav
elif command -v pacman >/dev/null; then
  sudo pacman -S --needed webkit2gtk gtk3 libappindicator-gtk3 librsvg patchelf \
    gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav gst-plugin-va
fi

echo "== [2/5] 检查工具链 =="
command -v cargo >/dev/null || { echo "请先安装 Rust: https://sh.rustup.rs"; exit 1; }

echo "== [3/5] 安装 Tauri CLI =="
npm install

echo "== [4/5] 构建 Linux 版本 =="
npx tauri build --bundles deb,appimage

echo "== [5/5] 产物 =="
TARGET_ROOT="${CARGO_TARGET_DIR:-../target}"
ls -lh "$TARGET_ROOT"/release/bundle/deb/ "$TARGET_ROOT"/release/bundle/appimage/ 2>/dev/null || true
