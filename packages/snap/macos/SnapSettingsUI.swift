import AppKit
import Foundation
import Observation
import SwiftUI

// MARK: - C FFI Types & Entry Point

public typealias SnapSettingsActionFn = @convention(c) (
    UnsafeMutableRawPointer?,
    UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>?

public typealias SnapSettingsFreeFn = @convention(c) (
    UnsafeMutablePointer<CChar>?
) -> Void

/// Launches the authentic macOS SwiftUI Settings window hosted in AppKit `NSWindow`
/// (`contentViewController = NSHostingController`).
///
/// Return codes:
/// - `0`: ran and closed cleanly
/// - `1`: macOS < 13.0 (caller falls back to cross-platform settings UI)
/// - `2`: invalid initial snapshot JSON or missing FFI callbacks
@_cdecl("snap_settings_ui_run")
public func snapSettingsUIRun(
    _ initialStateJson: UnsafePointer<CChar>?,
    _ onAction: SnapSettingsActionFn?,
    _ freeStr: SnapSettingsFreeFn?,
    _ ctx: UnsafeMutableRawPointer?
) -> Int32 {
    guard #available(macOS 14.0, *) else {
        return 1
    }
    guard let rawPtr = initialStateJson,
          let actionFn = onAction,
          let freeFn = freeStr else {
        return 2
    }
    let jsonStr = String(cString: rawPtr)
    guard let data = jsonStr.data(using: .utf8),
          let initial = try? JSONDecoder().decode(SettingsSnapshot.self, from: data) else {
        return 2
    }

    return MainActor.assumeIsolated {
        runSwiftUISettingsWindow(
            initial: initial,
            onAction: actionFn,
            freeStr: freeFn,
            ctx: ctx
        )
    }
}

// MARK: - Snapshot & Action Protocol (Rust = Single Source of Truth)

struct SettingsSnapshot: Codable, Equatable {
    var windowTitle: String
    var appName: String
    var appSubtitle: String
    var configPath: String
    var version: String
    var architecture: String
    var activeLocale: String
    var activeLocaleNative: String
    var copy: SettingsCopy
    var general: GeneralState
    var afterCapture: AfterCaptureState
    var optimize: OptimizeState
    var builtinPlugins: [PluginItem]
    var externalPlugins: [PluginItem]
    var presets: [PresetItem]
    var language: LanguageState
    var permissions: PermissionsState
    var presetCreateError: String?
}

struct SettingsCopy: Codable, Equatable {
    var tabGeneral: String
    var tabAfterCapture: String
    var tabPlugins: String
    var tabPresets: String
    var tabLanguage: String
    var tabAbout: String
    var navBackHelp: String
    var navForwardHelp: String

    var secOutput: String
    var formatLabel: String
    var formatDesc: String
    var retinaLabel: String
    var retinaDesc: String
    var border1pxLabel: String
    var border1pxDesc: String
    var saveDirTitle: String
    var saveDirDesc: String
    var saveDirValue: String

    var secWindowBg: String
    var windowBgTransparent: String
    var windowBgWallpaper: String

    var secHistory: String
    var historyToggleLabel: String
    var historyToggleDesc: String
    var historyOpenLabel: String
    var historyOpenBtn: String

    var secInteraction: String
    var captureModeLabel: String
    var captureModeDesc: String
    var captureModeLive: String
    var captureModeFreeze: String
    var hintLabel: String
    var hintDesc: String
    var shortcutsTitle: String
    var shortcutsDesc: String

    var secArchitecture: String
    var warmStandbyLabel: String
    var warmStandbyDesc: String
    var archTitle: String
    var archDesc: String

    var afterOpenEditor: String
    var afterOpenEditorDesc: String
    var afterCopy: String
    var afterSave: String
    var afterSaveDesc: String
    var afterPin: String
    var cliQuickTitle: String
    var cliQuickDesc: String

    var pluginsIntro: String
    var secOptimizePlugin: String
    var losslessLabel: String
    var losslessDesc: String
    var losslessBalanced: String
    var losslessMax: String
    var losslessOff: String
    var losslessInactiveHint: String
    var concurrentExportsLabel: String
    var concurrentExportsDesc: String
    var secBuiltinPlugins: String
    var secExternalPlugins: String
    var externalEmpty: String

    var presetsIntro: String
    var newPresetBtn: String
    var newPresetTitle: String
    var presetNameLabel: String
    var presetNamePlaceholder: String
    var presetNameHint: String
    var presetPluginsHeader: String
    var createBtn: String
    var cancelBtn: String
    var defaultBadge: String
    var setDefaultBtn: String
    var deleteBtn: String
    var includedHeader: String
    var emptyPresetMsg: String
    var availableHeader: String
    var removeBtn: String
    var addBtn: String
    var presetCliPrefix: String
    var pluginsCountUnit: String

    var secSystemDefault: String
    var followSystemLabel: String
    var currentLabel: String
    var secLanguages: String

    var aboutTagline: String
    var aboutIsolationNote: String
    var secAboutInfo: String
    var aboutVersionLabel: String
    var aboutArchLabel: String

    var secPermissions: String
    var permScreenTitle: String
    var permScreenDesc: String
    var permScreenRestartNote: String
    var permAccessTitle: String
    var permAccessDesc: String
    var permGranted: String
    var permMissing: String
    var permAuthorizeBtn: String
    var permOpenSettingsBtn: String
    var permRevealHostBtn: String
    var permCopyPathBtn: String
    var permCopiedFeedback: String
}

struct GeneralState: Codable, Equatable {
    var outputFormat: String // "png" | "avif" | "webp"
    var downscaleRetina2x: Bool
    var add1pxBorder: Bool
    var windowBackground: String // "transparent" | "with_wallpaper"
    var captureMode: String // "live" | "freeze"
    var saveCaptureHistory: Bool
    var showHoverSettingsHint: Bool
    var warmStandby: Bool
}

struct AfterCaptureState: Codable, Equatable {
    var openEditor: Bool
    var copyToClipboard: Bool
    var saveToDisk: Bool
    var pinToScreen: Bool
}

