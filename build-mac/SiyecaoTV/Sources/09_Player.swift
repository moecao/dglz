import SwiftUI
import AVKit
import AVFoundation
import WebKit
import AppKit
import VideoToolbox

// MARK: - 调试日志（排查崩溃用，写 ~/Library/Logs/SiyecaoTV.log，超过 400KB 自动换新）

enum PlayerLog {
    static let enabled: Bool = ProcessInfo.processInfo.environment["SIYECAO_LOG"] != "0"
    private static let path = NSHomeDirectory() + "/Library/Logs/SiyecaoTV.log"
    private static let queue = DispatchQueue(label: "siyecao.playerlog")

    static func write(_ text: String) {
        guard enabled else { return }
        let line = "\(String(format: "%.3f", Date().timeIntervalSince1970)) \(text)\n"
        queue.async {
            let fm = FileManager.default
            if let size = (try? fm.attributesOfItem(atPath: path))?[.size] as? Int, size > 400_000 {
                try? fm.removeItem(atPath: path)
            }
            if !fm.fileExists(atPath: path) {
                fm.createFile(atPath: path, contents: nil)
            }
            guard let h = FileHandle(forWritingAtPath: path) else { return }
            h.seekToEndOfFile()
            if let d = line.data(using: .utf8) { h.write(d) }
            try? h.close()
        }
    }
}

// MARK: - 播放引擎

@MainActor
final class PlayerEngine: ObservableObject {
    enum Status: Equatable {
        case idle
        case loading(String)
        case ready
        case failed(String)
    }

    @Published var status: Status = .idle
    @Published var time: Double = 0
    @Published var duration: Double = 0
    @Published var isPlaying = false

    let player = AVPlayer()
    let frames = VideoFramePump()

    var onProgress: ((Double) -> Void)?
    var onEnded: (() -> Void)?
    /// 播放中持续缓冲超过阈值（视为卡顿）时回调，用于自动切换更快线路
    var onStall: (() -> Void)?
    /// 缓冲开始/结束回调，用于统计 10 秒内反复缓冲与 90 秒累计卡顿
    var onBufferState: ((Bool) -> Void)?

    private var timeObserver: Any?
    private var statusObservation: NSKeyValueObservation?
    private var endObserver: NSObjectProtocol?
    private var lastPush = Date.distantPast
    private var currentURL: String = ""
    private var bufferingSince: Date?
    private var stallFired = false
    private var lastWaiting = false
    private var loadToken = 0

    init() {
        player.actionAtItemEnd = .pause
        timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 4), queue: .main) { [weak self] t in
            Task { @MainActor in self?.tick(t) }
        }
        endObserver = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime,
                                                            object: nil, queue: .main) { [weak self] note in
            Task { @MainActor in
                guard let self = self,
                      let item = note.object as? AVPlayerItem,
                      item === self.player.currentItem else { return }
                self.isPlaying = false
                self.onEnded?()
            }
        }
    }

    func load(url: String, resume: Double = 0) {
        PlayerLog.write("engine.load \(url.prefix(120)) resume=\(resume)")
        guard let u = URL(string: url) else {
            status = .failed("播放地址无效")
            return
        }
        currentURL = url
        status = .loading("正在缓冲…")
        time = 0
        duration = 0
        bufferingSince = nil
        stallFired = false
        lastWaiting = false
        loadToken += 1
        let token = loadToken
        statusObservation?.invalidate()
        statusObservation = nil

        let item = AVPlayerItem(url: u)
        item.preferredForwardBufferDuration = 3
        statusObservation = item.observe(\.status, options: [.new, .initial]) { [weak self] item, _ in
            Task { @MainActor in
                guard let self = self, item === self.player.currentItem else { return }
                switch item.status {
                case .readyToPlay:
                    self.status = .ready
                    let secs = item.duration.seconds
                    if secs.isFinite && secs > 0 { self.duration = secs }
                case .failed:
                    let msg = item.error?.localizedDescription ?? "播放失败"
                    self.status = .failed(msg)
                default:
                    break
                }
            }
        }
        player.replaceCurrentItem(with: item)
        frames.attach(item: item)
        player.play()
        isPlaying = true
        if resume > 5 {
            player.seek(to: CMTime(seconds: resume, preferredTimescale: 600))
        }

        // 连接卡死兜底：6 秒仍未进入可播放状态判失败，切换下一线路
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 6_000_000_000)
            guard let self = self, self.loadToken == token else { return }
            if case .loading = self.status {
                self.status = .failed("连接超时")
            }
        }

        // 黑屏兜底：已进入可播放但没有视频轨/画面尺寸为 0，或时长与进度都停在 0，
        // 属于纯音频或空流线路，直接判失败并交给自动切线路，避免「有弹幕没画面」。
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 7_000_000_000)
            guard let self = self, self.loadToken == token else { return }
            switch self.status {
            case .ready, .loading:
                let item = self.player.currentItem
                let tracks = item?.tracks ?? []
                let hasVideo = tracks.contains { $0.assetTrack?.mediaType == .video }
                let hasPicture = (item?.presentationSize.width ?? 0) > 0 && (item?.presentationSize.height ?? 0) > 0
                let frozen = self.duration <= 0 && self.time < 0.2
                if !hasVideo || !hasPicture || frozen {
                    PlayerLog.write("engine.picture-missing video=\(hasVideo) size=\((item?.presentationSize.width ?? 0))x\((item?.presentationSize.height ?? 0))")
                    self.player.pause()
                    self.isPlaying = false
                    self.status = .failed("该线路没有画面")
                }
            default:
                break
            }
        }
    }

    func togglePlay() {
        if isPlaying {
            player.pause()
            isPlaying = false
        } else {
            player.play()
            isPlaying = true
        }
    }

    func seek(to seconds: Double) {
        guard seconds.isFinite, seconds >= 0 else { return }
        let target = CMTime(seconds: seconds, preferredTimescale: 600)
        player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
    }

    func stop() {
        PlayerLog.write("engine.stop enter status=\(status) time=\(time)")
        onProgress = nil
        onEnded = nil
        onStall = nil
        onBufferState = nil
        player.pause()
        statusObservation?.invalidate()
        statusObservation = nil
        frames.detach()
        PlayerLog.write("engine.stop detach done")
        player.replaceCurrentItem(with: nil)
        if let t = timeObserver {
            player.removeTimeObserver(t)
            timeObserver = nil
        }
        if let e = endObserver {
            NotificationCenter.default.removeObserver(e)
            endObserver = nil
        }
        PlayerLog.write("engine.stop done")
    }

    private func tick(_ t: CMTime) {
        let secs = t.seconds
        guard secs.isFinite else { return }
        time = secs
        if let item = player.currentItem {
            let d = item.duration.seconds
            if d.isFinite && d > 0 { duration = d }
        }
        isPlaying = player.timeControlStatus == .playing || player.rate > 0
        if Date().timeIntervalSince(lastPush) > 8 {
            lastPush = Date()
            onProgress?(time)
        }

        // 卡顿检测：播放中的缓冲持续超过 3 秒视为线路卡死；起播阶段放宽到 8 秒，
        // 避免慢线路刚起播就被切走（起播失败另有超时与黑屏兜底）。
        let waiting = player.timeControlStatus == .waitingToPlayAtSpecifiedRate
        if waiting != lastWaiting {
            lastWaiting = waiting
            onBufferState?(waiting)
        }
        if waiting {
            if bufferingSince == nil { bufferingSince = Date() }
            let threshold: TimeInterval = time > 0.5 ? 3.0 : 8.0
            if !stallFired, let since = bufferingSince,
               Date().timeIntervalSince(since) >= threshold {
                stallFired = true
                onStall?()
            }
        } else {
            bufferingSince = nil
            stallFired = false
        }
    }
}

