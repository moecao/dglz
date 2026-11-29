import SwiftUI

struct LibraryView: View {
    @EnvironmentObject private var app: AppState

    @State private var showFavorites = true

    private let pad: CGFloat = 34
    private let columns = [GridItem(.adaptive(minimum: 158, maximum: 188), spacing: 16)]

    var body: some View {
        PageScrollView {
            VStack(alignment: .leading, spacing: 0) {
                AppTopBar()
                header

                HStack(spacing: 8) {
                    Chip(text: "收藏 \(app.favorites.count)", selected: showFavorites) { showFavorites = true }
                    Chip(text: "历史 \(app.history.count)", selected: !showFavorites) { showFavorites = false }
                    Spacer()
                    if showFavorites && !app.favorites.isEmpty {
                        ClearAllButton(title: "清空收藏") { app.clearFavorites() }
                    } else if !showFavorites && !app.history.isEmpty {
                        ClearAllButton(title: "清空记录") {
                            app.clearHistory()
                            app.toast("播放记录已清空")
                        }
                    }
                }
                .padding(.horizontal, pad)
                .padding(.bottom, 6)

                if showFavorites {
                    if app.favorites.isEmpty {
                        EmptyState(icon: "heart", title: "还没有收藏", message: "在详情页点击心形按钮即可收藏")
                    } else {
                        LazyVGrid(columns: columns, alignment: .leading, spacing: 22) {
                            ForEach(app.favorites) { v in
                                favoriteCard(v)
                            }
                        }
                        .padding(.horizontal, pad)
                        .padding(.top, 16)
                        .padding(.bottom, 40)
                    }
                } else {
                    if app.history.isEmpty {
                        EmptyState(icon: "clock", title: "还没有观看记录", message: "播放后会自动记录进度")
                    } else {
                        VStack(spacing: 10) {
                            ForEach(app.history) { rec in
                                HistoryRow(record: rec) {
                                    app.openDetail(rec.vod)
                                }
                            }
                        }
                        .padding(.horizontal, pad)
                        .padding(.top, 16)
                        .padding(.bottom, 40)
                    }
                }
            }
        }
    }

    private func favoriteCard(_ video: CmsVideo) -> some View {
        let record = app.historyRecord(for: video)
        return PosterCard(title: video.name, pic: video.pic,
                          remarks: favoriteRemarks(video, record: record),
                          onPlay: { app.quickPlay(video, record: record) },
                          onCast: { app.prepareCast(video, record: record) }) {
            app.openDetail(video)
        }
    }

    private func favoriteRemarks(_ video: CmsVideo, record: WatchRecord?) -> String {
        guard let record else { return video.remarks }
        let episode = record.episodeName.isEmpty ? "第 \(record.episodeIndex + 1) 集" : record.episodeName
        guard record.position > 0 else { return episode }
        let seconds = Int(record.position)
        return String(format: "看到 %02d:%02d · %@", seconds / 60, seconds % 60, episode)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("我的")
                .font(.system(size: 27, weight: .heavy))
                .foregroundStyle(Theme.text)
            Text("收藏与观看记录")
                .font(.system(size: 12))
                .foregroundStyle(Theme.textDim)
        }
        .padding(.horizontal, pad)
        .padding(.top, 18)
        .padding(.bottom, 16)
    }
}

struct HistoryRow: View {
    var record: WatchRecord
    var action: () -> Void

    @State private var hover = false

    private var progressText: String {
        let epText = record.episodeName.isEmpty ? "第 \(record.episodeIndex + 1) 集" : record.episodeName
        if record.position > 0 {
            let s = Int(record.position)
            return String(format: "看到 %02d:%02d · %@", s / 60, s % 60, epText)
        }
        return epText
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 14) {
                RemoteImage(url: record.vod.pic, width: 78, height: 108, corner: 8)
                    .frame(width: 78, height: 108)
                VStack(alignment: .leading, spacing: 6) {
                    Text(record.vod.name)
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                    Text(progressText)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textDim)
                    Text(record.vod.siteName)
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textFaint)
                }
                Spacer()
                Image(systemName: "play.circle.fill")
                    .font(.system(size: 24))
                    .foregroundStyle(hover ? Theme.accent : Theme.textFaint)
            }
            .padding(10)
            .background(
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .fill(hover ? Theme.cardHover : Theme.card.opacity(0.6))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .stroke(Theme.stroke, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }
}
