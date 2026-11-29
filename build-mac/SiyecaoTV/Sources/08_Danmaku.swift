import Foundation
import SwiftUI

struct DanmakuComment: Identifiable, Hashable {
    var id: String
    var time: Double
    var text: String
    var color: Color
    var lane: Int
}

enum DanmakuService {
    private static let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"
    private static let cookie = "buvid3=\(UUID().uuidString)infoc; b_nut=\(Int(Date().timeIntervalSince1970))"

    private static let noisePattern = "预告|pv|花絮|解说|剪辑|混剪|片段|彩蛋|测评|吐槽|reaction|录播|搬运|主题曲|片头|片尾|抢先看|幕后|直播"

    private static var headers: [String: String] {
        ["User-Agent": ua, "Referer": "https://search.bilibili.com/", "Cookie": cookie]
    }

    static func fetch(title: String, episode: String) async -> [DanmakuComment] {
        guard !title.isEmpty else { return [] }
        let ep = parseEpisode(episode)
        // 1) UGC 视频搜索（关键词带集数，命中后按分P定位同一集）
        if let bvid = await searchBvid(keyword: searchKeyword(title, ep), title: title, episode: episode),
           let cid = await fetchCid(bvid: bvid, episode: ep) {
            let items = await fetchXML(cid: cid)
            if !items.isEmpty { return items }
        }
        // 2) 番剧/影视正片库：电视剧、动漫命中率更高
        if let cid = await bangumiCid(title: title, episode: ep) {
            return await fetchXML(cid: cid)
        }
        return []
    }

    private static func searchKeyword(_ title: String, _ ep: Int) -> String {
        // 各站集名格式不统一（第01集 / 01 / EP01），统一成 B 站更常见的「第N集」
        ep > 0 ? "\(title) 第\(ep)集" : title
    }

    // MARK: 搜索

    private static func searchBvid(keyword: String, title: String, episode: String) async -> String? {
        let encoded = keyword.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? keyword
        let url = "https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword=\(encoded)"
        guard let data = try? await HTTP.data(url, headers: headers, timeout: 10),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let code = obj["code"] as? Int, code == 0,
              let dataDict = obj["data"] as? [String: Any],
              let result = dataDict["result"] as? [[String: Any]] else {
            return nil
        }

        let target = Aggregator.normalize(title)
        let targetEp = parseEpisode(episode)
        var candidates: [(bvid: String, score: Int, title: String)] = []

        for item in result {
            guard let bvid = item["bvid"] as? String else { continue }
            let rawTitle = stripHtml(VodAPI.anyString(item["title"]))
            let norm = Aggregator.normalize(rawTitle)
            if norm.isEmpty { continue }
            if norm.range(of: noisePattern, options: [.regularExpression, .caseInsensitive]) != nil { continue }

            var score = 0
            if norm == target { score += 60 }
            else if norm.contains(target) || target.contains(norm) { score += 35 }
            else if Aggregator.nameMatches(rawTitle, title) { score += 20 }
            else { continue }

            let ep = extractEpisode(norm)
            if targetEp > 0 && ep > 0 && ep != targetEp { continue }
            if targetEp > 0 && ep == targetEp { score += 15 }
            candidates.append((bvid, score, norm))
        }

        candidates.sort { $0.score > $1.score }
        return candidates.first?.bvid
    }

    /// 按集号从分P列表里取 cid；单P视频只有在标题已写明本集时才采用，避免放错集的弹幕
    private static func fetchCid(bvid: String, episode: Int) async -> String? {
        let url = "https://api.bilibili.com/x/player/pagelist?bvid=\(bvid)"
        guard let data = try? await HTTP.data(url, headers: headers, timeout: 10),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = obj["data"] as? [[String: Any]],
              !list.isEmpty else {
            return nil
        }
        if list.count == 1 {
            guard episode <= 1 else { return nil }
            return cidString(list[0]["cid"])
        }
        if episode > 0 {
            for page in list {
                let part = VodAPI.anyString(page["part"])
                if parseEpisode(part) == episode { return cidString(page["cid"]) }
            }
            if episode <= list.count { return cidString(list[episode - 1]["cid"]) }
        }
        return cidString(list[0]["cid"])
    }

    private static func cidString(_ value: Any?) -> String? {
        if let n = value as? NSNumber { return n.stringValue }
        if let s = value as? String { return s }
        return nil
    }

    /// 番剧/影视正片：先搜 media_bangumi 找季度，再从季度信息里按集号取 cid
    private static func bangumiCid(title: String, episode: Int) async -> String? {
        let encoded = title.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? title
        let url = "https://api.bilibili.com/x/web-interface/search/type?search_type=media_bangumi&keyword=\(encoded)"
        guard let data = try? await HTTP.data(url, headers: headers, timeout: 10),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let dataDict = obj["data"] as? [String: Any],
              let result = dataDict["result"] as? [[String: Any]] else {
            return nil
        }
        let target = Aggregator.normalize(title)
        var seasonId: String?
        for item in result {
            let name = Aggregator.normalize(stripHtml(VodAPI.anyString(item["title"])))
            guard !name.isEmpty else { continue }
            if name == target || Aggregator.nameMatches(name, title) {
                let sid = VodAPI.anyString(item["season_id"])
                if !sid.isEmpty { seasonId = sid; break }
            }
        }
        guard let season = seasonId, !season.isEmpty else { return nil }
        let seasonUrl = "https://api.bilibili.com/pgc/view/web/season?season_id=\(season)"
        guard let seasonData = try? await HTTP.data(seasonUrl, headers: headers, timeout: 10),
              let seasonObj = try? JSONSerialization.jsonObject(with: seasonData) as? [String: Any],
              let seasonResult = seasonObj["result"] as? [String: Any],
              let episodes = seasonResult["episodes"] as? [[String: Any]],
              !episodes.isEmpty else {
            return nil
        }
        if episode > 0 {
            for item in episodes {
                let label = VodAPI.anyString(item["title"]) + VodAPI.anyString(item["long_title"])
                if parseEpisode(label) == episode { return cidString(item["cid"]) }
            }
            if episode <= episodes.count { return cidString(episodes[episode - 1]["cid"]) }
        }
        return cidString(episodes[0]["cid"])
    }

