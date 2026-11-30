#!/usr/bin/env bash
# Linux 一键构建：deb + AppImage
set -euo pipefail
cd "$(dirname "$0")"

echo "== [1/5] 检查/安装系统依赖 =="
if command -v apt-get >/dev/null; then
  sudo apt-get update
  sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf
elif command -v dnf >/dev/null; then
  sudo dnf install -y webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel librsvg2-devel patchelf
elif command -v pacman >/dev/null; then
  sudo pacman -S --needed webkit2gtk gtk3 libappindicator-gtk3 librsvg patchelf
fi

echo "== [2/5] 检查工具链 =="
command -v cargo >/dev/null || { echo "请先安装 Rust: https://sh.rustup.rs"; exit 1; }

echo "== [3/5] 安装 Tauri CLI =="
npm install

echo "== [4/5] 构建 Linux 版本 =="
npx tauri build --bundles deb,appimage

echo "== [5/5] 产物 =="
ls -lh src-tauri/target/release/bundle/deb/ src-tauri/target/release/bundle/appimage/ 2>/dev/null || true