// MARK: - 解析兜底

enum ParseResolver {
    /// 解析结果缓存：同一条地址切回线路/重试时直接命中，不再重复等待解析
    private static var cache: [String: (url: String, name: String, at: Date)] = [:]
    /// 各解析接口的实测延迟与成功率，用于把快的接口排到前面
    private static var stats: [String: (cost: Double, ok: Int, fail: Int)] = [:]

    static func playable(_ url: String) -> Bool {
        let lower = url.lowercased()
        let path = lower.components(separatedBy: "?").first ?? lower
        let media = [".m3u8", ".mp4", ".mov", ".m4v", ".mpd", ".ts"]
        return media.contains { path.contains($0) } || lower.contains("m3u8")
    }

    static func cached(_ raw: String) -> (url: String, name: String)? {
        guard let hit = cache[raw], Date().timeIntervalSince(hit.at) < 600 else { return nil }
        return (hit.url, hit.name)
    }

    private static func rank(_ entry: ParseEntry) -> Double {
        guard let api = entry.apiUrl, let s = stats[api] else { return 2.0 }
        let total = Double(s.ok + s.fail)
        let successRate = total == 0 ? 0.5 : Double(s.ok) / total
        return s.cost - successRate * 1.5
    }

    static func resolve(_ raw: String, parses: [ParseEntry]) async -> (url: String, name: String)? {
        if let hit = cached(raw) { return hit }
        let enabled = parses.filter { $0.enabled }
        guard !enabled.isEmpty else { return nil }

        var allowed = CharacterSet.urlQueryAllowed
        allowed.remove(charactersIn: "&?=+#%")
        let encoded = raw.addingPercentEncoding(withAllowedCharacters: allowed) ?? raw
        let ordered = enabled.sorted { rank($0) < rank($1) }

        return await withTaskGroup(of: (String, String)?.self) { group in
            var pending = ordered
            var workers = 0
            let maxWorkers = 4
            while workers < maxWorkers && !pending.isEmpty {
                let p = pending.removeFirst()
                workers += 1
                group.addTask { await tryParse(p, encoded: encoded) }
            }
            var result: (String, String)?
            for await r in group {
                if result == nil, let r = r {
                    result = r
                    group.cancelAll()
                }
                if !pending.isEmpty {
                    let p = pending.removeFirst()
                    group.addTask { await tryParse(p, encoded: encoded) }
                }
            }
            if let r = result { cache[raw] = (r.0, r.1, Date()) }
            return result
        }
    }

    private static func tryParse(_ p: ParseEntry, encoded: String) async -> (String, String)? {
        guard let api = p.apiUrl, !api.isEmpty else { return nil }
        let target = api.contains("{url}")
            ? api.replacingOccurrences(of: "{url}", with: encoded)
            : api + encoded
        let started = Date()
        let text = try? await HTTP.text(target, timeout: 6)
        let cost = Date().timeIntervalSince(started)
        defer {
            let old = stats[api] ?? (cost, 0, 0)
            let ok = text != nil ? 1 : 0
            stats[api] = ((old.cost * 3 + cost) / 4, old.ok + ok, old.fail + (1 - ok))
        }
        guard let text else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if playable(trimmed), trimmed.hasPrefix("http") {
            return (trimmed, p.displayName)
        }
        guard let data = trimmed.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) else { return nil }
        if let dict = obj as? [String: Any] {
            var candidates: [String] = []
            for key in ["url", "play_url", "video", "m3u8"] {
                candidates.append(VodAPI.anyString(dict[key]))
            }
            if let d = dict["data"] as? [String: Any] {
                for key in ["url", "play_url", "video", "m3u8"] {
                    candidates.append(VodAPI.anyString(d[key]))
                }
            }
            if let d = dict["data"] as? String { candidates.append(d) }
            for c in candidates where c.hasPrefix("http") && playable(c) {
                return (c, p.displayName)
            }
        }
        if let arr = obj as? [[String: Any]] {
            for item in arr {
                let c = VodAPI.anyString(item["url"])
                if c.hasPrefix("http") && playable(c) { return (c, p.displayName) }
            }
        }
        return nil
    }
}

// MARK: - 播放器界面

struct PlayerScreen: View {
    @EnvironmentObject private var app: AppState
    @StateObject private var engine = PlayerEngine()
    let request: PlayRequest

    @State private var webURL: URL?
    @State private var loadingText = "正在打开…"
    @State private var showEpisodes = false
    @State private var comments: [DanmakuComment] = []
    @State private var danmakuLoading = false
    @State private var danmakuOn = false
    @State private var parseName = ""
    @State private var lineFailed: Set<String> = []
    @State private var lineFailedAt: [String: Date] = [:]
    @State private var switching = false
    @State private var exhausted = false
    @State private var retryScheduled = false
    @State private var aggregateWaitScheduled = false
    @State private var autoSwitchCount = 0
    @State private var scrubbing = false
    @State private var scrubValue: Double = 0

    // 卡顿自动换线路（与 6.1.3 各端一致）
    @State private var stallEpisodes: [(start: Date, end: Date)] = []
    @State private var bufferStartedAt: Date?
    @State private var playbackReady = false
    @State private var sessionReadyAt: Date?
    @State private var lastSeekAt: Date?
    @State private var lastStutterSwitchAt = Date.distantPast
    @State private var stutterSwitchCount = 0
    @State private var stutterGaveUp = false
    /// 刚卡顿过的线路，短时间内部再切回去，避免线路来回横跳
    @State private var stutteredLines: [String: Date] = [:]
    /// 当前影片标识：同一部片换线路时保留抖动计数，换片才重置
    @State private var stutterFilmKey = ""

