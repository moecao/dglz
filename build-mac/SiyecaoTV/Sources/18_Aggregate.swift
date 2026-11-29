import Foundation

private let doubanNotFoundMessage = "未找到与片名、年份和类型匹配的播放源"

// MARK: - 全源线路聚合 + 自动切线
//
// 与安卓端 VodAggregateLines / VodPlaybackController 一致：
// 点击影片后按片名搜索全部可搜索站点，把各源的线路合并成一个线路池；
// 当前源固定最前，其余按源响应速度升序；播放失败或卡顿一次自动切到下一最快线路。

extension AppState {

    /// 开始聚合：当前源先入池，后台按片名搜索全部源并拉取详情合并线路
    func startAggregate(_ vod: CmsVideo, sources: [CmsVideo]) {
        guard !vod.name.isEmpty else { return }
        aggregateGeneration += 1
        let gen = aggregateGeneration
        aggregateName = vod.name
        aggregateReference = vod
        aggregateFuzzyMatch = false
        aggregateLines = []
        aggregateLoading = true
        autoSwitchLastAt = .distantPast

        Task { @MainActor in
            var reference = vod
            // 当前源待拉详情（播放地址为空时，既要起播也要拿它的分类/年份做形态基准）
            var pending: [(video: CmsVideo, speed: Int, order: Int)] = []
            var strictItems: [(video: CmsVideo, speed: Int, order: Int)] = []
            var fuzzyItems: [(video: CmsVideo, speed: Int, order: Int)] = []
            var seen = Set<String>()

            func addCandidate(_ v: CmsVideo, speed: Int, order: Int) {
                guard !v.vodId.isEmpty else { return }
                if v.siteKey == vod.siteKey && v.vodId == vod.vodId { return }
                // 严格同名优先（季数必须一致）；模糊同名只作为没有严格同名时的兜底
                let strict = Aggregator.sameTitle(v.name, reference.name)
                guard strict || Aggregator.nameMatches(v.name, reference.name) else { return }
                // 同名但形态不一致（电影 ↔ 剧集）或年份差太多：不是同一部作品
                guard Aggregator.compatible(v, reference: reference) else { return }
                // 同内容镜像站（如 7-非凡 / 13-非凡）合并为一条候选，减少重复线路
                let key = "\(sourceBase(v.siteName))|\(v.vodId)"
                guard seen.insert(key).inserted else { return }
                if strict {
                    strictItems.append((v, speed, order))
                } else {
                    fuzzyItems.append((v, speed, order))
                }
            }

            // 当前源详情最可信：先拉一次，既保证有线路可播，也让形态判断有真实分类/年份可用
            if !vod.playUrl.isEmpty {
                self.mergeSource(vod, speed: 0, order: 0)
            } else if let site = self.sites.first(where: { $0.key == vod.siteKey }) ?? self.activeSite,
                      let d = try? await VodAPI.detail(site, vodId: vod.vodId) {
                reference = self.enrichVideo(reference, with: d)
                if !d.playUrl.isEmpty {
                    self.mergeSource(d, speed: 0, order: 0)
                } else {
                    pending.append((vod, 0, 0))
                }
            } else {
                pending.append((vod, 0, 0))
            }

            if sources.count > 1 {
                // 预搜索入口：候选源先入池，保证点开就能播
                reference = self.enrichVideo(reference, with: sources.first {
                    $0.siteKey == vod.siteKey && $0.vodId == vod.vodId
                })
                self.aggregateReference = reference
                for (i, s) in sources.enumerated() {
                    addCandidate(s, speed: s.speedMs > 0 ? s.speedMs : i + 1, order: i + 1)
                }
                self.aggregateFuzzyMatch = strictItems.isEmpty && !fuzzyItems.isEmpty
                let firstBatch = pending + (strictItems.isEmpty ? fuzzyItems : strictItems)
                pending.removeAll()
                strictItems.removeAll()
                fuzzyItems.removeAll()
                await self.fetchSourceDetails(firstBatch, generation: gen)
                guard gen == self.aggregateGeneration else { return }
            }

            // 预搜索只是提前拿到首批线路，进入详情/播放后仍要按片名聚合全部源，持续补线路
            let found = await self.searchAllSources(vod.name, generation: gen)
            guard gen == self.aggregateGeneration else { return }
            // 用当前源在这次搜索里的结果补齐形态基准（列表卡片经常不带分类/年份）
            reference = self.enrichVideo(reference, with: found.first {
                $0.siteKey == vod.siteKey && $0.vodId == vod.vodId
            })
            self.aggregateReference = reference
            for (i, v) in found.sorted(by: { $0.speedMs < $1.speedMs }).enumerated() {
                addCandidate(v, speed: v.speedMs, order: i + 1)
            }

            // 严格同名一个都没有时，才退回带季数保护的模糊同名
            self.aggregateFuzzyMatch = strictItems.isEmpty && !fuzzyItems.isEmpty
            let items = pending + (strictItems.isEmpty ? fuzzyItems : strictItems)

            await self.fetchSourceDetails(items, generation: gen)
            if gen == self.aggregateGeneration {
                self.aggregateLoading = false
                if self.aggregateLines.isEmpty {
                    self.aggregateName = ""
                }
            }
        }
    }

