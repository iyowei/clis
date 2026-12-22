import AppKit
import Foundation
import Observation
import SwiftUI

// MARK: - Zero-Allocation #[repr(C)] FFI Types & Entry Point

/// Synchronous delivery callback invoked by Rust while its borrowed C-ABI snapshot
/// (`CExportHudSnapshot*`) and string arena are alive on the stack.
public typealias SnapExportHudDeliverFn = @convention(c) (
    UnsafeMutableRawPointer?, // deliver_ctx
    UnsafeRawPointer?         // const CExportHudSnapshot*
) -> Void

/// Poll callback into Rust. Rust checks `lastSeenVersion` and skips delivery completely
/// (~20ns, zero allocations) when no job is running and queue state has not changed.
public typealias SnapExportHudPollFn = @convention(c) (
    UnsafeMutableRawPointer?, // ctx
    UInt64,                   // last_seen_version
    SnapExportHudDeliverFn?,  // deliver
    UnsafeMutableRawPointer?  // deliver_ctx
) -> Void

public typealias SnapExportHudClickFn = @convention(c) (
    UnsafeMutableRawPointer?, // ctx
    UnsafePointer<CChar>?     // job_id (UTF-8 NUL-terminated)
) -> Void

/// Launches the non-activating floating corner Export Progress Thumbnail HUD (`NSPanel` + `NSHostingController`).
///
/// Never steals keyboard focus or activates the app, so new screenshots (`Cmd+Shift+6/7/8`)
/// and active apps remain 100% uninterrupted.
///
/// Return codes:
/// - `0`: ran and exited cleanly with zero resident process
/// - `1`: macOS < 13.0 (caller falls back to headless queue drain)
/// - `2`: missing required FFI callbacks
@_cdecl("snap_export_hud_run")
public func snapExportHudRun(
    _ pollState: SnapExportHudPollFn?,
    _ onCardClick: SnapExportHudClickFn?,
    _ ctx: UnsafeMutableRawPointer?
) -> Int32 {
    guard #available(macOS 14.0, *) else {
        return 1
    }
    guard let pollFn = pollState,
          let clickFn = onCardClick else {
        return 2
    }

    return MainActor.assumeIsolated {
        runFloatingExportHud(
            pollState: pollFn,
            onCardClick: clickFn,
            ctx: ctx
        )
    }
}

// MARK: - C-ABI Layout Offsets (verified 1:1 against Rust `#[repr(C)]` in `export_queue.rs`)

private enum CExportHudLayout {
    // Rust `#[repr(C)] struct CExportHudSnapshot` (40 bytes, align 8, LP64)
    static let snapOffsetStateVersion = 0     // u64
    static let snapOffsetQueuedMore = 8       // *const c_char
    static let snapOffsetJobsPtr = 16         // *const CExportHudJob
    static let snapOffsetJobsLen = 24         // usize (Int)
    static let snapOffsetShouldClose = 32     // u8

    // Rust `#[repr(C)] struct CExportHudJob` (64 bytes, align 8, LP64)
    static let jobStride = 64
    static let jobOffsetId = 0                // *const c_char
    static let jobOffsetTitle = 8             // *const c_char
    static let jobOffsetSubtitle = 16         // *const c_char
    static let jobOffsetStatusText = 24       // *const c_char
    static let jobOffsetThumbPath = 32        // *const c_char
    static let jobOffsetOutputPath = 40       // *const c_char
    static let jobOffsetProgress = 48         // f64 (Double)
    static let jobOffsetStatus = 56           // u8
}

enum ExportHudJobStatus: UInt8, Equatable {
    case queued = 0
    case running = 1
    case done = 2
    case error = 3
}

struct ExportHudSnapshot: Equatable {
    var stateVersion: UInt64
    var shouldClose: Bool
    var queuedMoreLabel: String
    var jobs: [ExportHudJob]
}

struct ExportHudJob: Equatable, Identifiable {
    var id: String
    var title: String
    var subtitle: String
    var statusText: String
    var status: ExportHudJobStatus
    var progress: Double // < 0 for indeterminate/queued, 0.0...1.0 otherwise
    var thumbPath: String
    var outputPath: String
}

private final class DeliveryBox {
    var snapshot: ExportHudSnapshot?
}

