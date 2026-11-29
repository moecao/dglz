import SwiftUI

struct LiveView: View {
    @EnvironmentObject private var app: AppState

    @State private var groups: [LiveGroup] = []
    @State private var selectedGroup: String = ""
    @State private var loading = false
    @State private var error: String?
    @State private var filter = ""
    @State private var loadToken = 0

    private let pad: CGFloat = 34
    private let columns = [GridItem(.adaptive(minimum: 142, maximum: 200), spacing: 12)]

    private var currentGroup: LiveGroup? {
        groups.first { $0.id == selectedGroup } ?? groups.first
    }

    private var channels: [LiveChannel] {
        let list = currentGroup?.items ?? []
        guard !filter.isEmpty else { return list }
        return list.filter { $0.title.localizedCaseInsensitiveContains(filter) }
    }

    var body: some View {
        ScrollView(.vertical, showsIndicators: false) {
            VStack(alignment: .leading, spacing: 0) {
                AppTopBar()
                header

                if loading && groups.isEmpty {
                    LoadingBlock(text: "正在加载直播源…")
                } else if groups.isEmpty {
                    EmptyState(icon: "tv.slash", title: "暂无直播源", message: error ?? "请稍后重试")
                } else {
                    HStack(alignment: .top, spacing: 18) {
                        groupList
                        channelPanel
                    }
                    .padding(.horizontal, pad)
                    .padding(.bottom, 24)
                }
            }
        }
        .task { await load() }
    }

    private var header: some View {
        HStack {
            VStack(alignment: .leading, spacing: 5) {
                Text("电视直播")
                    .font(.system(size: 27, weight: .heavy))
                    .foregroundStyle(Theme.text)
                Text("\(groups.count) 个分组 · \(groups.reduce(0) { $0 + $1.items.count }) 个频道")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textDim)
            }
            Spacer()
            if loading { Spinner(size: 14) }
            Button {
                Task { await load(force: true) }
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.textDim)
                    .padding(9)
                    .background(Theme.card, in: Circle())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, pad)
        .padding(.top, 18)
        .padding(.bottom, 16)
    }

    private var groupList: some View {
        VStack(alignment: .leading, spacing: 4) {
                ForEach(groups) { g in
                    Button {
                        selectedGroup = g.id
                    } label: {
                        HStack {
                            Text(g.title)
                                .font(.system(size: 12.5, weight: (currentGroup?.id == g.id) ? .semibold : .regular))
                                .foregroundStyle((currentGroup?.id == g.id) ? Theme.accent : Theme.textDim)
                                .lineLimit(1)
                            Spacer()
                            Text("\(g.items.count)")
                                .font(.system(size: 10))
                                .foregroundStyle(Theme.textFaint)
                        }
                        .padding(.horizontal, 11)
                        .frame(height: 34)
                        .background(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .fill((currentGroup?.id == g.id) ? Theme.accentDim : .clear)
                        )
                    }
                    .buttonStyle(.plain)
                }
        }
        .padding(8)
        .frame(width: 172)
        .glassPanel(corner: 12)
    }

    private var channelPanel: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.textFaint)
                TextField("筛选频道", text: $filter)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.text)
            }
            .padding(.horizontal, 12)
            .frame(height: 36)
            .glassPanel(corner: 9)

            LazyVGrid(columns: columns, alignment: .leading, spacing: 12) {
                ForEach(channels) { ch in
                    ChannelCard(channel: ch) {
                        play(channel: ch)
                    }
                }
            }
            .padding(.bottom, 20)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func play(channel: LiveChannel) {
        let links = channel.links.filter { $0.hasPrefix("http") }
        guard !links.isEmpty else {
            app.toast("该频道暂无可用地址")
            return
        }
        let eps = links.enumerated().map { CmsEpisode(name: "线路\($0.offset + 1)", url: $0.element) }
        app.playLive(title: channel.title,
                     subTitle: currentGroup?.title ?? "直播",
                     episodes: eps,
                     index: 0)
    }

    private func load(force: Bool = false) async {
        if loading { return }
        if !force && !groups.isEmpty { return }
        loadToken += 1
        let token = loadToken
        loading = true
        error = nil

        if app.config == nil { await app.ensureConfig() }

        var list: [LiveGroup] = []
        if let cfg = app.config {
            list = cfg.liveList.filter { !$0.items.isEmpty }
        }

        if list.isEmpty {
            for url in app.liveMirrors {
                if let text = try? await HTTP.text(url, timeout: 15),
                   text.contains("#EXTM3U") || text.contains("#genre#") {
                    list = LiveParser.parse(text)
                    if !list.isEmpty {
                        try? text.data(using: .utf8)?.write(to: cacheLiveURL(), options: .atomic)
                        break
                    }
                }
            }
            if list.isEmpty, let text = try? String(contentsOf: cacheLiveURL(), encoding: .utf8) {
                list = LiveParser.parse(text)
            }
        }

        if token != loadToken { return }
        if list.isEmpty {
            error = "直播源加载失败，请检查网络后重试"
        } else {
            groups = list
            if currentGroup == nil { selectedGroup = list.first?.id ?? "" }
            if !filter.isEmpty { filter = "" }
        }
        loading = false
    }

    private func cacheLiveURL() -> URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appendingPathComponent("SiyecaoTV/live.txt")
    }
}

