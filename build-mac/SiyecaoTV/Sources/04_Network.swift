import Foundation

enum ApiError: LocalizedError {
    case badURL
    case http(Int)
    case empty
    case parse

    var errorDescription: String? {
        switch self {
        case .badURL: return "地址无效"
        case .http(let code): return "网络错误 \(code)"
        case .empty: return "没有数据"
        case .parse: return "数据解析失败"
        }
    }
}

enum HTTP {
    static let userAgent = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Safari/605.1.15"

    static let session: URLSession = {
        let cfg = URLSessionConfiguration.default
        cfg.timeoutIntervalForRequest = 15
        cfg.timeoutIntervalForResource = 30
        cfg.httpMaximumConnectionsPerHost = 6
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        let dir = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("SiyecaoTV", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        cfg.urlCache = URLCache(memoryCapacity: 64 * 1024 * 1024,
                                diskCapacity: 512 * 1024 * 1024,
                                directory: dir)
        return URLSession(configuration: cfg)
    }()

    static func data(_ url: String,
                     headers: [String: String] = [:],
                     timeout: TimeInterval = 12) async throws -> Data {
        guard let u = URL(string: url) else { throw ApiError.badURL }
        var req = URLRequest(url: u, timeoutInterval: timeout)
        req.setValue(userAgent, forHTTPHeaderField: "User-Agent")
        for (k, v) in headers { req.setValue(v, forHTTPHeaderField: k) }

        let (data, response) = try await session.data(for: req)
        if let http = response as? HTTPURLResponse, !(200...399).contains(http.statusCode) {
            throw ApiError.http(http.statusCode)
        }
        if data.isEmpty { throw ApiError.empty }
        return data
    }

    static func text(_ url: String,
                     headers: [String: String] = [:],
                     timeout: TimeInterval = 12) async throws -> String {
        let data = try await data(url, headers: headers, timeout: timeout)
        return String(data: data, encoding: .utf8)
            ?? String(data: data, encoding: .isoLatin1)
            ?? ""
    }

    /// 图片沿用统一 URLSession；兼容 TVBox 的 `@Referer=` 后缀。
    static func imageData(_ rawURL: String, timeout: TimeInterval = 12) async throws -> Data {
        var url = rawURL.trimmingCharacters(in: .whitespacesAndNewlines)
        var headers: [String: String] = [:]
        if let range = url.range(of: "@Referer=", options: .caseInsensitive) {
            let referer = String(url[range.upperBound...])
            url = String(url[..<range.lowerBound])
            if !referer.isEmpty { headers["Referer"] = referer }
        }
        if headers["Referer"] == nil, url.contains("doubanio.com") {
            headers["Referer"] = "https://movie.douban.com/"
        }
        return try await data(url, headers: headers, timeout: timeout)
    }

    /// 探测图片能否真正加载：先 HEAD，图床不支持时退回只取前 1KB 的 Range 请求
    static func cover(_ url: String, timeout: TimeInterval = 6) async -> Bool {
        guard let u = URL(string: url) else { return false }
        var head = URLRequest(url: u, timeoutInterval: timeout)
        head.httpMethod = "HEAD"
        head.setValue(userAgent, forHTTPHeaderField: "User-Agent")
        if let (_, resp) = try? await session.data(for: head),
           let http = resp as? HTTPURLResponse,
           (200...399).contains(http.statusCode) {
            return true
        }
        var range = URLRequest(url: u, timeoutInterval: timeout)
        range.setValue(userAgent, forHTTPHeaderField: "User-Agent")
        range.setValue("bytes=0-1023", forHTTPHeaderField: "Range")
        guard let (data, resp) = try? await session.data(for: range),
              let http = resp as? HTTPURLResponse else { return false }
        return (200...399).contains(http.statusCode) && !data.isEmpty
    }

    static func json(_ url: String,
                     headers: [String: String] = [:],
                     timeout: TimeInterval = 12) async throws -> Any {
        let data = try await self.data(url, headers: headers, timeout: timeout)
        let cleaned = sanitize(data)
        do {
            return try JSONSerialization.jsonObject(with: cleaned)
        } catch {
            throw ApiError.parse
        }
    }

    /// 部分接口会在 JSON 前面混入 BOM 或空白字符，先清理再解析
    private static func sanitize(_ data: Data) -> Data {
        guard var text = String(data: data, encoding: .utf8) else { return data }
        text = text.replacingOccurrences(of: "\u{feff}", with: "")
        if let start = text.firstIndex(where: { $0 == "{" || $0 == "[" }) {
            text = String(text[start...])
        }
        return Data(text.utf8)
    }
}

// MARK: - CMS 接口

enum VodAPI {