struct OptimizeState: Codable, Equatable {
    var losslessLevel: String // "balanced" | "max" | "off"
    var enabledInDefaultPreset: Bool
    var maxConcurrentExports: Int // 1...6
}

struct PluginItem: Codable, Equatable, Identifiable {
    var id: String
    var title: String
    var desc: String
    var symbol: String
    var color: String
}

struct PresetItem: Codable, Equatable, Identifiable {
    var name: String
    var displayTitle: String
    var isBuiltin: Bool
    var isDefault: Bool
    var plugins: [String]
    var id: String { name }
}

struct LocaleItem: Codable, Equatable, Identifiable {
    var code: String
    var nativeName: String
    var id: String { code }
}

struct LanguageState: Codable, Equatable {
    var followSystem: Bool
    var fixedLocale: String?
    var locales: [LocaleItem]
}

struct PermissionsState: Codable, Equatable {
    var screenRecordingGranted: Bool
    var accessibilityGranted: Bool
    var hostAppName: String?
    var hostAppPath: String?
    var binaryPath: String?
    var hostGuidance: String?
    var revealTargetLabel: String?
}

struct SettingsActionPayload: Encodable {
    var type: String
    var value: String?
    var flag: Bool?
    var name: String?
    var preset: String?
    var pluginId: String?
    var plugins: [String]?
    var code: String?
}

struct SettingsIntActionPayload: Encodable {
    var type: String
    var value: Int
}

// MARK: - Navigation & Store

@available(macOS 14.0, *)
enum SettingsTab: String, CaseIterable, Identifiable, Hashable {
    case general
    case afterCapture
    case plugins
    case presets
    case language
    case about

    var id: String { rawValue }
}

@available(macOS 14.0, *)
enum PresetPage: Equatable, Hashable {
    case list
    case detail(String)
    case createNew
}

@available(macOS 14.0, *)
struct NavEntry: Equatable {
    var tab: SettingsTab
    var presetPage: PresetPage
}

@available(macOS 14.0, *)
struct NavState: Equatable {
    var selectedTab: SettingsTab = .general
    var presetPage: PresetPage = .list
    var back: [NavEntry] = []
    var forward: [NavEntry] = []
    var mountedTabs: Set<SettingsTab> = [.general]
}

@available(macOS 14.0, *)
@MainActor
@Observable
final class SettingsStore {
    var snapshot: SettingsSnapshot
    var nav: NavState = NavState()
    var draftPresetName: String = ""
    var draftPresetPlugins: Set<String> = []
    var copiedPathRecently: Bool = false

    @ObservationIgnored weak var window: NSWindow?

    @ObservationIgnored private let onAction: SnapSettingsActionFn
    @ObservationIgnored private let freeStr: SnapSettingsFreeFn
    @ObservationIgnored private var ctx: UnsafeMutableRawPointer?
    @ObservationIgnored private var isInvalidated: Bool = false
    @ObservationIgnored private let encoder = JSONEncoder()
    @ObservationIgnored private let decoder = JSONDecoder()
    @ObservationIgnored private var permissionPollTimer: Timer?
    @ObservationIgnored private var copiedResetTimer: Timer?

    init(
        initial: SettingsSnapshot,
        onAction: @escaping SnapSettingsActionFn,
        freeStr: @escaping SnapSettingsFreeFn,
        ctx: UnsafeMutableRawPointer?
    ) {
        self.snapshot = initial
        self.onAction = onAction
        self.freeStr = freeStr
        self.ctx = ctx
    }

    deinit {
        permissionPollTimer?.invalidate()
        copiedResetTimer?.invalidate()
    }

    var selectedTab: SettingsTab { nav.selectedTab }
    var presetPage: PresetPage { nav.presetPage }
    var canGoBack: Bool { !nav.back.isEmpty }
    var canGoForward: Bool { !nav.forward.isEmpty }

    var allCatalogPlugins: [PluginItem] {
        snapshot.builtinPlugins + snapshot.externalPlugins
    }

    var currentNavigationTitle: String {
        let c = snapshot.copy
        switch nav.selectedTab {
        case .general: return c.tabGeneral
        case .afterCapture: return c.tabAfterCapture
        case .plugins: return c.tabPlugins
        case .language: return c.tabLanguage
        case .about: return c.tabAbout
        case .presets:
            switch nav.presetPage {
            case .list:
                return c.tabPresets
            case .detail(let name):
                return snapshot.presets.first(where: { $0.name == name })?.displayTitle ?? name
            case .createNew:
                return c.newPresetTitle
            }
        }
    }

    func selectTab(_ nextTab: SettingsTab) {
        let nextPage: PresetPage = (nextTab == .presets) ? nav.presetPage : .list
        navigate(to: NavEntry(tab: nextTab, presetPage: nextPage))
    }

    func openPresetDetail(_ name: String) {
        navigate(to: NavEntry(tab: .presets, presetPage: .detail(name)))
    }

    func openCreatePreset() {
        draftPresetName = suggestPresetName()
        draftPresetPlugins = []
        if snapshot.presetCreateError != nil {
            snapshot.presetCreateError = nil
        }
        navigate(to: NavEntry(tab: .presets, presetPage: .createNew))
    }

    func cancelCreatePreset() {
        if snapshot.presetCreateError != nil {
            snapshot.presetCreateError = nil
        }
        navigate(to: NavEntry(tab: .presets, presetPage: .list))
    }

    func goBack() {
        var nextNav = nav
        guard let prev = nextNav.back.popLast() else { return }
        nextNav.forward.append(NavEntry(tab: nextNav.selectedTab, presetPage: nextNav.presetPage))
        nextNav.selectedTab = prev.tab
        nextNav.presetPage = prev.presetPage
        commitNav(nextNav)
    }

    func goForward() {
        var nextNav = nav
        guard let next = nextNav.forward.popLast() else { return }
        nextNav.back.append(NavEntry(tab: nextNav.selectedTab, presetPage: nextNav.presetPage))
        nextNav.selectedTab = next.tab
        nextNav.presetPage = next.presetPage
        commitNav(nextNav)
    }