    /// 用同源的搜索结果/详情补齐当前影片缺失的分类、备注、年份，作为形态基准
    private func enrichVideo(_ base: CmsVideo, with other: CmsVideo?) -> CmsVideo {
        guard let other else { return base }
        var v = base
        if v.typeName.isEmpty { v.typeName = other.typeName }
        if v.remarks.isEmpty { v.remarks = other.remarks }
        if v.year.isEmpty { v.year = other.year }
        if v.area.isEmpty { v.area = other.area }
        return v
    }

    /// 线路是否仍属于当前影片：同名（严格/兜底模糊）+ 形态与年份一致
    func lineMatchesCurrentFilm(_ line: AggregateLine) -> Bool {
        guard let vod = line.vod else { return false }
        guard let ref = aggregateReference else { return true }
        let nameOK = aggregateFuzzyMatch
            ? Aggregator.nameMatches(vod.name, ref.name)
            : Aggregator.sameTitle(vod.name, ref.name)
        return nameOK && Aggregator.compatible(vod, reference: ref)
    }

    // MARK: - 豆瓣目录匹配真实 CMS

    /// 切换配置源后旧站点的匹配结果不再有效
    func resetDoubanSourceCache() {
        doubanSourceCache.removeAll()
        doubanPrefetchQueue.removeAll()
        for task in doubanSourceTasks.values { task.cancel() }
        doubanSourceTasks.removeAll()
    }

    /// 预搜索：分类页加载或卡片进入可视区时提前解析真实 CMS 源，点击时无需再等
    func prefetchDouban(_ items: [CmsVideo]) {
        guard !sites.isEmpty else { return }
        for item in items where item.siteKey == DoubanCatalog.siteKey {
            let key = item.vodId
            guard !key.isEmpty,
                  doubanSourceCache[key] == nil,
                  doubanSourceTasks[key] == nil,
                  !doubanPrefetchQueue.contains(where: { $0.vodId == key }) else { continue }
            doubanPrefetchQueue.append(item)
        }
        pumpDoubanPrefetch()
    }

    private func pumpDoubanPrefetch() {
        while doubanPrefetchRunning < doubanPrefetchParallel, !doubanPrefetchQueue.isEmpty {
            let next = doubanPrefetchQueue.removeFirst()
            doubanPrefetchRunning += 1
            Task { @MainActor in
                _ = await self.doubanSources(next)
                self.doubanPrefetchRunning -= 1
                self.pumpDoubanPrefetch()
            }
        }
    }

    /// 命中缓存立即返回；同一豆瓣 ID 的并发请求共用同一次搜索
    private func doubanSources(_ catalog: CmsVideo) async -> [CmsVideo] {
        let key = catalog.vodId
        if let cached = doubanSourceCache[key] { return cached }
        if let task = doubanSourceTasks[key] { return await task.value }
        let task = Task { @MainActor in await self.resolveDoubanSources(catalog) }
        doubanSourceTasks[key] = task
        let result = await task.value
        doubanSourceTasks[key] = nil
        // 只有找到可播源才缓存；空结果不缓存，允许下次重试
        if !result.isEmpty {
            doubanSourceCache[key] = result
        }
        return result
    }