@inline(__always)
private func readCString(_ raw: UnsafeRawPointer, offset: Int) -> String {
    guard let ptr = raw.load(fromByteOffset: offset, as: UnsafePointer<CChar>?.self) else {
        return ""
    }
    return String(cString: ptr)
}

private let deliverSnapshotTrampoline: SnapExportHudDeliverFn = { deliverCtx, snapshotPtr in
    guard let deliverCtx, let snapRaw = snapshotPtr else { return }
    let box = Unmanaged<DeliveryBox>.fromOpaque(deliverCtx).takeUnretainedValue()

    let stateVersion = snapRaw.load(
        fromByteOffset: CExportHudLayout.snapOffsetStateVersion,
        as: UInt64.self
    )
    let queuedMoreLabel = readCString(snapRaw, offset: CExportHudLayout.snapOffsetQueuedMore)
    let jobsPtr = snapRaw.load(
        fromByteOffset: CExportHudLayout.snapOffsetJobsPtr,
        as: UnsafeRawPointer?.self
    )
    let jobsLen = snapRaw.load(
        fromByteOffset: CExportHudLayout.snapOffsetJobsLen,
        as: Int.self
    )
    let shouldClose = snapRaw.load(
        fromByteOffset: CExportHudLayout.snapOffsetShouldClose,
        as: UInt8.self
    ) != 0

    var jobs: [ExportHudJob] = []
    if let base = jobsPtr, jobsLen > 0 {
        jobs.reserveCapacity(min(jobsLen, 6))
        for i in 0..<jobsLen {
            let entry = base.advanced(by: i * CExportHudLayout.jobStride)
            let statusRaw = entry.load(
                fromByteOffset: CExportHudLayout.jobOffsetStatus,
                as: UInt8.self
            )
            let progress = entry.load(
                fromByteOffset: CExportHudLayout.jobOffsetProgress,
                as: Double.self
            )
            jobs.append(ExportHudJob(
                id: readCString(entry, offset: CExportHudLayout.jobOffsetId),
                title: readCString(entry, offset: CExportHudLayout.jobOffsetTitle),
                subtitle: readCString(entry, offset: CExportHudLayout.jobOffsetSubtitle),
                statusText: readCString(entry, offset: CExportHudLayout.jobOffsetStatusText),
                status: ExportHudJobStatus(rawValue: statusRaw) ?? .queued,
                progress: progress,
                thumbPath: readCString(entry, offset: CExportHudLayout.jobOffsetThumbPath),
                outputPath: readCString(entry, offset: CExportHudLayout.jobOffsetOutputPath)
            ))
        }
    }

    box.snapshot = ExportHudSnapshot(
        stateVersion: stateVersion,
        shouldClose: shouldClose,
        queuedMoreLabel: queuedMoreLabel,
        jobs: jobs
    )
}

// MARK: - Non-Activating Panel & Store

@available(macOS 14.0, *)
private final class NonActivatingHudPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

@available(macOS 14.0, *)
@MainActor
@Observable
private final class ExportHudStore {
    static let maxVisibleCards = 6
    static let cardWidth: CGFloat = 296
    static let cardHeight: CGFloat = 68
    static let cardSpacing: CGFloat = 8
    static let pillHeight: CGFloat = 26
    // 留足 16pt 边距以完整容纳卡片向下延伸 14pt 的柔和投影, 避免窗口底边硬裁切
    static let panelMargin: CGFloat = 16
    static let screenInset: CGFloat = 18

    private(set) var visibleJobs: [ExportHudJob] = []
    private(set) var overflowLabel: String = ""
    private(set) var thumbnails: [String: NSImage] = [:]

    @ObservationIgnored private let pollState: SnapExportHudPollFn
    @ObservationIgnored private let onCardClick: SnapExportHudClickFn
    @ObservationIgnored private var ctx: UnsafeMutableRawPointer?
    @ObservationIgnored private var isInvalidated: Bool = false
    @ObservationIgnored private let deliveryBox = DeliveryBox()
    @ObservationIgnored private var lastSeenVersion: UInt64 = 0
    @ObservationIgnored private var loadingThumbIds: Set<String> = []

