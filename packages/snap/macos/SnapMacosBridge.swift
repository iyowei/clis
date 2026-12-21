import AppKit
import CoreGraphics
import Foundation
import ScreenCaptureKit

public typealias SnapGlobalEscFn = @convention(c) (UnsafeMutableRawPointer?) -> Void

private final class SnapGlobalEscToken {
    let monitor: Any
    let callback: SnapGlobalEscFn
    let ctx: UnsafeMutableRawPointer?

    init(monitor: Any, callback: @escaping SnapGlobalEscFn, ctx: UnsafeMutableRawPointer?) {
        self.monitor = monitor
        self.callback = callback
        self.ctx = ctx
    }
}

/// 现代 macOS 14+ 激活路径: 仅调用非弃用的 `NSRunningApplication.activate(options: [.activateAllWindows])` 与 `NSApp.activate()`.
@_cdecl("snap_activate_app_modern")
public func snapActivateAppModern() {
    NSRunningApplication.current.activate(options: [.activateAllWindows])
    if #available(macOS 14.0, *) {
        NSApp.activate()
    }
}

/// 安装会话级全局 `Esc` 按键观察器 (仅在截屏覆盖窗显示期间挂载, 退出后立即卸载):
/// 即使 macOS 协同激活尚未把键盘焦点交给覆盖窗, `addGlobalMonitorForEvents` 也会把发往底层应用的 `Esc`
/// 立即转告 `snap` 退出, 且本应用已有焦点时不会重复触发.
@_cdecl("snap_install_global_esc_monitor")
public func snapInstallGlobalEscMonitor(
    _ callback: SnapGlobalEscFn?,
    _ ctx: UnsafeMutableRawPointer?
) -> UnsafeMutableRawPointer? {
    guard let callback = callback else {
        return nil
    }
    let monitor = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { event in
        // macOS virtual keyCode 53 == Escape; 忽略带 Cmd/Ctrl/Option 修饰键的组合键
        let mods = event.modifierFlags.intersection([.command, .control, .option])
        if event.keyCode == 53 && mods.isEmpty {
            callback(ctx)
        }
    }
    guard let monitor = monitor else {
        return nil
    }
    let holder = SnapGlobalEscToken(monitor: monitor, callback: callback, ctx: ctx)
    return Unmanaged.passRetained(holder).toOpaque()
}

/// 卸载会话级全局 `Esc` 观察器并释放句柄.
@_cdecl("snap_remove_global_esc_monitor")
public func snapRemoveGlobalEscMonitor(_ rawToken: UnsafeMutableRawPointer?) {
    guard let rawToken = rawToken else {
        return
    }
    let holder = Unmanaged<SnapGlobalEscToken>.fromOpaque(rawToken).takeRetainedValue()
    NSEvent.removeMonitor(holder.monitor)
}

// MARK: - Native ScreenCaptureKit (macOS 14+) Capture Bridge

private final class ShareableContentCache {
    static let shared = ShareableContentCache()
    private let lock = NSLock()
    private var cachedContent: AnyObject?
    private var cachedAt: CFAbsoluteTime = 0

    @available(macOS 14.0, *)
    func get(maxAgeSecs: Double, timeoutMs: Int) -> SCShareableContent? {
        let now = CFAbsoluteTimeGetCurrent()
        if maxAgeSecs > 0 {
            lock.lock()
            let hit = (now - cachedAt <= maxAgeSecs) ? (cachedContent as? SCShareableContent) : nil
            lock.unlock()
            if let hit = hit {
                return hit
            }
        }

        let sem = DispatchSemaphore(value: 0)
        let resLock = NSLock()
        var result: SCShareableContent?
        var done = false

        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { content, error in
            resLock.lock()
            if !done {
                if error == nil {
                    result = content
                }
                done = true
                sem.signal()
            }
            resLock.unlock()
        }

        _ = sem.wait(timeout: .now() + .milliseconds(max(200, timeoutMs)))
        resLock.lock()
        let fetched = result
        done = true
        resLock.unlock()

        if let fetched = fetched {
            lock.lock()
            cachedContent = fetched
            cachedAt = CFAbsoluteTimeGetCurrent()
            lock.unlock()
        }
        return fetched
    }
}

private func displayPixelScale(_ displayId: CGDirectDisplayID, logicalWidth: Double) -> Double {
    guard logicalWidth > 0 else { return 1.0 }
    if let mode = CGDisplayCopyDisplayMode(displayId) {
        let pw = Double(mode.pixelWidth)
        if pw > 0 {
            return max(1.0, pw / logicalWidth)
        }
    }
    return 1.0
}