    static func buildURL(_ base: String, _ params: [(String, String)]) -> String? {
        guard var comps = URLComponents(string: base) else { return nil }
        var items = comps.queryItems ?? []
        for (k, v) in params {
            items.removeAll { $0.name == k }
            items.append(URLQueryItem(name: k, value: v))
        }
        comps.queryItems = items
        return comps.url?.absoluteString
    }

    static func home(_ site: CmsSite,
                     headers: [String: String] = [:],
                     timeout: TimeInterval = 12) async throws -> (list: [CmsVideo], classes: [CmsClass]) {
        guard let u = buildURL(site.baseApi, []) else { throw ApiError.badURL }
        let obj = try await HTTP.json(u, headers: headers, timeout: timeout)
        return parseRoot(obj, site: site)
    }

    static func list(_ site: CmsSite,
                     tid: String,
                     page: Int,
                     headers: [String: String] = [:],
                     timeout: TimeInterval = 12) async throws -> (list: [CmsVideo], classes: [CmsClass]) {
        guard let u = buildURL(site.baseApi, [("ac", "videolist"), ("t", tid), ("pg", "\(page)")]) else { throw ApiError.badURL }
        let obj = try await HTTP.json(u, headers: headers, timeout: timeout)
        return parseRoot(obj, site: site)
    }

    static func detail(_ site: CmsSite,
                       vodId: String,
                       headers: [String: String] = [:],
                       timeout: TimeInterval = 12) async throws -> CmsVideo {
        guard let u = buildURL(site.baseApi, [("ac", "detail"), ("ids", vodId)]) else { throw ApiError.badURL }
        let obj = try await HTTP.json(u, headers: headers, timeout: timeout)
        let root = parseRoot(obj, site: site)
        if let first = root.list.first { return first }
        if let u2 = buildURL(site.baseApi, [("ac", "videolist"), ("ids", vodId)]),
           let obj2 = try? await HTTP.json(u2, headers: headers, timeout: timeout) {
            let r2 = parseRoot(obj2, site: site)
            if let first = r2.list.first { return first }
        }
        throw ApiError.empty
    }

    static func search(_ site: CmsSite,
                       keyword: String,
                       page: Int = 1,
                       headers: [String: String] = [:]) async throws -> [CmsVideo] {
        guard let u = buildURL(site.baseApi, [("wd", keyword), ("pg", "\(page)")]) else { throw ApiError.badURL }
        let obj = try await HTTP.json(u, headers: headers, timeout: 3)
        return parseRoot(obj, site: site).list
    }

    private static func parseRoot(_ obj: Any, site: CmsSite) -> (list: [CmsVideo], classes: [CmsClass]) {
        guard let dict = obj as? [String: Any] else { return ([], []) }
        var rawList: [[String: Any]] = []
        if let l = dict["list"] as? [[String: Any]] {
            rawList = l
        } else if let data = dict["data"] as? [String: Any], let l = data["list"] as? [[String: Any]] {
            rawList = l
        }
        let list = rawList.map { video(from: $0, site: site) }.filter { !$0.vodId.isEmpty && !$0.name.isEmpty }

        var classes: [CmsClass] = []
        if let c = dict["class"] as? [[String: Any]] {
            classes = c.compactMap { item in
                let id = anyString(item["type_id"])
                let name = anyString(item["type_name"])
                if id.isEmpty || name.isEmpty { return nil }
                return CmsClass(typeId: id, typeName: name)
            }
        }
        if classes.isEmpty { classes = synthClasses(list) }
        // 搜索接口 list 就是最终结果，class 字段只用于分类浏览
        // 不再按 class 的 typeName 二次过滤 list，否则会丢失返回的有效条目
        return (list, classes)
    }

