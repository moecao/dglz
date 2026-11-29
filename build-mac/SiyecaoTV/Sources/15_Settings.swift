import SwiftUI
import AppKit

struct SettingsView: View {
    @EnvironmentObject private var app: AppState
    @State private var qrImage: NSImage?

    private let pad: CGFloat = 34

    var body: some View {
        PageScrollView {
            VStack(alignment: .leading, spacing: 22) {
                AppTopBar()
                VStack(alignment: .leading, spacing: 22) {
                    header
                    homeSection
                    sourceSection
                    playbackSection
                    dataSection
                    syncSection
                    updateSection
                    aboutSection
                }
                .padding(.horizontal, pad)
            }
            .padding(.bottom, 50)
        }
        .onAppear {
            if qrImage == nil,
               let url = Bundle.main.url(forResource: "donate_qr", withExtension: "png") {
                qrImage = NSImage(contentsOf: url)
            }
        }
        .task {
            // 进入设置页自动刷新注册用户量
            await app.syncFetchStats()
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("设置")
                .font(.system(size: 27, weight: .heavy))
                .foregroundStyle(Theme.text)
            Text("内置源、播放与本地数据")
                .font(.system(size: 12))
                .foregroundStyle(Theme.textDim)
        }
        .padding(.top, 18)
        .padding(.bottom, 4)
    }

    private var homeSection: some View {
        section("首页内容") {
            HStack(spacing: 10) {
                SourceModeCard(title: "聚合首页",
                               subtitle: "汇总全源分类与封面影片，无需预搜索",
                               selected: app.homeMode == "aggregate") {
                                    setHomeMode("aggregate")
                }
                SourceModeCard(title: "豆瓣首页",
                               subtitle: "电影、电视剧、综艺、动漫目录，点击后匹配可播放源",
                               selected: app.homeMode == "douban") {
                                    setHomeMode("douban")
                }
                SourceModeCard(title: "配置源首页",
                               subtitle: "显示当前配置站的最新上架与分类",
                               selected: app.homeMode == "config") {
                                    setHomeMode("config")
                }
            }
            Text("默认使用聚合首页，直接展示全源分类中的封面影片；切换后首页立即刷新，继续观看与播放记录不受影响。")
                .font(.system(size: 10.5))
                .foregroundStyle(Theme.textFaint)
        }
    }

    private func setHomeMode(_ mode: String) {
        guard app.homeMode != mode else { return }
        app.homeMode = mode
        UserDefaults.standard.set(mode, forKey: "homeMode")
        app.resetSearch()
    }

