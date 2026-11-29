import Foundation
import SwiftUI
import AppKit

// MARK: - 卡片直接投屏

/// 从封面卡片发起投屏时携带的影片、线路、集数与进度
struct CastTarget: Identifiable {
    let id = UUID()
    let vod: CmsVideo
    let flag: String
    let episodes: [CmsEpisode]
    let index: Int
    let position: Double
}

@MainActor
final class AppState: ObservableObject {
    static let shared = AppState()

    // 配置与站点
    @Published var config: TVConfig?
    @Published var sites: [CmsSite] = []
    @Published var configLoading = false
    @Published var configError: String?
    /// 配置源或过滤条件实际变化时递增，首页仅据此刷新，切换版块不刷新。
    @Published private(set) var configRevision = 0
    @Published var mirrorIndex: Int = 0
    /// 用户在设置面板手动锁定的精确配置源 URL；非空时只加载该源（不做镜像回退遍历），
    /// 加载失败则自动清除并切回自动模式；0 站点（源可达但本端不支持）时保留选择并提示。
    @Published var exactConfigURL: String = "" {
        didSet { UserDefaults.standard.set(exactConfigURL, forKey: "exactConfigURL") }
    }

    // 偏好
    @Published var preferredSiteKey: String = ""
    // 成人过滤默认开启；关闭时完全无限制，遍历所有站点、返回全部条目
    @Published var adultFilter: Bool = false
    @Published var danmakuEnabled: Bool = true
    @Published var danmakuSize: Double = 20
    @Published var alwaysOnTop: Bool = false
    @Published var danmakuOpacity: Double = 0.9
    @Published var useCustomConfig: Bool = false
    @Published var customConfigURL: String = ""
    @Published var homeMode: String = "aggregate"

    // 豆瓣目录匹配缓存：分类页预搜索，点击后直接取用
    // 空数组 = 本轮预搜索未命中，不永久标记，允许后续重试
    var doubanSourceCache: [String: [CmsVideo]] = [:]
    var doubanSourceTasks: [String: Task<[CmsVideo], Never>] = [:]
    var doubanPrefetchQueue: [CmsVideo] = []
    var doubanPrefetchRunning = 0
    // 预搜索并发数从 4 提升到 8，加快分类页全部影片的预搜索完成速度
    let doubanPrefetchParallel = 8

    // 界面状态
    @Published var detailTarget: CmsVideo?
    @Published var detailSources: [CmsVideo] = []
    @Published var player: PlayRequest?
    @Published var toast: String?
    /// 点播到播放页出现之间的准备提示（获取地址 / 匹配剧集），避免等待时界面毫无反馈
    @Published var playPreparing: String?

    // 聚合线路池（按片名把所有源的线路合并后按速度排序）
    @Published var aggregateLines: [AggregateLine] = []
    @Published var aggregateLoading: Bool = false
    var aggregateName: String = ""
    /// 本次聚合的基准影片（含从详情/搜索补齐的分类、年份、备注），切线时用它校验是不是同一部
    var aggregateReference: CmsVideo?
    /// 严格同名没有其它源时才退回模糊同名，切线校验同步放宽到带季数保护的模糊匹配
    var aggregateFuzzyMatch: Bool = false
    var aggregateGeneration: Int = 0
    var autoSwitchLastAt: Date = .distantPast

    // 顶部搜索栏发起的搜索请求
    @Published var searchQuery: String = ""
    @Published var searchSeq: Int = 0
    @Published var route: MainRoute = .home

    // 搜索结果状态（存在 AppState 上，切版块再回来不重建 HomeView 也能保持）
    @Published var searchResults: [AggregateItem] = []
    @Published var searching: Bool = false
    @Published var searched: Bool = false
    @Published var searchProgressText: String = ""
    /// HomeView 已处理的 searchSeq，避免切版块回来后 .task 重复触发搜索
    @Published var handledSearchSeq: Int = 0

    @Published var history: [WatchRecord] = []
    @Published var favorites: [CmsVideo] = []
    /// 收藏时间戳（毫秒），键为 favoriteKey；用于跨端合并与删除墓碑排序
    private var favoriteTimes: [String: Int64] = [:]

    // 播放记录同步
    @Published var syncUsername: String = ""
    @Published var syncToken: String = ""
    @Published var syncEnabled: Bool = false
    @Published var syncStatus: String = ""
    @Published var syncLoading: Bool = false
    /// 云端注册用户总量
    @Published var userCount: Int = 0
    /// 当前账号是第几位注册用户
    @Published var userNo: Int = 0
    /// 服务端紧急关停标记（持久化）
    @Published var appDisabled: Bool = false
    private var syncDebounceTask: Task<Void, Never>?
    private var syncLoopRunning = false
    private var disabledWatchdogRunning = false
    /// 播放中被推迟的同步
    private var syncPendingAfterPlay = false
    private var statsLoopRunning = false

    // 跨端投屏：同账号在线设备与播放指令
    @Published var remoteDevices: [RemoteDevice] = []
    @Published var remoteStatus: String = ""
    /// 封面卡片「在其它设备上播放」弹窗的目标
    @Published var castTarget: CastTarget?
    /// 正在为投屏补拉播放地址
    @Published var castPreparing = false
    // 自有更新源状态
    @Published var updateChecking = false
    @Published var updateDownloading = false
    @Published var updateVersion = ""
    @Published var updateNotes = ""
    var updateURL: URL?
    private var deviceLoopRunning = false

    // 4 路独立仓库配置源（每个仓库 × 多种代理，互不依赖），参与「自动」智能切换
    // 仓库 1：hkuc/tvbox-config（主源）
    // 仓库 2：gaotianliuyun/gao（备用）
    // 仓库 3：liu673cn/box（备用）
    // 仓库 4：xyq254245/xyqonlinerule（备用，站点多为 spider jar / drpy）
    // 代理：jsdelivr CDN + raw.gitmirror + raw.githubusercontent
    let mirrors: [String] = [
        // —— hkuc/tvbox-config ——
        "https://cdn.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json",
        "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json",
        "https://raw.gitmirror.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json",
        "https://raw.githubusercontent.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json",
        // —— gaotianliuyun/gao ——
        "https://cdn.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json",
        "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json",
        "https://raw.gitmirror.com/gaotianliuyun/gao/master/0827.json",
        "https://raw.githubusercontent.com/gaotianliuyun/gao/master/0827.json",
        // —— liu673cn/box ——
        "https://cdn.jsdelivr.net/gh/liu673cn/box@main/m.json",
        "https://fastly.jsdelivr.net/gh/liu673cn/box@main/m.json",
        "https://raw.gitmirror.com/liu673cn/box/main/m.json",
        "https://raw.githubusercontent.com/liu673cn/box/main/m.json",
        // —— xyq254245/xyqonlinerule ——
        "https://cdn.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json",
        "https://fastly.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json",
        "https://raw.githubusercontent.com/xyq254245/xyqonlinerule/main/XYQTVBox.json"
    ]

    /// 设置页展示用：内置智能源列表
    var allMirrors: [String] { mirrors }

