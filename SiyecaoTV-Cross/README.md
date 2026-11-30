# 四叶草TV 跨平台版（macOS / Linux / Android）

基于 `build-win/SiyecaoTV-Rust`（Tauri v2 + Rust）的代码，完成 macOS、Linux、Android 三端适配。
原 Windows 工程保持不变，所有改动都在本目录 `SiyecaoTV-Cross/`。

## 目录结构

```
SiyecaoTV-Cross/
├── ui/                         # 前端（原样复用）
├── src-tauri/
│   ├── src/                    # Rust 业务代码（含三端平台适配）
│   │   ├── cred.rs             # 凭据库：Win Credential / macOS Keychain / Linux libsecret / Android 私有存储
│   │   ├── power.rs            # 播放电源：Win EcoQoS / macOS caffeinate / Linux systemd-inhibit / Android WakeLock
│   │   ├── update.rs           # 更新包按平台挑选：exe / dmg / AppImage+deb / apk
│   │   ├── sync.rs             # DEVICE_TYPE 按平台：win / mac / linux / android
│   │   └── state.rs            # 设备默认名按平台生成
│   ├── assets/                 # 全平台图标：icns / ico / 多尺寸 png
│   ├── capabilities/           # Tauri 权限配置
│   └── tauri.conf.json         # 跨平台打包配置
├── android-overlay/            # Android 定制覆盖层（CI 在 tauri android init 后覆盖）
│   └── app/src/main/           # Manifest 权限 + 全屏/常亮主题（Activity 用 Tauri 默认 Kotlin 版）
├── build-macos.sh              # macOS 一键构建
├── build-linux.sh              # Linux 一键构建
└── build-android.sh            # Android 一键构建
```

## 平台适配点

| 能力 | Windows | macOS | Linux | Android |
|---|---|---|---|---|
| 凭据存储 | Credential Manager | `security` Keychain | `secret-tool` (libsecret) | 应用私有目录 0700 |
| 防息屏/电源 | EcoQoS + 1ms 定时器 + SetThreadExecutionState | `caffeinate -dims` | `systemd-inhibit` / `xset` | 主题 `windowKeepScreenOn`（Tauri 默认 Activity） |
| 设备类型标识 | `win` | `mac` | `linux` | `android` |
| 更新包格式 | `.exe` / `.zip` | `.dmg` / `.app.tar.gz` | `.AppImage` / `.deb` | `.apk` |
| 打包产物 | NSIS installer | `.app` / `.dmg` | `.deb` / `.AppImage` | `.apk` (arm64 / armv7) |

业务代码（聚合搜索、配置镜像轮换、直播、弹幕、封面缓存、本地代理、云同步、HLS 重写）全部平台无关，三端直接复用。

## 构建

```bash
# macOS（在 Mac 上执行）
./build-macos.sh

# Linux（在 Linux 上执行）
./build-linux.sh

# Android（任意主机，需 Android SDK + NDK）
export ANDROID_HOME=/path/to/Android/Sdk
export NDK_HOME=$ANDROID_HOME/ndk/<version>
./build-android.sh
```

前置条件：Rust（https://sh.rustup.rs）、Node.js 18+、Tauri v2 CLI（脚本自动安装）。
Linux 打包依赖由脚本通过 apt/dnf/pacman 自动安装。

## 验证

构建完成后检查：

```bash
# macOS
ls src-tauri/target/release/bundle/macos/ src-tauri/target/release/bundle/dmg/

# Linux
ls src-tauri/target/release/bundle/deb/ src-tauri/target/release/bundle/appimage/

# Android
find src-tauri/gen/android/app/build/outputs/apk -name '*.apk'
```