@available(macOS 14.0, *)
private func captureImageWithTimeout(
    filter: SCContentFilter,
    config: SCStreamConfiguration,
    timeoutMs: Int
) -> CGImage? {
    let sem = DispatchSemaphore(value: 0)
    let lock = NSLock()
    var outImg: CGImage?
    var done = false

    SCScreenshotManager.captureImage(contentFilter: filter, configuration: config) { image, _ in
        lock.lock()
        if !done {
            outImg = image
            done = true
            sem.signal()
        }
        lock.unlock()
    }

    _ = sem.wait(timeout: .now() + .milliseconds(max(200, timeoutMs)))
    lock.lock()
    let img = outImg
    done = true
    lock.unlock()
    return img
}

/// 批量并行抓取全部指定显示器 (`ScreenCaptureKit` 原生 `SCScreenshotManager`, 共享单次 `SCShareableContent` 查询).
/// `outImages` 写入 retained `CGImageRef` (调用方负责 `CFRelease`), 返回成功抓取数量.
@_cdecl("snap_sck_capture_displays")
public func snapSckCaptureDisplays(
    _ displayIds: UnsafePointer<UInt32>?,
    _ widthsPx: UnsafePointer<Int32>?,
    _ heightsPx: UnsafePointer<Int32>?,
    _ count: Int32,
    _ excludePid: Int32,
    _ timeoutMs: Int32,
    _ outImages: UnsafeMutablePointer<UnsafeRawPointer?>?
) -> Int32 {
    guard #available(macOS 14.0, *),
          let displayIds = displayIds,
          let widthsPx = widthsPx,
          let heightsPx = heightsPx,
          let outImages = outImages,
          count > 0
    else {
        return 0
    }

    let n = Int(count)
    for i in 0..<n {
        outImages[i] = nil
    }

    let waitMs = max(500, Int(timeoutMs))
    guard let content = ShareableContentCache.shared.get(maxAgeSecs: 0, timeoutMs: min(waitMs, 1500)) else {
        return 0
    }

    let excludedWindows: [SCWindow] = excludePid > 0
        ? content.windows.filter { $0.owningApplication?.processID == excludePid }
        : []

    if n == 1 {
        let did = displayIds[0]
        guard let disp = content.displays.first(where: { $0.displayID == did }) ?? content.displays.first else {
            return 0
        }
        let filter = SCContentFilter(display: disp, excludingWindows: excludedWindows)
        let cfg = SCStreamConfiguration()
        cfg.width = max(1, Int(widthsPx[0]))
        cfg.height = max(1, Int(heightsPx[0]))
        cfg.showsCursor = false
        cfg.capturesAudio = false
        cfg.captureResolution = .best
        guard let img = captureImageWithTimeout(filter: filter, config: cfg, timeoutMs: waitMs) else {
            return 0
        }
        outImages[0] = UnsafeRawPointer(Unmanaged.passRetained(img).toOpaque())
        return 1
    }

    let group = DispatchGroup()
    let writeLock = NSLock()
    var results = [CGImage?](repeating: nil, count: n)

    for i in 0..<n {
        let did = displayIds[i]
        let w = max(1, Int(widthsPx[i]))
        let h = max(1, Int(heightsPx[i]))
        guard let disp = content.displays.first(where: { $0.displayID == did }) else {
            continue
        }
        let filter = SCContentFilter(display: disp, excludingWindows: excludedWindows)
        let cfg = SCStreamConfiguration()
        cfg.width = w
        cfg.height = h
        cfg.showsCursor = false
        cfg.capturesAudio = false
        cfg.captureResolution = .best
        group.enter()
        SCScreenshotManager.captureImage(contentFilter: filter, configuration: cfg) { image, _ in
            if let image = image {
                writeLock.lock()
                results[i] = image
                writeLock.unlock()
            }
            group.leave()
        }
    }

    _ = group.wait(timeout: .now() + .milliseconds(waitMs))
    writeLock.lock()
    let snapshot = results
    writeLock.unlock()

    var capturedCount: Int32 = 0
    for i in 0..<n {
        if let img = snapshot[i] {
            outImages[i] = UnsafeRawPointer(Unmanaged.passRetained(img).toOpaque())
            capturedCount += 1
        }
    }
    return capturedCount
}