    /// 没有 class 字段时，用列表中的 type_name 反推分类（部分站点不返回 class）
    private static func synthClasses(_ list: [CmsVideo]) -> [CmsClass] {
        var seen = Set<String>()
        var out: [CmsClass] = []
        for v in list where !v.typeName.isEmpty {
            if seen.insert(v.typeName).inserted {
                out.append(CmsClass(typeId: v.typeName, typeName: v.typeName))
            }
        }
        return out
    }

    static func video(from d: [String: Any], site: CmsSite) -> CmsVideo {
        var v = CmsVideo()
        v.vodId = anyString(d["vod_id"])
        v.name = anyString(d["vod_name"])
        v.pic = anyString(d["vod_pic"])
        v.remarks = anyString(d["vod_remarks"])
        v.year = anyString(d["vod_year"])
        v.area = anyString(d["vod_area"])
        v.typeName = anyString(d["type_name"])
        v.content = anyString(d["vod_content"])
        v.playFrom = anyString(d["vod_play_from"])
        v.playUrl = anyString(d["vod_play_url"])
        v.vodScore = anyString(d["vod_score"])
        v.siteKey = site.key ?? site.title
        v.siteName = site.title
        return v
    }

    static func anyString(_ v: Any?) -> String {
        if let s = v as? String { return s }
        if let n = v as? NSNumber { return n.stringValue }
        if let i = v as? Int { return String(i) }
        if let d = v as? Double { return String(Int(d)) }
        return ""
    }
}

// MARK: - 豆瓣目录（只负责展示目录，不提供 CMS 详情）

actor DoubanCatalog {
    static let shared = DoubanCatalog()
    static let siteKey = "__douban_catalog__"

    /// 一个豆瓣分类：tags 走豆瓣检索，fallbackType 对应内置目录里的 typeName
    struct Section {
        var typeId: String
        var typeName: String
        var tags: String
        var sort: String
        var fallbackType: String
    }

    /// 所有分类统一按近期热门排序（sort=U），新片优先且都带正规海报
    static let sections: [Section] = [
        Section(typeId: "movie", typeName: "电影", tags: "电影", sort: "U", fallbackType: "电影"),
        Section(typeId: "tv", typeName: "电视剧", tags: "电视剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "show", typeName: "综艺", tags: "综艺", sort: "U", fallbackType: "综艺"),
        Section(typeId: "anime", typeName: "动漫", tags: "动漫", sort: "U", fallbackType: "动漫"),
        Section(typeId: "documentary", typeName: "纪录片", tags: "纪录片", sort: "U", fallbackType: "纪录片"),
        Section(typeId: "us_tv", typeName: "美剧", tags: "美剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "kr_tv", typeName: "韩剧", tags: "韩剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "jp_tv", typeName: "日剧", tags: "日剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "cn_tv", typeName: "国产剧", tags: "国产剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "hk_tv", typeName: "港剧", tags: "港剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "uk_tv", typeName: "英剧", tags: "英剧", sort: "U", fallbackType: "电视剧"),
        Section(typeId: "jp_anime", typeName: "日本动画", tags: "日本动画", sort: "U", fallbackType: "动漫"),
        Section(typeId: "cn_anime", typeName: "国产动画", tags: "国产动画", sort: "U", fallbackType: "动漫"),
        Section(typeId: "us_anime", typeName: "欧美动画", tags: "欧美动画", sort: "U", fallbackType: "动漫"),
        Section(typeId: "anime_movie", typeName: "动画电影", tags: "动画电影", sort: "U", fallbackType: "动漫"),
        Section(typeId: "suspense", typeName: "悬疑", tags: "悬疑", sort: "U", fallbackType: ""),
        Section(typeId: "scifi", typeName: "科幻", tags: "科幻", sort: "U", fallbackType: ""),
        Section(typeId: "comedy", typeName: "喜剧", tags: "喜剧", sort: "U", fallbackType: ""),
        Section(typeId: "action", typeName: "动作", tags: "动作", sort: "U", fallbackType: ""),
        Section(typeId: "romance", typeName: "爱情", tags: "爱情", sort: "U", fallbackType: ""),
        Section(typeId: "crime", typeName: "犯罪", tags: "犯罪", sort: "U", fallbackType: ""),
        Section(typeId: "horror", typeName: "恐怖", tags: "恐怖", sort: "U", fallbackType: ""),
        Section(typeId: "fantasy", typeName: "奇幻", tags: "奇幻", sort: "U", fallbackType: "")
    ]

    static var classes: [CmsClass] {
        sections.map { CmsClass(typeId: $0.typeId, typeName: $0.typeName) }
    }

    private struct Builtin: Decodable {
        var list: [CmsVideo]
    }

    private let listURL = "https://movie.douban.com/j/new_search_subjects"
    private static let detailURL = "https://m.douban.com/rexxar/api/v2/subject/"
    private static let mobileUA = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1"
    private var cache: [String: [CmsVideo]] = [:]

    func list(typeId: String, page: Int) async -> [CmsVideo] {
        let page = max(1, page)
        let key = "\(typeId)#\(page)"
        if let cached = cache[key] { return cached }
        do {
            let items = try await online(typeId: typeId, page: page)
            if items.isEmpty, page == 1 { return builtin(typeId: typeId) }
            cache[key] = items
            return items
        } catch {
            return page == 1 ? builtin(typeId: typeId) : []
        }
    }

    private func online(typeId: String, page: Int) async throws -> [CmsVideo] {
        let section = Self.section(typeId)
        var items = try await fetchItems(section: section, tags: Self.tagsFor(section, page: page), start: Self.startFor(section, page: page))
        // 最新类目当年片源不足时，自动补上一年的最新影片，避免首页空或全是老片
        if items.isEmpty, page == 1, Self.isLatest(section) {
            let lastYearTags = "\(section.tags),\(Self.currentYear() - 1)"
            items = try await fetchItems(section: section, tags: lastYearTags, start: 0)
        }
        // 豆瓣无真实封面的冷门片基本也搜不到播放源，直接过滤
        items = items.filter { !Self.isDefaultPoster($0.pic) }
        guard !items.isEmpty else { return [] }

        // 最多 6 路补详情；单条详情失败仍保留在线列表返回的真实条目。
        var index = 0
        while index < items.count {
            let end = min(index + 6, items.count)
            let enriched = await withTaskGroup(of: (Int, CmsVideo).self) { group in
                for i in index..<end {
                    group.addTask { (i, await Self.enrich(items[i])) }
                }
                var out: [(Int, CmsVideo)] = []
                for await result in group { out.append(result) }
                return out
            }
            for (i, item) in enriched { items[i] = item }
            index = end
        }
        return items
    }

    private func fetchItems(section: Section, tags: String, start: Int) async throws -> [CmsVideo] {
        guard let url = VodAPI.buildURL(listURL, [
            ("sort", section.sort), ("range", "0,10"), ("tags", tags),
            ("start", "\(start)")
        ]) else { throw ApiError.badURL }
        let headers = ["User-Agent": HTTP.userAgent, "Referer": "https://m.douban.com/"]
        let object = try await HTTP.json(url, headers: headers, timeout: 10)
        guard let root = object as? [String: Any],
              let data = root["data"] as? [[String: Any]] else { throw ApiError.parse }
        return data.compactMap { Self.baseVideo($0, typeName: section.typeName) }
    }

    private static func isLatest(_ section: Section) -> Bool {
        section.typeId == "movie" || section.typeId == "tv"
    }

    private static func currentYear() -> Int {
        Calendar.current.component(.year, from: Date())
    }

    /// 电影 / 电视剧 用「年份」标签取真正的最新影片；其余分类用热度标签
    private static func tagsFor(_ section: Section, page: Int) -> String {
        guard isLatest(section) else { return section.tags }
        return "\(section.tags),\(currentYear() - (page - 1) / 5)"
    }

    private static func startFor(_ section: Section, page: Int) -> Int {
        guard isLatest(section) else { return (page - 1) * 20 }
        return ((page - 1) % 5) * 20
    }

    private static func baseVideo(_ item: [String: Any], typeName: String) -> CmsVideo? {
        let id = VodAPI.anyString(item["id"])
        let title = VodAPI.anyString(item["title"])
        guard !id.isEmpty, !title.isEmpty else { return nil }
        var vod = CmsVideo()
        vod.vodId = id
        vod.name = title
        vod.pic = withReferer(VodAPI.anyString(item["cover"]))
        vod.remarks = VodAPI.anyString(item["rate"])
        vod.typeName = typeName
        vod.siteKey = siteKey
        vod.siteName = "豆瓣"
        return vod
    }

    private static func enrich(_ base: CmsVideo) async -> CmsVideo {
        let url = "\(detailURL)\(base.vodId)?for_mobile=1"
        let headers = ["User-Agent": mobileUA, "Referer": "https://m.douban.com/"]
        guard let object = try? await HTTP.json(url, headers: headers, timeout: 10),
              let detail = object as? [String: Any] else { return base }
        var vod = base
        let title = VodAPI.anyString(detail["title"])
        if !title.isEmpty { vod.name = title }
        vod.year = VodAPI.anyString(detail["year"])
        vod.content = VodAPI.anyString(detail["intro"])
        if let rating = detail["rating"] as? [String: Any] {
            let score = VodAPI.anyString(rating["value"])
            if !score.isEmpty && score != "0" { vod.remarks = score }
        }
        if let pic = detail["pic"] as? [String: Any] {
            let large = VodAPI.anyString(pic["large"])
            let normal = VodAPI.anyString(pic["normal"])
            let image = large.isEmpty ? normal : large
            if !image.isEmpty, !Self.isDefaultPoster(image) { vod.pic = withReferer(image) }
        }
        return vod
    }

    private func builtin(typeId: String) -> [CmsVideo] {
        guard let url = Bundle.main.url(forResource: "douban_catalog", withExtension: "json"),
              let data = try? Data(contentsOf: url),
              let catalog = try? JSONDecoder().decode(Builtin.self, from: data) else { return [] }
        let fallback = Self.section(typeId).fallbackType
        guard !fallback.isEmpty else { return [] }
        return catalog.list.filter { $0.typeName == fallback }.map { item in
            var vod = item
            vod.siteKey = Self.siteKey
            vod.siteName = "豆瓣"
            vod.pic = Self.withReferer(vod.pic)
            return vod
        }
    }

    private static func section(_ typeId: String) -> Section {
        sections.first(where: { $0.typeId == typeId }) ?? sections[0]
    }

    private static func withReferer(_ url: String) -> String {
        guard !url.isEmpty, !url.contains("@Referer=") else { return url }
        return url + "@Referer=https://movie.douban.com/"
    }

    /// 豆瓣默认占位图（无真实海报）判定
    private static func isDefaultPoster(_ url: String) -> Bool {
        let u = url.components(separatedBy: "@Referer=").first ?? url
        return u.isEmpty || u.contains("movie_default") || u.contains("/f/frodo/")
    }
}

// MARK: - 片名聚合

enum Aggregator {
    private static let suffixPattern = "(第[0-9一二三四五六七八九十百千]+[集话期季]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)"

    /// 保留季/部/篇标记，仅去集数与画质等后缀（用于区分同名不同季）
    private static let suffixKeepSeasonPattern = "(第[0-9一二三四五六七八九十百千]+[集话]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)"

    static func normalize(_ name: String, keepSeason: Bool = false) -> String {
        var t = name.lowercased()
        t = t.replacingOccurrences(of: "[（(\\[【][^）)\\]】]*[）)\\]】]", with: "", options: .regularExpression)
        t = t.replacingOccurrences(of: "[\\s\\p{Punct}。，、！？：；“”‘’（）《》【】·…—-]+", with: "", options: .regularExpression)
        t = t.replacingOccurrences(of: keepSeason ? suffixKeepSeasonPattern : suffixPattern, with: "", options: [.regularExpression, .caseInsensitive])
        return t.trimmingCharacters(in: .whitespaces)
    }

    /// 严格同名（季数必须一致），用于同步记录自动开播，避免播出同名不同季的其它片子
    static func sameTitle(_ a: String, _ b: String) -> Bool {
        // 括号会在归一化时被移除，显式季数必须先单独比较。
        var lhs = a
        var rhs = b
        let seasonA = explicitSeason(a)
        let seasonB = explicitSeason(b)
        if let seasonA, let seasonB {
            if seasonA != seasonB { return false }
            // 同季允许「（第一季）」与「第一季」等格式差异，比较去掉季数后的片名。
            let pattern = "(第[0-9一二三四五六七八九十百千]+季|season\\s*[0-9]{1,2}|s[0-9]{1,2})"
            lhs = lhs.replacingOccurrences(of: pattern, with: "", options: [.regularExpression, .caseInsensitive])
            rhs = rhs.replacingOccurrences(of: pattern, with: "", options: [.regularExpression, .caseInsensitive])
        }
        let na = normalize(lhs, keepSeason: true)
        let nb = normalize(rhs, keepSeason: true)
        if na.isEmpty || nb.isEmpty { return false }
        return na == nb
    }

    /// 明确的季数标记：第N季/第N部/第N篇/第N期/第N集、S2、Season 2
    private static let seasonPattern = "(第[0-9一二三四五六七八九十百千]+[季部篇期集]|season[0-9]{1,2}|s[0-9]{1,2})$"

    /// 只剥离带季/部/篇/期/集等明确标记的数字，避免把「天下第一」截成「天下」
    private static func stripSeason(_ name: String) -> String {
        name.replacingOccurrences(of: seasonPattern, with: "", options: .regularExpression)
    }

    private static func seasonKey(_ name: String) -> String {
        guard let range = name.range(of: seasonPattern, options: .regularExpression) else { return "" }
        let marker = String(name[range])
        if marker.hasPrefix("第") { return marker }
        return "第\(marker.filter { $0.isNumber })季"
    }

    static func nameMatches(_ a: String, _ b: String) -> Bool {
        if isCommentary(a) != isCommentary(b) { return false }
        let na = normalize(a)
        let nb = normalize(b)
        if na.isEmpty || nb.isEmpty { return false }
        if na == nb { return true }
        let sa = stripSeason(na)
        let sb = stripSeason(nb)
        if sa.isEmpty || sb.isEmpty { return false }
        // 两边都带季数时季数必须一致，避免第一季和第三季被合并
        let ka = seasonKey(normalize(a, keepSeason: true))
        let kb = seasonKey(normalize(b, keepSeason: true))
        if !ka.isEmpty && !kb.isEmpty && ka != kb { return false }
        if sa == sb { return true }
        // 包含关系只在长度接近时兜底，避免「天下」匹配到「天下第一」
        let minLen = min(sa.count, sb.count)
        let maxLen = max(sa.count, sb.count)
        if minLen < 4 || maxLen - minLen > 2 { return false }
        return sa.contains(sb) || sb.contains(sa)
    }

    /// 明确是同人解说/剪辑/速看等二创内容，不能当作正片播放
    private static let commentaryPattern = "(解说|影视解说|电影解说|剧集解说|速看|解说版|剪辑版|混剪|片段|合集|盘点|影评|吐槽|名场面|高能片段|预告片?|花絮|彩蛋|幕后|拍摄花絮|完整解说|分钟看完|分钟看完本片|看完本片|讲电影|说电影|电影讲解|剧情讲解)"

    static func isCommentary(_ name: String) -> Bool {
        guard !name.isEmpty else { return false }
        return name.range(of: commentaryPattern, options: .regularExpression) != nil
    }

    // MARK: - 影片形态校验（防止切源时换成同名电影/剧集）

    enum MediaKind: Int {
        case unknown = 0
        case movie = 1
        case series = 2
    }

    private static let seriesRemarksPattern = "(全[0-9]+集|共[0-9]+集|更新至|已完结|[0-9]+集全|第[0-9一二三四五六七八九十百千]+[集话期])"
    private static let movieRemarksPattern = "(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|正片|完整版|抢先版|未删减|加长版)"

    /// 判断影片形态：优先看分类名，其次看备注（全40集 / 更新至12集 / HD）
    static func mediaKind(typeName: String, remarks: String) -> MediaKind {
        let type = typeName.lowercased()
        if type.contains("电影") { return .movie }
        if type.contains("剧") || type.contains("动漫") || type.contains("动画")
            || type.contains("番") || type.contains("综艺") || type.contains("记录") { return .series }
        // 动作片 / 喜剧片 / 科幻片 / 战争片… 都是电影分类，不能当成形态未知而放行剧集
        if type.hasSuffix("片") { return .movie }
        let mark = remarks.lowercased()
        if mark.range(of: seriesRemarksPattern, options: .regularExpression) != nil { return .series }
        if mark.range(of: movieRemarksPattern, options: .regularExpression) != nil { return .movie }
        return .unknown
    }

    /// 年份是否接近（两边都能解析出四位年份时相差不超过 2 年；条目年份与实际上映年份常有 1-2 年差）
    static func yearCompatible(_ a: String, _ b: String) -> Bool {
        let ya = parseYear(a)
        let yb = parseYear(b)
        if ya <= 0 || yb <= 0 { return true }
        return abs(ya - yb) <= 2
    }

    private static func parseYear(_ text: String) -> Int {
        guard let range = text.range(of: "(?:19|20)[0-9]{2}", options: .regularExpression) else { return 0 }
        return Int(text[range]) ?? 0
    }

    /// 候选源是否与当前影片是同一部作品：片名已由调用方校验，这里只看形态与年份
    static func compatible(_ candidate: CmsVideo, reference: CmsVideo) -> Bool {
        let refKind = mediaKind(typeName: reference.typeName, remarks: reference.remarks)
        let itemKind = mediaKind(typeName: candidate.typeName, remarks: candidate.remarks)
        if refKind != .unknown && itemKind != .unknown && refKind != itemKind { return false }
        return yearCompatible(reference.year, candidate.year)
    }

    /// 豆瓣目录只接受严格同名、同形态且年份相容的真实 CMS 候选。
    static func catalogMatches(_ candidate: CmsVideo, reference: CmsVideo) -> Bool {
        // 解说/剪辑/速看等二创内容不算正片，即使片名一致也不能拿来播放
        guard !isCommentary(candidate.name) else { return false }
        guard sameTitle(candidate.name, reference.name), compatible(candidate, reference: reference) else { return false }
        // normalize 会去掉括号，额外比较括号内外显式季数，避免相邻季在年份相差 1 年时误配。
        let a = explicitSeason(candidate.name)
        let b = explicitSeason(reference.name)
        return a == nil || b == nil || a == b
    }

    private static func explicitSeason(_ name: String) -> String? {
        let pattern = "(第[0-9一二三四五六七八九十百千]+季|season\\s*[0-9]{1,2}|s[0-9]{1,2})"
        guard let range = name.range(of: pattern, options: [.regularExpression, .caseInsensitive]) else { return nil }
        return String(name[range]).lowercased().replacingOccurrences(of: " ", with: "")
    }
}

struct AggregateItem: Identifiable, Hashable {
    var id: String
    var name: String
    var pic: String
    var remarks: String
    var year: String
    var typeName: String
    var siteName: String
    var sources: [CmsVideo]
    var speedMs: Int

    var sourceCountText: String { "\(sources.count)个源 · \(speedMs)ms" }
}