    // MARK: 弹幕 XML

    private static func fetchXML(cid: String) async -> [DanmakuComment] {
        let url = "https://api.bilibili.com/x/v1/dm/list.so?oid=\(cid)"
        guard let data = try? await HTTP.data(url, headers: headers, timeout: 12) else { return [] }
        let parser = DanmakuParser()
        let xml = XMLParser(data: data)
        xml.delegate = parser
        xml.parse()

        var comments = parser.items
        comments.sort { $0.time < $1.time }
        return comments.enumerated().map { idx, c in
            var item = c
            item.lane = idx % 14
            return item
        }
    }

    // MARK: 工具

    private static func stripHtml(_ s: String) -> String {
        s.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
            .replacingOccurrences(of: "&amp;", with: "&")
    }

    private static func parseEpisode(_ text: String) -> Int {
        if let m = text.range(of: "[0-9]+", options: .regularExpression),
           let n = Int(text[m]) {
            return n
        }
        let map: [Character: Int] = ["一": 1, "二": 2, "三": 3, "四": 4, "五": 5,
                                     "六": 6, "七": 7, "八": 8, "九": 9, "十": 10]
        if let c = text.first(where: { map[$0] != nil }) { return map[c] ?? 0 }
        return 0
    }

    private static func extractEpisode(_ norm: String) -> Int {
        if let r = norm.range(of: "第([0-9]+|[一二三四五六七八九十]+)[集话期季]", options: .regularExpression) {
            return parseEpisode(String(norm[r]))
        }
        if let r = norm.range(of: "[0-9]{1,3}$", options: .regularExpression) {
            return parseEpisode(String(norm[r]))
        }
        return 0
    }
}

private final class DanmakuParser: NSObject, XMLParserDelegate {
    var items: [DanmakuComment] = []
    private var currentText = ""
    private var currentP: String?
    private var inD = false

    func parser(_ parser: XMLParser, didStartElement elementName: String,
                namespaceURI: String?, qualifiedName qName: String?,
                attributes attributeDict: [String: String] = [:]) {
        if elementName == "d" {
            inD = true
            currentText = ""
            currentP = attributeDict["p"]
        }
    }

    func parser(_ parser: XMLParser, foundCharacters string: String) {
        if inD { currentText += string }
    }

    func parser(_ parser: XMLParser, didEndElement elementName: String,
                namespaceURI: String?, qualifiedName qName: String?) {
        guard elementName == "d", inD else { return }
        inD = false
        defer { currentP = nil; currentText = "" }
        guard let p = currentP else { return }
        let parts = p.components(separatedBy: ",")
        guard parts.count >= 4, let t = Double(parts[0]) else { return }
        let text = currentText.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty { return }
        var colorValue: Int = 0xFFFFFF
        if let c = Int(parts[3]) { colorValue = c }
        let color: Color
        if colorValue == 0xFFFFFF {
            color = .white
        } else {
            let r = Double((colorValue >> 16) & 0xFF) / 255
            let g = Double((colorValue >> 8) & 0xFF) / 255
            let b = Double(colorValue & 0xFF) / 255
            color = Color(red: r, green: g, blue: b)
        }
        items.append(DanmakuComment(id: p + text, time: t, text: text, color: color, lane: 0))
    }
}

struct DanmakuOverlay: View {
    var comments: [DanmakuComment]
    var time: Double
    var playing: Bool
    var fontSize: CGFloat
    var opacity: Double

    @State private var baseTime: Double = 0
    @State private var baseDate = Date()
    @State private var width: CGFloat = 0

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: !playing)) { ctx in
            Canvas { context, size in
                let now = currentTime(ctx.date)
                let laneHeight = fontSize + 9
                let lanes = max(1, Int((size.height * 0.72) / laneHeight))
                let duration = 9.0

                for c in comments {
                    let elapsed = now - c.time
                    guard elapsed >= 0, elapsed <= duration else { continue }
                    let textWidth = CGFloat(c.text.count) * fontSize * 0.95
                    let progress = elapsed / duration
                    let x = size.width + 12 - CGFloat(progress) * (size.width + textWidth + 24)
                    let lane = c.lane % lanes
                    let y = 14 + CGFloat(lane) * laneHeight + fontSize
                    let text = Text(c.text)
                        .font(.system(size: fontSize, weight: .semibold))
                        .foregroundColor(c.color)
                    context.draw(text, at: CGPoint(x: x, y: y), anchor: .leading)
                }
            }
        }
        .opacity(opacity)
        .allowsHitTesting(false)
        .onChange(of: time) { _, newValue in
            baseTime = newValue
            baseDate = Date()
        }
        .onAppear { baseTime = time; baseDate = Date() }
    }

    private func currentTime(_ date: Date) -> Double {
        guard playing else { return baseTime }
        return baseTime + date.timeIntervalSince(baseDate)
    }
}
