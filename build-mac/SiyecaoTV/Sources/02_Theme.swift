import SwiftUI
import AppKit

/// 纯 SwiftUI 的加载圈。
/// 不用 ProgressView：它背后是 NSProgressIndicator 这种平台视图，图片加载完被回收后
/// 若仍作为 responder 留在命中链里，鼠标点击/移动命中它就会崩（PlatformViewResponderBase → use-after-free）。
struct Spinner: View {
    var size: CGFloat = 16
    @State private var spin = false

    var body: some View {
        Circle()
            .trim(from: 0, to: 0.72)
            .stroke(Theme.accent, style: StrokeStyle(lineWidth: max(1.6, size * 0.12), lineCap: .round))
            .frame(width: size, height: size)
            .rotationEffect(.degrees(spin ? 360 : 0))
            .onAppear {
                withAnimation(.linear(duration: 0.9).repeatForever(autoreverses: false)) {
                    spin = true
                }
            }
    }
}

enum Theme {
    static let bg = Color(red: 0.039, green: 0.051, blue: 0.071)
    static let bgSoft = Color(red: 0.055, green: 0.071, blue: 0.094)
    static let sidebar = Color(red: 0.047, green: 0.059, blue: 0.082)
    static let card = Color(red: 0.086, green: 0.106, blue: 0.137)
    static let cardHover = Color(red: 0.118, green: 0.145, blue: 0.184)
    static let stroke = Color.white.opacity(0.07)
    static let accent = Color(red: 0.290, green: 0.878, blue: 0.573)
    static let accentDim = Color(red: 0.290, green: 0.878, blue: 0.573).opacity(0.16)
    static let gold = Color(red: 0.980, green: 0.749, blue: 0.302)
    static let text = Color.white.opacity(0.94)
    static let textDim = Color.white.opacity(0.58)
    static let textFaint = Color.white.opacity(0.36)
}

struct CloverLogo: View {
    var size: CGFloat = 30
    var color: Color = Theme.accent

    var body: some View {
        ZStack {
            ForEach(0..<4, id: \.self) { i in
                Circle()
                    .fill(color)
                    .frame(width: size * 0.52, height: size * 0.52)
                    .offset(coffset(i))
            }
            Circle()
                .fill(Color.black.opacity(0.25))
                .frame(width: size * 0.16, height: size * 0.16)
        }
        .frame(width: size, height: size)
        .shadow(color: color.opacity(0.5), radius: size * 0.25)
    }

    private func coffset(_ i: Int) -> CGSize {
        let d = size * 0.24
        switch i {
        case 0: return CGSize(width: 0, height: -d)
        case 1: return CGSize(width: d, height: 0)
        case 2: return CGSize(width: 0, height: d)
        default: return CGSize(width: -d, height: 0)
        }
    }
}

struct HoverScale: ViewModifier {
    var scale: CGFloat = 1.05

    func body(content: Content) -> some View {
        content
    }
}

struct PosterCard: View {
    var title: String
    var pic: String
    var remarks: String = ""
    var width: CGFloat = 168
    var height: CGFloat = 240
    var corner: CGFloat = 12
    /// 卡片上的播放入口（为 nil 则不显示）
    var onPlay: (() -> Void)? = nil
    /// 卡片右上角的投屏按钮（为 nil 则不显示）
    var onCast: (() -> Void)? = nil
    /// 卡片左上角的删除按钮（为 nil 则不显示）
    var onDelete: (() -> Void)? = nil
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        ZStack(alignment: .topLeading) {
            ZStack {
                ZStack(alignment: .bottomLeading) {
                    RemoteImage(url: pic, width: width, height: height, corner: corner)

                    LinearGradient(colors: [.clear, .black.opacity(0.78)],
                                   startPoint: .center, endPoint: .bottom)

                    VStack(alignment: .leading, spacing: 3) {
                        Text(title)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.white)
                            .lineLimit(1)
                        if !remarks.isEmpty {
                            Text(remarks)
                                .font(.system(size: 11))
                                .foregroundStyle(Theme.gold)
                                .lineLimit(1)
                        }
                    }
                    .padding(10)
                }
                .frame(width: width, height: height)
                .clipShape(RoundedRectangle(cornerRadius: corner, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: corner, style: .continuous)
                        .stroke(hover ? Theme.accent : Theme.stroke, lineWidth: hover ? 2 : 1)
                )
                .shadow(color: .black.opacity(0.3), radius: hover ? 14 : 6, y: 6)
                .contentShape(RoundedRectangle(cornerRadius: corner, style: .continuous))
                .onTapGesture { action() }

                if let onPlay = onPlay, hover {
                    Button(action: onPlay) {
                        Image(systemName: "play.fill")
                            .font(.system(size: 17, weight: .bold))
                            .foregroundStyle(.black)
                            .frame(width: 42, height: 42)
                            .background(Theme.accent.opacity(0.92), in: Circle())
                            .shadow(color: .black.opacity(0.45), radius: 8, y: 3)
                    }
                    .buttonStyle(.plain)
                }
            }
            .frame(width: width, height: height)
            .overlay(alignment: .topTrailing) {
                if false, let onCast = onCast, hover {
                    Button(action: onCast) {
                        Image(systemName: "airplayvideo")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.9))
                            .frame(width: 26, height: 26)
                            .background(.black.opacity(0.55), in: Circle())
                            .overlay(Circle().stroke(.white.opacity(0.22), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .padding(8)
                }
            }

            if let onDelete = onDelete, hover {
                Button(action: onDelete) {
                    Image(systemName: "trash.fill")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.white.opacity(0.85))
                        .frame(width: 26, height: 26)
                        .background(.black.opacity(0.55), in: Circle())
                        .overlay(Circle().stroke(.white.opacity(0.22), lineWidth: 1))
                }
                .buttonStyle(.plain)
                .padding(8)
            }
        }
        .frame(width: width, height: height)
        .onHover { hover = $0 }
        .animation(.spring(response: 0.26, dampingFraction: 0.75), value: hover)
    }
}