    @ObservationIgnored weak var panel: NSPanel?
    @ObservationIgnored private var pollTimer: Timer?
    @ObservationIgnored private(set) var isClosing: Bool = false
    @ObservationIgnored private var hasShownPanel: Bool = false

    init(
        pollState: @escaping SnapExportHudPollFn,
        onCardClick: @escaping SnapExportHudClickFn,
        ctx: UnsafeMutableRawPointer?
    ) {
        self.pollState = pollState
        self.onCardClick = onCardClick
        self.ctx = ctx
    }

    deinit {
        pollTimer?.invalidate()
    }

    func invalidate() {
        isInvalidated = true
        ctx = nil
        stopPolling()
    }

    func startPolling() {
        pollOnce()
        guard !isClosing else { return }
        pollTimer = Timer.scheduledTimer(withTimeInterval: 0.12, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.pollOnce()
            }
        }
    }

    func stopPolling() {
        pollTimer?.invalidate()
        pollTimer = nil
    }

    func handleCardClick(_ job: ExportHudJob) {
        guard !isInvalidated, let ctx, job.status == .done, !job.outputPath.isEmpty else { return }
        job.id.withCString { cStr in
            onCardClick(ctx, cStr)
        }
    }

    private func pollOnce() {
        guard !isClosing, !isInvalidated, let ctx else { return }
        deliveryBox.snapshot = nil
        let boxPtr = Unmanaged.passUnretained(deliveryBox).toOpaque()
        pollState(ctx, lastSeenVersion, deliverSnapshotTrampoline, boxPtr)

        guard let snap = deliveryBox.snapshot else {
            // Unchanged static state: skipped on Rust side with zero allocations.
            return
        }
        deliveryBox.snapshot = nil
        lastSeenVersion = snap.stateVersion

        if snap.shouldClose {
            beginDismissAndStop()
            return
        }

        let sliced = Array(snap.jobs.prefix(Self.maxVisibleCards))
        updateThumbnailCache(for: sliced)

        let overflow = snap.queuedMoreLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let changedLayout = visibleJobs.count != sliced.count || overflowLabel.isEmpty != overflow.isEmpty

        if visibleJobs != sliced {
            withAnimation(.easeOut(duration: 0.16)) {
                visibleJobs = sliced
            }
        }
        if overflowLabel != overflow {
            overflowLabel = overflow
        }

        if !sliced.isEmpty {
            if !hasShownPanel {
                updatePanelFrame(animated: false)
                showPanelWithoutFocus()
            } else if changedLayout {
                updatePanelFrame(animated: true)
            }
        }
    }

    private func updateThumbnailCache(for jobs: [ExportHudJob]) {
        let activeIds = Set(jobs.map(\.id))
        for existingId in thumbnails.keys where !activeIds.contains(existingId) {
            thumbnails.removeValue(forKey: existingId)
        }
        loadingThumbIds = loadingThumbIds.intersection(activeIds)
        for job in jobs
        where thumbnails[job.id] == nil && !loadingThumbIds.contains(job.id) && !job.thumbPath.isEmpty {
            let jobId = job.id
            let path = job.thumbPath
            loadingThumbIds.insert(jobId)
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                let img = NSImage(contentsOfFile: path)
                DispatchQueue.main.async {
                    guard let self, !self.isInvalidated else { return }
                    self.loadingThumbIds.remove(jobId)
                    if let img, self.visibleJobs.contains(where: { $0.id == jobId }) {
                        self.thumbnails[jobId] = img
                    }
                }
            }
        }
    }

    private func targetPanelSize() -> NSSize {
        let count = max(visibleJobs.count, 1)
        let cardsH = CGFloat(count) * Self.cardHeight + CGFloat(max(count - 1, 0)) * Self.cardSpacing
        let pillH = overflowLabel.isEmpty ? 0 : (Self.pillHeight + Self.cardSpacing)
        let width = Self.cardWidth + Self.panelMargin * 2
        let height = cardsH + pillH + Self.panelMargin * 2
        return NSSize(width: width, height: height)
    }

    private func updatePanelFrame(animated: Bool) {
        guard let panel else { return }
        // 优先锚定当前光标所在显示器 (多屏副屏截图时浮窗就近弹出, 不偏回主屏)
        let cursorPt = NSEvent.mouseLocation
        let screen = NSScreen.screens.first(where: { $0.frame.contains(cursorPt) })
            ?? NSScreen.main
            ?? NSScreen.screens.first
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let sz = targetPanelSize()
        let origin = NSPoint(
            x: visible.maxX - sz.width - (Self.screenInset - Self.panelMargin),
            y: visible.minY + (Self.screenInset - Self.panelMargin)
        )
        let frame = NSRect(origin: origin, size: sz)
        if animated {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.16
                ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
                panel.animator().setFrame(frame, display: true)
            }
        } else {
            panel.setFrame(frame, display: true)
        }
    }

    private func showPanelWithoutFocus() {
        guard let panel, !hasShownPanel else { return }
        hasShownPanel = true
        panel.alphaValue = 0
        // CRITICAL: Never call makeKeyAndOrderFront or NSApp.activate — preserve user focus 100%.
        panel.orderFrontRegardless()
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.16
            ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().alphaValue = 1
        }
    }

    private func beginDismissAndStop() {
        guard !isClosing else { return }
        isClosing = true
        stopPolling()

        guard let panel, hasShownPanel else {
            stopEventLoopCleanly()
            return
        }

        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.18
            ctx.timingFunction = CAMediaTimingFunction(name: .easeIn)
            panel.animator().alphaValue = 0
        }, completionHandler: { [weak panel] in
            Task { @MainActor in
                panel?.orderOut(nil)
                stopEventLoopCleanly()
            }
        })
    }
}