    /// 豆瓣 ID 仅用于目录展示；先解析出真实站点候选，再进入原有详情流程。
    func openDoubanDetail(_ catalog: CmsVideo) {
        guard playPreparing == nil else { return }
        if let cached = doubanSourceCache[catalog.vodId], let first = cached.first {
            openDetail(first, sources: cached)
            return
        }
        playPreparing = "正在按片名、年份和类型匹配播放源…"
        Task { @MainActor in
            var sources = await doubanSources(catalog)
            if sources.isEmpty { sources = await resolveDoubanRelaxed(catalog) }
            playPreparing = nil
            guard let first = sources.first else {
                toast(doubanNotFoundMessage)
                return
            }
            openDetail(first, sources: sources)
        }
    }

    /// 严格匹配失败后的兜底：只按同名包含匹配，尽量找到可播源
    private func resolveDoubanRelaxed(_ reference: CmsVideo) async -> [CmsVideo] {
        if config == nil { await ensureConfig() }
        let cmsSites = sites.filter { ($0.type ?? 1) == 0 || ($0.type ?? 1) == 1 }
        guard !cmsSites.isEmpty, !reference.name.isEmpty else { return [] }
        let deadline = Date().addingTimeInterval(8)
        var index = 0
        var playable: [CmsVideo] = []
        // 并发批次从 8 提高到 12，每批同时搜多个站点加快首轮返回
        let batchSize = 12
        while index < cmsSites.count, playable.isEmpty, Date() < deadline {
            let batch = Array(cmsSites[index..<min(index + batchSize, cmsSites.count)])
            index += batchSize
            // 并发搜索这批站点
            let hits: [(site: CmsSite, list: [CmsVideo])] = await withTaskGroup(of: (CmsSite, [CmsVideo]).self) { group in
                for site in batch {
                    group.addTask {
                        guard let list = try? await VodAPI.search(site, keyword: reference.name) else {
                            return (site, [CmsVideo]())
                        }
                        return (site, list)
                    }
                }
                var out: [(CmsSite, [CmsVideo])] = []
                for await hit in group { out.append(hit) }
                return out
            }
            for hit in hits {
                for item in hit.list where Aggregator.nameMatches(item.name, reference.name) {
                    guard !item.vodId.isEmpty else { continue }
                    if adultFilter && isAdult(item) { continue }
                    guard let detail = try? await VodAPI.detail(hit.site, vodId: item.vodId, timeout: 5),
                          !detail.playGroups.isEmpty else { continue }
                    var found = detail
                    if found.year.isEmpty { found.year = item.year }
                    if found.typeName.isEmpty { found.typeName = item.typeName }
                    if found.remarks.isEmpty { found.remarks = item.remarks }
                    if found.pic.isEmpty { found.pic = item.pic.isEmpty ? reference.pic : item.pic }
                    found.siteKey = hit.site.key ?? hit.site.title
                    found.siteName = hit.site.title
                    playable.append(found)
                    break // 每批只需找到 1 条可播源就返回
                }
                if !playable.isEmpty { break }
            }
        }
        return playable
    }

    private func quickPlayDouban(_ catalog: CmsVideo, record: WatchRecord?) {
        guard playPreparing == nil else { return }
        if let cached = doubanSourceCache[catalog.vodId], let first = cached.first {
            quickPlay(first, record: record)
            return
        }
        playPreparing = "正在按片名、年份和类型匹配播放源…"
        Task { @MainActor in
            var sources = await doubanSources(catalog)
            if sources.isEmpty { sources = await resolveDoubanRelaxed(catalog) }
            guard let first = sources.first else {
                playPreparing = nil
                toast(doubanNotFoundMessage)
                return
            }
            quickPlay(first, record: record)
        }
    }