struct ChannelCard: View {
    var channel: LiveChannel
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                ZStack {
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .fill(hover ? Theme.accent.opacity(0.2) : Theme.card)
                    Image(systemName: "tv")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(hover ? Theme.accent : Theme.textFaint)
                }
                .frame(width: 30, height: 30)

                VStack(alignment: .leading, spacing: 2) {
                    Text(channel.title)
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                    Text("\(channel.links.count) 条线路")
                        .font(.system(size: 10))
                        .foregroundStyle(Theme.textFaint)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 9)
            .frame(height: 46)
            .background(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(hover ? Theme.cardHover : Theme.card.opacity(0.68))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .stroke(Theme.stroke, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }
}

enum LiveParser {
    static func parse(_ text: String) -> [LiveGroup] {
        if text.contains("#EXTM3U") { return parseM3U(text) }
        return parseGenre(text)
    }

    private static func parseGenre(_ text: String) -> [LiveGroup] {
        var order: [String] = []
        var map: [String: [LiveChannel]] = [:]
        var current = "默认分组"

        for raw in text.components(separatedBy: .newlines) {
            let line = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if line.isEmpty || line.hasPrefix("//") { continue }
            if line.contains("#genre#") {
                current = line.components(separatedBy: ",").first?.trimmingCharacters(in: .whitespaces) ?? "其他"
                if order.contains(current) == false { order.append(current) }
                continue
            }
            let parts = line.components(separatedBy: ",")
            guard parts.count >= 2 else { continue }
            let name = parts[0].trimmingCharacters(in: .whitespaces)
            let url = parts[1...].joined(separator: ",").trimmingCharacters(in: .whitespaces)
            guard url.hasPrefix("http"), !name.isEmpty else { continue }
            append(name: name, url: url, group: current, order: &order, map: &map)
        }
        return groups(order: order, map: map)
    }

    private static func parseM3U(_ text: String) -> [LiveGroup] {
        var order: [String] = []
        var map: [String: [LiveChannel]] = [:]
        var name = ""
        var group = "默认分组"

        for raw in text.components(separatedBy: .newlines) {
            let line = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if line.hasPrefix("#EXTINF") {
                let title = line.components(separatedBy: ",").last?.trimmingCharacters(in: .whitespaces) ?? "频道"
                name = title
                if let r = line.range(of: "group-title=\"") {
                    let rest = line[r.upperBound...]
                    if let end = rest.firstIndex(of: "\"") {
                        group = String(rest[..<end])
                    }
                }
            } else if line.hasPrefix("http") {
                if name.isEmpty { name = "频道" }
                append(name: name, url: line, group: group, order: &order, map: &map)
                name = ""
            }
        }
        return groups(order: order, map: map)
    }

    private static func append(name: String, url: String, group: String,
                               order: inout [String], map: inout [String: [LiveChannel]]) {
        if order.contains(group) == false { order.append(group) }
        var list = map[group] ?? []
        if let idx = list.firstIndex(where: { $0.title == name }) {
            var ch = list[idx]
            var urls = ch.urls ?? []
            if !urls.contains(url) { urls.append(url) }
            ch.urls = urls
            list[idx] = ch
        } else {
            list.append(LiveChannel(name: name, urls: [url]))
        }
        map[group] = list
    }

    private static func groups(order: [String], map: [String: [LiveChannel]]) -> [LiveGroup] {
        order.compactMap { g in
            guard let chs = map[g], !chs.isEmpty else { return nil }
            return LiveGroup(group: g, name: nil, channels: chs)
        }
    }
}