    /// 内置 4K 直连 CMS 源：key 前缀统一为 syc_uhd_，供首页「4K电影 / 4K电视剧」聚合使用
    static let builtinUHDSites: [CmsSite] = [
        CmsSite(key: "syc_uhd_zuida", name: "4K·最大资源", api: "https://zuidazy.co/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_zuida2", name: "4K·最大备用", api: "https://api.zuidapi.com/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_zuida3", name: "4K·最大镜像", api: "https://zuida.xyz/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_niuniu", name: "4K·牛牛资源", api: "https://niuniuzy3.com/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_niuniu2", name: "4K·牛牛镜像", api: "https://niuniuzy6.com/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_yaya", name: "4K·丫丫资源", api: "https://yayazy2.com/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_shandian", name: "4K·闪电资源", api: "https://sdzyapi.com/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_shandian2", name: "4K·闪电镜像", api: "https://shandianzy.com/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil),
        CmsSite(key: "syc_uhd_ok", name: "4K·OK资源", api: "https://api.okzyw.net/api.php/provide/vod/",
                type: 1, searchable: 1, quickSearch: 1, categories: nil)
    ]

    let liveMirrors: [String] = [
        "https://cdn.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
        "https://raw.gitmirror.com/vbskycn/iptv/master/tv/iptv4.txt",
        "https://raw.githubusercontent.com/vbskycn/iptv/master/tv/iptv4.txt",
        "https://cdn.jsdelivr.net/gh/ssili126/tv@main/itvlist.txt",
        "https://raw.githubusercontent.com/ssili126/tv/main/itvlist.txt"
    ]

    private let cacheDir: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let dir = base.appendingPathComponent("SiyecaoTV", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }()

    private init() {
        let d = UserDefaults.standard
        mirrorIndex = d.integer(forKey: "mirrorIndex")
        preferredSiteKey = d.string(forKey: "preferredSiteKey") ?? ""
        // 成人内容限制已取消，忽略历史偏好，始终不过滤
        adultFilter = false
        danmakuEnabled = d.object(forKey: "danmakuEnabled") as? Bool ?? true
        danmakuSize = d.object(forKey: "danmakuSize") as? Double ?? 20
        alwaysOnTop = d.bool(forKey: "alwaysOnTop")
        danmakuOpacity = d.object(forKey: "danmakuOpacity") as? Double ?? 0.9
        useCustomConfig = d.object(forKey: "useCustomConfig") as? Bool ?? false
        customConfigURL = d.string(forKey: "customConfigURL") ?? ""
        exactConfigURL = d.string(forKey: "exactConfigURL") ?? ""
        if let saved = d.string(forKey: "homeMode"), ["aggregate", "douban", "config"].contains(saved) {
            homeMode = saved
        } else {
            // 6.0.9 起统一以聚合首页为预设，不再让旧 doubanHome 布尔值覆盖新默认值
            homeMode = "aggregate"
        }
        d.set(homeMode, forKey: "homeMode")
        // 同步状态恢复
        syncUsername = d.string(forKey: "syncUsername") ?? ""
        syncToken = d.string(forKey: "syncToken") ?? ""
        syncEnabled = !syncToken.isEmpty
        userCount = d.object(forKey: "userCount") as? Int ?? 0
        userNo = d.object(forKey: "userNo") as? Int ?? 0
        appDisabled = d.object(forKey: "appDisabled") as? Bool ?? false
        loadLocalLibrary()
        if let data = d.data(forKey: "favoriteTimes"),
           let times = try? JSONDecoder().decode([String: Int64].self, from: data) {
            favoriteTimes = times
        }
        if let data = try? Data(contentsOf: cacheDir.appendingPathComponent("config.json")),
           let cfg = try? JSONDecoder().decode(TVConfig.self, from: data) {
            apply(cfg)
        }
        if syncEnabled { startSyncLoop() }
        if syncEnabled { Task { [weak self] in _ = await self?.syncUpload() } }
        if !syncToken.isEmpty { startDeviceLoop() }
        startStatsLoop()
        checkAppEnabled()
        startDisabledWatchdog()
        checkForUpdate(manual: false)
    }

    private func apply(_ cfg: TVConfig) {
        config = cfg
        rebuildSites()
    }

    /// 按当前 adultFilter 开关重建站点列表（切换开关时调用）
    func rebuildSites() {
        guard let cfg = config else { return }
        var all = cfg.siteList.filter { ($0.api ?? "").hasPrefix("http") && (($0.type ?? 1) == 1 || ($0.type ?? 1) == 0) }
        if adultFilter { all = all.filter { !$0.isAdultSite } }
        // 内置 4K 直连源：老缓存升级后也要补上，按 key 幂等追加，重复调用不会产生重复站点
        let existingKeys = Set(all.compactMap(\.key))
        all.append(contentsOf: Self.builtinUHDSites.filter { site in
            guard let key = site.key else { return true }
            return !existingKeys.contains(key)
        })
        sites = all
        configRevision += 1
        resetDoubanSourceCache()
        if preferredSiteKey.isEmpty || !sites.contains(where: { $0.key == preferredSiteKey }) {
            preferredSiteKey = sites.first?.key ?? ""
        }
    }

    // MARK: 配置加载

    func ensureConfig() async {
        if config != nil { return }
        await loadConfig(force: true)
    }

    func loadConfig(force: Bool) async {
        if configLoading { return }
        configLoading = true
        configError = nil
        defer { configLoading = false }

        if useCustomConfig {
            await loadCustomConfig()
        } else if !exactConfigURL.isEmpty {
            // 用户手动锁定了某个源：只精确加载该 URL
            await loadExactConfig(exactConfigURL)
        } else {
            // 自动模式：从主源开始遍历找第一个可用的
            mirrorIndex = 0
            await loadMirrorsConfig()
        }
    }

    /// 用户手动锁定某个源时：只加载该 URL，不做镜像回退遍历。
    /// 加载成功且有可用站点 → 保留用户选择；加载失败或全是本端不支持的站点 → 清除锁定并自动切回自动模式。
    private func loadExactConfig(_ url: String) async {
        var unsupported = false
        do {
            let rawData = try await HTTP.data(url, headers: configHeaders(url), timeout: 20)
            let data = decodeConfigPayload(rawData)
            if let cfg = parseAndApply(data: data, sourceLabel: url, allowEmptySites: true) {
                // 只显示 type 0/1 的 CMS 站点；全部是 spider/drpy/网盘线路时本端无法播放，按不可用处理
                guard !sites.isEmpty else {
                    unsupported = true
                    throw ApiError.empty
                }
                try? data.write(to: cacheDir.appendingPathComponent("config.json"), options: .atomic)
                if let idx = mirrors.firstIndex(of: url) {
                    mirrorIndex = idx
                    UserDefaults.standard.set(idx, forKey: "mirrorIndex")
                }
                toast("配置已更新 · \(cfg.siteList.count) 个站点")
                return
            }
        } catch {
            // fallthrough to fallback below
        }
        // 精确加载失败 → 源不可用，清除锁定，切回自动模式
        exactConfigURL = ""
        mirrorIndex = 0
        UserDefaults.standard.set(0, forKey: "mirrorIndex")
        await loadMirrorsConfig()
        if configError == nil {
            toast(unsupported ? "该源只含网盘/JS 线路，本端不支持，已切回自动模式" : "所选源不可用，已自动切回自动模式")
        }
    }

    private func loadMirrorsConfig() async {
        let start = max(0, min(mirrorIndex, mirrors.count - 1))
        var lastError = ""
        for i in 0..<mirrors.count {
            let idx = (start + i) % mirrors.count
            let url = mirrors[idx]
            do {
                let rawData = try await HTTP.data(url, headers: configHeaders(url), timeout: 20)
                let data = decodeConfigPayload(rawData)
                if let cfg = parseAndApply(data: data, sourceLabel: "mirror#\(idx) \(url)") {
                    try? data.write(to: cacheDir.appendingPathComponent("config.json"), options: .atomic)
                    mirrorIndex = idx
                    UserDefaults.standard.set(idx, forKey: "mirrorIndex")
                    toast("配置已更新 · \(cfg.siteList.count) 个站点")
                    return
                }
            } catch {
                lastError = error.localizedDescription
            }
        }

        // 全部内置 mirrors 失败 → GitHub 自动发现新配置源
        if let discovered = await discoverConfigFromGitHub() {
            try? discovered.write(to: cacheDir.appendingPathComponent("config.json"), options: .atomic)
            toast("GitHub 自动发现 · 已加载新配置源")
            return
        }

        if let raw = try? Data(contentsOf: cacheDir.appendingPathComponent("config.json")),
           parseAndApply(data: decodeConfigPayload(raw), sourceLabel: "本地缓存") != nil {
            configError = "在线更新失败，已使用本地缓存（\(lastError)）"
        } else {
            configError = lastError.isEmpty ? "配置加载失败" : lastError
        }
    }

    // MARK: GitHub 自动发现

    /// 所有内置 mirrors 都失败时，通过 GitHub 匿名搜索发现新的 tvbox 配置源
    private func discoverConfigFromGitHub() async -> Data? {
        // 1. 匿名搜索 tvbox 相关仓库（10/min 限制，搜索 repos 不需要 auth）
        let searchURL = "https://api.github.com/search/repositories?q=tvbox+config+language:json&sort=stars&order=desc&per_page=10"
        let reposText: String
        do {
            reposText = try await HTTP.text(searchURL, timeout: 10)
        } catch {
            return nil
        }
        guard let reposData = reposText.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: reposData) as? [String: Any],
              let items = json["items"] as? [[String: Any]] else {
            return nil
        }

        // 2. 对每个候选仓库，查根目录 contents 找 .json 配置文件
        for repo in items.prefix(8) {
            guard let fullName = repo["full_name"] as? String else { continue }
            let contentsURL = "https://api.github.com/repos/\(fullName)/contents/"
            let contentsText: String
            do {
                contentsText = try await HTTP.text(contentsURL, timeout: 8)
            } catch { continue }
            guard let contentsData = contentsText.data(using: .utf8),
                  let files = try? JSONSerialization.jsonObject(with: contentsData) as? [[String: Any]] else {
                continue
            }

            for file in files {
                guard let name = file["name"] as? String,
                      let raw = file["download_url"] as? String,
                      (name.hasSuffix(".json") || name.hasSuffix(".JSON")),
                      !name.contains("package") else { continue }

                // 3. 下载 json 并验证是 TVBox 格式（包含 sites 数组）
                for candidateURL in [raw,
                    raw.replacingOccurrences(of: "raw.githubusercontent.com", with: "cdn.jsdelivr.net/gh")
                        .replacingOccurrences(of: "/blob/", with: "@")] {
                    if let data = await tryParseConfig(url: candidateURL) {
                        return data
                    }
                }
            }
        }
        return nil
    }