@available(macOS 14.0, *)
@MainActor
private func stopEventLoopCleanly() {
    let app = NSApplication.shared
    app.stop(nil)
    if let ev = NSEvent.otherEvent(
        with: .applicationDefined,
        location: .zero,
        modifierFlags: [],
        timestamp: 0,
        windowNumber: 0,
        context: nil,
        subtype: 0,
        data1: 0,
        data2: 0
    ) {
        app.postEvent(ev, atStart: true)
    }
}

@available(macOS 14.0, *)
@MainActor
private func runFloatingExportHud(
    pollState: @escaping SnapExportHudPollFn,
    onCardClick: @escaping SnapExportHudClickFn,
    ctx: UnsafeMutableRawPointer?
) -> Int32 {
    let app = NSApplication.shared
    // Accessory policy: no Dock icon, no menu bar takeover, zero focus disruption.
    app.setActivationPolicy(.accessory)

    let store = ExportHudStore(
        pollState: pollState,
        onCardClick: onCardClick,
        ctx: ctx
    )

    let hostingVC = NSHostingController(rootView: ExportHudStackView(store: store))
    hostingVC.view.wantsLayer = true
    hostingVC.view.layer?.backgroundColor = NSColor.clear.cgColor

    let initialRect = NSRect(
        x: 0,
        y: 0,
        width: ExportHudStore.cardWidth + ExportHudStore.panelMargin * 2,
        height: ExportHudStore.cardHeight + ExportHudStore.panelMargin * 2
    )
    let panel = NonActivatingHudPanel(
        contentRect: initialRect,
        styleMask: [.borderless, .nonactivatingPanel],
        backing: .buffered,
        defer: false
    )
    panel.isFloatingPanel = true
    panel.level = .floating
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.hasShadow = false
    panel.hidesOnDeactivate = false
    panel.isReleasedWhenClosed = false
    panel.ignoresMouseEvents = false
    panel.contentViewController = hostingVC

    store.panel = panel
    store.startPolling()

    if !store.isClosing {
        withExtendedLifetime(panel) {
            app.run()
        }
    }
    store.invalidate()
    return 0
}

// MARK: - SwiftUI Floating Corner HUD Views

@available(macOS 14.0, *)
private struct ExportHudStackView: View {
    var store: ExportHudStore

    var body: some View {
        VStack(alignment: .trailing, spacing: ExportHudStore.cardSpacing) {
            Spacer(minLength: 0)

            ForEach(store.visibleJobs) { job in
                ExportHudCardView(
                    job: job,
                    thumbnail: store.thumbnails[job.id]
                ) {
                    store.handleCardClick(job)
                }
                .transition(.asymmetric(
                    insertion: .opacity.combined(with: .move(edge: .trailing)),
                    removal: .opacity
                ))
            }

            if !store.overflowLabel.isEmpty {
                Text(store.overflowLabel)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .padding(.horizontal, 12)
                    .frame(height: ExportHudStore.pillHeight)
                    .background(.regularMaterial, in: Capsule(style: .continuous))
                    .overlay(
                        Capsule(style: .continuous)
                            .strokeBorder(Color.primary.opacity(0.10), lineWidth: 0.75)
                    )
                    .shadow(color: .black.opacity(0.16), radius: 6, y: 2)
            }
        }
        .padding(ExportHudStore.panelMargin)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
        .background(Color.clear)
    }
}