/// 从封面卡片直接投屏时选择目标设备
struct CastSheet: View {
    @EnvironmentObject private var app: AppState
    @Environment(\.dismiss) private var dismiss
    let target: CastTarget

    private var episodeName: String {
        guard target.index < target.episodes.count else { return "" }
        return target.episodes[target.index].name
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                Image(systemName: "airplayvideo")
                    .font(.system(size: 20))
                    .foregroundStyle(Theme.accent)
                VStack(alignment: .leading, spacing: 3) {
                    Text("在其它设备上播放")
                        .font(.system(size: 15, weight: .bold))
                        .foregroundStyle(Theme.text)
                    Text(episodeName.isEmpty ? target.vod.name : "\(target.vod.name) · \(episodeName)")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textDim)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                Button { dismiss() } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Theme.textDim)
                        .padding(8)
                        .background(Theme.card, in: Circle())
                }
                .buttonStyle(.plain)
            }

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
                                deviceRow(device)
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
        .task { await app.refreshRemoteDevices() }
    }

    private func deviceRow(_ device: RemoteDevice) -> some View {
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
        Task {
            let ok = await app.sendToDevice(device,
                                            vod: target.vod,
                                            flag: target.flag,
                                            episodes: target.episodes,
                                            index: target.index,
                                            position: target.position)
            if ok {
                app.castTarget = nil
                dismiss()
            }
        }
    }
}

/// 封面图内存缓存：切换分类或版块后封面视图被重建时直接复用，不再重新下载。
final class CoverImageCache: @unchecked Sendable {
    static let shared = CoverImageCache()

    private let cache = NSCache<NSString, NSImage>()

    private init() {
        cache.countLimit = 800
    }

    func image(for url: String) -> NSImage? {
        guard !url.isEmpty else { return nil }
        return cache.object(forKey: url as NSString)
    }

    func store(_ image: NSImage, for url: String) {
        guard !url.isEmpty else { return }
        cache.setObject(image, forKey: url as NSString)
    }
}

struct RemoteImage: View {
    var url: String
    var width: CGFloat
    var height: CGFloat
    var corner: CGFloat = 12

    @State private var image: NSImage?

    init(url: String, width: CGFloat, height: CGFloat, corner: CGFloat = 12) {
        self.url = url
        self.width = width
        self.height = height
        self.corner = corner
        // 已缓存的封面在首次渲染就显示，避免重建视图时闪回占位图。
        _image = State(initialValue: CoverImageCache.shared.image(for: url))
    }

    var body: some View {
        Group {
            if let image {
                Image(nsImage: image)
                    .resizable()
                    .aspectRatio(contentMode: .fill)
            } else {
                placeholder
            }
        }
        .frame(width: width, height: height)
        .clipShape(RoundedRectangle(cornerRadius: corner, style: .continuous))
        .animation(.easeOut(duration: 0.25), value: image != nil)
        .task(id: url) { await load() }
    }

