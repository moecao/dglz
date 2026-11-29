import SwiftUI

enum MainRoute: String, CaseIterable, Identifiable {
    case home = "首页"
    case live = "直播"
    case library = "收藏"
    case settings = "设置"

    var id: String { rawValue }

    var icon: String {
        switch self {
        case .home: return "house.fill"
        case .live: return "tv.fill"
        case .library: return "heart.fill"
        case .settings: return "gearshape.fill"
        }
    }
}

struct RootView: View {
    @EnvironmentObject private var app: AppState

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                // 播放页是全屏不透明黑底，下面这层页面不需要响应鼠标。
                // 关掉命中测试可以避免 SwiftUI 命中链遍历到下层页面里的
                // ScrollView 等平台视图（那类响应者在这版 macOS 上被访问就会崩）。
                .allowsHitTesting(app.player == nil)

            if let target = app.detailTarget {
                DetailView(initial: target, sources: app.detailSources)
                    .allowsHitTesting(app.player == nil)
                    .transition(.opacity)
                    .zIndex(5)
            }

            if let prep = app.playPreparing, app.player == nil {
                VStack(spacing: 14) {
                    Spinner(size: 24)
                    Text(prep)
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.textDim)
                }
                .padding(.horizontal, 34)
                .padding(.vertical, 26)
                .background(Color.black.opacity(0.82), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 16, style: .continuous)
                        .stroke(Theme.stroke, lineWidth: 1)
                )
                .shadow(color: .black.opacity(0.45), radius: 20, y: 10)
                .zIndex(25)
                .allowsHitTesting(false)
                .transition(.opacity)
            }

            if let req = app.player {
                PlayerScreen(request: req)
                    .transition(.opacity)
                    .zIndex(20)
            }

            if let toast = app.toast {
                VStack {
                    Spacer()
                    ToastBanner(text: toast)
                        .padding(.bottom, 34)
                }
                .zIndex(30)
                .allowsHitTesting(false)
            }

            if app.appDisabled {
                LockScreenView()
                    .transition(.opacity)
                    .zIndex(40)
            }
        }
        .animation(.easeOut(duration: 0.18), value: app.detailTarget?.id)
        .frame(minWidth: 480, minHeight: 320)
        .animation(.easeOut(duration: 0.18), value: app.player == nil)
        .sheet(item: $app.castTarget) { target in
            CastSheet(target: target)
                .environmentObject(app)
        }
        .task {
            if app.config == nil { await app.ensureConfig() }
            await PlayerAutoTest.runIfNeeded(app)
        }
    }

    @ViewBuilder
    private var content: some View {
        ZStack {
            // 首页始终保留在视图树中，切到设置等版块再回来不会重建或重新请求。
            HomeView()
                .opacity(app.route == .home ? 1 : 0)
                .allowsHitTesting(app.route == .home)

            if app.route != .home {
                switch app.route {
                case .live:
                    LiveView()
                case .library:
                    LibraryView()
                case .settings:
                    SettingsView()
                case .home:
                    EmptyView()
                }
            }
        }
    }
}

/// 页面滚动容器：向下滚过阈值后，右下角出现「返回顶部」悬浮按钮
struct PageScrollView<Content: View>: View {
    private let threshold: CGFloat
    private let content: Content
    @State private var scrolled = false

    init(threshold: CGFloat = 320, @ViewBuilder content: () -> Content) {
        self.threshold = threshold
        self.content = content()
    }

    var body: some View {
        ScrollViewReader { proxy in
            scrollArea
                .overlay(alignment: .bottomTrailing) {
                    if scrolled {
                        Button {
                            withAnimation(.easeInOut(duration: 0.3)) {
                                proxy.scrollTo("page_top", anchor: .top)
                            }
                        } label: {
                            Image(systemName: "arrow.up")
                                .font(.system(size: 15, weight: .bold))
                                .foregroundStyle(Theme.accent)
                                .frame(width: 42, height: 42)
                                .background(.ultraThinMaterial, in: Circle())
                                .overlay(Circle().stroke(Theme.stroke, lineWidth: 1))
                                .shadow(color: .black.opacity(0.45), radius: 12, y: 5)
                        }
                        .buttonStyle(.plain)
                        .help("返回顶部")
                        .padding(.trailing, 26)
                        .padding(.bottom, 26)
                        .transition(.opacity.combined(with: .scale(scale: 0.9)))
                    }
                }
        }
    }

    /// macOS 15+ 用系统的滚动几何回调（最可靠），旧系统退回 Preference + 命名坐标空间
    @ViewBuilder
    private var scrollArea: some View {
        if #available(macOS 15.0, *) {
            ScrollView(.vertical, showsIndicators: false) { inner }
                .onScrollGeometryChange(for: CGFloat.self) { geometry in
                    geometry.contentOffset.y + geometry.contentInsets.top
                } action: { _, offset in
                    update(offset)
                }
        } else {
            ScrollView(.vertical, showsIndicators: false) { inner }
                .coordinateSpace(name: "pageScroll")
                .onPreferenceChange(PageScrollOffsetKey.self) { value in
                    update(-value)
                }
        }
    }

    private var inner: some View {
        content
            .background(
                GeometryReader { geo in
                    Color.clear.preference(key: PageScrollOffsetKey.self,
                                           value: geo.frame(in: .named("pageScroll")).minY)
                }
            )
            .id("page_top")
    }

    /// offset 为向下滚动的距离（正数）
    private func update(_ offset: CGFloat) {
        let shouldShow = offset > threshold
        guard shouldShow != scrolled else { return }
        withAnimation(.easeOut(duration: 0.18)) { scrolled = shouldShow }
    }
}