    /// 尝试从 URL 下载并解析 TVBox 配置
    private func tryParseConfig(url: String) async -> Data? {
        do {
            let raw = try await HTTP.text(url, timeout: 8)
            guard let data = raw.data(using: .utf8),
                  let cfg = try? JSONDecoder().decode(TVConfig.self, from: data),
                  !cfg.siteList.isEmpty else { return nil }
            apply(cfg)
            return data
        } catch {
            return nil
        }
    }

    private func loadCustomConfig() async {
        let url = customConfigURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !url.isEmpty else {
            configError = "请先在设置中填写自定义配置地址"
            return
        }

        let data: Data?
        let label: String
        if url.hasPrefix("http://") || url.hasPrefix("https://") {
            do {
                let raw = try await HTTP.data(url, headers: configHeaders(url), timeout: 20)
                data = decodeConfigPayload(raw)
                label = url
            } catch {
                configError = "自定义源拉取失败：\(error.localizedDescription)"
                return
            }
        } else {
            let path = url.replacingOccurrences(of: "file://", with: "")
            data = (try? Data(contentsOf: URL(fileURLWithPath: path))).map(decodeConfigPayload)
            label = path
        }

        guard let data = data,
              let cfg = parseAndApply(data: data, sourceLabel: "自定义 · \(label)") else {
            configError = "自定义配置解析失败，请确认 JSON 格式"
            return
        }
        toast("自定义源已加载 · \(cfg.siteList.count) 个站点")
    }

    @discardableResult
    private func parseAndApply(data: Data, sourceLabel: String, allowEmptySites: Bool = false) -> TVConfig? {
        do {
            // 兼容 {data:{...}} 包裹的版本
            let cfg: TVConfig
            if let outer = try? JSONDecoder().decode(TVConfig.Outer.self, from: data) {
                cfg = outer.data
            } else {
                cfg = try JSONDecoder().decode(TVConfig.self, from: data)
            }
            guard !cfg.siteList.isEmpty else { return nil }
            let prev = config
            apply(cfg)
            // 站点全是 spider jar / drpy 等本端不支持的类型时
            guard !sites.isEmpty else {
                if allowEmptySites {
                    // 用户手动锁定该源：保留选择，不回退
                    configError = nil
                    return cfg
                }
                if let previous = prev { apply(previous) }
                return nil
            }
            configError = nil
            return cfg
        } catch {
            print("parse config error: \(error)")
            return nil
        }
    }

    /// 配置源请求头：当前内置源均无需特殊 UA
    private func configHeaders(_: String) -> [String: String] {
        return [:]
    }

    /// 部分配置源会在 JSON 里写 `//` 注释，先剔除再解析；字符串内的 `//`（如 URL）保留。
    private func stripJSONComments(_ text: String) -> String {
        var out = ""
        out.reserveCapacity(text.count)
        var inString = false
        var escaped = false
        let chars = Array(text)
        var i = 0
        while i < chars.count {
            let c = chars[i]
            if inString {
                out.append(c)
                if escaped { escaped = false }
                else if c == "\\" { escaped = true }
                else if c == "\"" { inString = false }
                i += 1
                continue
            }
            if c == "\"" {
                inString = true
                out.append(c)
                i += 1
                continue
            }
            if c == "/", i + 1 < chars.count, chars[i + 1] == "/" {
                // 前面是冒号时属于 http:// 之类的地址，不当作注释
                if out.last(where: { !$0.isWhitespace }) == ":" {
                    out.append(c)
                    i += 1
                    continue
                }
                while i < chars.count, chars[i] != "\n" { i += 1 }
                continue
            }
            out.append(c)
            i += 1
        }
        return out
    }

    /// 部分站点（如饭太硬）把 JSON 以 base64 追加在图片末尾，这里还原成纯 JSON 数据。
    private func decodeConfigPayload(_ raw: Data) -> Data {
        if let text = String(data: raw, encoding: .utf8) {
            let cleaned = stripJSONComments(text.replacingOccurrences(of: "\u{FEFF}", with: ""))
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if cleaned.hasPrefix("{") || cleaned.hasPrefix("[") {
                return cleaned.data(using: .utf8) ?? raw
            }
        }
        guard let latin = String(data: raw, encoding: .isoLatin1),
              let sep = latin.range(of: "**", options: .backwards) else { return raw }
        // 分隔符前必须是 8 位字母数字，避免图片二进制误判
        let prefix = latin[latin.startIndex..<sep.lowerBound].suffix(8)
        guard prefix.count == 8,
              prefix.allSatisfy({ $0.isLetter || $0.isNumber }) else { return raw }
        let body = latin[sep.upperBound...].filter {
            $0.isLetter || $0.isNumber || $0 == "+" || $0 == "/" || $0 == "="
        }
        guard body.count >= 32,
              let decoded = Data(base64Encoded: String(body)),
              let text = String(data: decoded, encoding: .utf8) else { return raw }
        let cleaned = stripJSONComments(text.replacingOccurrences(of: "\u{FEFF}", with: ""))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard cleaned.hasPrefix("{") else { return raw }
        return cleaned.data(using: .utf8) ?? decoded
    }

    var activeSite: CmsSite? {
        if !preferredSiteKey.isEmpty, let s = sites.first(where: { $0.key == preferredSiteKey }) {
            return s
        }
        return sites.first
    }

    func site(forKey key: String) -> CmsSite? {
        sites.first { $0.key == key }
    }

    func setPreferredSite(_ site: CmsSite) {
        preferredSiteKey = site.key ?? ""
        UserDefaults.standard.set(preferredSiteKey, forKey: "preferredSiteKey")
    }

    // MARK: 成人内容过滤
    // 关键词收窄为明显指向成人的词，避免误伤（"果冻"、"午夜"、"福利"、"写真"、"伦理"等常见词不做匹配）
    private let adultKeywords = [
        "成人片", "成人视频", "色情", "情色", "三级片", "三级", "性爱", "做爱",
        "乱伦", "女优", "18禁", "人妻", "里番", "强奸", "淫兽", "中出",
        "无码", "有码", "巨乳", "激情戏", "调教", "肉棒", "屄", "精液",
        "三级", "三級", "性愛", "做愛", "亂倫", "無碼", "有碼", "口交",
        "肛交", "性奴", "母狗", "婊子", "荡妇", "淫妇", "艳妻", "乳交"
    ]

    func isAdult(_ v: CmsVideo) -> Bool {
        let t = (v.name + " " + v.remarks + " " + v.typeName).lowercased()
        return adultKeywords.contains { t.contains($0.lowercased()) }
    }

    func isAdultCategory(_ name: String) -> Bool {
        let t = name.lowercased()
        return adultKeywords.contains { t.contains($0.lowercased()) }
    }

    /// 分类排序用的疑似成人分类词：只影响排列顺序，不参与内容过滤，避免误删正常分类。
    private let sensitiveCategoryKeywords = [
        "福利", "网红", "主播", "写真", "套图", "丝袜", "尤物", "女神", "模特",
        "私密", "秀人", "蜜桃", "花漾", "花颜", "星颜", "画语界", "嗲味", "波罗社",
        "魅影社", "哔哔图", "微女郎", "糖果画报", "优星馆", "尤果", "尤蜜", "星乐园",
        "女郎", "美图", "图片社", "宅男", "情趣", "偷拍", "自拍", "热舞", "午夜",
        "夜色", "怡红", "青楼", "风流", "艳遇", "裸", "蜜穴", "肥臀", "波霸"
    ]