    private func navigate(to entry: NavEntry) {
        let current = NavEntry(tab: nav.selectedTab, presetPage: nav.presetPage)
        if current == entry { return }
        var nextNav = nav
        nextNav.back.append(current)
        if nextNav.back.count > 32 {
            nextNav.back.removeFirst()
        }
        nextNav.forward.removeAll()
        nextNav.selectedTab = entry.tab
        nextNav.presetPage = entry.presetPage
        commitNav(nextNav)
    }

    private func commitNav(_ nextNav: NavState) {
        // 单次原子赋值 + 惰性常驻缓存已访问 Tab 的分组 Form, 二次切回 0ms 瞬切且保留滚动位置
        var updated = nextNav
        updated.mountedTabs.insert(updated.selectedTab)
        nav = updated
        if updated.selectedTab == .about {
            // 推迟到下一帧主循环再异步核验权限, 确保侧边栏切入「关于」零卡顿首帧直出
            DispatchQueue.main.async { [weak self] in
                guard let self, self.nav.selectedTab == .about else { return }
                self.refreshState()
            }
        }
        updatePermissionPolling()
    }

    private func suggestPresetName() -> String {
        let existing = Set(snapshot.presets.map(\.name))
        for idx in 1..<99 {
            let cand = "custom-\(idx)"
            if !existing.contains(cand) {
                return cand
            }
        }
        return "custom"
    }

    // MARK: - Rust Action Dispatch

    func send(_ payload: SettingsActionPayload) {
        sendEncodable(payload)
    }

    func sendIntAction(type: String, value: Int) {
        sendEncodable(SettingsIntActionPayload(type: type, value: value))
    }

    private func sendEncodable<T: Encodable>(_ payload: T) {
        guard !isInvalidated, let ctx else { return }
        guard let data = try? encoder.encode(payload),
              let json = String(data: data, encoding: .utf8) else {
            return
        }
        let updatedPtr = json.withCString { cStr in
            onAction(ctx, cStr)
        }
        guard let ptr = updatedPtr else { return }
        defer { freeStr(ptr) }
        let responseStr = String(cString: ptr)
        guard let respData = responseStr.data(using: .utf8),
              let updated = try? decoder.decode(SettingsSnapshot.self, from: respData) else {
            return
        }
        if updated != snapshot {
            snapshot = updated
            if let win = window, win.title != updated.windowTitle {
                win.title = updated.windowTitle
            }
        }
        // Keep preset detail valid if a preset was deleted externally.
        if case .detail(let name) = nav.presetPage,
           !updated.presets.contains(where: { $0.name == name }) {
            nav.presetPage = .list
        }
        updatePermissionPolling()
    }

    func submitCreatePreset() {
        let orderedSelected = allCatalogPlugins
            .map(\.id)
            .filter { draftPresetPlugins.contains($0) }
        let trimmed = draftPresetName.trimmingCharacters(in: .whitespacesAndNewlines)
        send(SettingsActionPayload(
            type: "create_preset",
            name: trimmed,
            plugins: orderedSelected
        ))
        if snapshot.presetCreateError == nil,
           let created = snapshot.presets.first(where: { $0.name == trimmed }) {
            navigate(to: NavEntry(tab: .presets, presetPage: .detail(created.name)))
        }
    }

    func deletePreset(_ name: String) {
        send(SettingsActionPayload(type: "delete_preset", name: name))
        if !snapshot.presets.contains(where: { $0.name == name }) {
            nav.presetPage = .list
        }
    }

    func copyPermissionPath() {
        send(SettingsActionPayload(type: "copy_permission_path"))
        copiedPathRecently = true
        copiedResetTimer?.invalidate()
        copiedResetTimer = Timer.scheduledTimer(withTimeInterval: 1.8, repeats: false) { [weak self] _ in
            Task { @MainActor in
                self?.copiedPathRecently = false
            }
        }
    }

    func refreshState() {
        send(SettingsActionPayload(type: "refresh_state"))
    }

    func notifyWindowWillClose() {
        stopTimers()
        send(SettingsActionPayload(type: "window_will_close"))
        invalidate()
    }

    func invalidate() {
        isInvalidated = true
        ctx = nil
        stopTimers()
    }

    func stopTimers() {
        permissionPollTimer?.invalidate()
        permissionPollTimer = nil
        copiedResetTimer?.invalidate()
        copiedResetTimer = nil
    }

    /// Lightweight 1.0s poll ONLY while viewing About with at least one ungranted permission,
    /// so flipping the switch in System Settings turns "Not Granted" -> "Granted" live.
    func updatePermissionPolling() {
        let needsPoll = selectedTab == .about &&
            (!snapshot.permissions.screenRecordingGranted || !snapshot.permissions.accessibilityGranted)
        if needsPoll {
            if permissionPollTimer == nil {
                permissionPollTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
                    Task { @MainActor in
                        self?.refreshState()
                    }
                }
            }
        } else {
            permissionPollTimer?.invalidate()
            permissionPollTimer = nil
        }
    }
}

// MARK: - Window Hosting & AppKit Lifecycle

@available(macOS 14.0, *)
@MainActor
private final class SettingsWindowDelegate: NSObject, NSWindowDelegate {
    private let store: SettingsStore
    private var activeObserver: NSObjectProtocol?

    init(store: SettingsStore) {
        self.store = store
        super.init()
        activeObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification,
            object: nil,
            queue: .main
        ) { [weak store] _ in
            DispatchQueue.main.async {
                store?.refreshState()
            }
        }
    }

    deinit {
        if let obs = activeObserver {
            NotificationCenter.default.removeObserver(obs)
        }
    }

    func windowWillClose(_ notification: Notification) {
        store.notifyWindowWillClose()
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
}