    // 控制条自动隐藏：鼠标最后一次活动时间 + 4 秒后隐藏
    @State private var mouseLastSeen = Date()
    @State private var controlsVisible = true

    // 空格键暂停/播放：用 NSEvent 本地监视器全局捕获，比 keyboardShortcut 更可靠
    @State private var keyMonitor: Any?

    var body: some View {
        ZStack {
            videoLayer
            contentOverlay
            controlBars
            // 全屏透明覆盖层：始终在 hitTesting 链上，但通过 MouseTrackingView.hitTest
            // 让顶部/底部控制条区域穿透（底下 Button 能点），只拦截视频画面区域
            PlayerGestureLayer(
                onMouseMoved: { mouseLastSeen = Date() },
                onSingleClick: { engine.togglePlay(); mouseLastSeen = Date() },
                onDoubleClick: { NSApp.keyWindow?.toggleFullScreen(nil); mouseLastSeen = Date() }
            )
            .allowsHitTesting(true)
        }
        .onExitCommand {
            app.stopPlayback()
        }
        .onAppear {
            if let m = keyMonitor { NSEvent.removeMonitor(m) }
            keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
                // 空格键 keyCode == 49，忽略按键重复，避免长按反复触发
                if event.keyCode == 49 && !event.isARepeat {
                    engine.togglePlay()
                    return nil
                }
                return event
            }
        }
        .task(id: request.id) {
            await startPlayback()
        }
        .task {
            await runMouseTick()
        }
        .onChange(of: engine.status) { _, newStatus in
            if case .failed(let msg) = newStatus {
                attemptNextLine(reason: msg)
            }
        }
        .onChange(of: app.aggregateLines) { _, _ in
            var isFailed = false
            if case .failed = engine.status { isFailed = true }
            let pool = currentPool()
            if exhausted && webURL == nil && isFailed && !pool.isEmpty {
                exhausted = false
                attemptNextLine(reason: "重新尝试线路")
            }
        }
        .onChange(of: engine.time) { _, t in
            if t > 10, autoSwitchCount > 0 { autoSwitchCount = 0 }
            // 已经真正出画面：记录本线路首帧保护期起点，起播阶段不参与抖动换线
            if t > 0.5, !playbackReady {
                playbackReady = true
                sessionReadyAt = Date()
            }
        }
        .onChange(of: engine.isPlaying) { _, _ in
            mouseLastSeen = Date()
        }
        .onChange(of: scrubbing) { _, _ in
            mouseLastSeen = Date()
        }
        .onChange(of: showEpisodes) { _, opened in
            mouseLastSeen = Date()
        }
        .onDisappear {
            if let m = keyMonitor {
                NSEvent.removeMonitor(m)
                keyMonitor = nil
            }
            PlayerLog.write("player onDisappear")
            engine.stop()
        }
    }

    @ViewBuilder
    private var videoLayer: some View {
        Color.black.ignoresSafeArea()
        VideoCanvas(pump: engine.frames)
            .ignoresSafeArea()
        if app.danmakuEnabled && danmakuOn && !comments.isEmpty {
            DanmakuOverlay(comments: comments,
                           time: engine.time,
                           playing: engine.isPlaying,
                           fontSize: CGFloat(app.danmakuSize),
                           opacity: app.danmakuOpacity)
                .ignoresSafeArea()
        }
    }

    @ViewBuilder
    private var contentOverlay: some View {
        switch engine.status {
        case .loading(let text):
            VStack(spacing: 14) {
                Spinner(size: 26)
                Text(text)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.textDim)
                if danmakuLoading {
                    Text("正在匹配弹幕…")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.textFaint)
                }
            }
            .padding(30)
            .background(.black.opacity(webURL == nil ? 0.35 : 0.0), in: RoundedRectangle(cornerRadius: 16))
        case .failed(let msg):
            // 已有画面仍在播放时（旧线路还在跑或正在自动切线路）不弹失败框，避免打断观看
            if engine.isPlaying {
                EmptyView()
            } else {
                failureCard(msg)
            }
        case .idle:
            // 播放页已出现但还没开始 load（例如正在逐个尝试解析接口），
            // 这里必须给提示，否则长时间黑屏会让人以为卡死
            VStack(spacing: 14) {
                Spinner(size: 26)
                Text(loadingText)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.textDim)
            }
            .padding(30)
            .background(.black.opacity(webURL == nil ? 0.35 : 0.0), in: RoundedRectangle(cornerRadius: 16))
        case .ready:
            EmptyView()
        }
    }

    @ViewBuilder
    private func failureCard(_ msg: String) -> some View {
        VStack(spacing: 16) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 34))
                .foregroundStyle(Theme.gold)
            Text("播放失败")
                .font(.system(size: 17, weight: .bold))
                .foregroundStyle(.white)
            Text(msg)
                .font(.system(size: 12))
                .foregroundStyle(Theme.textDim)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 420)
            HStack(spacing: 10) {
                Button("网页播放") {
                    tryWebPlayback()
                }
                .buttonStyle(.borderedProminent)
                .tint(Theme.accent)
                Button("关闭") { app.stopPlayback() }
                    .buttonStyle(.bordered)
            }
        }
        .padding(34)
        .background(.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 18))
    }

    private func currentPool() -> [AggregateLine] {
        // 直播不走影片聚合池
        guard request.siteKey != "live" else { return request.pool }
        if !app.aggregateLines.isEmpty, Aggregator.nameMatches(app.aggregateName, request.title) {
            // 只保留与当前影片同一部的线路，避免同名电影/剧集混进来
            return app.aggregateLines.filter { app.lineMatchesCurrentFilm($0) }
        }
        return request.pool.filter { app.lineMatchesCurrentFilm($0) }
    }

    private var lineLabel: String {
        if request.siteKey == "live" {
            return request.index < request.episodes.count ? request.episodes[request.index].name : ""
        }
        return currentPool().first(where: { $0.id == request.lineID })?.show ?? request.flag
    }

    private var topBar: some View {
        VStack {
            HStack(spacing: 14) {
                Button {
                    PlayerLog.write("back tapped")
                    DispatchQueue.main.async {
                        app.stopPlayback()
                        PlayerLog.write("back stopPlayback returned")
                    }
                } label: {
                    Image(systemName: "chevron.left")
                        .font(.system(size: 14, weight: .bold))
                        .foregroundStyle(.white)
                        .padding(9)
                        .background(.black.opacity(0.45), in: Circle())
                }
                .buttonStyle(.plain)

                VStack(alignment: .leading, spacing: 2) {
                    Text(request.title)
                        .font(.system(size: 16, weight: .bold))
                        .foregroundStyle(.white)
                    Text(request.subTitle + (lineLabel.isEmpty ? "" : " · \(lineLabel)") + (parseName.isEmpty ? "" : " · \(parseName)"))
                        .font(.system(size: 11))
                        .foregroundStyle(.white.opacity(0.6))
                }

                Spacer()

                if danmakuLoading {
                    Spinner(size: 14)
                }

                if !request.episodes.isEmpty && request.episodes.count > 1 {
                    IconButton(system: "list.bullet.rectangle", active: showEpisodes) {
                        showEpisodes.toggle()
                    }
                }

                IconButton(system: danmakuOn ? "text.bubble.fill" : "text.bubble", active: danmakuOn) {
                    danmakuOn.toggle()
                    if danmakuOn && comments.isEmpty { loadDanmaku() }
                }

                IconButton(system: engine.isPlaying ? "pause.fill" : "play.fill", active: false) {
                    engine.togglePlay()
                }
                .buttonStyle(.plain)

                // 播放中一键置顶/取消置顶
                IconButton(system: app.alwaysOnTop ? "pin.fill" : "pin", active: app.alwaysOnTop) {
                    app.setAlwaysOnTop(!app.alwaysOnTop)
                }
                .help(app.alwaysOnTop ? "取消窗口置顶" : "窗口始终显示在最前")

                IconButton(system: "arrow.up.left.and.arrow.down.right", active: false) {
                    NSApp.keyWindow?.toggleFullScreen(nil)
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)
            .background(
                LinearGradient(colors: [.black.opacity(0.75), .clear],
                               startPoint: .top, endPoint: .bottom)
            )

            Spacer()
        }
        .allowsHitTesting(true)
    }

    private var controlBars: some View {
        Group {
            topBar
                .onHover { _ in mouseLastSeen = Date() }
            bottomBar
                .onHover { _ in mouseLastSeen = Date() }
        }
        .opacity(controlsVisible ? 1 : 0)
        .animation(.easeInOut(duration: 0.25), value: controlsVisible)
    }

    private var bottomBar: some View {
        VStack {
            Spacer()
            if webURL == nil {
                playbackControls
                progressBar
            }
            if showEpisodes && !request.episodes.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    let pool = currentPool()
                    if pool.count > 1 {
                        HStack(spacing: 8) {
                            Text("线路 · \(pool.count)")
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(.white.opacity(0.7))
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 7) {
                                    ForEach(pool) { line in
                                        Button {
                                            switchLine(line)
                                        } label: {
                                            HStack(spacing: 4) {
                                                if lineCooling(line.id) {
                                                    Image(systemName: "xmark.circle.fill")
                                                        .font(.system(size: 9))
                                                        .foregroundStyle(Theme.gold)
                                                }
                                                Text(line.show)
                                                    .font(.system(size: 10.5, weight: line.id == request.lineID ? .bold : .regular))
                                            }
                                            .foregroundStyle(line.id == request.lineID ? .black : .white.opacity(0.85))
                                            .padding(.horizontal, 11)
                                            .padding(.vertical, 5)
                                            .background(line.id == request.lineID ? Theme.accent : Color.white.opacity(0.12),
                                                        in: RoundedRectangle(cornerRadius: 6))
                                        }
                                        .buttonStyle(.plain)
                                    }
                                }
                            }
                        }
                    }

                    HStack {
                        Text("选集 · \(request.episodes.count) 集")
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.7))
                        Spacer()
                        Button {
                            showEpisodes = false
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 11))
                                .foregroundStyle(.white.opacity(0.6))
                        }
                        .buttonStyle(.plain)
                    }
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            ForEach(Array(request.episodes.enumerated()), id: \.element.id) { idx, ep in
                                Button {
                                    switchEpisode(idx)
                                } label: {
                                    Text(ep.name)
                                        .font(.system(size: 11.5, weight: idx == request.index ? .bold : .regular))
                                        .foregroundStyle(idx == request.index ? .black : .white.opacity(0.85))
                                        .padding(.horizontal, 14)
                                        .padding(.vertical, 7)
                                        .background(idx == request.index ? Theme.accent : Color.white.opacity(0.12),
                                                    in: RoundedRectangle(cornerRadius: 7))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }
                .padding(14)
                .background(.black.opacity(0.72))
                .background(Color.black.opacity(0.82))
            }
        }
    }

    /// 播放控制行（参考 Emby：上一集 / 快退 30 秒 / 播放暂停 / 快进 30 秒 / 下一集）
    private var playbackControls: some View {
        let isLive = request.siteKey == "live"
        let canPrev = request.index > 0
        let canNext = request.index + 1 < request.episodes.count
        return HStack(spacing: 22) {
            controlButton(system: "backward.end.fill", enabled: canPrev, help: "上一集") { app.playPrev() }
            if !isLive {
                controlButton(system: "gobackward.30", enabled: true, help: "快退 30 秒") { seekRelative(-30) }
            }
            Button {
                engine.togglePlay()
                mouseLastSeen = Date()
            } label: {
                Image(systemName: engine.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 19, weight: .bold))
                    .foregroundStyle(.black)
                    .frame(width: 50, height: 50)
                    .background(Theme.accent, in: Circle())
                    .shadow(color: .black.opacity(0.35), radius: 8, y: 3)
            }
            .buttonStyle(.plain)
            .help(engine.isPlaying ? "暂停" : "播放")
            if !isLive {
                controlButton(system: "goforward.30", enabled: true, help: "快进 30 秒") { seekRelative(30) }
            }
            controlButton(system: "forward.end.fill", enabled: canNext, help: "下一集") { app.playNext() }
        }
        .padding(.bottom, 6)
    }

    private func controlButton(system: String, enabled: Bool, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: system)
                .font(.system(size: 17, weight: .semibold))
                .foregroundStyle(.white.opacity(enabled ? 0.88 : 0.28))
                .frame(width: 40, height: 40)
                .background(.black.opacity(0.4), in: Circle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .help(help)
    }

    private func seekRelative(_ delta: Double) {
        let total = engine.duration.isFinite ? engine.duration : 0
        var target = engine.time + delta
        if total > 0 { target = min(target, max(0, total - 1)) }
        engine.seek(to: max(0, target))
        lastSeekAt = Date()
        mouseLastSeen = Date()
    }

    // MARK: 播放流程

    private var progressBar: some View {
        let total = engine.duration.isFinite ? max(engine.duration, 0) : 0
        let current = scrubbing ? scrubValue : min(engine.time, total > 0 ? total : max(engine.time, 0))
        let fraction: CGFloat = total > 0 ? CGFloat(min(max(current / total, 0), 1)) : 0

        return HStack(spacing: 12) {
            Text(timeText(current))
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(.white.opacity(0.75))
                .frame(width: 52, alignment: .trailing)

            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(Color.white.opacity(0.18))
                        .frame(height: 4)
                    Capsule()
                        .fill(Theme.accent)
                        .frame(width: geo.size.width * fraction, height: 4)
                    Circle()
                        .fill(Theme.accent)
                        .frame(width: scrubbing ? 12 : 8, height: scrubbing ? 12 : 8)
                        .offset(x: max(0, geo.size.width * fraction - (scrubbing ? 6 : 4)))
                }
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { v in
                            guard total > 0, geo.size.width > 0 else { return }
                            scrubbing = true
                            let ratio = min(max(v.location.x / geo.size.width, 0), 1)
                            scrubValue = Double(ratio) * total
                        }
                        .onEnded { _ in
                            guard total > 0 else { return }
                            engine.seek(to: scrubValue)
                            lastSeekAt = Date()
                            scrubbing = false
                        }
                )
            }
            .frame(height: 16)

            Text(timeText(total))
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(.white.opacity(0.55))
                .frame(width: 52, alignment: .leading)
        }
        .padding(.horizontal, 26)
        .padding(.bottom, showEpisodes ? 6 : 20)
    }

    private func timeText(_ seconds: Double) -> String {
        guard seconds.isFinite, seconds >= 0 else { return "00:00" }
        let s = Int(seconds)
        let h = s / 3600, m = (s % 3600) / 60, sec = s % 60
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, sec) : String(format: "%02d:%02d", m, sec)
    }

    // MARK: 播放流程

    /// 鼠标活动检测 tick：0.5 秒一次，判断是否该显示/隐藏控制条
    private func runMouseTick() async {
        let tick = Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()
            .values
        for await _ in tick {
            let idle = Date().timeIntervalSince(mouseLastSeen)
            let shouldShow = idle < 4
                || !engine.isPlaying
                || showEpisodes
                || scrubbing
            if shouldShow != controlsVisible {
                withAnimation(.easeInOut(duration: 0.2)) {
                    controlsVisible = shouldShow
                }
            }
        }
    }

    private func startPlayback() async {
        webURL = nil
        parseName = ""
        switching = false
        exhausted = false
        scrubbing = false
        danmakuOn = app.danmakuEnabled
        // 换片才重置抖动计数；同片换线路保留 30 秒冷却与切换次数，避免来回横跳
        let filmKey = request.vod?.name ?? request.title
        if filmKey != stutterFilmKey {
            stutterFilmKey = filmKey
            resetStutterWatch()
        } else {
            beginLineWatch()
        }
        engine.onStall = { handleEngineStall() }
        engine.onBufferState = { waiting in handleBufferState(waiting) }

        let raw = request.url
        if ParseResolver.playable(raw) {
            loadingText = "正在缓冲…"
            engine.load(url: raw, resume: request.resumePosition)
        } else {
            loadingText = "正在解析播放地址…"
            // 换线路时 engine 可能还停在上一线路的 .ready/.failed，先切回 loading，
            // 保证解析等待期间画面上有提示而不是纯黑
            engine.status = .loading(loadingText)
            let parses = app.config?.parseList ?? []
            if let resolved = await ParseResolver.resolve(raw, parses: parses) {
                parseName = resolved.name
                engine.load(url: resolved.url, resume: request.resumePosition)
            } else {
                engine.status = .failed("自动解析失败，可尝试切换线路")
            }
        }

        engine.onProgress = { pos in
            app.updateHistoryPosition(pos)
        }
        engine.onEnded = {
            app.playNext()
        }

        if app.danmakuEnabled && request.siteKey != "live" && !request.title.isEmpty {
            loadDanmaku()
        }
    }

    // MARK: 卡顿自动换线路

    private static let stutterBurstWindow: TimeInterval = 10
    private static let stutterBurstCount = 2
    private static let stutterTotalWindow: TimeInterval = 90
    private static let stutterTotalCount = 3
    private static let stutterTotalBufferSeconds: TimeInterval = 8
    private static let stutterBufferRatio = 0.35
    private static let stutterSwitchCooldown: TimeInterval = 30
    private static let maxStutterSwitches = 20
    private static let seekWindow: TimeInterval = 10
    private static let readyGrace: TimeInterval = 5

    private func resetStutterWatch() {
        stallEpisodes.removeAll()
        bufferStartedAt = nil
        playbackReady = false
        sessionReadyAt = nil
        lastSeekAt = nil
        lastStutterSwitchAt = .distantPast
        stutterSwitchCount = 0
        stutterGaveUp = false
        stutteredLines.removeAll()
    }

    /// 同一部片切换到新线路：只重置本线路的抖动统计，保留冷却与切换次数
    private func beginLineWatch() {
        stallEpisodes.removeAll()
        bufferStartedAt = nil
        playbackReady = false
        sessionReadyAt = nil
        lastSeekAt = nil
    }

    /// AVPlayer 进入/离开缓冲：只在真正播放过之后统计，起播阶段不参与抖动换线。
    private func handleBufferState(_ waiting: Bool) {
        guard webURL == nil, request.siteKey != "live" else { return }
        if waiting {
            // 暂停、快进快退、片尾阶段的缓冲不算卡顿
            guard playbackReady, engine.isPlaying,
                  !isSeekWindowActive, !isNearPlaybackEnd else { return }
            bufferStartedAt = Date()
            // 10 秒内第二次缓冲：立即换线
            let now = Date()
            let recent = stallEpisodes.filter { now.timeIntervalSince($0.end) <= Self.stutterBurstWindow }.count
            if recent + 1 >= Self.stutterBurstCount {
                PlayerLog.write("stutter.burst recent=\(recent + 1)")
                requestStutterSwitch()
            }
        } else {
            if let start = bufferStartedAt {
                let now = Date()
                if now.timeIntervalSince(start) >= 0.3 {
                    stallEpisodes.append((start, now))
                }
                bufferStartedAt = nil
                // 每次恢复播放后按累计抖动再评估一次
                checkStutterRules()
            }
            // 已经出画面：记录本线路的首帧保护期起点
            if engine.status == .ready, !playbackReady || sessionReadyAt == nil {
                playbackReady = true
                sessionReadyAt = Date()
            }
        }
    }

    /// 90 秒内卡 3 次且累计缓冲 8 秒（或缓冲占比 35%）即换线
    private func checkStutterRules() {
        guard !stutterGaveUp, playbackReady, !isSeekWindowActive, !isNearPlaybackEnd else { return }
        if let ready = sessionReadyAt, Date().timeIntervalSince(ready) < Self.readyGrace { return }
        let now = Date()
        stallEpisodes.removeAll { now.timeIntervalSince($0.end) > Self.stutterTotalWindow }
        let from = max(sessionReadyAt ?? .distantPast, now.addingTimeInterval(-Self.stutterTotalWindow))
        let recent = stallEpisodes.filter { $0.start >= from }
        guard recent.count >= Self.stutterTotalCount else { return }
        let total = recent.reduce(0) { $0 + $1.end.timeIntervalSince($1.start) }
        let elapsed = max(1, now.timeIntervalSince(from))
        let frequent = total >= Self.stutterTotalBufferSeconds
        let heavy = total / elapsed >= Self.stutterBufferRatio
        guard frequent || heavy else { return }
        PlayerLog.write("stutter.cumulative count=\(recent.count) total=\(total) elapsed=\(elapsed)")
        requestStutterSwitch()
    }

    private var isSeekWindowActive: Bool {
        guard let at = lastSeekAt else { return false }
        return Date().timeIntervalSince(at) <= Self.seekWindow
    }

    private var isNearPlaybackEnd: Bool {
        engine.duration > 0 && engine.time > 0 && engine.duration - engine.time <= 3
    }

    /// 抖动换线：避开刚卡过的线路，30 秒内不再连续切换，全池都试过才判定片源问题。
    private func requestStutterSwitch() {
        guard !stutterGaveUp, webURL == nil, request.siteKey != "live", !switching else { return }
        guard playbackReady, !isSeekWindowActive, !isNearPlaybackEnd else { return }
        if let ready = sessionReadyAt, Date().timeIntervalSince(ready) < Self.readyGrace { return }
        guard Date().timeIntervalSince(lastStutterSwitchAt) >= Self.stutterSwitchCooldown else { return }
        lastStutterSwitchAt = Date()
        stallEpisodes.removeAll()

        if stutterSwitchCount >= Self.maxStutterSwitches {
            giveUpStutter()
            return
        }
        guard let next = pickStutterLine() else {
            giveUpStutter()
            return
        }
        stutterSwitchCount += 1
        stutteredLines[request.lineID] = Date()
        app.toast("自动切换线路 · \(next.show)")
        switching = true
        _ = app.play(line: next, index: mappedIndex(in: next), position: engine.time)
        switching = false
    }

    /// 优先切到没有卡顿记录、也不在失败冷却中的线路
    private func pickStutterLine() -> AggregateLine? {
        let pool = currentPool()
        let now = Date()
        return pool.first { line in
            guard line.id != request.lineID else { return false }
            guard line.vod != nil, app.lineMatchesCurrentFilm(line) else { return false }
            if lineCooling(line.id) { return false }
            if let at = stutteredLines[line.id], now.timeIntervalSince(at) < 60 { return false }
            return true
        }
    }

    private func giveUpStutter() {
        stutterGaveUp = true
        PlayerLog.write("stutter.giveUp switches=\(stutterSwitchCount) pool=\(currentPool().count)")
        // 只用会自动消失的 toast 提示；不要把播放器置为 failed，
        // 否则失败卡片会一直盖在画面上，且会反过来触发再次自动换线
        app.toast("当前片源普遍卡顿，可手动换线路")
    }

    /// 单线路连续缓冲超时：交给常规失败换线处理
    private func handleEngineStall() {
        guard request.siteKey != "live" else { attemptNextLine(reason: "播放卡顿"); return }
        // 暂停/快进快退/片尾阶段不做卡顿换线
        guard engine.isPlaying, !isSeekWindowActive, !isNearPlaybackEnd else { return }
        attemptNextLine(reason: "播放卡顿")
    }

    // MARK: 自动切换最快线路

    /// 失败线路冷却 60 秒，冷却结束后可重新参与自动切线
    private func lineCooling(_ id: String) -> Bool {
        guard let at = lineFailedAt[id] else { return false }
        return Date().timeIntervalSince(at) < 60
    }

    /// 播放失败或卡顿一次后，自动切到线路池中下一条最快线路；全部失败才提示
    private func attemptNextLine(reason: String) {
        guard webURL == nil, !switching, !exhausted else { return }

        // 直播：同频道的多条地址依次自动切换
        if request.siteKey == "live" {
            guard app.tryAutoSwitchGate() else {
                scheduleRetry()
                return
            }
            let next = request.index + 1
            guard next < request.episodes.count else {
                exhausted = true
                engine.status = .failed("全部直播线路均不可用，可尝试网页播放")
                return
            }
            app.toast("自动切换直播线路 · \(request.episodes[next].name)")
            app.playLive(title: request.title, subTitle: request.subTitle,
                         episodes: request.episodes, index: next, position: engine.time)
            return
        }

        // 片尾几秒内的缓冲属于正常收尾，不切线路，直接进入下一集
        if engine.duration > 0, engine.time > 0, engine.duration - engine.time <= 3 {
            PlayerLog.write("player.nearEnd auto next")
            app.playNext()
            return
        }

        let pool = currentPool()
        if pool.isEmpty {
            // 聚合列表还在刷新：先等列表，刷出来后再切
            if app.aggregateLoading {
                scheduleAggregateWaitRetry()
                return
            }
            exhausted = true
            engine.status = .failed(reason)
            return
        }

        lineFailed.insert(request.lineID)
        lineFailedAt[request.lineID] = Date()
        // 自动切线次数上限，避免线路之间来回弹跳导致播放视图被反复重建
        guard autoSwitchCount < max(3, pool.count + 1) else {
            exhausted = true
            engine.status = .failed("线路均不稳定，可尝试网页播放")
            return
        }
        guard app.tryAutoSwitchGate() else {
            // 冷却期内暂不切换，冷却结束后再尝试
            scheduleRetry()
            return
        }

        guard let next = pool.first(where: { !lineCooling($0.id) && $0.vod != nil && app.lineMatchesCurrentFilm($0) }) else {
            // 其余线路都在冷却中时先留在当前线路，等待恢复
            if pool.contains(where: { $0.vod != nil && app.lineMatchesCurrentFilm($0) }) {
                // 聚合列表还没刷完（例如只有原源一条线路）：等列表刷出来后立即切
                if app.aggregateLoading { scheduleAggregateWaitRetry() }
                return
            }
            exhausted = true
            engine.status = .failed("全部线路均不可用，可尝试网页播放")
            return
        }

        switching = true
        autoSwitchCount += 1
        app.toast("自动切换线路 · \(next.show)")
        let position = engine.time
        app.play(line: next, index: mappedIndex(in: next), position: position)
        switching = false
    }

    private func scheduleRetry() {
        guard !retryScheduled, !exhausted else { return }
        retryScheduled = true
        let token = request.id
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            retryScheduled = false
            guard request.id == token, webURL == nil, !exhausted else { return }
            guard case .failed = engine.status else { return }
            attemptNextLine(reason: "冷却后重试")
        }
    }

    /// 缓冲超阈值但聚合线路列表还没刷完：每秒复查，列表出来（仍在缓冲）立即切线
    private func scheduleAggregateWaitRetry() {
        guard !aggregateWaitScheduled, !exhausted else { return }
        aggregateWaitScheduled = true
        let token = request.id
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_000_000_000)
            aggregateWaitScheduled = false
            guard request.id == token, webURL == nil, !exhausted else { return }
            // 已经开始播放就不再切线
            guard !engine.isPlaying else { return }
            if app.aggregateLoading && currentPool().count <= 1 {
                scheduleAggregateWaitRetry()
            } else {
                attemptNextLine(reason: "线路列表刷新后仍在缓冲")
            }
        }
    }

    private func switchLine(_ line: AggregateLine) {
        guard line.vod != nil else { return }
        lineFailed.removeAll()
        lineFailedAt.removeAll()
        exhausted = false
        autoSwitchCount = 0
        // 手动换线路：用户主动操作，重置自动换线计数与放弃状态
        stutterGaveUp = false
        stutterSwitchCount = 0
        lastStutterSwitchAt = .distantPast
        stutteredLines.removeAll()
        // 切换后保持当前集与播放进度，线路不属于同一部影片时由 play(line:) 拒绝
        if app.play(line: line, index: mappedIndex(in: line), position: engine.time) {
            showEpisodes = false
        }
    }

    /// 跨源切换时按集名/集号保持同一集（与安卓端一致），找不到才按索引兜底
    private func mappedIndex(in line: AggregateLine) -> Int {
        guard !line.episodes.isEmpty else { return 0 }
        if request.index < request.episodes.count {
            let current = request.episodes[request.index]
            if let idx = app.matchEpisodeIndex(episodes: line.episodes, remarks: current.name) {
                return idx
            }
        }
        return min(max(request.index, 0), line.episodes.count - 1)
    }

    private func loadDanmaku() {
        guard !danmakuLoading, request.siteKey != "live" else { return }
        let title = request.vod?.name ?? request.title
        let episode = request.subTitle
        danmakuLoading = true
        Task {
            let list = await DanmakuService.fetch(title: title, episode: episode)
            comments = list
            danmakuLoading = false
            if list.isEmpty { app.toast("没有匹配到弹幕") }
        }
    }

    private func tryWebPlayback() {
        // 不再用 WKWebView 兜底：WKWebView 是 NSViewRepresentable，
        // 鼠标事件命中它的响应者会导致这版 macOS 闪退
        exhausted = true
        app.toast("所有线路都无法播放，建议换源或稍后再试")
    }

    private func switchEpisode(_ idx: Int) {
        guard let vod = request.vod else { return }
        lineFailed.removeAll()
        lineFailedAt.removeAll()
        exhausted = false
        autoSwitchCount = 0
        app.play(vod: vod, flag: request.flag, episodes: request.episodes, index: idx)
        showEpisodes = false
    }
}

