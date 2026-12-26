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

/// 现代 macOS 14+ 协同激活路径: 直接使用 `NSApp.activate()`.
@_cdecl("snap_activate_app_modern")
public func snapActivateAppModern() {
    if #available(macOS 14.0, *) {
        NSApp.activate()
    } else {
        NSRunningApplication.current.activate(options: [.activateAllWindows])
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
    private var cachedFilters: [String: AnyObject] = [:]

    func invalidate() {
        lock.lock()
        cachedContent = nil
        cachedAt = 0
        cachedFilters.removeAll()
        lock.unlock()
    }

    @available(macOS 14.0, *)
    func cachedFilter(key: String) -> SCContentFilter? {
        lock.lock()
        let filter = cachedFilters[key] as? SCContentFilter
        lock.unlock()
        return filter
    }

    @available(macOS 14.0, *)
    func storeFilter(key: String, filter: SCContentFilter) {
        lock.lock()
        if cachedFilters.count >= 16 {
            cachedFilters.removeAll()
        }
        cachedFilters[key] = filter
        lock.unlock()
    }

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
            cachedFilters.removeAll()
            lock.unlock()
        }
        return fetched
    }
}

/// 预热 ScreenCaptureKit 与 `replayd` 捕获管线 (仅在已获录屏权限时由热待机后台线程调用):
/// 通过一次 16×16 微型捕获将首次真实 4K 热唤醒抓屏从 ~120ms 压降至 ~30ms.
@_cdecl("snap_sck_warmup")
public func snapSckWarmup(_ displayId: UInt32, _ excludePid: Int32) {
    guard #available(macOS 14.0, *) else {
        return
    }
    guard let content = ShareableContentCache.shared.get(maxAgeSecs: 30.0, timeoutMs: 1500) else {
        return
    }
    guard let disp = (displayId > 0 ? content.displays.first(where: { $0.displayID == displayId }) : nil)
        ?? content.displays.first
    else {
        return
    }
    let selfApps = excludePid > 0
        ? content.applications.filter { $0.processID == excludePid }
        : []
    let filter: SCContentFilter
    if !selfApps.isEmpty {
        filter = SCContentFilter(display: disp, excludingApplications: selfApps, exceptingWindows: [])
        ShareableContentCache.shared.storeFilter(key: "\(disp.displayID):\(excludePid)", filter: filter)
    } else {
        filter = SCContentFilter(display: disp, excludingApplications: [], exceptingWindows: [])
    }
    let cfg = SCStreamConfiguration()
    cfg.width = 16
    cfg.height = 16
    cfg.showsCursor = false
    cfg.capturesAudio = false
    _ = captureImageWithTimeout(filter: filter, config: cfg, timeoutMs: 1500)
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

@available(macOS 14.0, *)
private func buildDisplayFilter(
    content: SCShareableContent,
    displayId: UInt32,
    excludePid: Int32
) -> (SCContentFilter?, Bool) {
    guard let disp = content.displays.first(where: { $0.displayID == displayId })
        ?? (content.displays.count == 1 ? content.displays.first : nil)
    else {
        return (nil, false)
    }
    if excludePid > 0 {
        let key = "\(disp.displayID):\(excludePid)"
        if let cached = ShareableContentCache.shared.cachedFilter(key: key) {
            return (cached, true)
        }
        let selfApps = content.applications.filter { $0.processID == excludePid }
        if !selfApps.isEmpty {
            let filter = SCContentFilter(display: disp, excludingApplications: selfApps, exceptingWindows: [])
            ShareableContentCache.shared.storeFilter(key: key, filter: filter)
            return (filter, true)
        }
        let excludedWindows = content.windows.filter { $0.owningApplication?.processID == excludePid }
        return (SCContentFilter(display: disp, excludingWindows: excludedWindows), false)
    }
    return (SCContentFilter(display: disp, excludingWindows: []), true)
}

