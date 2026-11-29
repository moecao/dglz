import Foundation

/// 首页固定置顶的分类顺序（顺序固定），其余分类保持原有相对顺序
enum AggregatePinnedCategories {
    static let order = ["电影", "电视剧", "4K电影", "4K电视剧"]
    static let uhdTVName = "4K电视剧"
    static let uhdSitePrefix = "syc_uhd_"
}

struct AggregateHomeCategory: Identifiable, Hashable {
    struct Source: Hashable {
        var site: CmsSite
        var typeId: String
    }

    var typeName: String
    var sources: [Source]
    var id: String { typeName }
}

struct AggregateHomeBootstrap {
    var categories: [AggregateHomeCategory]
    var category: AggregateHomeCategory
    var videos: [CmsVideo]
}

struct AggregateHomeCategoryBatch {
    var categories: [AggregateHomeCategory]
    var done: Bool
}

/// 全配置源分类目录，仅在内存中缓存分类映射与分类页结果。
actor AggregateHomeCatalog {
    static let shared = AggregateHomeCatalog()

    private enum BaseKind {
        case movie
        case series

        var title: String {
            switch self {
            case .movie: return "电影"
            case .series: return "电视剧"
            }
        }
    }

    private struct DiscoveryProgress {
        var categories: [AggregateHomeCategory] = []
        var categoryIndexes: [String: Int] = [:]
        var nextIndex = 0
    }

    private struct BootstrapResult {
        var movie: AggregateHomeBootstrap?
        var series: AggregateHomeBootstrap?
    }

    private let batchSize = 8
    private var categoryCache: [String: [AggregateHomeCategory]] = [:]
    private var discoveryProgress: [String: DiscoveryProgress] = [:]
    private var pageCache: [String: [CmsVideo]] = [:]

    /// 首屏只寻找一条能直接返回电影封面的线路；多个源并发，首个有效电影结果立即返回。
    /// 找不到电影时才使用电视剧作为兜底，完整目录由 nextCategoryBatch 在后台分批补齐。
    func bootstrap(sites: [CmsSite]) async -> AggregateHomeBootstrap? {
        guard !sites.isEmpty else { return nil }
        return await withTaskGroup(of: BootstrapResult?.self, returning: AggregateHomeBootstrap?.self) { group in
            for site in sites.prefix(6) {
                group.addTask {
                    guard let home = try? await VodAPI.home(site, timeout: 5) else { return nil }
                    let categories = Self.quickCategories(classes: home.classes, site: site)
                    if let movie = categories.first(where: { $0.typeName == BaseKind.movie.title }) {
                        let list = await self.videos(category: movie, page: 1, timeout: 5)
                        if !list.isEmpty {
                            return BootstrapResult(
                                movie: AggregateHomeBootstrap(categories: categories, category: movie, videos: list),
                                series: nil
                            )
                        }
                    }
                    if let series = categories.first(where: { $0.typeName == BaseKind.series.title }) {
                        let list = await self.videos(category: series, page: 1, timeout: 5)
                        if !list.isEmpty {
                            return BootstrapResult(
                                movie: nil,
                                series: AggregateHomeBootstrap(categories: categories, category: series, videos: list)
                            )
                        }
                    }
                    return BootstrapResult(movie: nil, series: nil)
                }
            }

            var seriesFallback: AggregateHomeBootstrap?
            for await result in group {
                if let movie = result?.movie {
                    group.cancelAll()
                    return movie
                }
                if seriesFallback == nil, let series = result?.series {
                    seriesFallback = series
                }
            }
            return seriesFallback
        }
    }

    /// 每批站点返回一次累计目录，调用方可以边接收边显示，不必等全部站点扫描结束。
    func nextCategoryBatch(sites: [CmsSite]) async -> AggregateHomeCategoryBatch {
        let cacheKey = Self.siteKey(sites)
        if let cached = categoryCache[cacheKey] {
            return AggregateHomeCategoryBatch(categories: cached, done: true)
        }
        guard !sites.isEmpty, !Task.isCancelled else {
            return AggregateHomeCategoryBatch(categories: [], done: true)
        }

        var progress = discoveryProgress[cacheKey] ?? DiscoveryProgress()
        let start = min(progress.nextIndex, sites.count)
        let end = min(start + batchSize, sites.count)
        let batch = Array(sites[start..<end])
        let results: [(Int, [CmsClass])] = await withTaskGroup(of: (Int, [CmsClass]).self) { group in
            for (offset, site) in batch.enumerated() {
                group.addTask {
                    let home = try? await VodAPI.home(site, timeout: 7)
                    return (offset, home?.classes ?? [])
                }
            }
            var output: [(Int, [CmsClass])] = []
            for await result in group { output.append(result) }
            return output
        }
        guard !Task.isCancelled else {
            return AggregateHomeCategoryBatch(categories: Self.prioritized(progress.categories), done: true)
        }

        for (offset, classes) in results.sorted(by: { $0.0 < $1.0 }) {
            let site = batch[offset]
            for item in classes {
                let name = item.typeName.trimmingCharacters(in: .whitespacesAndNewlines)
                let typeId = item.typeId.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !name.isEmpty, !typeId.isEmpty else { continue }
                // 电影片/电影统一成“电影”，连续剧/电视剧统一成“电视剧”，不再产生重复分类
                let display = Self.canonicalName(name) ?? name
                Self.appendSource(site: site, typeId: typeId, categoryName: display,
                                  categories: &progress.categories, indexes: &progress.categoryIndexes)
            }
        }
        progress.nextIndex = end
        // 内置 4K 源的剧集分类合成「4K电视剧」；没有可用 4K 源时不产生该分类
        Self.augmentUhdTV(categories: &progress.categories, indexes: &progress.categoryIndexes)
        let categories = Self.prioritized(progress.categories)
        let done = end >= sites.count
        if done {
            categoryCache[cacheKey] = categories
            discoveryProgress.removeValue(forKey: cacheKey)
        } else {
            discoveryProgress[cacheKey] = progress
        }
        return AggregateHomeCategoryBatch(categories: categories, done: done)
    }

    func videos(category: AggregateHomeCategory, page: Int, timeout: TimeInterval = 7) async -> [CmsVideo] {
        let page = max(1, page)
        let cacheKey = Self.pageKey(category: category, page: page)
        if let cached = pageCache[cacheKey] { return cached }

        var videos: [CmsVideo] = []
        var rejected: [CmsVideo] = []
        var seen = Set<String>()
        var index = 0
        let sources = category.sources

        while index < sources.count {
            guard !Task.isCancelled else { return [] }
            let batch = Array(sources[index..<min(index + batchSize, sources.count)])
            index += batch.count
            let results: [(Int, [CmsVideo])] = await withTaskGroup(of: (Int, [CmsVideo]).self) { group in
                for (offset, source) in batch.enumerated() {
                    group.addTask {
                        let result = try? await VodAPI.list(source.site, tid: source.typeId, page: page, timeout: timeout)
                        return (offset, result?.list ?? [])
                    }
                }
                var output: [(Int, [CmsVideo])] = []
                for await result in group { output.append(result) }
                return output
            }

            for (offset, list) in results.sorted(by: { $0.0 < $1.0 }) {
                let site = batch[offset].site
                for item in list {
                    var video = item
                    video.vodId = video.vodId.trimmingCharacters(in: .whitespacesAndNewlines)
                    video.name = video.name.trimmingCharacters(in: .whitespacesAndNewlines)
                    video.pic = video.pic.trimmingCharacters(in: .whitespacesAndNewlines)
                    video.siteKey = site.key ?? site.title
                    video.siteName = site.title
                    guard !video.vodId.isEmpty, !video.name.isEmpty, Self.validCover(video.pic) else { continue }
                    if video.typeName.isEmpty { video.typeName = category.typeName }
                    // 同一部影片在不同线路/条目 id 下会重复，按片名去重
                    let key = Self.nameKey(video)
                    guard seen.insert(key).inserted else { continue }
                    if Self.matches(video, category: category) {
                        videos.append(video)
                    } else {
                        rejected.append(video)
                    }
                }
            }
            // 已够一屏展示就先返回，其余源不再阻塞首屏。
            if videos.count >= 20 { break }
        }

        guard !Task.isCancelled else { return [] }
        // 只有电视剧分类才允许用同类目其它封面兜底；电影混入剧集会导致“电影/电视剧”内容一模一样
        // 「4K电视剧」必须只保留剧集，不参与该兜底
        if videos.count < 6, Self.baseKind(typeName: category.typeName, typeId: "") == .series,
           category.typeName != AggregatePinnedCategories.uhdTVName, !rejected.isEmpty {
            videos.append(contentsOf: rejected.prefix(30 - videos.count))
        }
        // 空结果可能是源暂时超时，不缓存，允许切换分类后重试。
        if !videos.isEmpty { pageCache[cacheKey] = videos }
        return videos
    }

    private static func nameKey(_ video: CmsVideo) -> String {
        // 片名去掉画质/语言标签（国语、粤语、4K…）后带年份去重，避免同一部片因标签不同重复
        let name = Aggregator.normalize(video.name, keepSeason: true)
        return name.isEmpty ? video.siteKey + "#" + video.vodId : name + "|" + video.year
    }

    private static func quickCategories(classes: [CmsClass], site: CmsSite) -> [AggregateHomeCategory] {
        var output: [AggregateHomeCategory] = []
        for kind in [BaseKind.movie, BaseKind.series] {
            let candidates = classes.filter { baseKind(typeName: $0.typeName, typeId: $0.typeId) == kind }
            let preferred = candidates.first(where: {
                $0.typeName.trimmingCharacters(in: .whitespacesAndNewlines) == kind.title
            }) ?? candidates.first(where: {
                ($0.typeId == "1" && kind.title == "电影") || ($0.typeId == "2" && kind.title == "电视剧")
            }) ?? candidates.first
            guard let item = preferred else { continue }
            let typeId = item.typeId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !typeId.isEmpty else { continue }
            output.append(AggregateHomeCategory(
                typeName: kind.title,
                sources: [AggregateHomeCategory.Source(site: site, typeId: typeId)]
            ))
        }
        return output
    }

    private static func appendSource(site: CmsSite, typeId: String, categoryName: String,
                                     categories: inout [AggregateHomeCategory], indexes: inout [String: Int]) {
        let source = AggregateHomeCategory.Source(site: site, typeId: typeId)
        if let index = indexes[categoryName] {
            if !categories[index].sources.contains(source) {
                categories[index].sources.append(source)
            }
        } else {
            indexes[categoryName] = categories.count
            categories.append(AggregateHomeCategory(typeName: categoryName, sources: [source]))
        }
    }

    /// 基础分类的常见别名，统一归并成“电影 / 电视剧”，避免出现电影片、连续剧等重复项。
    private static func canonicalName(_ raw: String) -> String? {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if ["电影", "電影", "电影片", "電影區", "电影区"].contains(name) { return BaseKind.movie.title }
        if ["电视剧", "電視劇", "连续剧", "連續劇", "电视连续剧", "電視連續劇", "剧集", "劇集"].contains(name) {
            return BaseKind.series.title
        }
        return nil
    }

    /// 疑似成人分类只排到最后，不隐藏内容。
    private static let sensitiveWords = [
        "成人", "色情", "情色", "伦理", "三级", "激情", "福利", "网红", "主播", "写真", "套图", "丝袜",
        "尤物", "女神", "模特", "私密", "秀人", "尤果", "蜜桃", "情趣", "自拍", "偷拍", "午夜", "夜色", "av"
    ]

    private static func isSensitive(_ name: String) -> Bool {
        let text = name.lowercased()
        return sensitiveWords.contains { text.contains($0) }
    }

    /// 电影、电视剧、4K电影、4K电视剧固定排在最前（顺序固定），其余分类保持原有相对顺序
    private static func prioritized(_ categories: [AggregateHomeCategory]) -> [AggregateHomeCategory] {
        var pinned: [AggregateHomeCategory] = []
        for name in AggregatePinnedCategories.order {
            pinned.append(contentsOf: categories.filter { $0.typeName == name })
        }
        let others = categories.filter { !AggregatePinnedCategories.order.contains($0.typeName) }
        return pinned + others.filter { !isSensitive($0.typeName) } + others.filter { isSensitive($0.typeName) }
    }

    /// 「4K电视剧」：由内置 4K 源（key 以 syc_uhd_ 开头）的剧集叶子分类合成一个独立分类。
    /// 无可用 4K 源时不产生该分类；重复调用按来源去重。
    private static func augmentUhdTV(categories: inout [AggregateHomeCategory], indexes: inout [String: Int]) {
        let sources = categories
            .filter { isTVLeaf($0.typeName) }
            .flatMap(\.sources)
            .filter { ($0.site.key ?? "").hasPrefix(AggregatePinnedCategories.uhdSitePrefix) }
        var seen = Set<AggregateHomeCategory.Source>()
        for source in sources where seen.insert(source).inserted {
            appendSource(site: source.site, typeId: source.typeId,
                         categoryName: AggregatePinnedCategories.uhdTVName,
                         categories: &categories, indexes: &indexes)
        }
    }

    /// 剧集叶子分类（国产剧/欧美剧…），排除电视剧/连续剧/剧集等父级名与 4K 合成分类
    private static func isTVLeaf(_ raw: String) -> Bool {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard name.hasSuffix("剧") || name.hasSuffix("劇") else { return false }
        if name.hasPrefix("4K") || name.hasPrefix("4k") { return false }
        return !["电视剧", "電視劇", "连续剧", "連續劇", "剧集", "劇集"].contains(name)
    }

    private static func baseKind(typeName: String, typeId: String) -> BaseKind? {
        let name = typeName.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if name.contains("剧场版") || name.contains("电影") || name.hasSuffix("片") { return .movie }
        if name == "剧集" || name.contains("电视剧") || name.contains("连续剧") || name.hasSuffix("剧") {
            return .series
        }
        // 常见苹果 CMS 的 1 / 2 分别是电影和电视剧，仅在名称无法判断时使用。
        if typeId == "1" { return .movie }
        if typeId == "2" { return .series }
        return nil
    }

    private static func matches(_ video: CmsVideo, category: AggregateHomeCategory) -> Bool {
        guard let categoryKind = baseKind(typeName: category.typeName, typeId: "") else { return true }
        let episodeNames = video.playGroups.flatMap(\.episodes).map(\.name).joined(separator: " ")
        let seriesMarked = hasSeriesMarker(video.remarks) || hasSeriesMarker(episodeNames)
        let itemKind = baseKind(typeName: video.typeName, typeId: "")
        switch categoryKind {
        case .movie:
            // 分类字段本身也可能被源标错，剧集备注和集名必须独立再检查一次。
            return !seriesMarked && itemKind != .series
        case .series:
            if seriesMarked { return true }
            if itemKind == .movie { return false }
            // 没有分类字段时，明确的 HD / 正片备注用于排除误入电视剧分类的电影。
            if video.typeName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
               video.remarks.range(of: "(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|正片|完整版)",
                                   options: [.regularExpression, .caseInsensitive]) != nil {
                return false
            }
            return true
        }
    }

    private static func hasSeriesMarker(_ text: String) -> Bool {
        guard !text.isEmpty else { return false }
        let pattern = "(全\\s*[0-9]+\\s*集|共\\s*[0-9]+\\s*集|更新至|已完结|[0-9]+\\s*集全|第\\s*[0-9零一二三四五六七八九十百千两]+\\s*[集话期]|ep\\s*[0-9]+)"
        return text.range(of: pattern, options: [.regularExpression, .caseInsensitive]) != nil
    }

    private static func validCover(_ raw: String) -> Bool {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if let range = text.range(of: "@Referer=", options: .caseInsensitive) {
            text = String(text[..<range.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let lowercased = text.lowercased()
        guard !text.isEmpty, !lowercased.contains("movie_default"), !lowercased.contains("/f/frodo/"),
              let components = URLComponents(string: text),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = components.host, !host.isEmpty else { return false }
        return true
    }

    private static func siteKey(_ sites: [CmsSite]) -> String {
        sites.map { site in
            [site.key ?? "", site.name ?? "", site.api ?? "", String(site.type ?? -1)].joined(separator: "|")
        }.joined(separator: "||")
    }

    private static func pageKey(category: AggregateHomeCategory, page: Int) -> String {
        let mappings = category.sources.map { source in
            siteKey([source.site]) + "#" + source.typeId
        }.joined(separator: "||")
        return category.typeName + "|" + String(page) + "|" + mappings
    }
}