    private var sourceSection: some View {
        section("源配置") {
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(app.config == nil ? "尚未加载" : "\(app.sites.count) 个可用站点")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(Theme.text)
                    Text({
                        if app.useCustomConfig {
                            return app.customConfigURL.isEmpty ? "自定义源尚未填写" : "自定义源 · \(app.customConfigURL)"
                        }
                        if app.exactConfigURL.isEmpty {
                            return "智能内置源 · 自动模式"
                        }
                        if let idx = app.allMirrors.firstIndex(of: app.exactConfigURL) {
                            return "智能内置源 · 已锁定 \(mirrorLabel(app.exactConfigURL, index: idx))"
                        }
                        return "智能内置源 · 已锁定自定义地址"
                    }())
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textFaint)
                        .lineLimit(2)
                }
                Spacer()
                Button {
                    Task { await app.loadConfig(force: true) }
                } label: {
                    HStack(spacing: 5) {
                        if app.configLoading {
                            Spinner(size: 12)
                        }
                        Text(app.configLoading ? "更新中…" : "重新加载")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .foregroundStyle(Theme.accent)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 7)
                    .background(Theme.accentDim, in: Capsule())
                }
                .buttonStyle(.plain)
                .disabled(app.configLoading)
            }

            if let err = app.configError {
                Text(err)
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.gold)
            }

            Divider().overlay(Theme.stroke)

            // 模式选择
            HStack(spacing: 10) {
                SourceModeCard(title: "智能内置源",
                               subtitle: "默认自动，也可手动指定某个源",
                               selected: !app.useCustomConfig) {
                    app.useCustomConfig = false
                    UserDefaults.standard.set(false, forKey: "useCustomConfig")
                    Task { await app.loadConfig(force: true) }
                }
                SourceModeCard(title: "自定义配置源",
                               subtitle: "粘贴任意 JSON 配置 URL 或本地文件路径",
                               selected: app.useCustomConfig) {
                    app.useCustomConfig = true
                    UserDefaults.standard.set(true, forKey: "useCustomConfig")
                    if !app.customConfigURL.isEmpty {
                        Task { await app.loadConfig(force: true) }
                    }
                }
            }

            if app.useCustomConfig {
                Divider().overlay(Theme.stroke)

                VStack(alignment: .leading, spacing: 8) {
                    Text("配置地址或本地 JSON 路径")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textFaint)

                    HStack(spacing: 8) {
                        Image(systemName: "link")
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textFaint)
                        TextField("https://… 或 /Users/…/config.json", text: Binding(
                            get: { app.customConfigURL },
                            set: {
                                app.customConfigURL = $0
                                UserDefaults.standard.set($0, forKey: "customConfigURL")
                            }
                        ))
                        .textFieldStyle(.plain)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.text)
                        .onSubmit {
                            UserDefaults.standard.set(app.customConfigURL, forKey: "customConfigURL")
                            Task { await app.loadConfig(force: true) }
                        }
                    }
                    .padding(.horizontal, 12)
                    .frame(height: 34)
                    .glassPanel(corner: 8)

                    HStack {
                        Button {
                            UserDefaults.standard.set(app.customConfigURL, forKey: "customConfigURL")
                            Task { await app.loadConfig(force: true) }
                        } label: {
                            Text("加载自定义源")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(.black)
                                .padding(.horizontal, 14)
                                .frame(height: 28)
                                .background(Theme.accent, in: RoundedRectangle(cornerRadius: 7))
                        }
                        .buttonStyle(.plain)

                        Button {
                            pickFile()
                        } label: {
                            Text("选择本地文件")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(Theme.text)
                                .padding(.horizontal, 14)
                                .frame(height: 28)
                                .background(Theme.card, in: RoundedRectangle(cornerRadius: 7))
                        }
                        .buttonStyle(.plain)
                        Spacer()
                    }

                    Text("支持格式：直接 TVBox JSON，或 FongMi 等仓库返回的 {\"data\":{...}} 包裹形式。")
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textFaint)
                }
            } else {
                Divider().overlay(Theme.stroke)

                Text("智能内置源（点击切换，默认自动；兜底源仅手动启用）")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.textFaint)

                VStack(spacing: 6) {
                    // 预设项：自动——不锁定任何源，启动时自动遍历找第一个可用的
                    let autoActive = !app.useCustomConfig && app.exactConfigURL.isEmpty
                    Button {
                        app.exactConfigURL = ""
                        app.mirrorIndex = 0
                        UserDefaults.standard.set(0, forKey: "mirrorIndex")
                        Task { await app.loadConfig(force: true) }
                    } label: {
                        HStack(spacing: 9) {
                            Image(systemName: autoActive ? "checkmark.circle.fill" : "circle")
                                .font(.system(size: 12))
                                .foregroundStyle(autoActive ? Theme.accent : Theme.textFaint)
                            VStack(alignment: .leading, spacing: 1) {
                                Text("自动")
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(autoActive ? Theme.text : Theme.textDim)
                                    .lineLimit(1)
                                Text("自动选择可用源，稳定可靠")
                                    .font(.system(size: 9.5))
                                    .foregroundStyle(Theme.textFaint)
                                    .lineLimit(1)
                            }
                            Spacer()
                        }
                        .padding(.horizontal, 10)
                        .frame(height: 32)
                        .background(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .fill(autoActive ? Theme.accentDim : Theme.card.opacity(0.5))
                        )
                    }
                    .buttonStyle(.plain)

                    ForEach(Array(app.allMirrors.enumerated()), id: \.offset) { idx, url in
                        let active = !app.useCustomConfig && app.exactConfigURL == url
                        Button {
                            app.exactConfigURL = url
                            Task { await app.loadConfig(force: true) }
                        } label: {
                            HStack(spacing: 9) {
                                Image(systemName: active ? "checkmark.circle.fill" : "circle")
                                    .font(.system(size: 12))
                                    .foregroundStyle(active ? Theme.accent : Theme.textFaint)
                                Text(mirrorLabel(url, index: idx))
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(active ? Theme.text : Theme.textDim)
                                    .lineLimit(1)
                                Spacer()
                            }
                            .padding(.horizontal, 10)
                            .frame(height: 30)
                            .background(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .fill(active ? Theme.accentDim : Theme.card.opacity(0.5))
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    private func pickFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.title = "选择自定义配置 JSON"
        if panel.runModal() == .OK, let url = panel.url {
            app.customConfigURL = url.path
            UserDefaults.standard.set(url.path, forKey: "customConfigURL")
            Task { await app.loadConfig(force: true) }
        }
    }

    private var playbackSection: some View {
        section("播放与弹幕") {
            ToggleRow(title: "弹幕",
                      subtitle: "自动匹配 B 站同名剧集弹幕",
                      isOn: Binding(get: { app.danmakuEnabled }, set: { app.danmakuEnabled = $0; UserDefaults.standard.set($0, forKey: "danmakuEnabled") }))

            if app.danmakuEnabled {
                HStack {
                    Text("字号")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textDim)
                        .frame(width: 40, alignment: .leading)
                    Slider(value: Binding(get: { app.danmakuSize }, set: { app.danmakuSize = $0; UserDefaults.standard.set($0, forKey: "danmakuSize") }), in: 14...34)
                        .tint(Theme.accent)
                    Text("\(Int(app.danmakuSize))")
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(Theme.textFaint)
                        .frame(width: 26)
                }
                HStack {
                    Text("透明")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textDim)
                        .frame(width: 40, alignment: .leading)
                    Slider(value: Binding(get: { app.danmakuOpacity }, set: { app.danmakuOpacity = $0; UserDefaults.standard.set($0, forKey: "danmakuOpacity") }), in: 0.3...1)
                        .tint(Theme.accent)
                }
            }
        }
    }

    private var dataSection: some View {
        section("本地数据") {
            HStack {
                Text("观看历史 \(app.history.count) 条 · 收藏 \(app.favorites.count) 部")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textDim)
                Spacer()
                ClearAllButton(title: "清空历史") {
                    app.clearHistory()
                    app.toast("播放记录已清空")
                }
                .disabled(app.history.isEmpty)
                ClearAllButton(title: "清空收藏") { app.clearFavorites() }
                    .disabled(app.favorites.isEmpty)
                Button("清空缓存") {
                    URLCache.shared.removeAllCachedResponses()
                    app.toast("图片缓存已清理")
                }
                .buttonStyle(.plain)
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textDim)
            }
        }
    }

    @State private var syncUsernameInput = ""
    @State private var syncPasswordInput = ""

    private var syncSection: some View {
        section("播放记录同步") {
            if app.userCount > 0 {
                HStack(spacing: 6) {
                    Image(systemName: "person.2.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.accent)
                    Text("注册用户总数：\(app.userCount)")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Theme.text)
                    if app.userNo > 0 {
                        Text("·")
                            .font(.system(size: 11))
                            .foregroundStyle(Theme.textFaint)
                        Text("您是第 \(app.userNo) 位用户")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(Theme.gold)
                    }
                    Spacer()
                    Text("每 20 秒自动刷新")
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textFaint)
                }
                Divider().overlay(Theme.stroke)
            }
            if app.syncEnabled {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(Theme.accent)
                        Text("已登录: \(app.syncUsername)")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Theme.text)
                        Spacer()
                        Button("退出登录") {
                            app.syncLogout()
                        }
                        .buttonStyle(.plain)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textDim)
                    }
                    Text(app.syncStatus.isEmpty ? "播放记录会自动同步" : app.syncStatus)
                        .font(.system(size: 11))
                        .foregroundStyle(app.syncStatus.contains("失败") || app.syncStatus.contains("错误") ? .red : Theme.textDim)
                }
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    Text("注册或登录后，播放记录会自动在多台设备间同步")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textDim)
                    HStack(spacing: 10) {
                        TextField("用户名", text: $syncUsernameInput)
                            .textFieldStyle(.roundedBorder)
                            .frame(width: 120)
                        SecureField("密码", text: $syncPasswordInput)
                            .textFieldStyle(.roundedBorder)
                            .frame(width: 120)
                        Button("注册") {
                            Task { await app.syncRegister(username: syncUsernameInput, password: syncPasswordInput) }
                        }
                        .buttonStyle(.plain)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.accent)
                        Button("登录") {
                            Task { await app.syncLogin(username: syncUsernameInput, password: syncPasswordInput) }
                        }
                        .buttonStyle(.plain)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.accent)
                    }
                    Text(app.syncStatus)
                        .font(.system(size: 11))
                        .foregroundStyle(app.syncStatus.contains("失败") || app.syncStatus.contains("错误") ? .red : Theme.textDim)
                }
            }
        }
    }

    private var updateSection: some View {
        section("版本更新") {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(app.updateVersion.isEmpty ? "当前版本 \(AppState.currentAppVersion)" : "发现新版本 \(app.updateVersion)")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(app.updateVersion.isEmpty ? Theme.text : Theme.gold)
                    Text(app.updateVersion.isEmpty ? "更新来自四叶草自有发布仓库" : "当前版本 \(AppState.currentAppVersion) · 下载 dmg 后拖入「应用程序」即可")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textFaint)
                }
                Spacer()
                Button {
                    app.checkForUpdate(manual: true)
                } label: {
                    HStack(spacing: 5) {
                        if app.updateChecking { Spinner(size: 12) }
                        Text(app.updateChecking ? "检查中…" : "检查更新")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .foregroundStyle(Theme.accent)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 7)
                    .background(Theme.accentDim, in: Capsule())
                }
                .buttonStyle(.plain)
                .disabled(app.updateChecking)

                if !app.updateVersion.isEmpty {
                    Button {
                        app.downloadUpdate()
                    } label: {
                        Text(app.updateDownloading ? "下载中…" : "下载更新")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.black)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 7)
                            .background(Theme.accent, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(app.updateDownloading)
                }
            }

            if !app.updateNotes.isEmpty {
                Text(app.updateNotes)
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.textDim)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var aboutSection: some View {
        section("关于") {
            HStack(alignment: .top, spacing: 24) {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 9) {
                        CloverLogo(size: 24)
                        Text("四叶草TV · macOS")
                            .font(.system(size: 14, weight: .bold))
                            .foregroundStyle(Theme.text)
                    }
                    Text("版本 \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "1.0.1") · SwiftUI 原生")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textFaint)
                    Text("内置四叶草智能源，支持分类、搜索、详情、选集、弹幕与直播。所有内容均来自第三方公开接口，本软件仅做聚合展示。")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("如果这个版本对你有帮助，欢迎扫码赞赏支持。")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textFaint)
                        .padding(.top, 4)
                }
                Spacer()
                VStack(spacing: 6) {
                    if let img = qrImage {
                        Image(nsImage: img)
                            .resizable()
                            .interpolation(.high)
                            .frame(width: 168, height: 168)
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.stroke, lineWidth: 1))
                    } else {
                        RoundedRectangle(cornerRadius: 10)
                            .fill(Theme.card)
                            .frame(width: 168, height: 168)
                    }
                    Text("微信扫码赞赏")
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textFaint)
                }
            }
        }
    }

    @ViewBuilder
    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            SectionTitle(text: title)
            VStack(alignment: .leading, spacing: 12) {
                content()
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .glassPanel(corner: 14)
        }
    }

    private func mirrorLabel(_ url: String, index: Int) -> String {
        if url.contains("anaer_meow") { return "主源 · anaer_meow" }
        if url.contains("gaotianliuyun") { return "备用 · 0827" }
        if url.contains("liu673cn") { return "备用 · m.json" }
        if url.contains("xyq254245") { return "备用 · XYQTVBox" }
        return url
    }
}

struct ToggleRow: View {
    var title: String
    var subtitle: String
    @Binding var isOn: Bool

    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(Theme.text)
                Text(subtitle)
                    .font(.system(size: 10.5))
                    .foregroundStyle(Theme.textFaint)
            }
            Spacer()
            Toggle("", isOn: $isOn)
                .toggleStyle(.switch)
                .labelsHidden()
                .tint(Theme.accent)
        }
    }
}

struct SourceModeCard: View {
    var title: String
    var subtitle: String
    var selected: Bool
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 16))
                    .foregroundStyle(selected ? Theme.accent : Theme.textFaint)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(selected ? Theme.text : Theme.textDim)
                    Text(subtitle)
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textFaint)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(selected ? Theme.accentDim : (hover ? Theme.card.opacity(0.8) : Theme.card.opacity(0.5)))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(selected ? Theme.accent : Theme.stroke.opacity(0.4), lineWidth: selected ? 1.5 : 1)
                    )
            )
        }
        .buttonStyle(.plain)
    }
}