    func prepareDoubanCast(_ catalog: CmsVideo, record: WatchRecord?) {
        guard !castPreparing, playPreparing == nil else { return }
        if let cached = doubanSourceCache[catalog.vodId], let first = cached.first {
            prepareCast(first, record: record)
            return
        }
        castPreparing = true
        playPreparing = "正在匹配可投屏播放源…"
        Task { @MainActor in
            defer {
                castPreparing = false
                playPreparing = nil
            }
            var sources = await doubanSources(catalog)
            if sources.isEmpty { sources = await resolveDoubanRelaxed(catalog) }
            guard let first = sources.first else {
                toast(doubanNotFoundMessage)
                return
            }
            prepareCast(first, record: record)
        }
    }

    /// 分批搜索、边搜边校验：凑够可播源立刻返回，不再先搜完全部站点
    private func resolveDoubanSources(_ reference: CmsVideo) async -> [CmsVideo] {
        if config == nil { await ensureConfig() }
        let cmsSites = sites.filter { ($0.type ?? 1) == 0 || ($0.type ?? 1) == 1 }
        guard !cmsSites.isEmpty, !reference.name.isEmpty else { return [] }

        var seen = Set<String>()
        var playable: [CmsVideo] = []
        var index = 0
        // 超时从 15 秒缩短到 8 秒，找到可播源立刻返回
        let deadline = Date().addingTimeInterval(8)
        // 批次并发从 8 提高到 12，更快覆盖全部站点
        let batchSize = 12

        while index < cmsSites.count, playable.count < 3, Date() < deadline {
            let batch = Array(cmsSites[index..<min(index + batchSize, cmsSites.count)])
            index += batchSize

            let hits: [(site: CmsSite, list: [CmsVideo], speed: Int)] = await withTaskGroup(
                of: (CmsSite, [CmsVideo], Int).self
            ) { group in
                for site in batch {
                    group.addTask {
                        let started = Date()
                        guard let list = try? await VodAPI.search(site, keyword: reference.name) else {
                            return (site, [CmsVideo](), 99_999)
                        }
                        return (site, list, Int(Date().timeIntervalSince(started) * 1000))
                    }
                }
                var out: [(site: CmsSite, list: [CmsVideo], speed: Int)] = []
                for await hit in group { out.append(hit) }
                return out
            }

            var candidates: [CmsVideo] = []
            for hit in hits.sorted(by: { $0.speed < $1.speed }) {
                for item in hit.list {
                    guard !item.vodId.isEmpty, Aggregator.catalogMatches(item, reference: reference) else { continue }
                    if adultFilter && isAdult(item) { continue }
                    let key = (hit.site.key ?? hit.site.title) + "|" + item.vodId
                    guard seen.insert(key).inserted else { continue }
                    var candidate = item
                    candidate.siteKey = hit.site.key ?? hit.site.title
                    candidate.siteName = hit.site.title
                    candidate.speedMs = hit.speed
                    candidates.append(candidate)
                }
            }
            candidates.sort { $0.speedMs < $1.speedMs }

            // 搜索命中不等于可播放，必须用真实 CMS ID 拉详情验证线路；每批最多校验 4 条，够快就行
            let verifyLimit = min(candidates.count, 4)
            var verifyIndex = 0
            while verifyIndex < verifyLimit, playable.count < 3 {
                let chunk = Array(candidates[verifyIndex..<min(verifyIndex + 3, verifyLimit)])
                verifyIndex += chunk.count
                let details: [CmsVideo] = await withTaskGroup(of: CmsVideo?.self) { group in
                    for candidate in chunk {
                        group.addTask {
                            guard let site = cmsSites.first(where: { ($0.key ?? $0.title) == candidate.siteKey }),
                                  var detail = try? await VodAPI.detail(site, vodId: candidate.vodId, timeout: 4),
                                  !detail.playGroups.isEmpty else { return nil }
                            if detail.year.isEmpty { detail.year = candidate.year }
                            if detail.typeName.isEmpty { detail.typeName = candidate.typeName }
                            if detail.remarks.isEmpty { detail.remarks = candidate.remarks }
                            guard Aggregator.catalogMatches(detail, reference: reference) else { return nil }
                            if detail.pic.isEmpty { detail.pic = candidate.pic.isEmpty ? reference.pic : candidate.pic }
                            if detail.content.isEmpty { detail.content = reference.content }
                            if detail.vodScore.isEmpty { detail.vodScore = reference.vodScore }
                            detail.siteKey = candidate.siteKey
                            detail.siteName = candidate.siteName
                            detail.speedMs = candidate.speedMs
                            return detail
                        }
                    }
                    var out: [CmsVideo] = []
                    for await detail in group { if let detail { out.append(detail) } }
                    return out
                }
                playable.append(contentsOf: details.sorted { $0.speedMs < $1.speedMs })
            }
        }
        return playable
    }