@available(macOS 14.0, *)
private func captureDisplayOnce(
    content: SCShareableContent,
    displayIds: UnsafePointer<UInt32>,
    widthsPx: UnsafePointer<Int32>,
    heightsPx: UnsafePointer<Int32>,
    n: Int,
    excludePid: Int32,
    waitMs: Int,
    outImages: UnsafeMutablePointer<UnsafeRawPointer?>
) -> Int32 {
    if n == 1 {
        let (filterOpt, _) = buildDisplayFilter(content: content, displayId: displayIds[0], excludePid: excludePid)
        guard let filter = filterOpt else {
            return 0
        }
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
        let (filterOpt, _) = buildDisplayFilter(content: content, displayId: displayIds[i], excludePid: excludePid)
        guard let filter = filterOpt else {
            continue
        }
        let cfg = SCStreamConfiguration()
        cfg.width = max(1, Int(widthsPx[i]))
        cfg.height = max(1, Int(heightsPx[i]))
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

/// 批量并行抓取全部指定显示器 (`ScreenCaptureKit` 原生 `SCScreenshotManager`, 热待机模式复用短时缓存的 `SCShareableContent` 与 `excludingApplications` 过滤器).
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
    let useWarmCache = excludePid > 0
    var maxAge: Double = useWarmCache ? 30.0 : 0.0
    var contentOpt = ShareableContentCache.shared.get(maxAgeSecs: maxAge, timeoutMs: min(waitMs, 1500))
    if useWarmCache, let content = contentOpt {
        // 若缓存内缺少当前显示器或自身应用尚未登记 (首次置前叠加窗后须刷新一次以缓存 `excludingApplications`), 立即强制刷新一次
        let allDisplaysPresent = (0..<n).allSatisfy { idx in
            let did = displayIds[idx]
            return content.displays.contains(where: { $0.displayID == did }) || content.displays.count == 1
        }
        let hasSelfApp = content.applications.contains(where: { $0.processID == excludePid })
        if !allDisplaysPresent || !hasSelfApp {
            maxAge = 0.0
            contentOpt = ShareableContentCache.shared.get(maxAgeSecs: 0, timeoutMs: min(waitMs, 1500))
        }
    }

    guard let content = contentOpt else {
        return 0
    }

    let captured = captureDisplayOnce(
        content: content,
        displayIds: displayIds,
        widthsPx: widthsPx,
        heightsPx: heightsPx,
        n: n,
        excludePid: excludePid,
        waitMs: waitMs,
        outImages: outImages
    )
    if captured < Int32(n) && useWarmCache && maxAge > 0 {
        for i in 0..<n {
            if let old = outImages[i] {
                Unmanaged<CGImage>.fromOpaque(old).release()
                outImages[i] = nil
            }
        }
        ShareableContentCache.shared.invalidate()
        if let fresh = ShareableContentCache.shared.get(maxAgeSecs: 0, timeoutMs: min(waitMs, 1500)) {
            return captureDisplayOnce(
                content: fresh,
                displayIds: displayIds,
                widthsPx: widthsPx,
                heightsPx: heightsPx,
                n: n,
                excludePid: excludePid,
                waitMs: waitMs,
                outImages: outImages
            )
        }
    }
    return captured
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

    let filter = SCContentFilter(desktopIndependentWindow: scWin)
    let contentRect = filter.contentRect
    let baseSize = (contentRect.width >= 1.0 && contentRect.height >= 1.0)
        ? contentRect.size
        : frame.size
    let filterScale = Double(filter.pointPixelScale)
    let scale = (filterScale.isFinite && filterScale > 0.0)
        ? filterScale
        : (disp.map { displayPixelScale($0.displayID, logicalWidth: Double($0.frame.width)) } ?? 2.0)

    let cfg = SCStreamConfiguration()
    cfg.width = max(1, Int((Double(baseSize.width) * scale).rounded()))
    cfg.height = max(1, Int((Double(baseSize.height) * scale).rounded()))
    cfg.scalesToFit = true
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
/// 自动排除自身引导框与 HUD 窗口).
/// 为避免非整数逻辑点 `sourceRect` 触发 `ScreenCaptureKit` 双线性重采样导致文字变形/发虚,
/// 这里将 `sourceRect` 向外取整到包含目标区域的整数逻辑点矩形, 并返回精确物理像素裁剪偏移 `(outCropX, outCropY, outCropW, outCropH)`.
/// 返回 retained `CGImageRef` (调用方负责 `CFRelease`).
@_cdecl("snap_sck_capture_rect")
public func snapSckCaptureRect(
    _ x: Double,
    _ y: Double,
    _ w: Double,
    _ h: Double,
    _ excludePid: Int32,
    _ timeoutMs: Int32,
    _ outCropX: UnsafeMutablePointer<Int32>?,
    _ outCropY: UnsafeMutablePointer<Int32>?,
    _ outCropW: UnsafeMutablePointer<Int32>?,
    _ outCropH: UnsafeMutablePointer<Int32>?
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
    let dispW = Double(disp.frame.width)
    let dispH = Double(disp.frame.height)
    let localMinX = max(0.0, Double(clipped.origin.x - disp.frame.origin.x))
    let localMinY = max(0.0, Double(clipped.origin.y - disp.frame.origin.y))
    let localMaxX = min(dispW, Double(clipped.maxX - disp.frame.origin.x))
    let localMaxY = min(dispH, Double(clipped.maxY - disp.frame.origin.y))
    let scale = displayPixelScale(disp.displayID, logicalWidth: dispW)

    // 期望的精确物理像素裁剪区域
    let wantPxX = Int((localMinX * scale).rounded())
    let wantPxY = Int((localMinY * scale).rounded())
    let wantPxW = max(1, Int(((localMaxX - localMinX) * scale).rounded()))
    let wantPxH = max(1, Int(((localMaxY - localMinY) * scale).rounded()))

    // 外扩至整数逻辑点矩形抓取, 确保 `ScreenCaptureKit` 1:1 像素对齐、零重采样变形
    let intMinX = floor(localMinX)
    let intMinY = floor(localMinY)
    let intMaxX = min(dispW, ceil(localMaxX))
    let intMaxY = min(dispH, ceil(localMaxY))
    let intRect = CGRect(
        x: intMinX,
        y: intMinY,
        width: max(1.0, intMaxX - intMinX),
        height: max(1.0, intMaxY - intMinY)
    )
    let excludedWindows: [SCWindow] = excludePid > 0
        ? content.windows.filter { $0.owningApplication?.processID == excludePid }
        : []

    let filter = SCContentFilter(display: disp, excludingWindows: excludedWindows)
    let cfg = SCStreamConfiguration()
    cfg.sourceRect = intRect
    cfg.width = max(1, Int((Double(intRect.width) * scale).rounded()))
    cfg.height = max(1, Int((Double(intRect.height) * scale).rounded()))
    cfg.showsCursor = false
    cfg.capturesAudio = false
    cfg.captureResolution = .best

    guard let img = captureImageWithTimeout(filter: filter, config: cfg, timeoutMs: waitMs) else {
        return nil
    }
    let cropX = max(0, min(img.width - 1, wantPxX - Int((intMinX * scale).rounded())))
    let cropY = max(0, min(img.height - 1, wantPxY - Int((intMinY * scale).rounded())))
    let cropW = max(1, min(wantPxW, img.width - cropX))
    let cropH = max(1, min(wantPxH, img.height - cropY))
    outCropX?.pointee = Int32(cropX)
    outCropY?.pointee = Int32(cropY)
    outCropW?.pointee = Int32(cropW)
    outCropH?.pointee = Int32(cropH)
    return UnsafeRawPointer(Unmanaged.passRetained(img).toOpaque())
}