@available(macOS 14.0, *)
@MainActor
private func runSwiftUISettingsWindow(
    initial: SettingsSnapshot,
    onAction: @escaping SnapSettingsActionFn,
    freeStr: @escaping SnapSettingsFreeFn,
    ctx: UnsafeMutableRawPointer?
) -> Int32 {
    let app = NSApplication.shared
    let store = SettingsStore(
        initial: initial,
        onAction: onAction,
        freeStr: freeStr,
        ctx: ctx
    )

    let rootView = SnapSettingsRootView(store: store)
    let hostingVC = NSHostingController(rootView: rootView)

    let style: NSWindow.StyleMask = [
        .titled,
        .closable,
        .miniaturizable,
        .resizable,
        .fullSizeContentView
    ]
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 760, height: 580),
        styleMask: style,
        backing: .buffered,
        defer: false
    )
    window.toolbarStyle = .unified
    window.title = initial.windowTitle
    window.minSize = NSSize(width: 680, height: 460)
    window.isReleasedWhenClosed = false
    // Critical: assign `contentViewController` (never `contentView`) so AppKit
    // automatically bridges SwiftUI `.toolbar`, `.navigationTitle`, and native
    // macOS floating Liquid Glass sidebar chrome.
    window.contentViewController = hostingVC
    window.setContentSize(NSSize(width: 760, height: 580))
    window.center()

    store.window = window
    let delegate = SettingsWindowDelegate(store: store)
    window.delegate = delegate

    snapActivateAppModern()
    window.makeKeyAndOrderFront(nil)

    withExtendedLifetime(delegate) {
        app.run()
    }
    store.invalidate()
    return 0
}

// MARK: - Authentic Apple HIG SwiftUI Views

@available(macOS 14.0, *)
private struct SnapSettingsRootView: View {
    var store: SettingsStore
    @State private var columnVisibility: NavigationSplitViewVisibility = .all

    var body: some View {
        NavigationSplitView(columnVisibility: $columnVisibility) {
            SidebarView(store: store)
                .navigationSplitViewColumnWidth(min: 196, ideal: 218, max: 260)
        } detail: {
            DetailRouterView(store: store)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .navigationTitle(store.currentNavigationTitle)
                .toolbar {
                    ToolbarItemGroup(placement: .navigation) {
                        Button(action: { store.goBack() }) {
                            Image(systemName: "chevron.left")
                        }
                        .disabled(!store.canGoBack)
                        .help(store.snapshot.copy.navBackHelp)

                        Button(action: { store.goForward() }) {
                            Image(systemName: "chevron.right")
                        }
                        .disabled(!store.canGoForward)
                        .help(store.snapshot.copy.navForwardHelp)
                    }

                    if store.selectedTab == .presets {
                        presetsToolbarItems
                    }
                }
        }
        .navigationSplitViewStyle(.balanced)
    }

    @ToolbarContentBuilder
    private var presetsToolbarItems: some ToolbarContent {
        switch store.presetPage {
        case .list:
            ToolbarItem(placement: .primaryAction) {
                Button(action: { store.openCreatePreset() }) {
                    Label(store.snapshot.copy.newPresetBtn, systemImage: "plus")
                }
            }
        case .detail(let name):
            if let preset = store.snapshot.presets.first(where: { $0.name == name }) {
                ToolbarItemGroup(placement: .primaryAction) {
                    if !preset.isDefault {
                        Button(store.snapshot.copy.setDefaultBtn) {
                            store.send(SettingsActionPayload(type: "set_default_preset", name: preset.name))
                        }
                    }
                    if !preset.isBuiltin {
                        Button(role: .destructive) {
                            store.deletePreset(preset.name)
                        } label: {
                            Text(store.snapshot.copy.deleteBtn)
                        }
                    }
                }
            }
        case .createNew:
            ToolbarItemGroup(placement: .primaryAction) {
                Button(store.snapshot.copy.cancelBtn) {
                    store.cancelCreatePreset()
                }
                Button(store.snapshot.copy.createBtn) {
                    store.submitCreatePreset()
                }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
            }
        }
    }
}

// MARK: - Sidebar

@available(macOS 14.0, *)
private struct SidebarView: View {
    var store: SettingsStore

    private var tabSelection: Binding<SettingsTab?> {
        Binding(
            get: { store.selectedTab },
            set: { newValue in
                if let tab = newValue {
                    store.selectTab(tab)
                }
            }
        )
    }