    /// 封面播放按钮：跳过详情页直接播放；有观看记录时从记录集数与进度继续
    func quickPlay(_ vod: CmsVideo, record: WatchRecord? = nil) {
        if vod.siteKey == DoubanCatalog.siteKey {
            quickPlayDouban(vod, record: record)
            return
        }
        let siteKnown = sites.contains { s in
            let key = s.key ?? s.title
            return key == vod.siteKey
        }
        // 跨端同步过来的记录：本机没有对应源时，先按片名找「严格同名」的条目，
        // 优先使用与原记录相同的站点，避免搜到同名不同季的其它片子直接播放。
        if record != nil && !siteKnown {
            playPreparing = "正在按片名匹配同名剧集…"
            Task { @MainActor in
                let items = await searchAll(vod.name, maxSites: 16, stopOnFirstHit: true)
                let candidates = items.flatMap(\.sources)
                    .filter { Aggregator.sameTitle($0.name, vod.name) && Aggregator.compatible($0, reference: vod) }
                guard let matched = candidates.first(where: { $0.siteKey == vod.siteKey }) ?? candidates.first else {
                    playPreparing = nil
                    toast("本机没有「\(vod.name)」的同名剧集，请手动搜索")
                    return
                }
                // 先播匹配到的源，卡顿超过 2 秒时聚合池会自动切换线路
                quickPlay(matched, record: record)
            }
            return
        }

        if !vod.playUrl.isEmpty, let group = preferredGroup(vod, flag: record?.flag) {
            let idx = resolveEpisodeIndex(episodes: group.episodes, record: record)
            play(vod: vod,
                 flag: group.flag,
                 episodes: group.episodes,
                 index: idx,
                 pool: aggregateLines,
                 position: record?.position)
            startAggregate(vod, sources: [vod])
            return
        }

        playPreparing = "正在获取播放地址…"
        Task { @MainActor in
            guard let site = sites.first(where: { $0.key == vod.siteKey }) ?? activeSite else {
                playPreparing = nil
                toast("未找到可用源")
                return
            }
            var detail: CmsVideo?
            if let d = try? await VodAPI.detail(site, vodId: vod.vodId), !d.playUrl.isEmpty {
                detail = d
            } else if let list = try? await VodAPI.search(site, keyword: vod.name),
                      let hit = list.first(where: { Aggregator.nameMatches($0.name, vod.name) }),
                      let d = try? await VodAPI.detail(site, vodId: hit.vodId), !d.playUrl.isEmpty {
                detail = d
            }
            guard let d = detail, let group = preferredGroup(d, flag: record?.flag) else {
                playPreparing = nil
                toast("该影片暂时无法直接播放，请进入详情页")
                return
            }
            startAggregate(d, sources: [d])
            let idx = resolveEpisodeIndex(episodes: group.episodes, record: record)
            play(vod: d,
                 flag: group.flag,
                 episodes: group.episodes,
                 index: idx,
                 pool: aggregateLines,
                 position: record?.position)
        }
    }

