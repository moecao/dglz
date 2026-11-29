import SwiftUI
import AppKit

@main
struct SiyecaoApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @StateObject private var app = AppState.shared

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(app)
                .preferredColorScheme(.dark)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1320, height: 840)
        .windowResizability(.automatic)
        .commands {
            CommandGroup(replacing: .newItem) {}
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
        DispatchQueue.main.async {
            for w in NSApp.windows {
                w.isMovableByWindowBackground = true
                w.titlebarAppearsTransparent = true
                w.backgroundColor = NSColor(red: 0.039, green: 0.051, blue: 0.071, alpha: 1)
                // 关闭鼠标移动事件：SwiftUI 的 NSHostingView.mouseMoved → HoverEventDispatcher
                // 会遍历响应者做命中测试，命中平台视图时这版 macOS 会崩在
                // NSViewResponder.platformCurrentEvent → MainActor.assumeIsolated。
                // 界面上没有任何 hover 效果，关掉不影响外观。
                w.acceptsMouseMovedEvents = false
                // 允许缩小到很小；置顶偏好持久化，启动时恢复
                w.contentMinSize = NSSize(width: 520, height: 360)
                w.level = UserDefaults.standard.bool(forKey: "alwaysOnTop") ? .floating : .normal
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}