/// 通过 `SCContentFilter(desktopIndependentWindow:)` 单独抓取无桌面壁纸、无外部阴影的独立透明窗口图像.
/// 返回 retained `CGImageRef` (调用方负责 `CFRelease`).
@_cdecl("snap_sck_capture_window")
public func snapSckCaptureWindow(
    _ windowId: UInt32,
    _ timeoutMs: Int32
) -> UnsafeRawPointer? {
    guard #available(macOS 14.0, *), windowId > 0 else {
        return nil
    }
    let waitMs = max(500, Int(timeoutMs))
    guard let content = ShareableContentCache.shared.get(maxAgeSecs: 0, timeoutMs: min(waitMs, 1500)) else {
        return nil
    }
    guard let scWin = content.windows.first(where: { $0.windowID == windowId }) else {
        return nil
    }
    let frame = scWin.frame
    guard frame.width >= 1.0, frame.height >= 1.0 else {
        return nil
    }
    let cx = frame.midX
    let cy = frame.midY
    let disp = content.displays.first(where: { $0.frame.contains(CGPoint(x: cx, y: cy)) })
        ?? content.displays.first
    let scale = disp.map { displayPixelScale($0.displayID, logicalWidth: Double($0.frame.width)) } ?? 2.0

    let filter = SCContentFilter(desktopIndependentWindow: scWin)
    let cfg = SCStreamConfiguration()
    cfg.width = max(1, Int((Double(frame.width) * scale).rounded()))
    cfg.height = max(1, Int((Double(frame.height) * scale).rounded()))
    cfg.showsCursor = false
    cfg.capturesAudio = false
    cfg.ignoreShadowsSingleWindow = true
    cfg.captureResolution = .best

    guard let img = captureImageWithTimeout(filter: filter, config: cfg, timeoutMs: waitMs) else {
        return nil
    }
    return UnsafeRawPointer(Unmanaged.passRetained(img).toOpaque())
}

/// 通过 `ScreenCaptureKit` 仅抓取指定全局逻辑矩形区域 (供长截图 9Hz 定时采集复用短时 `SCShareableContent` 缓存,
/// 自动排除自身引导框与 HUD 窗口). 返回 retained `CGImageRef` (调用方负责 `CFRelease`).
@_cdecl("snap_sck_capture_rect")
public func snapSckCaptureRect(
    _ x: Double,
    _ y: Double,
    _ w: Double,
    _ h: Double,
    _ excludePid: Int32,
    _ timeoutMs: Int32
) -> UnsafeRawPointer? {
    guard #available(macOS 14.0, *),
          x.isFinite, y.isFinite, w.isFinite, h.isFinite,
          w >= 1.0, h >= 1.0
    else {
        return nil
    }
    let waitMs = max(400, Int(timeoutMs))
    guard let content = ShareableContentCache.shared.get(maxAgeSecs: 2.5, timeoutMs: min(waitMs, 1000)) else {
        return nil
    }

    let reqRect = CGRect(x: x, y: y, width: w, height: h)
    let center = CGPoint(x: reqRect.midX, y: reqRect.midY)
    guard let disp = content.displays.first(where: { $0.frame.contains(center) })
        ?? content.displays.first(where: { $0.frame.intersects(reqRect) })
        ?? content.displays.first
    else {
        return nil
    }

    let clipped = reqRect.intersection(disp.frame)
    guard !clipped.isNull, clipped.width >= 1.0, clipped.height >= 1.0 else {
        return nil
    }
    let localRect = CGRect(
        x: clipped.origin.x - disp.frame.origin.x,
        y: clipped.origin.y - disp.frame.origin.y,
        width: clipped.width,
        height: clipped.height
    )
    let scale = displayPixelScale(disp.displayID, logicalWidth: Double(disp.frame.width))
    let excludedWindows: [SCWindow] = excludePid > 0
        ? content.windows.filter { $0.owningApplication?.processID == excludePid }
        : []

    let filter = SCContentFilter(display: disp, excludingWindows: excludedWindows)
    let cfg = SCStreamConfiguration()
    cfg.sourceRect = localRect
    cfg.width = max(1, Int((Double(localRect.width) * scale).rounded()))
    cfg.height = max(1, Int((Double(localRect.height) * scale).rounded()))
    cfg.showsCursor = false
    cfg.capturesAudio = false
    cfg.captureResolution = .best

    guard let img = captureImageWithTimeout(filter: filter, config: cfg, timeoutMs: waitMs) else {
        return nil
    }
    return UnsafeRawPointer(Unmanaged.passRetained(img).toOpaque())
}
