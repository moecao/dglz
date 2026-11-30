import SwiftUI

struct AggregatePageState {
    var videos: [CmsVideo]
    var page: Int
    var hasMore: Bool
}

struct HomeView: View {
    @EnvironmentObject private var app: AppState

    // 发现（最新上架）
    @State private var loading = false
    @State private var error: String?
    @State private var latest: [CmsVideo] = []
    @State private var usingSite: CmsSite?
    @State private var loadToken = 0

    // 分类浏览
    @State private var classes: [CmsClass] = []
    @State private var selectedClass: String = ""
    @State private var videos: [CmsVideo] = []
    @State private var page = 1
    @State private var siteLoading = false
    @State private var loadingMore = false
    @State private var hasMore = true

    // 豆瓣目录
    private let doubanClasses = DoubanCatalog.classes
    @State private var selectedDoubanClass = "movie"
    @State private var doubanVideos: [CmsVideo] = []
    @State private var doubanPage = 1
    @State private var doubanLoading = false
    @State private var doubanLoadingMore = false
    @State private var doubanHasMore = true
    @State private var doubanError: String?
    @State private var doubanLoadToken = 0

    // 聚合目录
    @State private var aggregateClasses: [AggregateHomeCategory] = []
    @State private var selectedAggregateClass = ""
    @State private var aggregateVideos: [CmsVideo] = []
    @State private var aggregatePage = 1
    @State private var aggregateLoading = false
    @State private var aggregateLoadingMore = false
    @State private var aggregateHasMore = true
    @State private var aggregateError: String?
    @State private var aggregateLoadToken = 0
    @State private var aggregateCatalogLoading = false
    @State private var aggregateCatalogToken = 0
    @State private var aggregateEmptyCategoryIDs: Set<String> = []
    /// 已加载过的分类页结果：切回该分类直接复用，不再重新请求。
    @State private var aggregatePageCache: [String: AggregatePageState] = [:]

    // 全网搜索（状态已提升到 AppState，切版块回来不丢失）
    @State private var prevRoute: MainRoute = .home
    @State private var homeReady = false
    @State private var observedConfigRevision = 0

    private let pad: CGFloat = 34
    private let columns = [GridItem(.adaptive(minimum: 158, maximum: 188), spacing: 16)]