    private func load() async {
        guard !url.isEmpty else {
            image = nil
            return
        }
        if let cached = CoverImageCache.shared.image(for: url) {
            image = cached
            return
        }
        do {
            let data = try await HTTP.imageData(url)
            guard !Task.isCancelled, let decoded = NSImage(data: data) else { return }
            CoverImageCache.shared.store(decoded, for: url)
            image = decoded
        } catch {
            if !Task.isCancelled, image == nil { image = nil }
        }
    }

    private var placeholder: some View {
        ZStack {
            LinearGradient(colors: [Theme.card, Theme.bgSoft],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            CloverLogo(size: 34, color: Theme.textFaint)
        }
    }
}

struct Chip: View {
    var text: String
    var selected: Bool
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        Button(action: action) {
            Text(text)
                .font(.system(size: 12.5, weight: selected ? .semibold : .regular))
                .foregroundStyle(selected ? .black : Theme.text.opacity(0.8))
                .padding(.horizontal, 14)
                .padding(.vertical, 7)
                .background(
                    Capsule().fill(selected ? Theme.accent : (hover ? Theme.cardHover : Theme.card))
                )
                .overlay(Capsule().stroke(Theme.stroke, lineWidth: selected ? 0 : 1))
        }
        .buttonStyle(.plain)
    }
}

struct ClearAllButton: View {
    var title: String
    var action: () -> Void

    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: "trash")
                    .font(.system(size: 10.5, weight: .semibold))
                Text(title)
                    .font(.system(size: 11.5, weight: .semibold))
            }
            .foregroundStyle(hover ? Theme.gold : Theme.textDim)
            .padding(.horizontal, 11)
            .padding(.vertical, 6)
            .background(hover ? Theme.gold.opacity(0.12) : Theme.card, in: Capsule())
            .overlay(Capsule().stroke(hover ? Theme.gold.opacity(0.32) : Theme.stroke, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
    }
}

struct SectionTitle: View {
    var text: String
    var trailing: String? = nil

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            RoundedRectangle(cornerRadius: 2)
                .fill(Theme.accent)
                .frame(width: 4, height: 17)
            Text(text)
                .font(.system(size: 18, weight: .bold))
                .foregroundStyle(Theme.text)
            Spacer()
            if let trailing = trailing {
                Text(trailing)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textDim)
            }
        }
    }
}

struct EmptyState: View {
    var icon: String = "film.stack"
    var title: String
    var message: String = ""

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: icon)
                .font(.system(size: 42, weight: .light))
                .foregroundStyle(Theme.textFaint)
            Text(title)
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(Theme.textDim)
            if !message.isEmpty {
                Text(message)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textFaint)
                    .multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 60)
    }
}

struct LoadingBlock: View {
    var text: String = "正在加载…"

    var body: some View {
        VStack(spacing: 14) {
            Spinner(size: 22)
            Text(text)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textDim)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 70)
    }
}

struct ToastBanner: View {
    var text: String

    var body: some View {
        Text(text)
            .font(.system(size: 13, weight: .medium))
            .foregroundStyle(.white)
            .padding(.horizontal, 18)
            .padding(.vertical, 10)
            // 不用 .ultraThinMaterial：它背后是 NSVisualEffectView 这种平台视图，
            // 在 SwiftUI 命中测试里会被 NSViewResponder.platformCurrentEvent 访问，
            // 这版 macOS 上鼠标一移动/点击就崩（PlatformViewResponderBase.containsGlobalPoints）。
            .background(Color.black.opacity(0.82), in: Capsule())
            .overlay(Capsule().stroke(Theme.stroke, lineWidth: 1))
            .shadow(color: .black.opacity(0.4), radius: 16, y: 8)
            .transition(.opacity.combined(with: .move(edge: .bottom)))
    }
}

struct GlassPanel: ViewModifier {
    var corner: CGFloat = 14
    func body(content: Content) -> some View {
        content
            .background(Theme.card.opacity(0.7), in: RoundedRectangle(cornerRadius: corner, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: corner, style: .continuous)
                    .stroke(Theme.stroke, lineWidth: 1)
            )
    }
}

extension View {
    func glassPanel(corner: CGFloat = 14) -> some View { modifier(GlassPanel(corner: corner)) }

    func thinScroll() -> some View { self }
}

struct BackdropImage: View {
    var url: String

    var body: some View {
        GeometryReader { geo in
            AsyncImage(url: URL(string: url)) { phase in
                switch phase {
                case .success(let image):
                    image
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped()
                default:
                    ZStack {
                        LinearGradient(colors: [Theme.card, Theme.bgSoft],
                                       startPoint: .topLeading, endPoint: .bottomTrailing)
                        CloverLogo(size: 46, color: Theme.textFaint)
                    }
                }
            }
        }
    }
}