    private func preferredGroup(_ vod: CmsVideo, flag: String?) -> PlayGroup? {
        let groups = vod.playGroups.filter { !$0.episodes.isEmpty }
        if let flag = flag, let g = groups.first(where: { $0.flag == flag }) { return g }
        // 优先直接可播的线路（m3u8/mp4），避免起播前还要等解析
        if let direct = groups.first(where: { g in g.episodes.contains { ParseResolver.playable($0.url) } }) {
            return direct
        }
        return groups.first
    }

    /// 播放线路池中的指定线路与集数；线路不属于当前影片时拒绝切换
    @discardableResult
    func play(line: AggregateLine, index: Int, position: Double = 0) -> Bool {
        guard let vod = line.vod, !line.episodes.isEmpty else { return false }
        guard lineMatchesCurrentFilm(line) else {
            toast("该线路不是同一部影片，已跳过")
            return false
        }
        let idx = min(max(index, 0), line.episodes.count - 1)
        play(vod: vod,
             flag: line.flag,
             episodes: line.episodes,
             index: idx,
             pool: aggregateLines,
             position: position > 0 ? position : nil)
        return true
    }

    /// 从 WatchRecord 解析应该从哪一集开始播：
    /// 优先按集名（如"第11集"）在 episodes 里匹配（跨源最稳），匹配不到再回退到 episodeIndex
    func resolveEpisodeIndex(episodes: [CmsEpisode], record: WatchRecord?) -> Int {
        guard !episodes.isEmpty, let record else { return 0 }
        if !record.episodeName.isEmpty, let idx = matchEpisodeIndex(episodes: episodes, remarks: record.episodeName) {
            return idx
        }
        return min(max(record.episodeIndex, 0), episodes.count - 1)
    }

    /// 按集名（含中文/阿拉伯数字）在 episode 列表里找最匹配的一集；匹配不到返回 nil
    func matchEpisodeIndex(episodes: [CmsEpisode], remarks: String) -> Int? {
        let trimmed = remarks.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { return nil }
        // 精确匹配（不同源可能用不同分隔符/前缀，如 "第11集" / "第11话" / "EP11" / "Ep.11"）
        if let exact = episodes.firstIndex(where: { $0.name.contains(trimmed) || trimmed.contains($0.name) }) {
            return exact
        }
        // 提取 remarks 中的数字，再在每个 episode.name 里找相同数字（按数字匹配最稳）
        if let n = Int(trimmed.replacingOccurrences(of: "[^0-9]", with: "", options: .regularExpression)), n > 0 {
            for (i, ep) in episodes.enumerated() {
                if let m = Int(ep.name.replacingOccurrences(of: "[^0-9]", with: "", options: .regularExpression)), m == n {
                    return i
                }
            }
            // 最后兜底：找第一个包含该数字的集名
            for (i, ep) in episodes.enumerated() where ep.name.contains("\(n)") { return i }
        }
        return nil
    }

    /// 自动切线冷却：1 秒内不重复切换，避免极端抖动
    func tryAutoSwitchGate() -> Bool {
        let now = Date()
        guard now.timeIntervalSince(autoSwitchLastAt) >= 1 else { return false }
        autoSwitchLastAt = now
        return true
    }

    // MARK: - 内部

    /// 并发搜索全部可搜索站点（分批限制并发数），结果带响应耗时
    private func searchAllSources(_ name: String, generation: Int) async -> [CmsVideo] {
        // 关闭过滤时遍历所有站点（忽略 canSearch 标记）
        let candidates = sites
        var found: [CmsVideo] = []
        var seen = Set<String>()
        let batchSize = 8
        var i = 0
        while i < candidates.count {
            if generation != aggregateGeneration { return found }
            let batch = Array(candidates[i..<min(i + batchSize, candidates.count)])
            i += batchSize
            let results: [CmsVideo] = await withTaskGroup(of: CmsVideo?.self) { group in
                for site in batch {
                    group.addTask {
                        let t0 = Date()
                        guard let list = try? await VodAPI.search(site, keyword: name) else { return nil }
                        // 同一个源里优先取严格同名（季数一致）的条目，没有才用模糊同名
                        let hit = list.first(where: { Aggregator.sameTitle($0.name, name) })
                            ?? list.first(where: { Aggregator.nameMatches($0.name, name) })
                        guard let hit else { return nil }
                        var v = hit
                        v.siteKey = site.key ?? site.title
                        v.siteName = site.title
                        v.speedMs = Int(Date().timeIntervalSince(t0) * 1000)
                        return v
                    }
                }
                var out: [CmsVideo] = []
                for await r in group { if let r = r { out.append(r) } }
                return out
            }
            for v in results {
                guard !v.vodId.isEmpty else { continue }
                if adultFilter && isAdult(v) { continue }
                if seen.insert(v.siteKey + "|" + v.vodId).inserted { found.append(v) }
            }
        }
        return found
    }