    /// 疑似成人分类：用于排到分类列表末尾（比 isAdultCategory 更宽松）。
    func isSensitiveCategory(_ name: String) -> Bool {
        if isAdultCategory(name) { return true }
        let t = name.lowercased()
        return sensitiveCategoryKeywords.contains { t.contains($0.lowercased()) }
    }

    func filterAdult(_ list: [CmsVideo]) -> [CmsVideo] {
        guard adultFilter else { return list }
        return list.filter { !isAdult($0) }
    }

    // MARK: 详情 / 播放

    func openDetail(_ video: CmsVideo) {
        openDetail(video, sources: [video])
    }

    func openDetail(_ video: CmsVideo, sources: [CmsVideo]) {
        if video.siteKey == DoubanCatalog.siteKey {
            openDoubanDetail(video)
            return
        }
        let list = sources.isEmpty ? [video] : sources
        detailSources = list
        detailTarget = video
        // 从任何入口进入都按片名聚合全部源的线路
        startAggregate(video, sources: list)
    }

    func closeDetail() {
        detailTarget = nil
        detailSources = []
    }

    /// 顶部搜索栏发起搜索：切回首页并执行全网搜索
    func requestSearch(_ text: String) {
        let kw = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !kw.isEmpty else { return }
        searchQuery = kw
        searchSeq += 1
    }

    /// 清空搜索状态，回到首页默认浏览（最新 + 分类）
    /// 同时递增 searchSeq，让还在后台跑的搜索立即失效，避免结果回填把页面弹回搜索页
    func resetSearch() {
        searchSeq += 1
        searchQuery = ""
        searchResults = []
        searching = false
        searched = false
        searchProgressText = ""
    }

    /// 播放指定线路与集数，自动记录观看进度
    func play(vod: CmsVideo, flag: String, episodes: [CmsEpisode], index: Int,
              pool: [AggregateLine]? = nil, position: Double? = nil) {
        guard index >= 0, index < episodes.count else { return }
        var req = PlayRequest(url: episodes[index].url,
                              title: vod.name,
                              subTitle: episodes[index].name,
                              vod: vod,
                              flag: flag,
                              episodes: episodes,
                              index: index,
                              siteKey: vod.siteKey)
        req.lineID = "\(vod.siteKey)|\(vod.vodId)|\(flag)"
        req.pool = pool ?? aggregateLines
        if let position = position, position > 0 {
            req.resumePosition = position
        } else if let record = history.first(where: { $0.vod.id == vod.id && $0.flag == flag && $0.episodeIndex == index }) {
            req.resumePosition = record.position
        }
        playPreparing = nil
        player = req
        touchHistory(req)
    }

    /// 直播播放：同一频道的多条地址在失败/卡顿时可自动切换
    func playLive(title: String, subTitle: String, episodes: [CmsEpisode], index: Int, position: Double = 0) {
        guard index >= 0, index < episodes.count else { return }
        var req = PlayRequest(url: episodes[index].url,
                              title: title,
                              subTitle: subTitle,
                              vod: nil,
                              flag: "直播",
                              episodes: episodes,
                              index: index,
                              siteKey: "live")
        req.lineID = "live|\(index)"
        req.resumePosition = position
        playPreparing = nil
        player = req
    }

    func playNext() {
        guard var p = player, p.index + 1 < p.episodes.count else { return }
        p.id = UUID()
        p.index += 1
        p.url = p.episodes[p.index].url
        p.subTitle = p.episodes[p.index].name
        p.resumePosition = 0
        player = p
        touchHistory(p)
    }

    func playPrev() {
        guard var p = player, p.index > 0 else { return }
        p.id = UUID()
        p.index -= 1
        p.url = p.episodes[p.index].url
        p.subTitle = p.episodes[p.index].name
        p.resumePosition = 0
        player = p
        touchHistory(p)
    }

    func stopPlayback() {
        PlayerLog.write("state.stopPlayback")
        player = nil
        // 播放期间攒下的同步，退出播放页后再补上
        if syncPendingAfterPlay {
            syncPendingAfterPlay = false
            PlayerLog.write("state.stopPlayback flush pending sync")
            scheduleAutoSync()
        }
    }

    // MARK: 历史与收藏

    private func touchHistory(_ req: PlayRequest) {
        guard let vod = req.vod else { return }
        // 跨源切线时带上当前进度，避免新线路留下 0 进度记录
        let episodeName = req.index >= 0 && req.index < req.episodes.count ? req.episodes[req.index].name : ""
        let record = WatchRecord(vod: vod, flag: req.flag, episodeIndex: req.index, episodeName: episodeName, position: max(0, req.resumePosition))
        history.removeAll { $0.vod.id == vod.id && $0.flag == req.flag }
        history.insert(record, at: 0)
        if history.count > 1000 { history = Array(history.prefix(1000)) }
        saveLocalLibrary()
        scheduleAutoSync()
    }

    func updateHistoryPosition(_ position: Double) {
        guard let p = player, let vod = p.vod else { return }
        guard let idx = history.firstIndex(where: { $0.vod.id == vod.id && $0.flag == p.flag && $0.episodeIndex == p.index }) else { return }
        history[idx].position = position
        history[idx].updated = Date()
        saveLocalLibrary()
        scheduleAutoSync()
    }

    func clearHistory() {
        let removed = history
        history = []
        saveLocalLibrary()
        syncDeleteRecords(removed)
        scheduleAutoSync()
    }

    /// 同一部影片跨线路共用最新播放进度，收藏封面据此同步显示集数与位置。
    func historyRecord(for video: CmsVideo) -> WatchRecord? {
        let name = Aggregator.normalize(video.name)
        return history.filter {
            name.isEmpty ? $0.vod.id == video.id : Aggregator.normalize($0.vod.name) == name
        }.max(by: { $0.updated < $1.updated })
    }

    /// 删除单条观看历史（按片子唯一 key）
    func removeHistory(for video: CmsVideo, flag: String? = nil) {
        let removed: [WatchRecord]
        if let flag {
            removed = history.filter { $0.vod.id == video.id && $0.flag == flag }
            history.removeAll { $0.vod.id == video.id && $0.flag == flag }
        } else {
            removed = history.filter { Aggregator.normalize($0.vod.name) == Aggregator.normalize(video.name) }
            history.removeAll { Aggregator.normalize($0.vod.name) == Aggregator.normalize(video.name) }
        }
        saveLocalLibrary()
        syncDeleteRecords(removed)
        scheduleAutoSync()
    }

    /// 上传删除墓碑：否则其它设备会把已删记录重新同步回来
    func syncDeleteRecords(_ removed: [WatchRecord]) {
        guard syncEnabled, !syncToken.isEmpty, !removed.isEmpty else { return }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let items: [[String: Any]] = removed.map {
            ["id": "\($0.vod.siteKey)|\($0.vod.vodId)", "deleted": true, "updatedAt": now]
        }
        Task {
            do {
                let payload = try JSONSerialization.data(withJSONObject: ["records": items])
                _ = try await postJSON(url: syncBaseURL + "/sync", data: payload, token: syncToken)
                PlayerLog.write("sync.delete tombstone \(items.count)")
            } catch {
                PlayerLog.write("sync.delete fail \(error.localizedDescription)")
            }
        }
    }

    func isFavorite(_ vod: CmsVideo) -> Bool {
        let key = favoriteKey(vod)
        return favorites.contains { favoriteKey($0) == key }
    }

    func toggleFavorite(_ vod: CmsVideo) {
        let key = favoriteKey(vod)
        if favorites.contains(where: { favoriteKey($0) == key }) {
            // 同一部剧跨线路只保留一个收藏身份，取消时一并移除旧版本可能留下的重复项。
            favorites.removeAll { favoriteKey($0) == key }
            favoriteTimes.removeValue(forKey: key)
            saveFavoriteTimes()
            syncDeleteFavorites(keys: [key])
            toast("已取消收藏")
        } else {
            favorites.insert(vod, at: 0)
            favoriteTimes[key] = Int64(Date().timeIntervalSince1970 * 1000)
            saveFavoriteTimes()
            toast("已收藏")
        }
        saveLocalLibrary()
        scheduleAutoSync()
    }