struct PageScrollOffsetKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = nextValue()
    }
}

/// 顶部导航条：随页面内容一起滚动（各页面把它放在自己的 ScrollView 顶部）
struct AppTopBar: View {
    @EnvironmentObject private var app: AppState
    @State private var searchText = ""

    var body: some View {
        HStack(spacing: 20) {
            HStack(spacing: 9) {
                CloverLogo(size: 22)
                VStack(alignment: .leading, spacing: 0) {
                    Text("四叶草TV")
                        .font(.system(size: 14, weight: .bold))
                        .foregroundStyle(Theme.text)
                    Text("macOS 原生版")
                        .font(.system(size: 9))
                        .foregroundStyle(Theme.textFaint)
                }
            }

            HStack(spacing: 4) {
                ForEach(MainRoute.allCases) { item in
                    TopNavItem(route: item, selected: app.route == item) {
                        withAnimation(.easeOut(duration: 0.18)) {
                            // 已在首页时再次点首页 tab → 如果正在搜索则清空回到冷启动浏览态
                            if item == .home && app.route == .home {
                                if app.searched || app.searching {
                                    app.resetSearch()
                                }
                            } else {
                                app.route = item
                            }
                        }
                    }
                }
            }

            Spacer(minLength: 18)

            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textFaint)
                TextField("搜索电影、电视剧、动漫…", text: $searchText)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text)
                    .onSubmit { doSearch() }
                if !searchText.isEmpty {
                    Button {
                        searchText = ""
                        // 关闭搜索即终止后台搜索并回到首页，避免结果稍后回填把页面弹回搜索页
                        app.resetSearch()
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 11))
                            .foregroundStyle(Theme.textFaint)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 12)
            .frame(width: 300, height: 34)
            .glassPanel(corner: 10)

            // 窗口置顶开关（原「全网搜索」按钮位置，搜索改为回车触发）
            Button {
                app.setAlwaysOnTop(!app.alwaysOnTop)
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: app.alwaysOnTop ? "pin.fill" : "pin")
                        .font(.system(size: 11, weight: .semibold))
                    Text("置顶")
                        .font(.system(size: 12, weight: .semibold))
                }
                .foregroundStyle(app.alwaysOnTop ? .black : Theme.textDim)
                .padding(.horizontal, 16)
                .frame(height: 34)
                .background(app.alwaysOnTop ? AnyShapeStyle(Theme.accent) : AnyShapeStyle(Color.white.opacity(0.06)),
                            in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(app.alwaysOnTop ? Color.clear : Theme.stroke, lineWidth: 1)
                )
            }
            .buttonStyle(.plain)
            .help(app.alwaysOnTop ? "取消窗口置顶" : "窗口始终显示在最前")
        }
        .padding(.horizontal, 28)
        .frame(height: 54)
        .background(Theme.sidebar)
        .overlay(alignment: .bottom) {
            Rectangle().fill(Theme.stroke).frame(height: 1)
        }
    }

    private func doSearch() {
        let kw = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !kw.isEmpty else { return }
        app.route = .home
        app.requestSearch(kw)
    }
}

/// 服务端紧急关停后的锁定页：全屏接管，服务恢复后自动消失
struct LockScreenView: View {
    @EnvironmentObject private var app: AppState

    @State private var busy = false

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            VStack(spacing: 12) {
                CloverLogo(size: 46)
                    .padding(.bottom, 6)

                Text("服务已停用")
                    .font(.system(size: 26, weight: .bold))
                    .foregroundStyle(Theme.text)

                Text("四叶草TV 服务端已紧急关停，本设备暂时无法使用。")
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.textDim)

                Text("服务恢复后将自动解锁，无需重装 App。")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textFaint)

                Button(action: retry) {
                    Text(busy ? "正在检测…" : "立即重试")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.black)
                        .padding(.horizontal, 20)
                        .frame(height: 34)
                        .background(Theme.accent.opacity(busy ? 0.55 : 1), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(busy)
                .padding(.top, 14)
            }
            .padding(40)
        }
        .task {
            while !Task.isCancelled && app.appDisabled {
                try? await Task.sleep(nanoseconds: 5_000_000_000)
                if Task.isCancelled { return }
                retry()
            }
        }
    }

    private func retry() {
        guard !busy else { return }
        busy = true
        app.checkAppEnabled()
        Task {
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            busy = false
        }
    }
}

struct TopNavItem: View {
    var route: MainRoute
    var selected: Bool
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: route.icon)
                    .font(.system(size: 12, weight: .semibold))
                Text(route.rawValue)
                    .font(.system(size: 13, weight: selected ? .semibold : .regular))
            }
            .foregroundStyle(selected ? Theme.accent : (hover ? Theme.text : Theme.textDim))
            .padding(.horizontal, 14)
            .frame(height: 34)
            .background(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(selected ? Theme.accentDim : .clear)
            )
        }
        .buttonStyle(.plain)
    }
}