    var body: some View {
        PageScrollView {
            VStack(alignment: .leading, spacing: 22) {
                AppTopBar()

                if !historyRecords.isEmpty {
                    historyRow
                }

                // 流式搜索：有结果就显示（哪怕还在搜下一批），进度文字叠加在顶部
                if app.searched || !app.searchResults.isEmpty {
                    if app.searching {
                        HStack(spacing: 8) {
                            Spinner(size: 14)
                            Text(app.searchProgressText)
                                .font(.system(size: 12))
                                .foregroundStyle(Theme.textDim)
                        }
                        .padding(.horizontal, pad)
                    }
                    searchResults
                } else if app.searching {
                    HStack(spacing: 8) {
                        Spinner(size: 14)
                        Text(app.searchProgressText)
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textDim)
                    }
                    .padding(.horizontal, pad)
                } else {
                    browseContent
                }
            }
            .padding(.bottom, 40)
        }
        .task {
            prevRoute = app.route
            // handledSearchSeq 在 AppState 上，HomeView 重建时不会归零，
            // 切版块回来不会重复触发搜索
            if app.searchSeq != app.handledSearchSeq {
                app.handledSearchSeq = app.searchSeq
                startSearch()
            }
            await load()
            observedConfigRevision = app.configRevision
            homeReady = true
        }
        .onChange(of: app.configRevision) { _, newValue in
            guard homeReady, newValue != observedConfigRevision else { return }
            observedConfigRevision = newValue
            Task { await load(force: true) }
        }
        .onChange(of: app.searchSeq) { _, newValue in
            guard newValue != app.handledSearchSeq else { return }
            app.handledSearchSeq = newValue
            startSearch()
        }
        .onChange(of: app.route) { _, new in
            prevRoute = new
        }
        .onChange(of: app.preferredSiteKey) { _, newValue in
            if app.homeMode == "config", newValue != usingSite?.key {
                Task { await load(force: true) }
            }
        }
        .onChange(of: app.homeMode) { _, _ in
            reloadHomeMode()
        }
    }

    // MARK: 继续观看

    /// 同一部片子可能来自不同源/线路，只保留最近一次观看记录
    private var historyRecords: [WatchRecord] {
        var seen = Set<String>()
        return app.history.filter { r in
            seen.insert(Aggregator.normalize(r.vod.name)).inserted
        }
    }

    private var historyRow: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                SectionTitle(text: "继续观看", trailing: "共 \(historyRecords.count) 条")
                ClearAllButton(title: "清空记录") {
                    app.clearHistory()
                    app.toast("播放记录已清空")
                }
            }
            .padding(.horizontal, pad)
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(spacing: 14) {
                    ForEach(historyRecords) { r in
                        PosterCard(title: r.vod.name, pic: r.vod.pic,
                                   remarks: "看到 \(r.position > 0 ? timeText(r.position) : (r.episodeName.isEmpty ? "第 \(r.episodeIndex + 1) 集" : r.episodeName))",
                                   onPlay: { app.quickPlay(r.vod, record: r) },
                                   onCast: { app.prepareCast(r.vod, record: r) },
                                   onDelete: {
                                       app.removeHistory(for: r.vod, flag: r.flag)
                                       app.toast("已从观看历史移除")
                                   }) {
                            app.openDetail(r.vod)
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.vertical, 6)
            }
        }
    }

    // MARK: 浏览（最新 + 分类）

    @ViewBuilder
    private var browseContent: some View {
        if app.homeMode == "aggregate" {
            aggregateSection
        } else if app.homeMode == "douban" {
            doubanSection
        } else if loading && latest.isEmpty {
            LoadingBlock(text: "正在连接内置源…")
        } else if let error = error, latest.isEmpty {
            EmptyState(icon: "wifi.exclamationmark", title: "加载失败", message: error)
        } else {
            if !latest.isEmpty {
                latestRow
            }
            categorySection
        }
    }

    private var aggregateSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "聚合首页",
                         trailing: aggregateCatalogLoading
                            ? (aggregateClasses.isEmpty ? "正在读取首批分类…" : "正在补全全部分类…")
                            : "\(aggregateClasses.count) 个分类")
                .padding(.horizontal, pad)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(aggregateClasses) { category in
                        Chip(text: category.typeName, selected: selectedAggregateClass == category.id) {
                            guard selectedAggregateClass != category.id else { return }
                            aggregateLoadToken += 1
                            selectedAggregateClass = category.id
                            aggregateError = nil
                            aggregateLoading = false
                            aggregateLoadingMore = false
                            if let cached = aggregatePageCache[category.id], !cached.videos.isEmpty {
                                // 之前加载过：立即恢复封面与分页位置，不发网络请求。
                                aggregateVideos = cached.videos
                                aggregatePage = cached.page
                                aggregateHasMore = cached.hasMore
                            } else {
                                aggregateVideos = []
                                aggregatePage = 1
                                aggregateHasMore = true
                                Task { await loadAggregatePage(reset: true) }
                            }
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.vertical, 2)
            }

            if aggregateLoading && aggregateVideos.isEmpty {
                LoadingBlock(text: "正在优先加载首批影片…")
            } else if aggregateVideos.isEmpty {
                EmptyState(icon: "film.stack",
                           title: aggregateClasses.isEmpty ? "暂无聚合分类" : "暂无封面影片",
                           message: aggregateError ?? "该分类没有带有效封面的影片，请换个分类试试")
            } else {
                LazyVGrid(columns: columns, alignment: .leading, spacing: 22) {
                    ForEach(aggregateVideos) { v in
                        PosterCard(title: v.name, pic: v.pic, remarks: v.remarks,
                                   onPlay: { app.quickPlay(v) },
                                   onCast: { app.prepareCast(v) }) {
                            app.openDetail(v)
                        }
                        .onAppear {
                            if v.id == aggregateVideos.last?.id { loadMoreAggregate() }
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.top, 6)

                if aggregateLoadingMore {
                    HStack { Spacer(); Spinner(size: 12); Spacer() }
                        .padding(.vertical, 20)
                }
            }
        }
    }

    private var doubanSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "豆瓣目录",
                         trailing: doubanLoading ? "正在读取目录…" : "\(doubanClasses.count) 个分类")
                .padding(.horizontal, pad)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(doubanClasses) { c in
                        Chip(text: c.typeName, selected: selectedDoubanClass == c.typeId) {
                            guard selectedDoubanClass != c.typeId else { return }
                            selectedDoubanClass = c.typeId
                            doubanVideos = []
                            doubanPage = 1
                            doubanHasMore = true
                            Task { await loadDoubanPage(reset: true) }
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.vertical, 2)
            }

            if doubanLoading && doubanVideos.isEmpty {
                LoadingBlock(text: "正在读取豆瓣目录…")
            } else if doubanVideos.isEmpty {
                EmptyState(icon: "film.stack", title: "暂无豆瓣目录内容",
                           message: doubanError ?? "请稍后重试")
            } else {
                LazyVGrid(columns: columns, alignment: .leading, spacing: 22) {
                    ForEach(doubanVideos) { v in
                        PosterCard(title: v.name, pic: v.pic,
                                   remarks: doubanRemarks(v),
                                   onPlay: { app.quickPlay(v) },
                                   onCast: { app.prepareCast(v) }) {
                            app.openDetail(v)
                        }
                        .onAppear {
                            app.prefetchDouban([v])
                            if v.id == doubanVideos.last?.id { loadMoreDouban() }
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.top, 6)

                if doubanLoadingMore {
                    HStack { Spacer(); Spinner(size: 12); Spacer() }
                        .padding(.vertical, 20)
                }
            }
        }
    }

    private func doubanRemarks(_ video: CmsVideo) -> String {
        var parts: [String] = []
        if !video.year.isEmpty { parts.append(video.year) }
        let score = Self.normalizedScore(video.remarks)
        if !score.isEmpty { parts.append("豆瓣 \(score)") }
        return parts.joined(separator: " · ")
    }

    /// 豆瓣接口偶尔返回 9.6999999993 这类浮点值，统一收成一位小数
    private static func normalizedScore(_ raw: String) -> String {
        guard let value = Double(raw), value > 0 else { return raw }
        return String(format: "%.1f", value)
    }

    private var latestRow: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "最新上架", trailing: "\(latest.count) 部")
                .padding(.horizontal, pad)
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(spacing: 14) {
                    ForEach(latest) { v in
                        PosterCard(title: v.name, pic: v.pic, remarks: v.remarks,
                                   onPlay: { app.quickPlay(v) },
                                   onCast: { app.prepareCast(v) }) {
                            app.openDetail(v)
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.vertical, 6)
            }
        }
    }

    private var categorySection: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "分类浏览", trailing: siteLoading ? "正在读取分类…" : "\(classes.count) 个分类")
                .padding(.horizontal, pad)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(app.sites) { s in
                        Chip(text: s.cleanTitle, selected: usingSite?.key == s.key) {
                            selectSite(s)
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.vertical, 2)
            }

            if !classes.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(classes) { c in
                            Chip(text: c.typeName, selected: selectedClass == c.typeId) {
                                selectedClass = c.typeId
                                videos = []
                                page = 1
                                hasMore = true
                                Task { await loadPage(reset: true) }
                            }
                        }
                    }
                    .padding(.horizontal, pad)
                    .padding(.vertical, 2)
                }
            }

            if siteLoading {
                LoadingBlock(text: "正在读取分类…")
            } else if loading && videos.isEmpty {
                LoadingBlock()
            } else if videos.isEmpty {
                EmptyState(icon: "square.grid.2x2", title: error ?? "暂无内容",
                           message: error == nil ? "换个分类试试" : "")
            } else {
                LazyVGrid(columns: columns, alignment: .leading, spacing: 22) {
                    ForEach(videos) { v in
                        PosterCard(title: v.name, pic: v.pic, remarks: v.remarks,
                                   onPlay: { app.quickPlay(v) },
                                   onCast: { app.prepareCast(v) }) {
                            app.openDetail(v)
                        }
                        .onAppear {
                            if v.id == videos.last?.id { loadMore() }
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.top, 6)

                if loadingMore {
                    HStack { Spacer(); Spinner(size: 12); Spacer() }
                        .padding(.vertical, 20)
                }
            }
        }
    }

    // MARK: 搜索结果

    private var searchResults: some View {
        Group {
            if app.searchResults.isEmpty {
                VStack(spacing: 14) {
                    EmptyState(icon: "magnifyingglass",
                               title: "没有找到相关内容",
                               message: "换个关键词再试试")
                    Button {
                        app.resetSearch()
                    } label: {
                        Text("返回浏览")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(Theme.accent)
                            .padding(.horizontal, 16)
                            .padding(.vertical, 6)
                            .background(Theme.accentDim, in: Capsule())
                    }
                    .buttonStyle(.plain)
                }
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text("聚合结果 · \(app.searchResults.count) 部")
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textDim)
                        Text("「\(app.searchQuery)」")
                            .font(.system(size: 11))
                            .foregroundStyle(Theme.textFaint)
                        Spacer()
                        Button {
                            app.resetSearch()
                        } label: {
                            Text("返回浏览")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(Theme.accent)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 5)
                                .background(Theme.accentDim, in: Capsule())
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, pad)

                    LazyVGrid(columns: columns, alignment: .leading, spacing: 22) {
                        ForEach(app.searchResults) { item in
                            AggregateCard(item: item) {
                                guard let first = item.sources.first else { return }
                                app.openDetail(first, sources: item.sources)
                            } onPlay: {
                                guard let first = item.sources.first else { return }
                                app.quickPlay(first)
                            } onCast: {
                                guard let first = item.sources.first else { return }
                                app.prepareCast(first)
                            }
                        }
                    }
                    .padding(.horizontal, pad)
                    .padding(.top, 10)
                }
            }
        }
    }

    private func timeText(_ seconds: Double) -> String {
        let s = Int(seconds)
        return String(format: "%02d:%02d", s / 60, s % 60)
    }

    // MARK: 数据加载

    private func load(force: Bool = false) async {
        if app.homeMode == "aggregate" {
            if !force && !aggregateVideos.isEmpty { return }
            await loadAggregateHome()
            return
        }
        if app.homeMode == "douban" {
            if !force && !doubanVideos.isEmpty { return }
            await loadDoubanPage(reset: true)
            return
        }
        if loading { return }
        if !force && !latest.isEmpty { return }
        loadToken += 1
        let token = loadToken
        loading = true
        error = nil

        if app.config == nil { await app.ensureConfig() }
        guard token == loadToken, app.homeMode == "config" else { return }

        var candidates: [CmsSite] = []
        if let active = app.activeSite { candidates.append(active) }
        for s in app.sites where !candidates.contains(where: { $0.key == s.key }) {
            candidates.append(s)
        }

        var chosen: CmsSite?
        var homeClasses: [CmsClass] = []
        var homeList: [CmsVideo] = []

        // 封面校验不通过时的兜底源：保证首页永远能出内容，不会一直卡在“正在连接内置源”
        var fallbackSite: CmsSite?
        var fallbackClasses: [CmsClass] = []
        var fallbackList: [CmsVideo] = []
        let startedAt = Date()

        for site in candidates.prefix(6) {
            if token != loadToken || app.homeMode != "config" { return }
            // 已经有兜底源时最多再试 10 秒，超时先用兜底源出内容，避免长时间卡在加载态
            if fallbackSite != nil, Date().timeIntervalSince(startedAt) > 10 { break }
            guard let home = try? await VodAPI.home(site) else { continue }
            var list = app.filterAdult(home.list)
            var classes = home.classes
            // 部分源首页接口返回的是「最近更新」条目，不带封面：改用分类页拼一个带封面的推荐列表
            if !list.isEmpty {
                let withPic = list.filter { !$0.pic.isEmpty }.count
                if withPic == 0 || withPic * 2 < list.count {
                    var filled: [CmsVideo] = []
                    for c in classes.prefix(4) where !c.typeId.isEmpty {
                        if let page = try? await VodAPI.list(site, tid: c.typeId, page: 1) {
                            filled += app.filterAdult(page.list).filter { !$0.pic.isEmpty }
                            if classes.isEmpty && !page.classes.isEmpty { classes = page.classes }
                        }
                        if filled.count >= 20 { break }
                    }
                    if !filled.isEmpty { list = filled }
                }
            }
            if list.isEmpty { continue }
            if fallbackSite == nil {
                fallbackSite = site
                fallbackClasses = classes
                fallbackList = list
            }
            // 首页预设源优先「推荐栏有影片 + 封面能真正加载」，不合格先记作兜底再试下一个源
            guard await coverLoadable(list) else { continue }
            guard token == loadToken, app.homeMode == "config" else { return }
            chosen = site
            homeClasses = classes
            homeList = list
            latest = list
            usingSite = site
            app.setPreferredSite(site)
            break
        }

        guard token == loadToken, app.homeMode == "config" else { return }
        if chosen == nil, let site = fallbackSite {
            chosen = site
            homeClasses = fallbackClasses
            homeList = fallbackList
            latest = fallbackList
            usingSite = site
        }

        if chosen == nil && latest.isEmpty {
            error = "所有内置源暂时无法连接，请在设置中切换源或稍后重试。"
            loading = false
            return
        }

        if let site = chosen {
            var cls = homeClasses
            if app.adultFilter { cls = cls.filter { !app.isAdultCategory($0.typeName) } }
            if cls.isEmpty { cls = homeClasses }
            classes = cls
            if let first = cls.first {
                selectedClass = first.typeId
                videos = []
                page = 1
                hasMore = true
                await loadPage(reset: true, site: site)
            } else {
                videos = homeList
            }
        }
        guard token == loadToken, app.homeMode == "config" else { return }
        loading = false
    }

    /// 推荐列表里至少有一张封面能真正下载下来；封面全是死链的源不能作为首页预设源
    private func coverLoadable(_ list: [CmsVideo]) async -> Bool {
        let pics = Array(list.map { $0.pic }.filter { !$0.isEmpty }.prefix(2))
        if pics.isEmpty { return false }
        // 并发探测 + 短超时，避免图床不通时把首页加载拖到几十秒
        return await withTaskGroup(of: Bool.self) { group in
            for pic in pics {
                group.addTask { await HTTP.cover(pic, timeout: 3) }
            }
            for await ok in group where ok {
                group.cancelAll()
                return true
            }
            return false
        }
    }

    private func selectSite(_ s: CmsSite) {
        guard s.key != usingSite?.key else { return }
        loadToken += 1
        let token = loadToken
        usingSite = s
        app.setPreferredSite(s)
        siteLoading = true
        error = nil
        videos = []
        classes = []
        selectedClass = ""
        page = 1
        hasMore = true

        Task {
            defer {
                if token == loadToken { siteLoading = false }
            }
            do {
                let home = try await VodAPI.home(s)
                guard token == loadToken, app.homeMode == "config", usingSite?.key == s.key else { return }
                var cls = home.classes
                if app.adultFilter { cls = cls.filter { !app.isAdultCategory($0.typeName) } }
                if cls.isEmpty { cls = home.classes }
                classes = cls
                latest = app.filterAdult(home.list)
                if let first = cls.first {
                    selectedClass = first.typeId
                    await loadPage(reset: true, site: s)
                } else if !home.list.isEmpty {
                    videos = app.filterAdult(home.list)
                } else {
                    error = "该站点没有返回分类数据"
                }
            } catch {
                guard token == loadToken, app.homeMode == "config", usingSite?.key == s.key else { return }
                self.error = "站点连接失败：\(error.localizedDescription)"
            }
        }
    }

    private func loadPage(reset: Bool, site explicit: CmsSite? = nil) async {
        guard app.homeMode == "config", let s = explicit ?? usingSite, !selectedClass.isEmpty else { return }
        let requestToken = loadToken
        let typeId = selectedClass
        if reset { loading = true } else { loadingMore = true }
        defer {
            if requestToken == loadToken {
                loading = false
                loadingMore = false
            }
        }
        do {
            let target = reset ? 1 : page + 1
            let (list, cls) = try await VodAPI.list(s, tid: typeId, page: target)
            let filtered = app.filterAdult(list)
            guard requestToken == loadToken, app.homeMode == "config",
                  selectedClass == typeId, usingSite?.key == s.key else { return }
            if reset {
                videos = filtered
                page = 1
                if classes.isEmpty && !cls.isEmpty { classes = cls }
                if filtered.isEmpty { error = "该分类下暂时没有内容" }
            } else {
                let existing = Set(videos.map(\.id))
                videos.append(contentsOf: filtered.filter { !existing.contains($0.id) })
                page = target
                if filtered.isEmpty { hasMore = false }
            }
        } catch let err {
            guard requestToken == loadToken, app.homeMode == "config",
                  selectedClass == typeId, usingSite?.key == s.key else { return }
            if reset { videos = [] }
            self.error = "加载失败：\(err.localizedDescription)"
        }
    }

    private func loadMore() {
        guard hasMore, !loadingMore, !loading, !selectedClass.isEmpty, videos.count > 0 else { return }
        Task { await loadPage(reset: false) }
    }

    private func loadAggregateHome() async {
        aggregateLoadToken += 1
        let token = aggregateLoadToken
        aggregateCatalogToken += 1
        let catalogToken = aggregateCatalogToken
        aggregateEmptyCategoryIDs = []
        aggregatePageCache = [:]
        aggregateLoading = true
        aggregateCatalogLoading = true
        aggregateLoadingMore = false
        aggregateError = nil
        aggregateVideos = []
        aggregateHasMore = true

        if app.config == nil { await app.ensureConfig() }
        guard token == aggregateLoadToken, app.homeMode == "aggregate" else { return }
        let sites = app.sites
        guard !sites.isEmpty else {
            aggregateLoading = false
            aggregateCatalogLoading = false
            aggregateError = "暂无可用线路，请先在设置中更新配置"
            return
        }

        // 完整目录和首屏内容同时开始：目录按批增量显示，首屏找到第一批电影后立即返回。
        Task { await completeAggregateCategories(sites: sites, token: catalogToken) }
        defer {
            if token == aggregateLoadToken {
                aggregateLoading = false
                aggregateLoadingMore = false
            }
        }

        let result = await AggregateHomeCatalog.shared.bootstrap(sites: sites)
        guard token == aggregateLoadToken, app.homeMode == "aggregate" else { return }
        if let result {
            let filtered = app.filterAdult(result.videos)
            aggregateClasses = mergeAggregateCategories(aggregateClasses, result.categories)
                .filter { !app.isAdultCategory($0.typeName) || !app.adultFilter }
                .filter { !aggregateEmptyCategoryIDs.contains($0.id) }
            selectedAggregateClass = result.category.id
            aggregateVideos = filtered
            aggregatePage = 1
            aggregateHasMore = !filtered.isEmpty
            aggregateError = filtered.isEmpty ? "该分类暂时没有可显示的封面影片，正在尝试其它分类" : nil
            if !filtered.isEmpty {
                aggregatePageCache[result.category.id] = AggregatePageState(videos: filtered,
                                                                           page: 1,
                                                                           hasMore: aggregateHasMore)
            }
            if filtered.isEmpty {
                aggregateEmptyCategoryIDs.insert(result.category.id)
                aggregateClasses.removeAll { $0.id == result.category.id }
                if let next = preferredAggregateCategory(aggregateClasses) {
                    selectedAggregateClass = next.id
                    aggregateVideos = []
                    aggregateHasMore = true
                    await loadAggregatePage(reset: true)
                }
            }
            return
        }

        // 首批线路未命中时，后台目录若已有分类就立即续载，无需等待全部分类扫描。
        if selectedAggregateClass.isEmpty,
           let preferred = preferredAggregateCategory(aggregateClasses) {
            selectedAggregateClass = preferred.id
        }
        if aggregateClasses.contains(where: { $0.id == selectedAggregateClass }) {
            await loadAggregatePage(reset: true)
        } else {
            aggregateHasMore = true
            aggregateError = "首批线路暂未返回内容，正在后台继续读取…"
        }
    }

    private func preferredAggregateCategory(_ categories: [AggregateHomeCategory]) -> AggregateHomeCategory? {
        categories.first(where: { $0.typeName == "电影" }) ??
            categories.first(where: { $0.typeName == "电视剧" }) ??
            categories.first(where: { $0.typeName.contains("电影") }) ??
            categories.first(where: { $0.typeName.contains("电视剧") || $0.typeName.contains("剧集") }) ??
            categories.first
    }

    private func mergeAggregateCategories(_ current: [AggregateHomeCategory],
                                          _ additions: [AggregateHomeCategory]) -> [AggregateHomeCategory] {
        var output = current
        for category in additions {
            if let index = output.firstIndex(where: { $0.id == category.id }) {
                for source in category.sources where !output[index].sources.contains(source) {
                    output[index].sources.append(source)
                }
            } else {
                output.append(category)
            }
        }
        var pinned: [AggregateHomeCategory] = []
        for name in AggregatePinnedCategories.order {
            pinned.append(contentsOf: output.filter { $0.typeName == name })
        }
        let others = output.filter { !AggregatePinnedCategories.order.contains($0.typeName) }
        // 电影/电视剧/4K电影/4K电视剧固定最前，成人分类一律排到最后，其余保持原有相对顺序。
        return pinned
            + others.filter { !app.isSensitiveCategory($0.typeName) }
            + others.filter { app.isSensitiveCategory($0.typeName) }
    }

    private func completeAggregateCategories(sites: [CmsSite], token: Int) async {
        while !Task.isCancelled {
            guard token == aggregateCatalogToken, app.homeMode == "aggregate" else { return }
            let batch = await AggregateHomeCatalog.shared.nextCategoryBatch(sites: sites)
            guard token == aggregateCatalogToken, app.homeMode == "aggregate" else { return }
            let additions = app.adultFilter ? batch.categories.filter { !app.isAdultCategory($0.typeName) } : batch.categories
            aggregateClasses = mergeAggregateCategories(aggregateClasses, additions)
                .filter { !aggregateEmptyCategoryIDs.contains($0.id) }
            aggregateCatalogLoading = !batch.done

            if !aggregateClasses.contains(where: { $0.id == selectedAggregateClass }),
               let preferred = preferredAggregateCategory(aggregateClasses) {
                selectedAggregateClass = preferred.id
                aggregatePage = 1
                aggregateHasMore = true
            }
            // 首批内容失败时，随到随试；已有封面则绝不因目录补全而刷新当前页面。
            if aggregateVideos.isEmpty && !aggregateLoading && !aggregateClasses.isEmpty {
                await loadAggregatePage(reset: true)
            }
            if batch.done { break }
        }
        guard token == aggregateCatalogToken, app.homeMode == "aggregate" else { return }
        aggregateCatalogLoading = false
        if aggregateClasses.isEmpty && !aggregateLoading {
            selectedAggregateClass = ""
            aggregateVideos = []
            aggregateHasMore = false
            aggregateError = "暂无可显示的非空分类，请刷新重试"
        }
    }

    /// 聚合列表去重键：片名去除画质/语言标签并带年份，避免同名不同年份的片被误合并
    private func aggregateNameKey(_ video: CmsVideo) -> String {
        let name = Aggregator.normalize(video.name, keepSeason: true)
        guard !name.isEmpty else { return "\(video.siteKey)#\(video.vodId)" }
        return name + "|" + video.year
    }

    private func loadAggregatePage(reset: Bool) async {
        guard app.homeMode == "aggregate",
              let category = aggregateClasses.first(where: { $0.id == selectedAggregateClass }) else { return }
        if reset {
            aggregateLoadToken += 1
            aggregateLoading = true
            aggregateLoadingMore = false
            aggregateError = nil
        } else {
            guard aggregateHasMore, !aggregateLoading, !aggregateLoadingMore else { return }
            aggregateLoadingMore = true
        }
        let token = aggregateLoadToken
        let target = reset ? 1 : aggregatePage + 1
        defer {
            if token == aggregateLoadToken {
                aggregateLoading = false
                aggregateLoadingMore = false
            }
        }

        let list = await AggregateHomeCatalog.shared.videos(category: category, page: target)
        let filtered = app.filterAdult(list)
        guard token == aggregateLoadToken, app.homeMode == "aggregate",
              selectedAggregateClass == category.id else { return }
        if reset {
            var seen = Set<String>()
            aggregateVideos = filtered.filter { seen.insert(aggregateNameKey($0)).inserted }
            aggregatePage = 1
        } else {
            let existingId = Set(aggregateVideos.map(\.id))
            var seenName = Set(aggregateVideos.map { aggregateNameKey($0) })
            // 同一部片换页后可能从别的镜像源再次出现：按片名再兜一次，避免跨页重复
            let fresh = filtered.filter { v in
                guard !existingId.contains(v.id) else { return false }
                let key = aggregateNameKey(v)
                guard !seenName.contains(key) else { return false }
                seenName.insert(key)
                return true
            }
            aggregateVideos.append(contentsOf: fresh)
            aggregatePage = target
        }
        if reset && filtered.isEmpty {
            aggregatePageCache.removeValue(forKey: category.id)
            aggregateEmptyCategoryIDs.insert(category.id)
            await removeEmptyAggregateCategory(category.id)
            return
        }
        aggregateHasMore = !filtered.isEmpty
        if !filtered.isEmpty {
            aggregatePageCache[category.id] = AggregatePageState(videos: aggregateVideos,
                                                                page: aggregatePage,
                                                                hasMore: aggregateHasMore)
        } else {
            aggregateError = reset ? "该分类没有带有效封面的影片，请换个分类试试" : "没有更多内容"
        }
    }

    private func removeEmptyAggregateCategory(_ id: String) async {
        guard let index = aggregateClasses.firstIndex(where: { $0.id == id }) else { return }
        aggregateClasses.remove(at: index)
        guard !aggregateClasses.isEmpty else {
            selectedAggregateClass = ""
            aggregateVideos = []
            aggregateHasMore = false
            aggregateError = "暂无可显示的非空分类，请刷新重试"
            return
        }
        let next = aggregateClasses[min(index, aggregateClasses.count - 1)]
        selectedAggregateClass = next.id
        aggregateVideos = []
        aggregatePage = 1
        aggregateHasMore = true
        aggregateError = nil
        await loadAggregatePage(reset: true)
    }

    private func loadMoreAggregate() {
        guard app.homeMode == "aggregate", aggregateHasMore,
              !aggregateLoading, !aggregateLoadingMore, !aggregateVideos.isEmpty else { return }
        Task { await loadAggregatePage(reset: false) }
    }

    private func loadDoubanPage(reset: Bool) async {
        if reset {
            doubanLoadToken += 1
            doubanLoading = true
            doubanError = nil
        } else {
            guard doubanHasMore, !doubanLoading, !doubanLoadingMore else { return }
            doubanLoadingMore = true
        }
        let token = doubanLoadToken
        let typeId = selectedDoubanClass
        let target = reset ? 1 : doubanPage + 1
        defer {
            if token == doubanLoadToken {
                doubanLoading = false
                doubanLoadingMore = false
            }
        }

        let list = await DoubanCatalog.shared.list(typeId: typeId, page: target)
        guard token == doubanLoadToken, app.homeMode == "douban", selectedDoubanClass == typeId else { return }
        if reset {
            doubanVideos = list
            doubanPage = 1
        } else {
            let existing = Set(doubanVideos.map(\.id))
            doubanVideos.append(contentsOf: list.filter { !existing.contains($0.id) })
            doubanPage = target
        }
        doubanHasMore = !list.isEmpty
        if list.isEmpty {
            doubanError = reset ? "在线目录不可用，且未读取到内置目录" : "没有更多内容"
        }
        // 该分类下已显示的影片全部提前搜索，点击即可直接播放
        app.prefetchDouban(list)
    }

    private func loadMoreDouban() {
        guard app.homeMode == "douban", doubanHasMore, !doubanLoading, !doubanLoadingMore, !doubanVideos.isEmpty else { return }
        Task { await loadDoubanPage(reset: false) }
    }

    private func reloadHomeMode() {
        app.resetSearch()
        loadToken += 1
        doubanLoadToken += 1
        aggregateLoadToken += 1
        aggregateCatalogToken += 1
        loading = false
        siteLoading = false
        loadingMore = false
        doubanLoading = false
        doubanLoadingMore = false
        aggregateLoading = false
        aggregateLoadingMore = false
        aggregateCatalogLoading = false
        latest = []
        videos = []
        classes = []
        usingSite = nil
        doubanVideos = []
        doubanPage = 1
        doubanHasMore = true
        aggregateClasses = []
        aggregateVideos = []
        aggregatePage = 1
        aggregateHasMore = true
        aggregatePageCache = [:]
        aggregateEmptyCategoryIDs = []
        error = nil
        doubanError = nil
        aggregateError = nil
        Task { await load(force: true) }
    }

    // MARK: 搜索

    private func startSearch() {
        let kw = app.searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !kw.isEmpty, !app.searching else { return }
        app.searching = true
        app.searched = false
        app.searchResults = []
        app.searchProgressText = "正在搜索 \(app.sites.count) 个站点…"
        // 取当前代次：用户点首页/清空搜索会递增 searchSeq，本次搜索随即作废
        let run = app.searchSeq
        Task {
            // searchAll 内部每搜完一批就 emit 一次 app.searchResults + app.searched=true，
            // UI 边搜边显示，不等所有站点搜完
            _ = await app.searchAll(kw, run: run)
        }
    }
}