@available(macOS 14.0, *)
private struct ExportHudCardView: View {
    let job: ExportHudJob
    let thumbnail: NSImage?
    let onTap: () -> Void

    @State private var isHovered: Bool = false
    @State private var cursorPushed: Bool = false

    private var isDoneClickable: Bool {
        job.status == .done && !job.outputPath.isEmpty
    }

    private func syncHoverCursor() {
        let shouldShowHand = isHovered && isDoneClickable
        if shouldShowHand && !cursorPushed {
            NSCursor.pointingHand.push()
            cursorPushed = true
        } else if !shouldShowHand && cursorPushed {
            NSCursor.pop()
            cursorPushed = false
        }
    }

    var body: some View {
        HStack(spacing: 10) {
            thumbnailView

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(job.title)
                        .font(.callout.weight(.medium))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    Spacer(minLength: 4)

                    statusBadge
                }

                Text(job.subtitle)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)

                progressBar
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 10)
        .frame(width: ExportHudStore.cardWidth, height: ExportHudStore.cardHeight)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(
                    isHovered && isDoneClickable
                        ? Color.accentColor.opacity(0.55)
                        : Color.primary.opacity(0.10),
                    lineWidth: 0.75
                )
        )
        .shadow(color: .black.opacity(0.18), radius: 10, y: 4)
        .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onHover { hovering in
            isHovered = hovering
            syncHoverCursor()
        }
        .onChange(of: isDoneClickable) { _, _ in
            syncHoverCursor()
        }
        .onDisappear {
            if cursorPushed {
                NSCursor.pop()
                cursorPushed = false
            }
        }
        .help(isDoneClickable ? job.outputPath : "")
        .onTapGesture {
            if isDoneClickable {
                onTap()
            }
        }
    }

    private var thumbnailView: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 7, style: .continuous)
                .fill(Color.primary.opacity(0.06))
            if let img = thumbnail {
                Image(nsImage: img)
                    .resizable()
                    .interpolation(.medium)
                    .aspectRatio(contentMode: .fill)
                    .frame(width: 56, height: 42)
                    .clipped()
            } else {
                Image(systemName: "photo")
                    .font(.system(size: 16, weight: .regular))
                    .foregroundStyle(.secondary)
            }
        }
        .frame(width: 56, height: 42)
        .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 7, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.10), lineWidth: 0.5)
        )
        .accessibilityHidden(true)
    }

    private var statusBadge: some View {
        HStack(spacing: 3) {
            if job.status == .done {
                Image(systemName: "checkmark.circle.fill")
                    .font(.caption2)
                    .foregroundStyle(.green)
            } else if job.status == .error {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.caption2)
                    .foregroundStyle(.orange)
            }
            Text(job.statusText)
                .font(.caption2.weight(.medium).monospacedDigit())
                .foregroundStyle(statusTextColor)
                .lineLimit(1)
        }
        .fixedSize()
    }

    private var statusTextColor: Color {
        switch job.status {
        case .done: return .green
        case .error: return .orange
        default: return .secondary
        }
    }

    @ViewBuilder
    private var progressBar: some View {
        switch job.status {
        case .done:
            ProgressView(value: 1.0, total: 1.0)
                .progressViewStyle(.linear)
                .tint(.green)
                .controlSize(.small)
        case .error:
            ProgressView(value: 1.0, total: 1.0)
                .progressViewStyle(.linear)
                .tint(.orange)
                .controlSize(.small)
        case .running where job.progress >= 0:
            ProgressView(value: min(max(job.progress, 0.0), 1.0), total: 1.0)
                .progressViewStyle(.linear)
                .controlSize(.small)
        default:
            ProgressView()
                .progressViewStyle(.linear)
                .controlSize(.small)
        }
    }
}