    /// 清空收藏：先发删除墓碑，避免被其它设备同步回来
    func clearFavorites() {
        guard !favorites.isEmpty else { return }
        let keys = favorites.map { favoriteKey($0) }
        favorites = []
        favoriteTimes = [:]
        saveFavoriteTimes()
        UserDefaults.standard.removeObject(forKey: "favoriteData")
        syncDeleteFavorites(keys: keys)
        toast("收藏已清空")
    }

    /// 收藏的跨端身份：片名归一化结果；名称为空时退回站点+影片 ID
    func favoriteKey(_ vod: CmsVideo) -> String {
        let norm = Aggregator.normalize(vod.name)
        if norm.isEmpty { return "fav|\(vod.siteKey)|\(vod.vodId)" }
        return "fav|\(norm)"
    }

    private func favoriteTime(_ key: String) -> Int64 {
        if let t = favoriteTimes[key], t > 0 { return t }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        favoriteTimes[key] = now
        saveFavoriteTimes()
        return now
    }

    private func saveFavoriteTimes() {
        if let d = try? JSONEncoder().encode(favoriteTimes) {
            UserDefaults.standard.set(d, forKey: "favoriteTimes")
        }
    }

    /// 上传收藏删除墓碑
    private func syncDeleteFavorites(keys: [String]) {
        guard syncEnabled, !syncToken.isEmpty, !keys.isEmpty else { return }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let items: [[String: Any]] = keys.map {
            ["id": $0, "kind": "favorite", "deleted": true, "updatedAt": now]
        }
        Task {
            do {
                let payload = try JSONSerialization.data(withJSONObject: ["records": items])
                _ = try await postJSON(url: syncBaseURL + "/sync", data: payload, token: syncToken)
                PlayerLog.write("sync.favorite.delete \(items.count)")
            } catch {
                PlayerLog.write("sync.favorite.delete fail \(error.localizedDescription)")
            }
        }
    }

    private func saveLocalLibrary() {
        let enc = JSONEncoder()
        if let d = try? enc.encode(history) {
            UserDefaults.standard.set(d, forKey: "historyData")
        }
        if let d = try? enc.encode(favorites) {
            UserDefaults.standard.set(d, forKey: "favoriteData")
        }
    }

    private func loadLocalLibrary() {
        let dec = JSONDecoder()
        if let d = UserDefaults.standard.data(forKey: "historyData"),
           let h = try? dec.decode([WatchRecord].self, from: d) {
            history = h
        }
        if let d = UserDefaults.standard.data(forKey: "favoriteData"),
           let f = try? dec.decode([CmsVideo].self, from: d) {
            var seen = Set<String>()
            favorites = f.filter { seen.insert(favoriteKey($0)).inserted }
        }
    }

    // MARK: 搜索聚合

