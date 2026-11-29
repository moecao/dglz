import Foundation

// MARK: - 配置

struct TVConfig: Decodable {
    var sites: [CmsSite]?
    var parses: [ParseEntry]?
    var lives: [LiveGroup]?
    var flags: [String]?
    var updateTime: String?

    var siteList: [CmsSite] { sites ?? [] }
    var parseList: [ParseEntry] { parses ?? [] }
    var liveList: [LiveGroup] { lives ?? [] }

    /// 部分仓库返回 { "code": 0, "data": { ...TVConfig... } }，兼容这种包裹
    struct Outer: Decodable {
        var code: Int?
        var data: TVConfig
    }
}

struct CmsSite: Codable, Identifiable, Hashable {
    var key: String?
    var name: String?
    var api: String?
    var type: Int?
    var searchable: Int?
    var quickSearch: Int?
    var categories: [String]?

    var id: String { key ?? api ?? name ?? "unknown" }
    var title: String { name ?? "未命名站点" }
    var isJson: Bool { (type ?? 1) == 1 }
    var canSearch: Bool { (searchable ?? 1) != 0 }
    var baseApi: String {
        var s = api ?? ""
        if s.hasSuffix("?") { s.removeLast() }
        return s
    }

    /// 去掉名字前缀的分组序号，用于界面显示：1-艾旦 -> 艾旦
    var cleanTitle: String {
        var t = title
        if let range = t.range(of: "^\\d+[-—－.、]\\s*", options: .regularExpression) {
            t.removeSubrange(range)
        }
        return t
    }

    /// 站点名或分类里带明显成人关键词，用于按站点整体过滤
    /// 只匹配明确指向成人内容的组合词，避免误伤"福利社""福利彩票""色情文艺评论"等正常站点
    var isAdultSite: Bool {
        let keywords = [
            // 中文明确成人组合
            "成人影院", "成人专区", "成人片", "成人视频", "成人网站",
            "黄站", "黃站", "黄色网站", "色情网", "情色网",
            "三级片", "三级影院", "三級片", "三級影院",
            "福利站", "福利影", "福利播", "福利吧", "福利av",
            "激情影院", "激情视频",
            // 单独出现不会误伤的明确词
            "18禁", "18+", "av影院", "av基地", "av天堂", "av影片",
            // 英文明确域名前缀
            "porn", "sex.com", "sexvideo"
        ]
        let t = (title.lowercased() + " " + (categories?.joined(separator: " ") ?? "").lowercased())
                .replacingOccurrences(of: "-", with: "")
        return keywords.contains { t.contains($0.lowercased()) }
    }
}

struct CmsClass: Decodable, Identifiable, Hashable {
    var typeId: String
    var typeName: String
    var id: String { typeId }

    enum K: String, CodingKey { case typeId = "type_id", typeName = "type_name" }

    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        typeId = c.flex(.typeId)
        typeName = c.flex(.typeName)
    }

    init(typeId: String, typeName: String) {
        self.typeId = typeId
        self.typeName = typeName
    }
}

struct ParseEntry: Codable, Identifiable {
    var name: String?
    var type: Int?
    var url: String?

    var id: String { (url ?? "") + (name ?? "") }
    var displayName: String { name ?? "解析" }
    var apiUrl: String? { url }
    var enabled: Bool { (type ?? 1) == 1 && !(url ?? "").isEmpty }
}

struct LiveGroup: Codable, Identifiable {
    var group: String?
    var name: String?
    var channels: [LiveChannel]?

    var id: String { (group ?? name ?? "直播") }
    var title: String { group ?? name ?? "直播" }
    var items: [LiveChannel] { channels ?? [] }
}

struct LiveChannel: Codable, Identifiable, Hashable {
    var name: String?
    var urls: [String]?

    var id: String { (name ?? "") + (urls?.first ?? "") }
    var title: String { name ?? "频道" }
    var links: [String] { urls ?? [] }
}

// MARK: - 影片

struct CmsVideo: Codable, Identifiable, Hashable {
    var vodId: String = ""
    var name: String = ""
    var pic: String = ""
    var remarks: String = ""
    var year: String = ""
    var area: String = ""
    var typeName: String = ""
    var content: String = ""
    var playFrom: String = ""
    var playUrl: String = ""
    var siteKey: String = ""
    var siteName: String = ""
    var vodScore: String = ""
    /// 聚合搜索时该源返回耗时（毫秒），用于线路池排序
    var speedMs: Int = 0

    var id: String { siteKey.isEmpty ? vodId : "\(siteKey)#\(vodId)" }

    enum K: String, CodingKey {
        case vodId = "vod_id"
        case name = "vod_name"
        case pic = "vod_pic"
        case remarks = "vod_remarks"
        case year = "vod_year"
        case area = "vod_area"
        case typeName = "type_name"
        case content = "vod_content"
        case playFrom = "vod_play_from"
        case playUrl = "vod_play_url"
        case siteKey, siteName
        case vodScore = "vod_score"
    }