    /// 并发（3 路）拉取候选源详情，把线路合并进线路池
    private func fetchSourceDetails(_ items: [(video: CmsVideo, speed: Int, order: Int)],
                                    generation: Int) async {
        var index = 0
        while index < items.count {
            if generation != aggregateGeneration { return }
            let chunk = Array(items[index..<min(index + 3, items.count)])
            index += 3

            let targets: [(site: CmsSite, video: CmsVideo, speed: Int, order: Int)] = chunk.compactMap { item in
                guard let site = sites.first(where: { $0.key == item.video.siteKey }) else { return nil }
                return (site, item.video, item.speed, item.order)
            }

            let results: [(detail: CmsVideo, speed: Int, order: Int)] = await withTaskGroup(
                of: (CmsVideo, Int, Int)?.self
            ) { group in
                for target in targets {
                    group.addTask {
                        guard let detail = try? await VodAPI.detail(target.site, vodId: target.video.vodId),
                              !detail.playUrl.isEmpty else { return nil }
                        return (detail, target.speed, target.order)
                    }
                }
                var out: [(CmsVideo, Int, Int)] = []
                for await r in group { if let r = r { out.append(r) } }
                return out
            }

            if generation != aggregateGeneration { return }
            for r in results {
                mergeSource(r.detail, speed: r.speed, order: r.order)
            }
        }
    }

    /// 把某个源的线路合并进线路池（同源同 flag 只更新集数）
    private func mergeSource(_ vod: CmsVideo, speed: Int, order: Int) {
        let groups = vod.playGroups
        guard !groups.isEmpty else { return }
        for group in groups {
            let lineID = "\(vod.siteKey)|\(vod.vodId)|\(group.flag)"
            if let i = aggregateLines.firstIndex(where: { $0.id == lineID }) {
                if aggregateLines[i].episodes != group.episodes {
                    aggregateLines[i].episodes = group.episodes
                }
                aggregateLines[i].speedMs = min(aggregateLines[i].speedMs, speed)
                aggregateLines[i].vod = vod
            } else {
                // 同内容镜像源只保留最快的一条
                let dupKey = "\(sourceBase(vod.siteName))|\(vod.vodId)|\(group.flag)"
                let isDup = aggregateLines.contains {
                    "\(sourceBase($0.sourceName))|\($0.sourceId)|\($0.flag)" == dupKey
                }
                if isDup { continue }
                aggregateLines.append(AggregateLine(sourceKey: vod.siteKey,
                                                    sourceId: vod.vodId,
                                                    sourceName: vod.siteName,
                                                    flag: group.flag,
                                                    episodes: group.episodes,
                                                    speedMs: speed,
                                                    order: order,
                                                    vod: vod))
            }
        }
        sortPool()
    }

    /// 当前源（order = 0）固定最前，其余按源响应速度升序
    private func sortPool() {
        aggregateLines.sort { a, b in
            if a.order == 0 || b.order == 0 {
                if a.order != b.order { return a.order == 0 }
            }
            if a.speedMs != b.speedMs { return a.speedMs < b.speedMs }
            return a.order < b.order
        }
    }
}

/// 去掉站点名前缀的分组序号：13-非凡 -> 非凡
private func sourceBase(_ name: String) -> String {
    var t = name
    if let range = t.range(of: "^\\d+[-—－.、]\\s*", options: .regularExpression) {
        t.removeSubrange(range)
    }
    return t.lowercased()
}