struct AggregateCard: View {
    var item: AggregateItem
    var action: () -> Void
    /// 卡片上的播放入口（nil 则不显示）
    var onPlay: (() -> Void)? = nil
    /// 卡片右上角的投屏按钮（nil 则不显示）
    var onCast: (() -> Void)? = nil

    @State private var hover = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ZStack(alignment: .topLeading) {
                ZStack {
                    RemoteImage(url: item.pic, width: 168, height: 240, corner: 12)
                        .frame(width: 168, height: 240)

                    if let onPlay = onPlay, hover {
                        Button(action: onPlay) {
                            Image(systemName: "play.fill")
                                .font(.system(size: 17, weight: .bold))
                                .foregroundStyle(.black)
                                .frame(width: 42, height: 42)
                                .background(Theme.accent.opacity(0.92), in: Circle())
                                .shadow(color: .black.opacity(0.45), radius: 8, y: 3)
                        }
                        .buttonStyle(.plain)
                    }
                }

                Text("\(item.sources.count) 源")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(.black)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Theme.accent, in: Capsule())
                    .padding(7)
            }
            .frame(width: 168, height: 240)
            .overlay(alignment: .topTrailing) {
                if false, let onCast = onCast, hover {
                    Button(action: onCast) {
                        Image(systemName: "airplayvideo")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.9))
                            .frame(width: 26, height: 26)
                            .background(.black.opacity(0.55), in: Circle())
                            .overlay(Circle().stroke(.white.opacity(0.22), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .padding(8)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(Theme.stroke, lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .onTapGesture { action() }

            Text(item.name)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Theme.text)
                .lineLimit(1)
            Text(subtitle)
                .font(.system(size: 11))
                .foregroundStyle(Theme.textFaint)
                .lineLimit(1)
        }
        .frame(width: 168)
        .onHover { hover = $0 }
        .animation(.easeInOut(duration: 0.15), value: hover)
    }

    private var subtitle: String {
        var parts: [String] = []
        if !item.year.isEmpty { parts.append(item.year) }
        if !item.typeName.isEmpty { parts.append(item.typeName) }
        parts.append("\(item.speedMs)ms")
        return parts.joined(separator: " · ")
    }
}