    init() {}

    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        vodId = c.flex(.vodId)
        name = c.flex(.name)
        pic = c.flex(.pic)
        remarks = c.flex(.remarks)
        year = c.flex(.year)
        area = c.flex(.area)
        typeName = c.flex(.typeName)
        content = c.flex(.content)
        playFrom = c.flex(.playFrom)
        playUrl = c.flex(.playUrl)
        siteKey = c.flex(.siteKey)
        siteName = c.flex(.siteName)
        vodScore = c.flex(.vodScore)
    }

    func encode(to e: Encoder) throws {
        var c = e.container(keyedBy: K.self)
        try c.encode(vodId, forKey: .vodId)
        try c.encode(name, forKey: .name)
        try c.encode(pic, forKey: .pic)
        try c.encode(remarks, forKey: .remarks)
        try c.encode(year, forKey: .year)
        try c.encode(area, forKey: .area)
        try c.encode(typeName, forKey: .typeName)
        try c.encode(content, forKey: .content)
        try c.encode(playFrom, forKey: .playFrom)
        try c.encode(playUrl, forKey: .playUrl)
        try c.encode(siteKey, forKey: .siteKey)
        try c.encode(siteName, forKey: .siteName)
        try c.encode(vodScore, forKey: .vodScore)
    }

    var metaLine: String {
        var parts: [String] = []
        if !year.isEmpty { parts.append(year) }
        if !area.isEmpty { parts.append(area) }
        if !typeName.isEmpty { parts.append(typeName) }
        if !remarks.isEmpty { parts.append(remarks) }
        return parts.joined(separator: " · ")
    }

    var plainContent: String {
        var t = content
        t = t.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
        t = t.replacingOccurrences(of: "&nbsp;", with: " ")
        t = t.replacingOccurrences(of: "&amp;", with: "&")
        t = t.replacingOccurrences(of: "&quot;", with: "\"")
        t = t.replacingOccurrences(of: "&lt;", with: "<")
        t = t.replacingOccurrences(of: "&gt;", with: ">")
        t = t.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
        return t.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// 播放线路：vod_play_from 与 vod_play_url 按 $$$ 分割后一一对应
    var playGroups: [PlayGroup] {
        guard !playUrl.isEmpty else { return [] }
        let froms = playFrom.isEmpty ? [] : playFrom.components(separatedBy: "$$$")
        let urls = playUrl.components(separatedBy: "$$$")
        var groups: [PlayGroup] = []
        for (i, block) in urls.enumerated() {
            let flagName = i < froms.count ? froms[i] : "线路\(i + 1)"
            let episodes = block.components(separatedBy: "#").compactMap { item -> CmsEpisode? in
                let line = item.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !line.isEmpty else { return nil }
                if let idx = line.firstIndex(of: "$") {
                    let n = String(line[line.startIndex..<idx]).trimmingCharacters(in: .whitespaces)
                    let u = String(line[line.index(after: idx)...]).trimmingCharacters(in: .whitespaces)
                    guard !u.isEmpty else { return nil }
                    return CmsEpisode(name: n.isEmpty ? "正片" : n, url: u)
                }
                return CmsEpisode(name: "正片", url: line)
            }
            if !episodes.isEmpty {
                groups.append(PlayGroup(flag: flagName, episodes: episodes))
            }
        }
        return groups
    }
}

struct PlayGroup: Identifiable, Hashable {
    var flag: String
    var episodes: [CmsEpisode]
    var id: String { flag }
}

struct CmsEpisode: Identifiable, Hashable {
    var name: String
    var url: String
    var id: String { name + "|" + url }
}

// MARK: - 播放请求

/// 聚合线路：来自某个源的一条播放线路
struct AggregateLine: Identifiable, Hashable {
    var sourceKey: String
    var sourceId: String
    var sourceName: String
    var flag: String
    var episodes: [CmsEpisode]
    var speedMs: Int
    var order: Int
    var vod: CmsVideo?

    var id: String { "\(sourceKey)|\(sourceId)|\(flag)" }
    var show: String { sourceName.isEmpty ? flag : "\(sourceName) · \(flag)" }
}

struct PlayRequest: Identifiable {
    var id = UUID()
    var url: String
    var title: String
    var subTitle: String
    var vod: CmsVideo?
    var flag: String
    var episodes: [CmsEpisode]
    var index: Int
    var siteKey: String
    var resumePosition: Double = 0
    /// 当前线路在聚合线路池中的标识
    var lineID: String = ""
    /// 聚合线路池（按源速度排序，当前源在最前）
    var pool: [AggregateLine] = []
}

// MARK: - 本地记录

struct WatchRecord: Codable, Identifiable {
    var vod: CmsVideo
    var flag: String
    var episodeIndex: Int
    /// 集名（如"第11集"）：跨端/跨源匹配同一集的关键字段
    var episodeName: String = ""
    var position: Double
    var updated: Date = Date()
    var id: String { vod.id + "#" + flag }
}

// MARK: - 跨端设备

struct RemotePlaying: Codable, Hashable {
    var name: String = ""
    var episode: String = ""
    var position: Int64 = 0
}

struct RemoteDevice: Codable, Identifiable, Hashable {
    var id: String
    var name: String = ""
    var type: String = ""
    var lastSeen: Int64 = 0
    var playing: RemotePlaying? = nil
}

// MARK: - JSON 解码辅助

extension KeyedDecodingContainer {
    func flex(_ key: Key) -> String {
        if let v = try? decode(String.self, forKey: key) { return v }
        if let v = try? decode(Int.self, forKey: key) { return String(v) }
        if let v = try? decode(Double.self, forKey: key) { return String(Int(v)) }
        return ""
    }

    func flexInt(_ key: Key) -> Int? {
        if let v = try? decode(Int.self, forKey: key) { return v }
        if let v = try? decode(String.self, forKey: key) { return Int(v) }
        return nil
    }
}