    func searchAll(_ keyword: String, maxSites: Int = .max, stopOnFirstHit: Bool = false, run: Int? = nil) async -> [AggregateItem] {
        let kw = keyword.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !kw.isEmpty else { return [] }
        let candidates = sites
        var found: [(video: CmsVideo, ms: Int)] = []

        // 用户已经切回首页/清空搜索时，本次搜索立即作废，不再回填任何结果
        @MainActor func cancelled() -> Bool {
            guard let run else { return false }
            return run != searchSeq
        }

        // 从 found 实时聚合成 AggregateItem，每搜完一批就调用一次
        @MainActor func emit() {
            if cancelled() { return }
            var map: [String: [(video: CmsVideo, ms: Int)]] = [:]
            for f in found {
                var key = Aggregator.normalize(f.video.name)
                if key.isEmpty { key = f.video.siteKey + "#" + f.video.vodId }
                map[key, default: []].append(f)
            }
            var items: [AggregateItem] = []
            for (key, list) in map {
                let sorted = list.sorted { $0.ms < $1.ms }
                var videos = sorted.map(\.video)
                var seen = Set<String>()
                videos = videos.filter { seen.insert($0.siteKey + "#" + $0.vodId).inserted }
                guard let first = videos.first else { continue }
                items.append(AggregateItem(id: "agg-" + key,
                                           name: first.name,
                                           pic: videos.first(where: { !$0.pic.isEmpty })?.pic ?? "",
                                           remarks: "\(videos.count) 个源",
                                           year: first.year,
                                           typeName: first.typeName,
                                           siteName: first.siteName,
                                           sources: videos,
                                           speedMs: sorted.first?.ms ?? 0))
            }
            items.sort { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            if !items.isEmpty {
                self.searchResults = items
                self.searched = true
            }
        }

        let batchSize = 8
        var i = 0
        var done = 0
        var hit = false
        let limit = min(maxSites, candidates.count)
        while i < limit {
            // 已被用户取消：立刻停下，不再发请求
            if await cancelled() { break }
            let batch = Array(candidates[i..<min(i + batchSize, candidates.count)])
            i += batchSize
            let perSiteLists: [[CmsVideo]] = await withTaskGroup(of: [CmsVideo].self) { group in
                for site in batch {
                    group.addTask {
                        let t0 = Date()
                        let ms: Int
                        do {
                            let list = try await VodAPI.search(site, keyword: kw)
                            ms = Int(Date().timeIntervalSince(t0) * 1000)
                            let siteKey = site.key ?? site.title
                            let siteName = site.title
                            return list.map { v in
                                var item = v
                                item.siteKey = siteKey
                                item.siteName = siteName
                                item.speedMs = ms
                                return item
                            }
                        } catch {
                            return []
                        }
                    }
                }
                var out: [[CmsVideo]] = []
                for await r in group { out.append(r) }
                return out
            }
            done += batch.count
            for list in perSiteLists {
                for item in list {
                    if !(adultFilter && isAdult(item)) {
                        found.append((item, item.speedMs))
                        hit = true
                    }
                }
            }
            // 每搜完一批就 emit 一次，UI 实时更新
            emit()
            // 更新进度文字
            await MainActor.run {
                if cancelled() { return }
                self.searchProgressText = "已搜 \(done)/\(candidates.count) 个站点 · \(found.count) 条结果"
            }
            // 只要第一批就有命中，直接返回（用于“点同步记录立刻开播”这种场景）
            if stopOnFirstHit && hit { break }
        }
        await MainActor.run {
            if cancelled() { return }
            self.searching = false
            self.searchProgressText = ""
            // 全部搜完仍无结果，兜底设 searched=true 让 UI 显示空状态
            if !self.searched {
                self.searched = true
                self.searchResults = []
            }
        }
        return searchResults
    }

    // MARK: 播放记录同步

    private let syncBaseURL = "http://xushunyang.dynv6.net:1986"

    // MARK: 跨端设备与投屏

    /// 本机设备标识：首次启动生成后一直复用，保证同一台 mac 在设备列表里只有一项
    var deviceID: String {
        let d = UserDefaults.standard
        if let id = d.string(forKey: "deviceId"), !id.isEmpty { return id }
        let id = UUID().uuidString
        d.set(id, forKey: "deviceId")
        return id
    }

    var deviceName: String {
        Host.current().localizedName ?? "Mac"
    }

    /// 心跳里带上的“正在播放”：其它端的设备列表可直接显示
    private func currentPlayingSnapshot() -> [String: Any]? {
        guard let p = player, let vod = p.vod else { return nil }
        let idx = history.firstIndex {
            $0.vod.id == vod.id && $0.flag == p.flag && $0.episodeIndex == p.index
        }
        let seconds = idx.map { history[$0].position } ?? p.resumePosition
        return [
            "name": vod.name,
            "episode": p.subTitle,
            "position": Int64(max(0, seconds * 1000)),
        ]
    }

    func startDeviceLoop() {
        guard !syncToken.isEmpty else { return }
        if deviceLoopRunning { return }
        deviceLoopRunning = true
        Task { [weak self] in
            while !Task.isCancelled {
                guard let app = self else { return }
                if !app.syncToken.isEmpty {
                    await app.deviceHeartbeat()
                }
                try? await Task.sleep(nanoseconds: 20_000_000_000)
            }
        }
    }

    private func parseDevices(_ list: [[String: Any]]) -> [RemoteDevice] {
        list.compactMap { item in
            guard let id = item["id"] as? String else { return nil }
            var playing: RemotePlaying?
            if let p = item["playing"] as? [String: Any] {
                playing = RemotePlaying(
                    name: p["name"] as? String ?? "",
                    episode: p["episode"] as? String ?? "",
                    position: (p["position"] as? NSNumber)?.int64Value ?? 0
                )
            }
            return RemoteDevice(
                id: id,
                name: item["name"] as? String ?? "",
                type: item["type"] as? String ?? "",
                lastSeen: (item["lastSeen"] as? NSNumber)?.int64Value ?? 0,
                playing: playing
            )
        }
    }

    /// 2 秒一次心跳：上报在线状态、刷新设备列表，并领取发给本机的播放指令
    func deviceHeartbeat() async {
        guard !syncToken.isEmpty else { return }
        var body: [String: Any] = ["id": deviceID, "name": deviceName, "type": "mac"]
        if let playing = currentPlayingSnapshot() { body["playing"] = playing }
        do {
            let data = try await postJSON(url: syncBaseURL + "/device/heartbeat", body: body, token: syncToken)
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
            if let devices = json["devices"] as? [[String: Any]] {
                remoteDevices = parseDevices(devices).filter { $0.id != deviceID }
            }
            if let commands = json["commands"] as? [[String: Any]] {
                for command in commands {
                    await executeRemote(command)
                }
            }
        } catch {
            // 心跳失败不改变界面状态，等下一轮
        }
    }

    /// 详情页“在其它设备上播放”弹窗打开时主动刷新一次
    func refreshRemoteDevices() async {
        guard !syncToken.isEmpty else {
            remoteDevices = []
            remoteStatus = "请先在设置中登录账号"
            return
        }
        do {
            var req = URLRequest(url: URL(string: syncBaseURL + "/devices")!)
            req.timeoutInterval = 8
            req.setValue("Bearer \(syncToken)", forHTTPHeaderField: "Authorization")
            let (data, _) = try await URLSession.shared.data(for: req)
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let devices = json["devices"] as? [[String: Any]] else {
                remoteStatus = "获取在线设备失败"
                return
            }
            remoteDevices = parseDevices(devices).filter { $0.id != deviceID }
            remoteStatus = ""
        } catch {
            remoteDevices = []
            remoteStatus = "网络错误：\(error.localizedDescription)"
        }
    }

    /// 封面卡片直接投屏：有剧集就立即弹设备列表，没有则先补拉详情
    func prepareCast(_ video: CmsVideo, record: WatchRecord? = nil) {
        guard !syncToken.isEmpty else {
            toast("请先在设置中登录账号后再投屏")
            return
        }
        if video.siteKey == DoubanCatalog.siteKey {
            prepareDoubanCast(video, record: record)
            return
        }
        let flag = record?.flag ?? ""
        let index = record?.episodeIndex ?? 0
        let position = record?.position ?? 0
        if let group = castGroup(in: video, flag: flag) {
            openCast(video, group: group, index: index, position: position)
            return
        }
        guard !castPreparing else { return }
        castPreparing = true
        toast("正在准备投屏…")
        Task { @MainActor in
            defer { castPreparing = false }
            guard let site = sites.first(where: { $0.key == video.siteKey }) ?? activeSite else {
                toast("未找到可用源，暂时不能投屏")
                return
            }
            guard let detail = try? await VodAPI.detail(site, vodId: video.vodId),
                  let group = castGroup(in: detail, flag: flag) else {
                toast("获取播放地址失败，暂时不能投屏")
                return
            }
            openCast(detail, group: group, index: index, position: position)
        }
    }

    private func castGroup(in video: CmsVideo, flag: String) -> PlayGroup? {
        if !flag.isEmpty, let g = video.playGroups.first(where: { $0.flag == flag }) { return g }
        return video.playGroups.first
    }

    private func openCast(_ video: CmsVideo, group: PlayGroup,
                          index: Int, position: Double) {
        guard !group.episodes.isEmpty else { return }
        castTarget = CastTarget(vod: video,
                                flag: group.flag,
                                episodes: group.episodes,
                                index: min(max(index, 0), group.episodes.count - 1),
                                position: position)
        Task { await refreshRemoteDevices() }
    }

    /// 把当前影片/线路/集/进度发送到目标设备
    func sendToDevice(_ device: RemoteDevice, vod: CmsVideo, flag: String,
                      episodes: [CmsEpisode], index: Int, position: Double) async -> Bool {
        guard !syncToken.isEmpty else {
            toast("请先在设置中登录账号")
            return false
        }
        guard !episodes.isEmpty else {
            toast("没有可发送的剧集")
            return false
        }
        let safeIndex = min(max(index, 0), episodes.count - 1)
        let payload: [String: Any] = [
            "name": vod.name,
            "pic": vod.pic,
            "siteKey": vod.siteKey,
            "siteName": vod.siteName,
            "vodId": vod.vodId,
            "flag": flag,
            "episodeRemarks": episodes[safeIndex].name,
            "episodeIndex": safeIndex,
            "position": Int64(max(0, position * 1000)),
        ]
        do {
            let data = try await postJSON(url: syncBaseURL + "/play",
                                          body: ["target": device.id, "payload": payload],
                                          token: syncToken)
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ok = json["ok"] as? Bool, ok else {
                let err = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
                toast(err ?? "发送失败")
                return false
            }
            toast("已发送到 \(device.name.isEmpty ? "设备" : device.name)")
            return true
        } catch {
            toast("发送失败：\(error.localizedDescription)")
            return false
        }
    }

    /// 接收其它端发来的播放指令：构造影片与观看记录，复用 quickPlay 的跨源同名匹配
    private func executeRemote(_ command: [String: Any]) async {
        guard let id = command["id"] as? String,
              let payload = command["payload"] as? [String: Any] else { return }
        var vod = CmsVideo()
        vod.name = payload["name"] as? String ?? ""
        vod.pic = payload["pic"] as? String ?? ""
        vod.siteKey = payload["siteKey"] as? String ?? ""
        vod.siteName = payload["siteName"] as? String ?? ""
        vod.vodId = payload["vodId"] as? String ?? ""
        guard !vod.name.isEmpty || !vod.vodId.isEmpty else {
            _ = try? await postJSON(url: syncBaseURL + "/play/ack", body: ["id": id], token: syncToken)
            return
        }
        let flag = payload["flag"] as? String ?? ""
        let episodeName = payload["episodeRemarks"] as? String ?? ""
        let episodeIndex = (payload["episodeIndex"] as? NSNumber)?.intValue ?? 0
        let ms = (payload["position"] as? NSNumber)?.doubleValue ?? 0
        let record = WatchRecord(vod: vod, flag: flag, episodeIndex: episodeIndex,
                                 episodeName: episodeName, position: max(0, ms / 1000))
        PlayerLog.write("remote.play \(vod.name) \(episodeName)")
        toast("已接收来自其它设备的播放")
        quickPlay(vod, record: record)
        _ = try? await postJSON(url: syncBaseURL + "/play/ack", body: ["id": id], token: syncToken)
    }

    struct SyncRecord: Codable {
        var id: String
        var name: String
        var pic: String
        var siteKey: String
        var siteName: String
        var vodId: String
        var flag: String
        var episodeIndex: Int
        /// 集名（如"第11集"）：跨端/跨源匹配同一集的关键字段
        var episodeRemarks: String = ""
        /// 服务端 int64 毫秒，mac 本地用秒，上传/下载时换算
        var position: Int64
        var updatedAt: Int64
        /// 删除墓碑（只有 id/deleted/updatedAt 会被编码）
        var deleted: Bool? = nil
        /// 收藏记录标记：favorite；播放记录不带该字段
        var kind: String? = nil
    }

    func syncRegister(username: String, password: String) async -> Bool {
        syncLoading = true
        syncStatus = "注册中…"
        defer { syncLoading = false }
        do {
            let body: [String: String] = ["username": username, "password": password]
            let data = try await postJSON(url: syncBaseURL + "/register", body: body)
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ok = json["ok"] as? Bool, ok,
                  let token = json["token"] as? String else {
                let err = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
                handleServiceDisabled(err)
                syncStatus = err ?? "注册失败"
                return false
            }
            syncUsername = username
            syncToken = token
            syncEnabled = true
            applyUserStats(json)
            syncStatus = "已注册，正在自动同步"
            saveSyncPrefs()
            startSyncLoop()
            startDeviceLoop()
            Task { _ = await self.syncUpload() }
            return true
        } catch {
            syncStatus = "网络错误: \(error.localizedDescription)（\((error as NSError).code)）"
            return false
        }
    }

    func syncLogin(username: String, password: String) async -> Bool {
        syncLoading = true
        syncStatus = "登录中…"
        defer { syncLoading = false }
        do {
            let body: [String: String] = ["username": username, "password": password]
            let data = try await postJSON(url: syncBaseURL + "/login", body: body)
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ok = json["ok"] as? Bool, ok,
                  let token = json["token"] as? String else {
                let err = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
                handleServiceDisabled(err)
                syncStatus = err ?? "登录失败"
                return false
            }
            syncUsername = username
            syncToken = token
            syncEnabled = true
            applyUserStats(json)
            syncStatus = "已登录，正在自动同步"
            saveSyncPrefs()
            startSyncLoop()
            startDeviceLoop()
            Task { _ = await self.syncUpload() }
            return true
        } catch {
            syncStatus = "网络错误: \(error.localizedDescription)（\((error as NSError).code)）"
            return false
        }
    }

    /// 窗口置顶：持久化偏好并立即应用到所有窗口
    func setAlwaysOnTop(_ on: Bool) {
        alwaysOnTop = on
        UserDefaults.standard.set(on, forKey: "alwaysOnTop")
        DispatchQueue.main.async {
            for w in NSApplication.shared.windows {
                w.level = on ? .floating : .normal
            }
        }
    }

    func syncLogout() {
        if !syncToken.isEmpty {
            let token = syncToken
            let id = deviceID
            Task { try? await self.postJSON(url: self.syncBaseURL + "/device/leave",
                                            body: ["id": id], token: token) }
        }
        // 退出账号时清空本机播放记录与收藏，其它设置保留
        history = []
        favorites = []
        favoriteTimes = [:]
        saveFavoriteTimes()
        UserDefaults.standard.removeObject(forKey: "favoriteData")
        saveLocalLibrary()
        syncUsername = ""
        syncToken = ""
        syncEnabled = false
        syncStatus = ""
        userNo = 0
        remoteDevices = []
        remoteStatus = ""
        saveSyncPrefs()
    }

    /// 从注册/登录响应里取用户量与注册序号（值没变就不发布，避免无谓重绘）
    private func applyUserStats(_ json: [String: Any]) {
        if let c = Self.intValue(json["userCount"]), c != userCount { userCount = c }
        if let n = Self.intValue(json["userNo"]), n != userNo { userNo = n }
    }

    private static func intValue(_ v: Any?) -> Int? {
        if let i = v as? Int { return i }
        if let d = v as? Double { return Int(d) }
        if let s = v as? String { return Int(s) }
        return nil
    }

    /// 每 20 秒刷新一次注册用户总数（播放中不刷新，避免打断播放页）
    func startStatsLoop() {
        guard !statsLoopRunning else { return }
        statsLoopRunning = true
        Task { [weak self] in
            while !Task.isCancelled {
                guard let app = self else { return }
                if app.syncEnabled && app.player == nil {
                    await app.syncFetchStats()
                }
                try? await Task.sleep(nanoseconds: 20_000_000_000)
            }
        }
    }

    /// 刷新当前注册用户量（设置页展示用，不需要登录）
    func syncFetchStats() async {
        guard let url = URL(string: syncBaseURL + "/stats") else { return }
        var req = URLRequest(url: url)
        req.timeoutInterval = 8
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              (resp as? HTTPURLResponse)?.statusCode == 200,
              let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return }
        applyUserStats(json)
        saveSyncPrefs()
    }