struct IconButton: View {
    var system: String
    var active: Bool
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: system)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(active ? Theme.accent : .white.opacity(0.82))
                .frame(width: 32, height: 32)
                .background(.black.opacity(0.4), in: Circle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - 鼠标手势覆盖层

/// 全屏透明 NSView：用 NSTrackingArea 精准感知鼠标移动、单击、双击。
/// 比 SwiftUI 的 onHover/onTapGesture 更可靠——onHover 在某些 SwiftUI 版本里
/// 只有鼠标真正"悬停停住"才触发，不会在每帧 mouseMoved 都触发。
struct PlayerGestureLayer: NSViewRepresentable {
    var onMouseMoved: () -> Void
    var onSingleClick: () -> Void
    var onDoubleClick: () -> Void

    func makeNSView(context: Context) -> MouseTrackingView {
        let v = MouseTrackingView()
        v.coordinator = context.coordinator
        return v
    }

    func updateNSView(_ nsView: MouseTrackingView, context: Context) {
        nsView.onMouseMoved = onMouseMoved
        nsView.onSingleClick = onSingleClick
        nsView.onDoubleClick = onDoubleClick
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    class Coordinator {}
}

final class MouseTrackingView: NSView {
    weak var coordinator: PlayerGestureLayer.Coordinator?
    var onMouseMoved: (() -> Void)?
    var onSingleClick: (() -> Void)?
    var onDoubleClick: (() -> Void)?
    private var trackingArea: NSTrackingArea?
    private var pendingSingleClick: DispatchWorkItem?

    override var acceptsFirstResponder: Bool { true }

    // NSView 坐标原点在左下角，y 轴向上增加：
    //   屏幕顶部 → y ≈ bounds.height
    //   屏幕底部 → y ≈ 0
    private let topBarH: CGFloat = 100
    private let bottomBarH: CGFloat = 230

    override func hitTest(_ point: NSPoint) -> NSView? {
        if point.y > bounds.height - topBarH { return nil }
        if point.y < bottomBarH { return nil }
        return self
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let old = trackingArea { removeTrackingArea(old) }
        let opts: NSTrackingArea.Options = [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect]
        trackingArea = NSTrackingArea(rect: bounds, options: opts, owner: self, userInfo: nil)
        if let ta = trackingArea { addTrackingArea(ta) }
    }

    override func mouseMoved(with event: NSEvent) {
        onMouseMoved?()
    }

    override func mouseDown(with event: NSEvent) {
        // 点击就算活动，重置隐藏计时
        onMouseMoved?()
        super.mouseDown(with: event)
    }

    override func mouseUp(with event: NSEvent) {
        if event.clickCount >= 2 {
            // 双击：取消任何待执行的单击，立即触发全屏
            pendingSingleClick?.cancel()
            pendingSingleClick = nil
            onDoubleClick?()
        } else {
            // 单击：延迟确认，等 doubleClickInterval 后没第二次点击再触发
            pendingSingleClick?.cancel()
            let work = DispatchWorkItem { [weak self] in
                self?.pendingSingleClick = nil
                self?.onSingleClick?()
            }
            pendingSingleClick = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3, execute: work)
        }
        super.mouseUp(with: event)
    }
}

// MARK: - 视频画面（纯 SwiftUI 渲染）

/// 把 AVPlayer 解码出的画面逐帧转成 CGImage 交给 SwiftUI 画。
/// 不用 NSViewRepresentable + AVPlayerLayer：那会在 SwiftUI 命中链里注册
/// NSViewResponder，鼠标移动/点击命中它时这版 macOS 会崩在
/// PlatformViewResponderBase.containsGlobalPoints → NSViewResponder.platformCurrentEvent。
final class VideoFramePump: ObservableObject {
    @Published private(set) var frame: CGImage?

    /// 取帧、解码成 CGImage 全部在这个串行队列上做，主线程只接收结果。
    /// 之前用主线程 Timer + CIContext.createCGImage，30fps 的图每帧都要 GPU→CPU 同步，
    /// 主线程被占满后画面停住（看起来像「播放一秒就卡住」），事件也开始排队。
    private let io = DispatchQueue(label: "siyecao.video.frames", qos: .userInitiated)
    private let lock = NSLock()
    private var output: AVPlayerItemVideoOutput?   // 只在 io 队列读写
    private var timer: DispatchSourceTimer?        // 只在 io 队列读写
    private var token = 0                          // lock 保护
    private var showing = false                    // lock 保护：主线程还有一帧没画完

    // 调试统计
    private var pulls = 0
    private var newBufs = 0
    private var publishes = 0
    private var vtFails = 0
    private var lastLog = CACurrentMediaTime()

    func attach(item: AVPlayerItem) {
        detach()
        let attrs: [String: Any] = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:],
            kCVPixelBufferMetalCompatibilityKey as String: true
        ]
        let out = AVPlayerItemVideoOutput(pixelBufferAttributes: attrs)
        item.add(out)

        lock.lock(); token += 1; let my = token; lock.unlock()
        io.async { [weak self] in
            guard let self = self else { return }
            self.output = out
            self.startTimer(token: my)
        }
    }

    func detach() {
        lock.lock(); token += 1; lock.unlock()
        io.async { [weak self] in
            guard let self = self else { return }
            self.timer?.cancel()
            self.timer = nil
            self.output = nil
        }
        if Thread.isMainThread {
            frame = nil
        } else {
            DispatchQueue.main.async { self.frame = nil }
        }
    }

    private func startTimer(token my: Int) {
        timer?.cancel()
        let t = DispatchSource.makeTimerSource(queue: io)
        t.schedule(deadline: .now(), repeating: 1.0 / 30.0, leeway: .milliseconds(2))
        t.setEventHandler { [weak self] in self?.pull(token: my) }
        t.resume()
        timer = t
    }

    private func pull(token my: Int) {
        pulls += 1
        if CACurrentMediaTime() - lastLog > 2 {
            lastLog = CACurrentMediaTime()
            lock.lock()
            let s = "pulls=\(pulls) new=\(newBufs) pub=\(publishes) vtFail=\(vtFails) render=\(VideoCanvas.renderCount)"
            let sh = showing
            lock.unlock()
            PlayerLog.write("pump \(s) showing=\(sh)")
        }
        guard let out = output else { return }
        let time = out.itemTime(forHostTime: CACurrentMediaTime())
        guard out.hasNewPixelBuffer(forItemTime: time),
              let buffer = out.copyPixelBuffer(forItemTime: time, itemTimeForDisplay: nil) else { return }
        newBufs += 1

        // VTCreateCGImageFromCVPixelBuffer 直接借用 surface，不做像素拷贝
        var image: CGImage?
        let st = VTCreateCGImageFromCVPixelBuffer(buffer, options: nil, imageOut: &image)
        guard st == noErr, let cg = image else {
            vtFails += 1
            if vtFails <= 3 { PlayerLog.write("pump vt fail status=\(st)") }
            return
        }

        lock.lock()
        if showing {               // 上一帧还没画完就丢帧，不让主线程排队
            lock.unlock()
            return
        }
        showing = true
        lock.unlock()

        DispatchQueue.main.async { [weak self] in
            guard let self = self else { return }
            self.lock.lock()
            let valid = (self.token == my)
            self.showing = false
            if valid { self.publishes += 1 }
            self.lock.unlock()
            if valid { self.frame = cg }
        }
    }
}

