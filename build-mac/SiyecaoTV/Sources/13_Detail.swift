import SwiftUI

struct DetailView: View {
    @EnvironmentObject private var app: AppState

    let initial: CmsVideo
    let sources: [CmsVideo]

    @State private var vod: CmsVideo
    @State private var loading = true
    @State private var error: String?
    @State private var selectedGroup: String = ""
    @State private var selectedLineID: String = ""
    @State private var sourceIndex = 0
    @State private var showRemoteSheet = false

    private let pad: CGFloat = 34
    private let epColumns = [GridItem(.adaptive(minimum: 78, maximum: 110), spacing: 10)]

    init(initial: CmsVideo, sources: [CmsVideo]) {
        self.initial = initial
        // 搜索聚合可能把同名但不同形态（电影 / 剧集）的条目放在一起，这里先按同一部影片过滤
        let list = sources.isEmpty ? [initial] : sources
        let sameFilm = list.filter {
            ($0.siteKey == initial.siteKey && $0.vodId == initial.vodId)
                || (Aggregator.sameTitle($0.name, initial.name) && Aggregator.compatible($0, reference: initial))
        }
        self.sources = sameFilm.isEmpty ? [initial] : sameFilm
        _vod = State(initialValue: initial)
    }

    private var groups: [PlayGroup] { vod.playGroups }
    private var pool: [AggregateLine] { app.aggregateLines }
    private var activeLine: AggregateLine? {
        pool.first { $0.id == selectedLineID } ?? pool.first
    }
    private var currentGroup: PlayGroup? {
        if let line = activeLine {
            return PlayGroup(flag: line.show, episodes: line.episodes)
        }
        return groups.first { $0.flag == selectedGroup } ?? groups.first
    }

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            VStack(spacing: 0) {
                topBar

                if loading {
                    LoadingBlock(text: "正在获取播放地址…")
                } else if let error = error, groups.isEmpty && pool.isEmpty {
                    EmptyState(icon: "exclamationmark.triangle", title: "无法获取详情", message: error)
                } else {
                    ScrollView(.vertical, showsIndicators: false) {
                        VStack(alignment: .leading, spacing: 24) {
                            infoBlock
                            if sources.count > 1 && pool.isEmpty { sourceBlock }
                            if !groups.isEmpty || !pool.isEmpty { episodeBlock }
                        }
                        .padding(.horizontal, pad)
                        .padding(.bottom, 40)
                    }
                }
            }
        }
        .task(id: initial.id) {
            await loadDetail()
        }
        .sheet(isPresented: $showRemoteSheet) {
            remoteSheet
        }
    }

    private var topBar: some View {
        HStack(spacing: 12) {
            Button {
                app.closeDetail()
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: "chevron.left")
                    Text("返回")
                }
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(Theme.textDim)
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(Theme.card, in: Capsule())
            }
            .buttonStyle(.plain)

            Text(initial.name)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Theme.text)
                .lineLimit(1)

            Spacer()

            Button {
                app.toggleFavorite(vod)
            } label: {
                Image(systemName: app.isFavorite(vod) ? "heart.fill" : "heart")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(app.isFavorite(vod) ? Theme.gold : Theme.textDim)
                    .padding(9)
                    .background(Theme.card, in: Circle())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, pad)
        .padding(.top, 30)
        .padding(.bottom, 16)
    }

    private var infoBlock: some View {
        HStack(alignment: .top, spacing: 26) {
            RemoteImage(url: vod.pic, width: 232, height: 330, corner: 16)
                .frame(width: 232, height: 330)
                .shadow(color: .black.opacity(0.5), radius: 18, y: 8)

            VStack(alignment: .leading, spacing: 14) {
                Text(vod.name)
                    .font(.system(size: 30, weight: .heavy))
                    .foregroundStyle(Theme.text)
                    .lineLimit(2)

                HStack(spacing: 8) {
                    if !vod.year.isEmpty { TagText(vod.year) }
                    if !vod.area.isEmpty { TagText(vod.area) }
                    if !vod.typeName.isEmpty { TagText(vod.typeName) }
                    if !vod.vodScore.isEmpty { TagText("评分 \(vod.vodScore)", color: Theme.gold) }
                    if !vod.siteName.isEmpty { TagText(vod.siteName) }
                }

                if !vod.remarks.isEmpty {
                    Text(vod.remarks)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.accent)
                }

                if !vod.plainContent.isEmpty {
                    ScrollView(.vertical, showsIndicators: true) {
                        Text(vod.plainContent)
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.textDim)
                            .lineSpacing(4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(maxHeight: 132)
                }

                HStack(spacing: 10) {
                    Button {
                        play(index: 0)
                    } label: {
                        Label("播放", systemImage: "play.fill")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(.black)
                            .padding(.horizontal, 26)
                            .padding(.vertical, 11)
                            .background(Theme.accent, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(groups.isEmpty && pool.isEmpty)

                    if let resume = resumeInfo {
                        Button {
                            play(index: resume.0)
                        } label: {
                            Text("继续观看 \(resume.1.name)")
                                .font(.system(size: 13, weight: .medium))
                                .foregroundStyle(Theme.text)
                                .padding(.horizontal, 20)
                                .padding(.vertical, 11)
                                .background(Theme.card, in: Capsule())
                        }
                        .buttonStyle(.plain)
                    }

                    Button {
                        Task { await app.refreshRemoteDevices() }
                        showRemoteSheet = true
                    } label: {
                        Label("在其它设备播放", systemImage: "airplayvideo")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(Theme.text)
                            .padding(.horizontal, 18)
                            .padding(.vertical, 11)
                            .background(Theme.card, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(groups.isEmpty && pool.isEmpty)

                    Spacer()
                }
                .padding(.top, 2)
            }
            Spacer(minLength: 0)
        }
    }

    private var resumeInfo: (Int, CmsEpisode)? {
        guard let rec = app.history.first(where: { $0.vod.id == vod.id }),
              let group = currentGroup else { return nil }
        // 优先按集名（跨端同步下来最靠谱）匹配当前线路的集列表
        let idx = app.resolveEpisodeIndex(episodes: group.episodes, record: rec)
        guard idx < group.episodes.count else { return nil }
        return (idx, group.episodes[idx])
    }

    private var sourceBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(text: "换源", trailing: "\(sources.count) 个可用源")
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(Array(sources.enumerated()), id: \.element.id) { idx, s in
                        Chip(text: s.siteName.isEmpty ? "源 \(idx + 1)" : s.siteName,
                             selected: idx == sourceIndex) {
                            sourceIndex = idx
                            Task { await loadDetail() }
                        }
                    }
                }
            }
        }
    }

    private var episodeBlock: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: activeLine == nil ? "选集" : "线路 · \(pool.count) 条",
                             trailing: currentGroup.map { "\($0.episodes.count) 集" })
                Spacer()
                if app.aggregateLoading {
                    HStack(spacing: 6) {
                        Spinner(size: 10)
                        Text("正在聚合全部源线路…")
                            .font(.system(size: 10.5))
                            .foregroundStyle(Theme.textFaint)
                    }
                } else if !pool.isEmpty {
                    Text("\(poolSourceCount) 个源")
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textFaint)
                }
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    if pool.isEmpty {
                        ForEach(groups) { g in
                            Chip(text: g.flag, selected: (currentGroup?.flag ?? "") == g.flag) {
                                selectedGroup = g.flag
                            }
                        }
                    } else {
                        ForEach(pool) { line in
                            Chip(text: line.show, selected: activeLine?.id == line.id) {
                                selectedLineID = line.id
                            }
                        }
                    }
                }
                .padding(.vertical, 2)
            }

            if let group = currentGroup {
                LazyVGrid(columns: epColumns, alignment: .leading, spacing: 10) {
                    ForEach(Array(group.episodes.enumerated()), id: \.element.id) { idx, ep in
                        EpisodeButton(name: ep.name,
                                      watched: watchedIndex(flag: group.flag) == idx) {
                            play(index: idx)
                        }
                    }
                }
            }
        }
        .padding(.top, 4)
    }

    private var poolSourceCount: Int {
        Set(pool.map { $0.sourceKey }).count
    }

    private func watchedIndex(flag: String) -> Int? {
        app.history.first(where: { $0.vod.id == vod.id && $0.flag == flag })?.episodeIndex
    }

    private var remoteSheet: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Text("在其它设备播放")
                    .font(.system(size: 18, weight: .bold))
                    .foregroundStyle(Theme.text)
                Spacer()
                Button("完成") { showRemoteSheet = false }
                    .buttonStyle(.plain)
                    .foregroundStyle(Theme.accent)
            }

            Text("\(vod.name) · \(currentGroup?.episodes.count ?? 0) 集")
                .font(.system(size: 12))
                .foregroundStyle(Theme.textDim)

            if app.remoteDevices.isEmpty {
                VStack(spacing: 10) {
                    Image(systemName: "airplayvideo")
                        .font(.system(size: 24))
                        .foregroundStyle(Theme.textFaint)
                    Text(app.remoteStatus.isEmpty
                         ? "没有其它在线设备。请确认其它端已登录同一账号并保持开启。"
                         : app.remoteStatus)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textDim)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView(.vertical, showsIndicators: false) {
                    VStack(spacing: 10) {
                        ForEach(app.remoteDevices) { device in
                            Button { send(to: device) } label: {
                                remoteDeviceRow(device)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
        }
        .padding(24)
        .frame(width: 460, height: 380)
        .background(Theme.bg)
    }

    private func remoteDeviceRow(_ device: RemoteDevice) -> some View {
        HStack(spacing: 12) {
            Text(deviceTypeLabel(device.type))
                .font(.system(size: 11, weight: .bold))
                .foregroundStyle(Theme.accent)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(Theme.accent.opacity(0.14), in: Capsule())

            VStack(alignment: .leading, spacing: 3) {
                Text(device.name.isEmpty ? "未命名设备" : device.name)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.text)
                Text(playingText(device))
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.textDim)
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
            Image(systemName: "paperplane.fill")
                .font(.system(size: 11))
                .foregroundStyle(Theme.textFaint)
        }
        .padding(12)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 12))
        .contentShape(RoundedRectangle(cornerRadius: 12))
    }

    private func deviceTypeLabel(_ type: String) -> String {
        switch type {
        case "mac": return "Mac"
        case "tv": return "TV"
        case "phone": return "手机"
        case "win": return "Windows"
        default: return type.isEmpty ? "设备" : type
        }
    }

    private func playingText(_ device: RemoteDevice) -> String {
        guard let playing = device.playing, !playing.name.isEmpty else { return "空闲" }
        return "正在播放：" + playing.name + (playing.episode.isEmpty ? "" : " · " + playing.episode)
    }

    private func send(to device: RemoteDevice) {
        guard let group = currentGroup, !group.episodes.isEmpty else { return }
        let index = min(resumeInfo?.0 ?? 0, group.episodes.count - 1)
        let position = app.history.first(where: { $0.vod.id == vod.id })?.position ?? 0
        let flag = activeLine?.flag ?? group.flag
        Task {
            if await app.sendToDevice(device, vod: vod, flag: flag,
                                      episodes: group.episodes, index: index, position: position) {
                showRemoteSheet = false
            }
        }
    }

    private func play(index: Int) {
        if let line = activeLine {
            app.play(line: line, index: index)
            return
        }
        guard let group = currentGroup, index < group.episodes.count else { return }
        app.play(vod: vod, flag: group.flag, episodes: group.episodes, index: index)
    }

    private func loadDetail() async {
        loading = true
        error = nil
        let ordered = Array(sources.dropFirst(sourceIndex)) + Array(sources.prefix(sourceIndex))
        for candidate in ordered {
            guard let site = app.site(forKey: candidate.siteKey) else { continue }
            do {
                var detail = try await VodAPI.detail(site, vodId: candidate.vodId)
                // 同名电影/剧集不是同一部作品：宁可换源失败也不能播成另一部
                guard Aggregator.sameTitle(detail.name, initial.name),
                      Aggregator.compatible(detail, reference: initial) else { continue }
                if detail.pic.isEmpty { detail.pic = candidate.pic }
                if detail.content.isEmpty { detail.content = candidate.content }
                if detail.siteKey.isEmpty { detail.siteKey = candidate.siteKey }
                if detail.siteName.isEmpty { detail.siteName = candidate.siteName }
                vod = detail
                if selectedGroup.isEmpty || !detail.playGroups.contains(where: { $0.flag == selectedGroup }) {
                    selectedGroup = detail.playGroups.first?.flag ?? ""
                }
                loading = false
                return
            } catch {
                continue
            }
        }

        if !initial.playUrl.isEmpty {
            vod = initial
            selectedGroup = vod.playGroups.first?.flag ?? ""
            loading = false
            return
        }
        loading = false
        error = "该源暂时无法解析播放地址，可尝试换源"
    }
}

struct TagText: View {
    var text: String
    var color: Color = Theme.textDim

    init(_ text: String, color: Color = Theme.textDim) {
        self.text = text
        self.color = color
    }

    var body: some View {
        Text(text)
            .font(.system(size: 11.5, weight: .medium))
            .foregroundStyle(color)
            .padding(.horizontal, 9)
            .padding(.vertical, 4)
            .background(Theme.card, in: Capsule())
            .overlay(Capsule().stroke(Theme.stroke, lineWidth: 1))
    }
}

struct EpisodeButton: View {
    var name: String
    var watched: Bool
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        Button(action: action) {
            Text(name)
                .font(.system(size: 12, weight: watched ? .semibold : .regular))
                .foregroundStyle(watched ? Theme.accent : Theme.text.opacity(0.82))
                .lineLimit(1)
                .frame(maxWidth: .infinity)
                .frame(height: 34)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(watched ? Theme.accentDim : Theme.card)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .stroke(watched ? Theme.accent.opacity(0.6) : Theme.stroke, lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }
}