    func syncUpload() async -> Bool {
        guard syncEnabled, !syncToken.isEmpty else { return false }
        guard player == nil else {
            syncPendingAfterPlay = true
            return false
        }
        PlayerLog.write("sync.upload begin count=\(history.count)")
        syncStatus = "同步中…"
        PlayerLog.write("sync.upload status set")
        do {
            var records = history.map { r in
                SyncRecord(
                    id: "\(r.vod.siteKey)|\(r.vod.vodId)",
                    name: r.vod.name,
                    pic: r.vod.pic,
                    siteKey: r.vod.siteKey,
                    siteName: r.vod.siteName,
                    vodId: r.vod.vodId,
                    flag: r.flag,
                    episodeIndex: r.episodeIndex,
                    episodeRemarks: r.episodeName,
                    // 服务端 position 是 int64 毫秒，本地是 Double 秒，必须转成整数，否则服务端 JSON 解码失败
                    position: Int64((r.position * 1000).rounded()),
                    updatedAt: Int64(r.updated.timeIntervalSince1970 * 1000)
                )
            }
            // 收藏与播放记录共用同一通道：id 前缀 fav| + kind=favorite，读取端据此分流
            records += favorites.map { f in
                let key = favoriteKey(f)
                return SyncRecord(
                    id: key,
                    name: f.name,
                    pic: f.pic,
                    siteKey: f.siteKey,
                    siteName: f.siteName,
                    vodId: f.vodId,
                    flag: "",
                    episodeIndex: 0,
                    episodeRemarks: "",
                    position: 0,
                    updatedAt: favoriteTime(key),
                    kind: "favorite"
                )
            }
            PlayerLog.write("sync.upload mapped \(records.count)")
            // 注意：records 是 Codable 结构体，不能塞进 JSONSerialization（会抛 ObjC 异常直接闪退），
            // 必须用 JSONEncoder 编码成 Data 再发送。
            let payload = try JSONEncoder().encode(["records": records])
            let data = try await postJSON(url: syncBaseURL + "/sync", data: payload, token: syncToken)
            PlayerLog.write("sync.upload got data \(data.count)")
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ok = json["ok"] as? Bool, ok else {
                let err = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
                handleServiceDisabled(err)
                syncStatus = err ?? "上传失败"
                return false
            }
            syncStatus = "已自动上传 \(records.count) 条"
            PlayerLog.write("sync.upload ok \(records.count)")
            return true
        } catch {
            syncStatus = "上传失败: \(error.localizedDescription)"
            PlayerLog.write("sync.upload fail \(error.localizedDescription)")
            return false
        }
    }