struct VideoCanvas: View {
    @ObservedObject var pump: VideoFramePump
    static var renderCount = 0

    var body: some View {
        let _ = Self.countRender()
        GeometryReader { geo in
            ZStack {
                Color.black
                if let cg = pump.frame {
                    Image(decorative: cg, scale: 1)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(width: geo.size.width, height: geo.size.height)
                }
            }
        }
        .allowsHitTesting(false)
    }

    private static func countRender() {
        renderCount += 1
    }
}

// MARK: - 自动化复现（只有设置环境变量 SIYECAO_AUTOTEST 才会执行，正常启动完全空转）

@MainActor
enum PlayerAutoTest {
    static func runIfNeeded(_ app: AppState) async {
        let env = ProcessInfo.processInfo.environment
        guard env["SIYECAO_AUTOTEST"] != nil else { return }
        let playAfter = Double(env["TEST_PLAY_AFTER"] ?? "") ?? 6
        let stopAfter = Double(env["TEST_STOP_AFTER"] ?? "") ?? 14
        PlayerLog.write("autotest begin playAfter=\(playAfter) stopAfter=\(stopAfter)")
        try? await Task.sleep(nanoseconds: UInt64(playAfter * 1_000_000_000))
        guard let rec = app.history.first else {
            PlayerLog.write("autotest no history")
            return
        }
        PlayerLog.write("autotest play \(rec.vod.name)")
        app.quickPlay(rec.vod, record: rec)
        try? await Task.sleep(nanoseconds: UInt64(stopAfter * 1_000_000_000))
        guard env["TEST_NO_STOP"] == nil else { return }
        PlayerLog.write("autotest stopPlayback")
        app.stopPlayback()
        PlayerLog.write("autotest stopPlayback returned")
    }
}