    var body: some View {
        let c = store.snapshot.copy
        List(selection: tabSelection) {
            Section {
                HStack(spacing: 10) {
                    AppIconView(size: 32)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(store.snapshot.appName)
                            .font(.headline)
                            .lineLimit(1)
                        Text(store.snapshot.appSubtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
                .padding(.vertical, 4)
            }

            Section {
                SidebarTabRow(title: c.tabGeneral, symbol: "gearshape.fill", color: .gray)
                    .tag(SettingsTab.general)
                SidebarTabRow(title: c.tabAfterCapture, symbol: "arrow.triangle.turn.up.right.circle.fill", color: .cyan)
                    .tag(SettingsTab.afterCapture)
                SidebarTabRow(title: c.tabPlugins, symbol: "puzzlepiece.extension.fill", color: .purple)
                    .tag(SettingsTab.plugins)
                SidebarTabRow(title: c.tabPresets, symbol: "square.stack.3d.up.fill", color: .indigo)
                    .tag(SettingsTab.presets)
                SidebarTabRow(title: c.tabLanguage, symbol: "globe", color: .blue)
                    .tag(SettingsTab.language)
                SidebarTabRow(title: c.tabAbout, symbol: "info.circle.fill", color: .green)
                    .tag(SettingsTab.about)
            }
        }
        .listStyle(.sidebar)
        .safeAreaInset(edge: .bottom) {
            Text(store.snapshot.configPath)
                .font(.system(size: 10, design: .monospaced))
                .foregroundStyle(.tertiary)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
        }
    }
}

@available(macOS 14.0, *)
private struct SidebarTabRow: View {
    let title: String
    let symbol: String
    let color: Color

    var body: some View {
        Label {
            Text(title)
        } icon: {
            SettingsSymbolBadge(symbol: symbol, color: color, size: 20, iconSize: 11)
        }
    }
}

/// System-Settings-style rounded SF Symbol tile using Apple semantic Color `.gradient`
/// (zero hand-painted bitmaps or hardcoded RGB tuples).
@available(macOS 14.0, *)
private struct SettingsSymbolBadge: View {
    let symbol: String
    let color: Color
    var size: CGFloat = 24
    var iconSize: CGFloat = 13

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size * 0.24, style: .continuous)
                .fill(color.gradient)
            Image(systemName: symbol)
                .font(.system(size: iconSize, weight: .semibold))
                .foregroundStyle(.white)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

@available(macOS 14.0, *)
private struct AppIconView: View {
    let size: CGFloat

    var body: some View {
        if let icon = NSApp.applicationIconImage {
            Image(nsImage: icon)
                .resizable()
                .interpolation(.high)
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        } else {
            SettingsSymbolBadge(
                symbol: "viewfinder",
                color: .blue,
                size: size,
                iconSize: size * 0.55
            )
        }
    }
}

// MARK: - Detail Router

@available(macOS 14.0, *)
private struct DetailRouterView: View {
    var store: SettingsStore

    var body: some View {
        ZStack {
            if store.nav.mountedTabs.contains(.general) {
                tabSlot(.general) { GeneralSettingsView(store: store) }
            }
            if store.nav.mountedTabs.contains(.afterCapture) {
                tabSlot(.afterCapture) { AfterCaptureSettingsView(store: store) }
            }
            if store.nav.mountedTabs.contains(.plugins) {
                tabSlot(.plugins) { PluginsSettingsView(store: store) }
            }
            if store.nav.mountedTabs.contains(.presets) {
                tabSlot(.presets) { PresetsSettingsView(store: store) }
            }
            if store.nav.mountedTabs.contains(.language) {
                tabSlot(.language) { LanguageSettingsView(store: store) }
            }
            if store.nav.mountedTabs.contains(.about) {
                tabSlot(.about) { AboutSettingsView(store: store) }
            }
        }
        .transaction { $0.animation = nil }
    }

    @ViewBuilder
    private func tabSlot<Content: View>(
        _ tab: SettingsTab,
        @ViewBuilder content: () -> Content
    ) -> some View {
        let isActive = store.selectedTab == tab
        content()
            .opacity(isActive ? 1 : 0)
            .allowsHitTesting(isActive)
            .accessibilityHidden(!isActive)
            .zIndex(isActive ? 1 : 0)
    }
}

// MARK: - Tab 1: General

@available(macOS 14.0, *)
private struct GeneralSettingsView: View {
    var store: SettingsStore

    private var formatBinding: Binding<String> {
        Binding(
            get: { store.snapshot.general.outputFormat },
            set: { store.send(SettingsActionPayload(type: "set_output_format", value: $0)) }
        )
    }

    private var retinaBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.general.downscaleRetina2x },
            set: { store.send(SettingsActionPayload(type: "set_retina_downscale", flag: $0)) }
        )
    }

    private var borderBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.general.add1pxBorder },
            set: { store.send(SettingsActionPayload(type: "set_border_1px", flag: $0)) }
        )
    }

    private var historyBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.general.saveCaptureHistory },
            set: { store.send(SettingsActionPayload(type: "set_save_history", flag: $0)) }
        )
    }

    private var hoverHintBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.general.showHoverSettingsHint },
            set: { store.send(SettingsActionPayload(type: "set_hover_hint", flag: $0)) }
        )
    }

    private var captureModeBinding: Binding<String> {
        Binding(
            get: { store.snapshot.general.captureMode },
            set: { store.send(SettingsActionPayload(type: "set_capture_mode", value: $0)) }
        )
    }

    private var warmStandbyBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.general.warmStandby },
            set: { store.send(SettingsActionPayload(type: "set_warm_standby", flag: $0)) }
        )
    }

    var body: some View {
        let c = store.snapshot.copy
        Form {
            Section(c.secOutput) {
                LabeledContent {
                    Picker("", selection: formatBinding) {
                        Text("PNG").tag("png")
                        Text("AVIF").tag("avif")
                        Text("WebP").tag("webp")
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 210)
                } label: {
                    SettingRowLabel(title: c.formatLabel, subtitle: c.formatDesc)
                }

                Toggle(isOn: retinaBinding) {
                    SettingRowLabel(title: c.retinaLabel, subtitle: c.retinaDesc)
                }

                Toggle(isOn: borderBinding) {
                    SettingRowLabel(title: c.border1pxLabel, subtitle: c.border1pxDesc)
                }

                LabeledContent {
                    Text(c.saveDirValue)
                        .foregroundStyle(.secondary)
                        .font(.callout.monospaced())
                } label: {
                    SettingRowLabel(title: c.saveDirTitle, subtitle: c.saveDirDesc)
                }
            }

            Section(c.secWindowBg) {
                HStack(spacing: 12) {
                    WindowBackgroundOptionTile(
                        title: c.windowBgTransparent,
                        isTransparentMode: true,
                        selected: store.snapshot.general.windowBackground == "transparent"
                    ) {
                        store.send(SettingsActionPayload(
                            type: "set_window_background",
                            value: "transparent"
                        ))
                    }

                    WindowBackgroundOptionTile(
                        title: c.windowBgWallpaper,
                        isTransparentMode: false,
                        selected: store.snapshot.general.windowBackground == "with_wallpaper"
                    ) {
                        store.send(SettingsActionPayload(
                            type: "set_window_background",
                            value: "with_wallpaper"
                        ))
                    }
                }
                .padding(.vertical, 4)
            }

            Section(c.secHistory) {
                Toggle(isOn: historyBinding) {
                    SettingRowLabel(title: c.historyToggleLabel, subtitle: c.historyToggleDesc)
                }

                LabeledContent {
                    Button(c.historyOpenBtn) {
                        store.send(SettingsActionPayload(type: "open_history"))
                    }
                } label: {
                    Text(c.historyOpenLabel)
                }
            }

            Section(c.secInteraction) {
                LabeledContent {
                    Picker("", selection: captureModeBinding) {
                        Text(c.captureModeLive).tag("live")
                        Text(c.captureModeFreeze).tag("freeze")
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 210)
                } label: {
                    SettingRowLabel(title: c.captureModeLabel, subtitle: c.captureModeDesc)
                }

                Toggle(isOn: hoverHintBinding) {
                    SettingRowLabel(title: c.hintLabel, subtitle: c.hintDesc)
                }

                SettingRowLabel(title: c.shortcutsTitle, subtitle: c.shortcutsDesc)
            }

            Section(c.secArchitecture) {
                Toggle(isOn: warmStandbyBinding) {
                    SettingRowLabel(title: c.warmStandbyLabel, subtitle: c.warmStandbyDesc)
                }

                SettingRowLabel(title: c.archTitle, subtitle: c.archDesc)
            }
        }
        .formStyle(.grouped)
    }
}

