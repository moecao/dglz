import Foundation
import AppKit

// MARK: - 自有更新源（GitHub Releases）
//
// 发布规则：tag 为 v1.6.0 形式，资源里放上 macOS 的 dmg，例如
// 四叶草TV-macOS-1.6.0.dmg。客户端只挑比当前版本新的正式 release。

extension AppState {

    static let updateRepo = "277383761/siyecao-tv-app"

    static var currentAppVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "1.0.0"
    }

    static func isNewerVersion(_ candidate: String, than current: String) -> Bool {
        let a = candidate.split(separator: ".").compactMap { Int($0) }
        let b = current.split(separator: ".").compactMap { Int($0) }
        guard !a.isEmpty else { return false }
        for i in 0..<max(a.count, b.count) {
            let x = i < a.count ? a[i] : 0
            let y = i < b.count ? b[i] : 0
            if x != y { return x > y }
        }
        return false
    }

    /// 静默检查：启动时调用；manual = 设置页手动点击
    func checkForUpdate(manual: Bool) {
        guard !updateChecking else { return }
        updateChecking = true
        Task { @MainActor in
            defer { updateChecking = false }
            do {
                guard let url = URL(string: "https://api.github.com/repos/\(Self.updateRepo)/releases?per_page=30") else { return }
                var req = URLRequest(url: url)
                req.timeoutInterval = 20
                req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
                let (data, _) = try await URLSession.shared.data(for: req)
                let list = try JSONSerialization.jsonObject(with: data) as? [[String: Any]] ?? []
                let current = Self.currentAppVersion
                for rel in list {
                    if (rel["draft"] as? Bool) == true || (rel["prerelease"] as? Bool) == true { continue }
                    let tag = (rel["tag_name"] as? String ?? "").trimmingCharacters(in: CharacterSet(charactersIn: "vV"))
                    guard Self.isNewerVersion(tag, than: current) else { continue }
                    let assets = rel["assets"] as? [[String: Any]] ?? []
                    guard let dmg = assets.first(where: { (($0["name"] as? String) ?? "").lowercased().hasSuffix(".dmg") }),
                          let link = dmg["browser_download_url"] as? String,
                          let download = URL(string: link) else { continue }
                    self.updateVersion = tag
                    self.updateNotes = (rel["body"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    self.updateURL = download
                    self.toast("发现新版本 \(tag)，可在「设置 → 关于」中更新")
                    return
                }
                if manual { self.toast("当前已是最新版本 \(current)") }
            } catch {
                if manual { self.toast("检查更新失败：\(error.localizedDescription)") }
            }
        }
    }

    /// 下载 dmg 到「下载」目录并打开，用户拖入 Applications 即完成更新
    func downloadUpdate() {
        guard let url = updateURL, !updateDownloading else { return }
        updateDownloading = true
        Task { @MainActor in
            defer { updateDownloading = false }
            do {
                let (tmp, _) = try await URLSession.shared.download(from: url)
                let dir = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first!
                let dest = dir.appendingPathComponent("四叶草TV-\(updateVersion).dmg")
                try? FileManager.default.removeItem(at: dest)
                try FileManager.default.moveItem(at: tmp, to: dest)
                NSWorkspace.shared.activateFileViewerSelecting([dest])
                NSWorkspace.shared.open(dest)
                toast("更新包已下载，拖入「应用程序」即可完成更新")
            } catch {
                toast("下载更新失败：\(error.localizedDescription)")
            }
        }
    }
}