    func syncDownload(silent: Bool = false) async -> Bool {
        guard syncEnabled, !syncToken.isEmpty else { return false }
        // 播放中不下载合并：合并会替换 history，播放页下方页面整棵重建
        guard player == nil else { return false }
        PlayerLog.write("sync.download begin silent=\(silent)")
        if !silent { syncStatus = "同步中…" }
        do {
            let req = NSMutableURLRequest(url: URL(string: syncBaseURL + "/sync")!)
            req.httpMethod = "GET"
            req.setValue("Bearer \(syncToken)", forHTTPHeaderField: "Authorization")
            let (data, _) = try await URLSession.shared.data(for: req as URLRequest)
            guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ok = json["ok"] as? Bool, ok,
                  let records = json["records"] as? [[String: Any]] else {
                let err = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
                handleServiceDisabled(err)
                syncStatus = err ?? "下载失败"
                return false
            }
            var downloaded: [WatchRecord] = []
            var deletedIds = Set<String>()
            var remoteFavorites: [(key: String, vod: CmsVideo, ts: Int64)] = []
            var deletedFavoriteTimes: [String: Int64] = [:]
            for r in records {
                let rid = r["id"] as? String ?? ""
                // 收藏记录与播放记录分流，绝不能进入 history
                if (r["kind"] as? String) == "favorite" || rid.hasPrefix("fav|") {
                    let ts = Int64((r["updatedAt"] as? NSNumber)?.doubleValue ?? 0)
                    if (r["deleted"] as? Bool) == true {
                        if !rid.isEmpty { deletedFavoriteTimes[rid] = max(deletedFavoriteTimes[rid] ?? 0, ts) }
                        continue
                    }
                    guard let name = r["name"] as? String, !name.isEmpty else { continue }
                    var f = CmsVideo()
                    f.name = name
                    f.pic = r["pic"] as? String ?? ""
                    f.siteKey = r["siteKey"] as? String ?? ""
                    f.siteName = r["siteName"] as? String ?? ""
                    f.vodId = r["vodId"] as? String ?? ""
                    remoteFavorites.append((rid, f, ts))
                    continue
                }
                // 云端删除墓碑：直接删本地对应记录，避免已删记录又被同步回来
                if (r["deleted"] as? Bool) == true {
                    if let id = r["id"] as? String, id.contains("|") { deletedIds.insert(id) }
                    continue
                }
                guard let name = r["name"] as? String,
                      let siteKey = r["siteKey"] as? String,
                      let vodId = r["vodId"] as? String else { continue }
                var vod = CmsVideo()
                vod.name = name
                vod.pic = r["pic"] as? String ?? ""
                vod.siteKey = siteKey
                vod.siteName = r["siteName"] as? String ?? ""
                vod.vodId = vodId
                var record = WatchRecord(vod: vod,
                                         flag: r["flag"] as? String ?? "",
                                         episodeIndex: r["episodeIndex"] as? Int ?? 0,
                                         episodeName: r["episodeRemarks"] as? String ?? "",
                                         position: ((r["position"] as? NSNumber)?.doubleValue ?? 0) / 1000)
                record.updated = Date(timeIntervalSince1970: (r["updatedAt"] as? Double ?? 0) / 1000)
                downloaded.append(record)
            }
            // 合并：按 站点+影片ID 匹配（跨端统一，不依赖各端本地 key 格式）
            var merged = 0
            if !deletedIds.isEmpty {
                let before = history.count
                history.removeAll { deletedIds.contains("\($0.vod.siteKey)|\($0.vod.vodId)") }
                merged += before - history.count
            }
            for remote in downloaded {
                if let idx = history.firstIndex(where: {
                    $0.vod.siteKey == remote.vod.siteKey && $0.vod.vodId == remote.vod.vodId
                }) {
                    if remote.updated > history[idx].updated {
                        if !remote.flag.isEmpty { history[idx].flag = remote.flag }
                        // 服务端未保存 episodeIndex，返回 0 时不要覆盖本地集数
                        if remote.episodeIndex > 0 { history[idx].episodeIndex = remote.episodeIndex }
                        if !remote.episodeName.isEmpty { history[idx].episodeName = remote.episodeName }
                        history[idx].position = remote.position
                        history[idx].updated = remote.updated
                        merged += 1
                    }
                } else {
                    history.append(remote)
                    merged += 1
                }
            }
            // 收藏合并：墓碑按片名 key 删除（本地更新过的不删），云端新增/更新按时间合并
            var favMerged = 0
            for (key, ts) in deletedFavoriteTimes {
                guard let idx = favorites.firstIndex(where: { favoriteKey($0) == key }) else { continue }
                if (favoriteTimes[key] ?? 0) > ts { continue }
                favorites.remove(at: idx)
                favoriteTimes.removeValue(forKey: key)
                favMerged += 1
            }
            for remote in remoteFavorites {
                let key = remote.key.isEmpty ? favoriteKey(remote.vod) : remote.key
                if let idx = favorites.firstIndex(where: { favoriteKey($0) == key }) {
                    guard remote.ts > (favoriteTimes[key] ?? 0) else { continue }
                    if !remote.vod.pic.isEmpty { favorites[idx].pic = remote.vod.pic }
                    if !remote.vod.siteName.isEmpty { favorites[idx].siteName = remote.vod.siteName }
                    favoriteTimes[key] = remote.ts
                    favMerged += 1
                } else {
                    favorites.append(remote.vod)
                    favoriteTimes[key] = remote.ts > 0 ? remote.ts : Int64(Date().timeIntervalSince1970 * 1000)
                    favMerged += 1
                }
            }
            if favMerged > 0 {
                favorites.sort { (favoriteTimes[favoriteKey($0)] ?? 0) > (favoriteTimes[favoriteKey($1)] ?? 0) }
                saveFavoriteTimes()
                merged += favMerged
            }
            if merged > 0 {
                PlayerLog.write("sync.download merged=\(merged)")
                history.sort { $0.updated > $1.updated }
                if history.count > 1000 { history = Array(history.prefix(1000)) }
                saveLocalLibrary()
                syncStatus = "已同步 \(merged) 条记录"
            } else if !silent {
                syncStatus = "记录已是最新"
            }
            return true
        } catch {
            if !silent { syncStatus = "网络错误: \(error.localizedDescription)（\((error as NSError).code)）" }
            return false
        }
    }

    // MARK: 自动同步

    /// 播放记录变化后延迟自动上传（合并短时间内的多次变化）
    func scheduleAutoSync() {
        guard syncEnabled, !syncToken.isEmpty else { return }
        // 播放中完全不碰网络同步：同步会改 history / syncStatus，导致播放页上方整套视图反复重建，
        // 这版 macOS 上 SwiftUI 一边重建视图一边做命中测试就会崩（未登录不会崩正是因为没有这条链路）。
        // 播放结束后再补一次上传。
        guard player == nil else {
            syncPendingAfterPlay = true
            return
        }
        PlayerLog.write("sync.schedule")
        syncDebounceTask?.cancel()
        syncDebounceTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 4_000_000_000)
            guard !Task.isCancelled else { return }
            PlayerLog.write("sync.schedule fire")
            _ = await self?.syncUpload()
            PlayerLog.write("sync.schedule fired")
        }
    }

    /// 启动自动拉取循环：登录后立即拉一次，之后每 60 秒拉一次
    func startSyncLoop() {
        guard !syncLoopRunning else {
            Task { _ = await syncDownload(silent: true) }
            return
        }
        syncLoopRunning = true
        Task { [weak self] in
            while !Task.isCancelled {
                guard let app = self else { return }
                // 播放中跳过拉取：合并记录会让播放页下方的页面整棵重建
                if app.player == nil {
                    _ = await app.syncDownload(silent: true)
                }
                try? await Task.sleep(nanoseconds: 60_000_000_000)
            }
        }
    }

    private func saveSyncPrefs() {
        let d = UserDefaults.standard
        d.set(syncUsername, forKey: "syncUsername")
        d.set(syncToken, forKey: "syncToken")
        d.set(userCount, forKey: "userCount")
        d.set(userNo, forKey: "userNo")
        d.set(appDisabled, forKey: "appDisabled")
    }

    /// 检查服务端关停开关（启动、定时、收到 service_disabled 时调用）
    func checkAppEnabled() {
        guard let url = URL(string: syncBaseURL + "/health") else { return }
        Task {
            do {
                var req = URLRequest(url: url)
                req.timeoutInterval = 8
                let (data, _) = try await URLSession.shared.data(for: req)
                guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let enabled = json["app_enabled"] as? Bool else { return }
                await MainActor.run { self.setAppDisabled(!enabled) }
            } catch {
                // 网络不通时不处理，保持现有状态
            }
        }
    }

    /// 每 30 秒巡检一次服务端开关：被关停立即锁定界面，恢复后自动解锁
    func startDisabledWatchdog() {
        guard !disabledWatchdogRunning else { return }
        disabledWatchdogRunning = true
        Task { [weak self] in
            while !Task.isCancelled {
                guard let app = self else { return }
                app.checkAppEnabled()
                try? await Task.sleep(nanoseconds: 30_000_000_000)
            }
        }
    }

    /// 从错误响应中检测是否为服务端关停，是则锁定 App
    private func handleServiceDisabled(_ error: String?) {
        if error == "service_disabled" {
            setAppDisabled(true)
        }
    }

    private func setAppDisabled(_ disabled: Bool) {
        guard appDisabled != disabled else { return }
        appDisabled = disabled
        saveSyncPrefs()
        if disabled { stopPlayback() }
    }

    private func postJSON(url: String, body: [String: Any], token: String? = nil) async throws -> Data {
        try await postJSON(url: url, data: try JSONSerialization.data(withJSONObject: body), token: token)
    }

    private func postJSON(url: String, data: Data, token: String? = nil) async throws -> Data {
        var req = URLRequest(url: URL(string: url)!)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let token = token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        req.httpBody = data
        let (data, resp) = try await URLSession.shared.data(for: req)
        guard let http = resp as? HTTPURLResponse else { return data }
        if http.statusCode != 200 {
            // 服务端关停时返回 403 + service_disabled：解析出来立即锁定，而不是只报 HTTP 403
            if let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let err = json["error"] as? String {
                handleServiceDisabled(err)
                throw NSError(domain: "Sync", code: http.statusCode, userInfo: [NSLocalizedDescriptionKey: err])
            }
            throw NSError(domain: "Sync", code: http.statusCode, userInfo: [NSLocalizedDescriptionKey: "HTTP \(http.statusCode)"])
        }
        return data
    }

    // MARK: 提示

    func toast(_ text: String) {
        toast = text
        let current = text
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 2_200_000_000)
            if self.toast == current { self.toast = nil }
        }
    }
}