/// Native SwiftUI vector preview tile (replaces offscreen `NSBitmapImageRep` pixel painting).
@available(macOS 14.0, *)
private struct WindowBackgroundOptionTile: View {
    let title: String
    let isTransparentMode: Bool
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 8) {
                ZStack {
                    if isTransparentMode {
                        CheckerboardPreviewBackdrop()
                    } else {
                        LinearGradient(
                            colors: [.blue, .indigo, .purple],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    }

                    // Crisp miniature macOS window silhouette using native SwiftUI shapes
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 4) {
                            Circle().fill(Color.red.opacity(0.9)).frame(width: 5, height: 5)
                            Circle().fill(Color.yellow.opacity(0.9)).frame(width: 5, height: 5)
                            Circle().fill(Color.green.opacity(0.9)).frame(width: 5, height: 5)
                            Spacer()
                        }
                        .padding(.horizontal, 6)
                        .padding(.top, 5)
                        Spacer()
                    }
                    .frame(width: 96, height: 46)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(Color(nsColor: .windowBackgroundColor).opacity(0.88))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .strokeBorder(.white.opacity(0.25), lineWidth: 0.75)
                    )
                    .shadow(color: .black.opacity(isTransparentMode ? 0.12 : 0.26), radius: 4, y: 1.5)
                }
                .frame(height: 76)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(
                            selected ? Color.accentColor : Color.secondary.opacity(0.28),
                            lineWidth: selected ? 2.5 : 1.0
                        )
                )

                HStack(spacing: 6) {
                    Text(title)
                        .font(.callout)
                        .foregroundStyle(selected ? .primary : .secondary)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(Color.accentColor)
                        .font(.callout)
                        .opacity(selected ? 1 : 0)
                        .accessibilityHidden(!selected)
                }
                .frame(minHeight: 18)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(maxWidth: .infinity)
        .transaction { $0.animation = nil }
    }
}

@available(macOS 14.0, *)
private struct CheckerboardPreviewBackdrop: View {
    var body: some View {
        Canvas { context, size in
            let cell: CGFloat = 10
            let cols = Int(ceil(size.width / cell))
            let rows = Int(ceil(size.height / cell))
            var lightPath = Path()
            for r in 0..<rows {
                for c in 0..<cols where (r + c).isMultiple(of: 2) {
                    lightPath.addRect(CGRect(x: CGFloat(c) * cell, y: CGFloat(r) * cell, width: cell, height: cell))
                }
            }
            context.fill(lightPath, with: .color(Color.primary.opacity(0.09)))
        }
        .background(Color(nsColor: .controlBackgroundColor))
    }
}

// MARK: - Tab 2: After Capture

@available(macOS 14.0, *)
private struct AfterCaptureSettingsView: View {
    var store: SettingsStore

    private var openEditorBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.afterCapture.openEditor },
            set: { store.send(SettingsActionPayload(type: "set_after_open_editor", flag: $0)) }
        )
    }

    private var copyBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.afterCapture.copyToClipboard },
            set: { store.send(SettingsActionPayload(type: "set_after_copy", flag: $0)) }
        )
    }

    private var saveBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.afterCapture.saveToDisk },
            set: { store.send(SettingsActionPayload(type: "set_after_save", flag: $0)) }
        )
    }

    private var pinBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.afterCapture.pinToScreen },
            set: { store.send(SettingsActionPayload(type: "set_after_pin", flag: $0)) }
        )
    }

    var body: some View {
        let c = store.snapshot.copy
        Form {
            Section(c.tabAfterCapture) {
                Toggle(isOn: openEditorBinding) {
                    SettingRowLabel(title: c.afterOpenEditor, subtitle: c.afterOpenEditorDesc)
                }

                Toggle(c.afterCopy, isOn: copyBinding)

                Toggle(isOn: saveBinding) {
                    SettingRowLabel(title: c.afterSave, subtitle: c.afterSaveDesc)
                }

                Toggle(c.afterPin, isOn: pinBinding)
            }

            Section {
                LabeledContent {
                    Text(c.cliQuickDesc)
                        .font(.callout.monospaced())
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                } label: {
                    Text(c.cliQuickTitle)
                }
            }
        }
        .formStyle(.grouped)
    }
}

// MARK: - Tab 3: Plugins (with builtin.optimize settings section)

@available(macOS 14.0, *)
private struct PluginsSettingsView: View {
    var store: SettingsStore

    private var losslessBinding: Binding<String> {
        Binding(
            get: { store.snapshot.optimize.losslessLevel },
            set: { store.send(SettingsActionPayload(type: "set_lossless_level", value: $0)) }
        )
    }

    private var concurrentExportsBinding: Binding<Int> {
        Binding(
            get: { min(max(store.snapshot.optimize.maxConcurrentExports, 1), 6) },
            set: { store.sendIntAction(type: "set_max_concurrent_exports", value: $0) }
        )
    }

