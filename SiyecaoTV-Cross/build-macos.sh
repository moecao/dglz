#!/usr/bin/env bash
# macOS 一键构建：dmg + app（支持 Apple Silicon / Intel）
set -euo pipefail
cd "$(dirname "$0")"

echo "== [1/4] 检查工具链 =="
command -v cargo >/dev/null || { echo "请先安装 Rust: https://sh.rustup.rs"; exit 1; }
xcode-select -p >/dev/null 2>&1 || { echo "请先安装 Xcode Command Line Tools: xcode-select --install"; exit 1; }

echo "== [2/4] 安装 Tauri CLI =="
npm install

echo "== [3/4] 构建 macOS 版本 =="
npx tauri build --target "$(rustc -vV | sed -n 's/^host: //p')" --bundles dmg,app

echo "== [4/4] 产物 =="
TARGET_ROOT="${CARGO_TARGET_DIR:-../target}"
HOST_TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
ls -lh "$TARGET_ROOT/$HOST_TRIPLE"/release/bundle/macos/ "$TARGET_ROOT/$HOST_TRIPLE"/release/bundle/dmg/ 2>/dev/null || true
