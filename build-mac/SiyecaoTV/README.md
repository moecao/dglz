# 四叶草TV · macOS 原生版

基于 FongMi/TV（四叶草TV盒子）交互与播放逻辑，使用 **SwiftUI 原生自研** 的 macOS 桌面客户端。UI 贴近 Android leanback 电视端布局，无 Electron、无跨端壳。

## 功能特性

- **顶部导航**：首页 / 直播 / 收藏 / 设置，导航条随页面内容滚动
- **首页一体化**：继续观看、最新上架、分类浏览、全网搜索合并为一个页面
- **全网聚合搜索**：并发搜索全部可搜索站点，按片名归一化合并，按响应速度排序
- **全源线路池**：点击任意影片后自动加载所有源中的线路，按源速度排序，默认选最快线路
- **智能自动切线**：播放失败立即切换下一条最快线路；播放中缓冲超过阈值视为卡顿并切换；跨源切换保持同一集与播放进度
- **直播自动切线**：同一频道的多条地址按顺序自动切换，全部失败才提示
- **封面快速播放**：鼠标悬停封面出现播放按钮，点击直接播放；继续观看的播放按钮从上次集数与进度续播
- **弹幕**：B 站弹幕源，支持开关、字号、透明度
- **双源模式**：智能内置源（8 个镜像自动切换）或用户自定义 JSON 配置源（URL / 本地文件）

## 系统要求

- macOS 14.0 及以上
- Apple Silicon（当前构建目标为 arm64）

## 安装

直接下载 `dist/四叶草TV.dmg`，打开后将 `四叶草TV.app` 拖入「应用程序」即可。

应用为 ad-hoc 签名（未做 Apple 公证），首次打开如被拦截，可在「系统设置 → 隐私与安全性」中点击「仍要打开」，或执行：

```bash
xattr -dr com.apple.quarantine "/Applications/四叶草TV.app"
```

## 从源码构建

需要 Xcode Command Line Tools（无需完整 Xcode）：

```bash
cd SiyecaoTV
./build.sh
```

产物：

- `build/四叶草TV.app`
- `build/四叶草TV.dmg`

构建说明：新版 macOS SDK 把 SwiftUI 属性包装器改为宏实现，而 Command Line Tools 不自带 `SwiftUIMacros` 插件，直接编译会报 `external macro implementation type 'SwiftUICore.StateMacro' not found`。因此 `build.sh` 优先使用仍以属性包装器实现 SwiftUI 的 `MacOSX26.5.sdk`，若本机不存在则回退到 `xcrun --show-sdk-path`。

## 目录结构

```
SiyecaoTV/
├── build.sh                 # 一键构建 + 打包 DMG
├── Sources/
│   ├── 01_App.swift         # App 入口与窗口配置
│   ├── 02_Theme.swift       # 配色、海报卡、通用组件
│   ├── 03_Models.swift      # 配置/站点/影片/播放请求等模型
│   ├── 04_Network.swift     # CMS 接口客户端与片名归一化
│   ├── 05_State.swift       # 全局状态、配置加载、历史收藏
│   ├── 08_Danmaku.swift     # 弹幕抓取与渲染
│   ├── 09_Player.swift      # 播放器、解析兜底、自动切线
│   ├── 10_Home.swift        # 首页（继续观看/最新/分类/搜索）
│   ├── 13_Detail.swift      # 详情页与选集
│   ├── 14_Live.swift        # 直播页
│   ├── 15_Settings.swift    # 设置页（源模式、弹幕、打赏）
│   ├── 16_Root.swift        # 路由与顶部导航
│   ├── 17_Library.swift     # 收藏与历史
│   └── 18_Aggregate.swift   # 全源线路池与快速播放
├── Resources/
│   ├── Info.plist
│   ├── icon.icns
│   └── donate_qr.png
└── dist/
    └── 四叶草TV.dmg         # 已编译安装包
```

## 说明

- 本项目仅用于 macOS 客户端技术学习与自用，不内置、不分发任何影视内容。
- 站点数据均来自用户自行填写或公开的第三方接口，内容版权归原站点所有。
- 请遵守所在地法律法规，不要用于任何商业或侵权用途。