    var body: some View {
        let c = store.snapshot.copy
        Form {
            Section {
                LabeledContent {
                    Picker("", selection: losslessBinding) {
                        Text(c.losslessBalanced).tag("balanced")
                        Text(c.losslessMax).tag("max")
                        Text(c.losslessOff).tag("off")
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 210)
                } label: {
                    SettingRowLabel(title: c.losslessLabel, subtitle: c.losslessDesc)
                }
                .opacity(store.snapshot.optimize.enabledInDefaultPreset ? 1.0 : 0.72)

                LabeledContent {
                    Picker("", selection: concurrentExportsBinding) {
                        ForEach([1, 2, 3, 4, 5, 6], id: \.self) { count in
                            Text("\(count)").tag(count)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 210)
                } label: {
                    SettingRowLabel(title: c.concurrentExportsLabel, subtitle: c.concurrentExportsDesc)
                }
            } header: {
                Text(c.secOptimizePlugin)
            } footer: {
                if !store.snapshot.optimize.enabledInDefaultPreset {
                    Text(c.losslessInactiveHint)
                }
            }

            Section {
                ForEach(store.snapshot.builtinPlugins) { item in
                    PluginCatalogRow(item: item)
                }
            } header: {
                Text("\(c.secBuiltinPlugins) (\(store.snapshot.builtinPlugins.count))")
            } footer: {
                Text(c.pluginsIntro)
            }

            Section(c.secExternalPlugins) {
                if store.snapshot.externalPlugins.isEmpty {
                    Text(c.externalEmpty)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(store.snapshot.externalPlugins) { item in
                        PluginCatalogRow(item: item)
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}

@available(macOS 14.0, *)
private struct PluginCatalogRow: View {
    let item: PluginItem

    var body: some View {
        HStack(spacing: 12) {
            SettingsSymbolBadge(
                symbol: item.symbol,
                color: semanticColor(for: item.color),
                size: 24,
                iconSize: 13
            )
            SettingRowLabel(title: item.title, subtitle: item.desc)
            Spacer(minLength: 8)
            Text(item.id)
                .font(.caption.monospaced())
                .foregroundStyle(.tertiary)
                .lineLimit(1)
        }
        .padding(.vertical, 2)
    }
}

// MARK: - Tab 4: Presets (List / Detail / CreateNew)

@available(macOS 14.0, *)
private struct PresetsSettingsView: View {
    var store: SettingsStore

    var body: some View {
        switch store.presetPage {
        case .list:
            PresetsListView(store: store)
        case .detail(let name):
            PresetDetailView(store: store, presetName: name)
        case .createNew:
            PresetCreateView(store: store)
        }
    }
}

@available(macOS 14.0, *)
private struct PresetsListView: View {
    var store: SettingsStore

    var body: some View {
        let c = store.snapshot.copy
        Form {
            Section {
                ForEach(store.snapshot.presets) { preset in
                    Button {
                        store.openPresetDetail(preset.name)
                    } label: {
                        HStack(spacing: 10) {
                            SettingRowLabel(
                                title: preset.displayTitle,
                                subtitle: "snap --preset \(preset.name)  ·  \(preset.plugins.count) \(c.pluginsCountUnit)"
                            )
                            Spacer(minLength: 8)
                            if preset.isDefault {
                                Text(c.defaultBadge)
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(Color.accentColor)
                            }
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .padding(.vertical, 2)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            } footer: {
                Text(c.presetsIntro)
            }
        }
        .formStyle(.grouped)
    }
}

@available(macOS 14.0, *)
private struct PresetDetailView: View {
    var store: SettingsStore
    let presetName: String

    var body: some View {
        let c = store.snapshot.copy
        if let preset = store.snapshot.presets.first(where: { $0.name == presetName }) {
            let catalog = store.allCatalogPlugins
            let includedSet = Set(preset.plugins)
            let included = catalog.filter { includedSet.contains($0.id) }
            let available = catalog.filter { !includedSet.contains($0.id) }

            Form {
                Section {
                    LabeledContent {
                        Text("snap --preset \(preset.name)")
                            .font(.callout.monospaced())
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    } label: {
                        Text(c.presetCliPrefix)
                    }
                }

                Section("\(c.includedHeader) (\(included.count))") {
                    if included.isEmpty {
                        Text(c.emptyPresetMsg)
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(included) { item in
                            HStack(spacing: 12) {
                                SettingsSymbolBadge(
                                    symbol: item.symbol,
                                    color: semanticColor(for: item.color),
                                    size: 24,
                                    iconSize: 13
                                )
                                SettingRowLabel(title: item.title, subtitle: item.desc)
                                Spacer(minLength: 8)
                                Button(c.removeBtn) {
                                    store.send(SettingsActionPayload(
                                        type: "remove_preset_plugin",
                                        preset: preset.name,
                                        pluginId: item.id
                                    ))
                                }
                                .controlSize(.small)
                            }
                            .padding(.vertical, 2)
                        }
                    }
                }

                if !available.isEmpty {
                    Section(c.availableHeader) {
                        ForEach(available) { item in
                            HStack(spacing: 12) {
                                SettingsSymbolBadge(
                                    symbol: item.symbol,
                                    color: semanticColor(for: item.color),
                                    size: 24,
                                    iconSize: 13
                                )
                                .opacity(0.85)
                                SettingRowLabel(title: item.title, subtitle: item.desc)
                                Spacer(minLength: 8)
                                Button(c.addBtn) {
                                    store.send(SettingsActionPayload(
                                        type: "add_preset_plugin",
                                        preset: preset.name,
                                        pluginId: item.id
                                    ))
                                }
                                .controlSize(.small)
                            }
                            .padding(.vertical, 2)
                        }
                    }
                }
            }
            .formStyle(.grouped)
        } else {
            PresetsListView(store: store)
        }
    }
}

@available(macOS 14.0, *)
private struct PresetCreateView: View {
    @Bindable var store: SettingsStore

    var body: some View {
        let c = store.snapshot.copy
        Form {
            Section {
                TextField(
                    c.presetNameLabel,
                    text: $store.draftPresetName,
                    prompt: Text(c.presetNamePlaceholder)
                )
                .onSubmit {
                    store.submitCreatePreset()
                }
            } footer: {
                if let err = store.snapshot.presetCreateError, !err.isEmpty {
                    Text(err)
                        .foregroundStyle(.red)
                } else {
                    Text(c.presetNameHint)
                }
            }

            Section(c.presetPluginsHeader) {
                ForEach(store.allCatalogPlugins) { item in
                    Toggle(isOn: Binding(
                        get: { store.draftPresetPlugins.contains(item.id) },
                        set: { checked in
                            if checked {
                                store.draftPresetPlugins.insert(item.id)
                            } else {
                                store.draftPresetPlugins.remove(item.id)
                            }
                        }
                    )) {
                        HStack(spacing: 12) {
                            SettingsSymbolBadge(
                                symbol: item.symbol,
                                color: semanticColor(for: item.color),
                                size: 24,
                                iconSize: 13
                            )
                            SettingRowLabel(title: item.title, subtitle: item.desc)
                        }
                        .padding(.vertical, 2)
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}

// MARK: - Tab 5: Language

@available(macOS 14.0, *)
private struct LanguageSettingsView: View {
    var store: SettingsStore

    private var followSystemBinding: Binding<Bool> {
        Binding(
            get: { store.snapshot.language.followSystem },
            set: { store.send(SettingsActionPayload(type: "set_lang_system", flag: $0)) }
        )
    }

    var body: some View {
        let c = store.snapshot.copy
        let activeDesc = "\(c.currentLabel): \(store.snapshot.activeLocaleNative) (\(store.snapshot.activeLocale))"
        Form {
            Section(c.secSystemDefault) {
                Toggle(isOn: followSystemBinding) {
                    SettingRowLabel(title: c.followSystemLabel, subtitle: activeDesc)
                }
            }

            Section("\(c.secLanguages) (\(store.snapshot.language.locales.count))") {
                ForEach(store.snapshot.language.locales) { loc in
                    let isSelected = !store.snapshot.language.followSystem &&
                        store.snapshot.language.fixedLocale == loc.code
                    Button {
                        store.send(SettingsActionPayload(type: "set_locale", code: loc.code))
                    } label: {
                        HStack(spacing: 8) {
                            Text(loc.nativeName)
                                .foregroundStyle(.primary)
                            Spacer(minLength: 8)
                            Text(loc.code)
                                .font(.caption.monospaced())
                                .foregroundStyle(.tertiary)
                            Image(systemName: "checkmark")
                                .font(.callout.weight(.semibold))
                                .foregroundStyle(Color.accentColor)
                                .opacity(isSelected ? 1 : 0)
                                .accessibilityHidden(!isSelected)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .transaction { $0.animation = nil }
                }
            }
        }
        .formStyle(.grouped)
    }
}

// MARK: - Tab 6: About & Permissions (Aligned with @ax-ux #68)

@available(macOS 14.0, *)
private struct AboutSettingsView: View {
    var store: SettingsStore

    var body: some View {
        let c = store.snapshot.copy
        let perms = store.snapshot.permissions

        Form {
            Section {
                HStack(spacing: 16) {
                    AppIconView(size: 64)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(store.snapshot.appName)
                            .font(.title2.weight(.semibold))
                        Text(c.aboutTagline)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                        Text(c.aboutIsolationNote)
                            .font(.caption)
                            .foregroundStyle(.tertiary)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.vertical, 6)
            }

            Section(c.secAboutInfo) {
                LabeledContent(c.aboutVersionLabel, value: store.snapshot.version)
                LabeledContent(c.aboutArchLabel, value: store.snapshot.architecture)
            }

            Section {
                PermissionRow(
                    title: c.permScreenTitle,
                    subtitle: perms.screenRecordingGranted
                        ? c.permScreenDesc
                        : "\(c.permScreenDesc) · \(c.permScreenRestartNote)",
                    granted: perms.screenRecordingGranted,
                    grantedText: c.permGranted,
                    missingText: c.permMissing,
                    actionTitle: perms.screenRecordingGranted ? c.permOpenSettingsBtn : c.permAuthorizeBtn
                ) {
                    store.send(SettingsActionPayload(type: "request_screen_recording"))
                }

                PermissionRow(
                    title: c.permAccessTitle,
                    subtitle: c.permAccessDesc,
                    granted: perms.accessibilityGranted,
                    grantedText: c.permGranted,
                    missingText: c.permMissing,
                    actionTitle: perms.accessibilityGranted ? c.permOpenSettingsBtn : c.permAuthorizeBtn
                ) {
                    store.send(SettingsActionPayload(type: "request_accessibility"))
                }

                if let guidance = perms.hostGuidance, !guidance.isEmpty {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(alignment: .top, spacing: 8) {
                            Image(systemName: "info.circle")
                                .foregroundStyle(.secondary)
                                .padding(.top, 1)
                            Text(guidance)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }

                        if perms.hostAppPath != nil || perms.binaryPath != nil {
                            HStack(spacing: 8) {
                                Button {
                                    store.send(SettingsActionPayload(type: "reveal_permission_target"))
                                } label: {
                                    Label(
                                        perms.revealTargetLabel ?? c.permRevealHostBtn,
                                        systemImage: "folder"
                                    )
                                }
                                .controlSize(.small)

                                Button {
                                    store.copyPermissionPath()
                                } label: {
                                    Label(
                                        store.copiedPathRecently ? c.permCopiedFeedback : c.permCopyPathBtn,
                                        systemImage: store.copiedPathRecently ? "checkmark" : "doc.on.doc"
                                    )
                                }
                                .controlSize(.small)
                            }
                            .padding(.leading, 22)
                        }
                    }
                    .padding(.vertical, 4)
                }
            } header: {
                Text(c.secPermissions)
            }
        }
        .formStyle(.grouped)
    }
}

@available(macOS 14.0, *)
private struct PermissionRow: View {
    let title: String
    let subtitle: String
    let granted: Bool
    let grantedText: String
    let missingText: String
    let actionTitle: String
    let action: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            SettingRowLabel(title: title, subtitle: subtitle)
            Spacer(minLength: 8)
            HStack(spacing: 4) {
                Image(systemName: granted ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                    .foregroundStyle(granted ? .green : .orange)
                Text(granted ? grantedText : missingText)
                    .font(.callout.weight(.medium))
                    .foregroundStyle(granted ? .green : .orange)
            }
            .fixedSize()

            Button(actionTitle, action: action)
                .controlSize(.small)
        }
        .padding(.vertical, 2)
    }
}

// MARK: - Shared Helpers

@available(macOS 14.0, *)
private struct SettingRowLabel: View {
    let title: String
    let subtitle: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .foregroundStyle(.primary)
                .lineLimit(2)
            if !subtitle.isEmpty {
                Text(subtitle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
        }
    }
}

@available(macOS 14.0, *)
private func semanticColor(for name: String) -> Color {
    switch name {
    case "red": return .red
    case "orange": return .orange
    case "yellow": return .yellow
    case "green": return .green
    case "mint": return .mint
    case "teal": return .teal
    case "cyan": return .cyan
    case "blue": return .blue
    case "indigo": return .indigo
    case "purple": return .purple
    case "pink": return .pink
    case "brown": return .brown
    default: return .gray
    }
}
