// Otoha macOS 原生无焦点悬浮候选窗（支持横竖排版、极光青蓝主色、深浅色自适应、神经下划线与鼠标点选）。
//
// 许可证：GPL-3.0-or-later

import AppKit
import Foundation
import QuartzCore

struct CandidatePanelSnapshot {
    let preeditConfirmed: String
    let preeditTail: String
    let preeditCursorUtf8: Int
    let showPreeditBar: Bool
    let candidates: [ComposedCandidate]
    let pageStart: Int
    let pageSize: Int
    let highlightedIndex: Int
    let totalCount: Int
    let vertical: Bool
    let showUnderline: Bool
    let readonlyNotice: Bool
}

/// 从 `~/.config/otoha/studio_ui.json` 读取的 Fluent 2 候选框偏好（与 Otoha Studio 热同步）。
private struct FluentUiSettings {
    enum ThemePref {
        case auto
        case dark
        case light
    }

    var enabled: Bool = true
    var themePref: ThemePref = .auto
    var studioThemeLight: Bool? = nil
    var fontSizePx: Float = 17.5
    var reducedMotion: Bool = false

    func resolvedTheme(appearance: NSAppearance? = nil, preferAppearance: Bool = false) -> UInt8 {
        switch themePref {
        case .dark:
            return UInt8(OTOHA_UI_THEME_DARK.rawValue)
        case .light:
            return UInt8(OTOHA_UI_THEME_LIGHT.rawValue)
        case .auto:
            if let light = studioThemeLight {
                return light ? UInt8(OTOHA_UI_THEME_LIGHT.rawValue) : UInt8(OTOHA_UI_THEME_DARK.rawValue)
            }
            // `.prohibited` 后台进程中 `NSApp?.effectiveAppearance` 可能滞后于系统深浅色切换；
            // 默认优先结合面板外观与 `AppleInterfaceStyle`（浅色时该键会被移除，深色时为 "Dark"），
            // 在外观变更回调中则信任刚更新的 `panel.effectiveAppearance`。
            let effective = appearance ?? NSApp?.effectiveAppearance
            let match = effective?.bestMatch(from: [.darkAqua, .aqua])
            let defaultsDark = UserDefaults.standard.string(forKey: "AppleInterfaceStyle") == "Dark"
            let isDark: Bool
            if preferAppearance, let match = match {
                isDark = (match == .darkAqua)
            } else {
                isDark = defaultsDark
            }
            return isDark ? UInt8(OTOHA_UI_THEME_DARK.rawValue) : UInt8(OTOHA_UI_THEME_LIGHT.rawValue)
        }
    }
}

/// 轻量 `stat()` 监听 `studio_ui.json` 变更，实现在 Otoha Studio 修改配色/字号/开关后即时生效。
private final class FluentUiPrefsWatcher {
    private let path: String
    private var lastStatCheck: TimeInterval = 0
    private var lastExists: Bool = false
    private var lastMtimeSec: Int = 0
    private var lastMtimeNsec: Int = 0
    private(set) var settings = FluentUiSettings()

    init() {
        let env = ProcessInfo.processInfo.environment
        if let xdg = env["XDG_CONFIG_HOME"], !xdg.isEmpty {
            self.path = "\(xdg)/otoha/studio_ui.json"
        } else {
            let home = env["HOME"] ?? NSHomeDirectory()
            self.path = "\(home)/.config/otoha/studio_ui.json"
        }
        reloadIfChanged(force: true)
    }

    func reloadIfChanged(force: Bool = false) {
        let now = ProcessInfo.processInfo.systemUptime
        if !force && now - lastStatCheck < 1.0 {
            return
        }
        lastStatCheck = now

        var st = stat()
        let exists = stat(path, &st) == 0
        if !exists {
            if force || lastExists {
                lastExists = false
                lastMtimeSec = 0
                lastMtimeNsec = 0
                settings = FluentUiSettings()
            }
            return
        }
        let mSec = st.st_mtimespec.tv_sec
        let mNsec = st.st_mtimespec.tv_nsec
        if !force && lastExists && mSec == lastMtimeSec && mNsec == lastMtimeNsec {
            return
        }
        lastExists = true
        lastMtimeSec = mSec
        lastMtimeNsec = mNsec

        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return
        }

        var next = FluentUiSettings()
        if let theme = obj["theme"] as? String {
            if theme == "light" {
                next.studioThemeLight = true
            } else if theme == "dark" {
                next.studioThemeLight = false
            }
        }
        if let en = obj["fcitx5_fluent_ui_enabled"] as? Bool {
            next.enabled = en
        }
        if let pref = obj["fcitx5_fluent_ui_theme"] as? String {
            if pref == "dark" {
                next.themePref = .dark
            } else if pref == "light" {
                next.themePref = .light
            } else {
                next.themePref = .auto
            }
        }
        if let fs = obj["fcitx5_fluent_ui_font_size"] as? NSNumber {
            let v = fs.floatValue
            if v.isFinite {
                next.fontSizePx = min(28.0, max(11.0, v))
            }
        }
        if let rm = obj["fcitx5_fluent_ui_reduced_motion"] as? Bool {
            next.reducedMotion = rm
        }
        settings = next
    }
}

/// 托管 BGRA8888 像素缓冲，供 `CGDataProvider` 零拷贝引用并在图像释放后自动回收到缓冲池。
private final class FluentPixelBuffer {
    let pointer: UnsafeMutablePointer<UInt8>
    let capacity: Int

    init(capacity: Int) {
        self.capacity = max(1, capacity)
        self.pointer = .allocate(capacity: self.capacity)
        self.pointer.initialize(repeating: 0, count: self.capacity)
    }

    deinit {
        pointer.deallocate()
    }
}

/// 线程安全的 BGRA 像素缓冲复用池（`CGDataProvider` 释放回调可能在后台线程触发）。
private final class FluentPixelBufferPool {
    private let lock = NSLock()
    private var available: [FluentPixelBuffer] = []
    private let maxCached: Int = 3

    func acquire(minBytes: Int) -> FluentPixelBuffer {
        let aligned = ((max(1, minBytes) + 65535) / 65536) * 65536
        lock.lock()
        if let idx = available.firstIndex(where: { $0.capacity >= minBytes }) {
            let buf = available.remove(at: idx)
            lock.unlock()
            return buf
        }
        // 若已有空闲缓冲均小于当前帧需求，淘汰最小的一块再按对齐容量分配
        if let minIdx = available.indices.min(by: { available[$0].capacity < available[$1].capacity }) {
            available.remove(at: minIdx)
        }
        lock.unlock()
        return FluentPixelBuffer(capacity: aligned)
    }

    func recycle(_ buffer: FluentPixelBuffer) {
        lock.lock()
        if available.count < maxCached {
            available.append(buffer)
        }
        lock.unlock()
    }
}

private final class FluentPixelLease {
    let buffer: FluentPixelBuffer
    let pool: FluentPixelBufferPool

    init(buffer: FluentPixelBuffer, pool: FluentPixelBufferPool) {
        self.buffer = buffer
        self.pool = pool
    }
}

/// 纯 Rust Fluent 2 光栅化帧呈现视图：通过 `CALayer.contents` 直接绘制预乘 BGRA8888 图像，并转发点击与悬停命中测试。
private final class FluentCandidateView: NSView {
    var onHitTest: ((Float, Float) -> Void)?
    var onHover: ((Float, Float) -> Void)?
    var onMouseExit: (() -> Void)?
    var onAppearanceChanged: (() -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.isOpaque = false
        layer?.backgroundColor = NSColor.clear.cgColor
        layer?.contentsGravity = .resize
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isOpaque: Bool { false }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        onAppearanceChanged?()
    }

    func present(image: CGImage, scaleFactor: CGFloat) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contentsScale = scaleFactor
        layer?.contents = image
        CATransaction.commit()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas {
            removeTrackingArea(area)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        // CoreGraphics/AppKit 视图默认左下角为原点，转换为渲染器使用的左上角逻辑坐标
        let lx = Float(pt.x)
        let ly = Float(bounds.height - pt.y)
        onHitTest?(lx, ly)
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let lx = Float(pt.x)
        let ly = Float(bounds.height - pt.y)
        onHover?(lx, ly)
    }

    override func mouseExited(with event: NSEvent) {
        onMouseExit?()
    }
}

final class CandidatePanelController {
    private let panel: NSPanel
    private let classicView: CandidateContentView
    private let fluentView: FluentCandidateView
    private let prefsWatcher = FluentUiPrefsWatcher()

    /// 纯 Rust `otoha-ui-renderer` 实例指针（主线程独占访问；启动期在后台预热初始化避免阻塞首键）。
    private var fluentRenderer: OpaquePointer?
    private var usingFluentView: Bool = false
    private var frameTimer: DispatchSourceTimer?
    private let pixelPool = FluentPixelBufferPool()
    private var lastAnchorRect: NSRect = .zero
    private var lastScaleFactor: CGFloat = 2.0
    private var lastPageStart: Int = 0
    private var lastReadonlyNotice: Bool = false
    private var fadingOut: Bool = false

    private static let releasePixelLease: CGDataProviderReleaseDataCallback = { info, _, _ in
        guard let info = info else { return }
        let lease = Unmanaged<FluentPixelLease>.fromOpaque(info).takeRetainedValue()
        lease.pool.recycle(lease.buffer)
    }

    /// macOS AppKit 为 72 DPI 逻辑点，而渲染器按 96 DPI 逻辑像素设计；
    /// 乘以 0.82 光学比例使默认 17.5 落在 ~14.35 pt，并直接以物理分辨率光栅化保持 Retina 1:1 锐利。
    private static let macOpticalScale: CGFloat = 0.82

    private static let fluentColorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
    private static let fluentBitmapInfo = CGBitmapInfo(
        rawValue: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
    )

    var onSelectIndex: ((Int) -> Void)? {
        didSet { classicView.onSelectIndex = onSelectIndex }
    }

    /// 点击 Fluent 2 候选框翻页箭头时回调：`-1` 表示上一页，`+1` 表示下一页。
    var onPageTurn: ((Int) -> Void)?

    init() {
        let classic = CandidateContentView(frame: NSRect(x: 0, y: 0, width: 320, height: 64))
        let fluent = FluentCandidateView(frame: NSRect(x: 0, y: 0, width: 320, height: 64))
        self.classicView = classic
        self.fluentView = fluent

        let p = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 64),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        // 禁止设置 isFloatingPanel = true（AppKit 会在其内部将 level 重置为 .floating = 3，导致被聚焦搜索遮挡）；
        // 直接使用 CGShieldingWindowLevel，确保候选窗稳居聚焦搜索、Raycast、弹出菜单与全屏辅助窗之上。
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.hidesOnDeactivate = false
        p.ignoresMouseEvents = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        p.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        p.contentView = classic
        self.panel = p

        fluent.onHitTest = { [weak self] lx, ly in
            self?.handleFluentClick(logicalX: lx, logicalY: ly)
        }
        fluent.onHover = { [weak self] lx, ly in
            self?.handleFluentHover(logicalX: lx, logicalY: ly)
        }
        fluent.onMouseExit = { [weak self] in
            self?.handleFluentHoverClear()
        }
        fluent.onAppearanceChanged = { [weak self] in
            self?.handleFluentAppearanceChange()
        }

        // 后台预热系统字体扫描与渲染器实例，完成后移交主线程独占持有
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let ptr = otoha_ui_new()
            DispatchQueue.main.async {
                guard let self = self else {
                    if let p = ptr {
                        otoha_ui_free(p)
                    }
                    return
                }
                self.fluentRenderer = ptr
            }
        }
    }

    deinit {
        stopFrameTimer()
        if let renderer = fluentRenderer {
            otoha_ui_free(renderer)
            fluentRenderer = nil
        }
    }

    private static func monotonicNowMs() -> UInt64 {
        DispatchTime.now().uptimeNanoseconds / 1_000_000
    }

    private func switchViewMode(fluent: Bool) {
        guard usingFluentView != fluent else { return }
        usingFluentView = fluent
        if fluent {
            // Fluent 渲染器内部自带 Mica 柔和投影，关闭系统窗口阴影防止双重重影
            panel.hasShadow = false
            panel.contentView = fluentView
        } else {
            stopFrameTimer()
            fadingOut = false
            if let r = fluentRenderer {
                otoha_ui_reset_immediate(r)
            }
            panel.hasShadow = true
            panel.contentView = classicView
        }
    }

    func update(snapshot: CandidatePanelSnapshot, anchorRect: NSRect) {
        prefsWatcher.reloadIfChanged(force: false)
        let shouldUseFluent = (fluentRenderer != nil) && prefsWatcher.settings.enabled && !snapshot.vertical
        if shouldUseFluent, let renderer = fluentRenderer {
            switchViewMode(fluent: true)
            updateFluent(renderer: renderer, snapshot: snapshot, anchorRect: anchorRect)
            return
        }

        switchViewMode(fluent: false)
        classicView.applyUiSettings(prefsWatcher.settings)
        let size = classicView.update(snapshot: snapshot)
        let origin = computeOrigin(panelSize: size, anchorRect: anchorRect, anchorOffsetX: 0, anchorOffsetY: 0, shadowBottom: 0)
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFrontRegardless()
    }

    func hide(immediate: Bool = false) {
        if usingFluentView, let renderer = fluentRenderer {
            if immediate || !panel.isVisible || prefsWatcher.settings.reducedMotion {
                stopFrameTimer()
                fadingOut = false
                otoha_ui_reset_immediate(renderer)
                if panel.isVisible {
                    panel.orderOut(nil)
                }
                return
            }
            if fadingOut {
                return
            }
            fadingOut = true
            let nowMs = Self.monotonicNowMs()
            var empty = OtohaUiSnapshotInput()
            empty.preedit_cursor = -1
            empty.cursor_index = -1
            empty.page_index = -1
            empty.visible = 0
            _ = otoha_ui_set_hover(renderer, -1)
            otoha_ui_update_snapshot(renderer, &empty, nowMs)
            renderFluentFrame(renderer: renderer, nowMs: nowMs, freezePosition: true)
            return
        }

        stopFrameTimer()
        fadingOut = false
        if panel.isVisible {
            panel.orderOut(nil)
        }
    }

    private func updateFluent(renderer: OpaquePointer, snapshot: CandidatePanelSnapshot, anchorRect: NSRect) {
        fadingOut = false
        lastAnchorRect = anchorRect
        lastPageStart = snapshot.pageStart
        lastReadonlyNotice = snapshot.readonlyNotice

        let targetScreen = Self.bestScreen(for: anchorRect)
        let backingScale = max(1.0, min(4.0, targetScreen?.backingScaleFactor ?? 2.0))
        lastScaleFactor = backingScale

        let visibleW = targetScreen?.visibleFrame.width ?? 1440
        let maxLogicalW = UInt32(max(480, min(920, Int((visibleW - 32.0) / Self.macOpticalScale))))
        let renderScale = Float(max(0.75, min(4.0, backingScale * Self.macOpticalScale)))
        var cfg = OtohaUiConfig(
            theme: prefsWatcher.settings.resolvedTheme(appearance: panel.effectiveAppearance),
            reduced_motion: prefsWatcher.settings.reducedMotion ? 1 : 0,
            font_size_px: prefsWatcher.settings.fontSizePx,
            scale_factor: renderScale,
            max_logical_w: maxLogicalW
        )
        otoha_ui_set_config(renderer, &cfg)

        // 将全部 UTF-8 字符串紧凑写入单一连续内存区，保证 C FFI 指针生命周期安全且无嵌套闭包开销
        var arena: [UInt8] = []
        arena.reserveCapacity(512)
        func appendUtf8(_ s: String) -> (Int, Int) {
            let start = arena.count
            arena.append(contentsOf: s.utf8)
            return (start, arena.count - start)
        }

        let preeditText = snapshot.showPreeditBar ? (snapshot.preeditConfirmed + snapshot.preeditTail) : ""
        let preeditSpan = appendUtf8(preeditText)
        let preeditCursor: Int32 = snapshot.showPreeditBar
            ? Int32(snapshot.preeditConfirmed.utf8.count + snapshot.preeditCursorUtf8)
            : -1
        let auxUpSpan = appendUtf8("")
        let auxDownSpan = appendUtf8("")

        let end = min(snapshot.candidates.count, snapshot.pageStart + snapshot.pageSize)
        let slice = snapshot.pageStart < end ? Array(snapshot.candidates[snapshot.pageStart..<end]) : []

        struct SpanCand {
            let label: (Int, Int)
            let text: (Int, Int)
            let comment: (Int, Int)
            let ulEnd: Int
        }
        var spanCands: [SpanCand] = []
        spanCands.reserveCapacity(slice.count)
        for (offset, cand) in slice.enumerated() {
            let labelStr = snapshot.readonlyNotice ? "" : "\(offset + 1)"
            let ulEnd = snapshot.showUnderline ? cand.underlineBytes : 0
            spanCands.append(SpanCand(
                label: appendUtf8(labelStr),
                text: appendUtf8(cand.text),
                comment: appendUtf8(cand.comment),
                ulEnd: ulEnd
            ))
        }

        // 确保 arena 非空，使 withUnsafeBufferPointer 始终提供有效非空基址
        if arena.isEmpty {
            arena.append(0)
        }

        let relCursor: Int32
        if snapshot.readonlyNotice || slice.isEmpty {
            relCursor = -1
        } else {
            let rel = snapshot.highlightedIndex - snapshot.pageStart
            relCursor = (rel >= 0 && rel < slice.count) ? Int32(rel) : -1
        }
        let pageIndex: Int32 = snapshot.readonlyNotice
            ? -1
            : Int32(snapshot.pageStart / max(1, snapshot.pageSize))
        let hasPrev: UInt8 = (!snapshot.readonlyNotice && snapshot.pageStart > 0) ? 1 : 0
        let hasNext: UInt8 = (!snapshot.readonlyNotice && snapshot.pageStart + snapshot.pageSize < snapshot.totalCount) ? 1 : 0
        let hasContent = !preeditText.isEmpty || !slice.isEmpty
        let nowMs = Self.monotonicNowMs()

        arena.withUnsafeBufferPointer { rawBuf in
            guard let base = rawBuf.baseAddress else { return }
            let charBase = UnsafeRawPointer(base).assumingMemoryBound(to: CChar.self)
            let ffiCands: [OtohaUiCandidateInput] = spanCands.map { sc in
                OtohaUiCandidateInput(
                    label_ptr: sc.label.1 > 0 ? charBase.advanced(by: sc.label.0) : nil,
                    label_len: sc.label.1,
                    text_ptr: sc.text.1 > 0 ? charBase.advanced(by: sc.text.0) : nil,
                    text_len: sc.text.1,
                    comment_ptr: sc.comment.1 > 0 ? charBase.advanced(by: sc.comment.0) : nil,
                    comment_len: sc.comment.1,
                    underline_start: 0,
                    underline_end: sc.ulEnd
                )
            }
            ffiCands.withUnsafeBufferPointer { candsBuf in
                var snap = OtohaUiSnapshotInput(
                    preedit_ptr: preeditSpan.1 > 0 ? charBase.advanced(by: preeditSpan.0) : nil,
                    preedit_len: preeditSpan.1,
                    preedit_cursor: preeditSpan.1 > 0 ? preeditCursor : -1,
                    aux_up_ptr: auxUpSpan.1 > 0 ? charBase.advanced(by: auxUpSpan.0) : nil,
                    aux_up_len: auxUpSpan.1,
                    aux_down_ptr: auxDownSpan.1 > 0 ? charBase.advanced(by: auxDownSpan.0) : nil,
                    aux_down_len: auxDownSpan.1,
                    candidates: candsBuf.isEmpty ? nil : candsBuf.baseAddress,
                    candidate_count: candsBuf.count,
                    cursor_index: relCursor,
                    page_index: pageIndex,
                    has_prev_page: hasPrev,
                    has_next_page: hasNext,
                    visible: hasContent ? 1 : 0
                )
                otoha_ui_update_snapshot(renderer, &snap, nowMs)
            }
        }

        renderFluentFrame(renderer: renderer, nowMs: nowMs, freezePosition: false)
    }

    private func renderFluentFrame(renderer: OpaquePointer, nowMs: UInt64, freezePosition: Bool) {
        let metrics = otoha_ui_measure(renderer, nowMs)
        if metrics.visible == 0 || metrics.buffer_w == 0 || metrics.buffer_h == 0 {
            stopFrameTimer()
            fadingOut = false
            if panel.isVisible {
                panel.orderOut(nil)
            }
            return
        }

        let bufW = Int(metrics.buffer_w)
        let bufH = Int(metrics.buffer_h)
        let stride = bufW * 4
        let byteCount = stride * bufH
        let buffer = pixelPool.acquire(minBytes: byteCount)
        let needsNext = otoha_ui_render_bgra(
            renderer,
            nowMs,
            buffer.pointer,
            metrics.buffer_w,
            metrics.buffer_h,
            UInt32(stride)
        )

        // 通过自定义释放回调将缓冲直接交给 CGDataProvider，避免每帧整图堆分配与拷贝；
        // 像素缓冲在对应 CGImage 释放后才归还复用池，避免被后续帧覆写。
        let lease = FluentPixelLease(buffer: buffer, pool: pixelPool)
        let leasePtr = Unmanaged.passRetained(lease).toOpaque()
        let image: CGImage?
        if let provider = CGDataProvider(
            dataInfo: leasePtr,
            data: buffer.pointer,
            size: byteCount,
            releaseData: Self.releasePixelLease
        ) {
            image = CGImage(
                width: bufW,
                height: bufH,
                bitsPerComponent: 8,
                bitsPerPixel: 32,
                bytesPerRow: stride,
                space: Self.fluentColorSpace,
                bitmapInfo: Self.fluentBitmapInfo,
                provider: provider,
                decode: nil,
                shouldInterpolate: true,
                intent: .defaultIntent
            )
        } else {
            // 创建失败时 CoreGraphics 不会调用释放回调，需主动释放并归还缓冲
            let failed = Unmanaged<FluentPixelLease>.fromOpaque(leasePtr).takeRetainedValue()
            pixelPool.recycle(failed.buffer)
            image = nil
        }

        if let cgImg = image {
            // 直接用物理缓冲尺寸除以 backingScaleFactor，确保 Retina 1:1 物理像素对齐无重采样模糊
            let displaySize = NSSize(
                width: CGFloat(bufW) / lastScaleFactor,
                height: CGFloat(bufH) / lastScaleFactor
            )
            if !freezePosition || !panel.isVisible {
                let origin = computeOrigin(
                    panelSize: displaySize,
                    anchorRect: lastAnchorRect,
                    anchorOffsetX: CGFloat(metrics.anchor_offset_x) * Self.macOpticalScale,
                    anchorOffsetY: CGFloat(metrics.anchor_offset_y) * Self.macOpticalScale,
                    shadowBottom: 18.0 * Self.macOpticalScale
                )
                let nextFrame = NSRect(origin: origin, size: displaySize)
                if panel.frame != nextFrame {
                    panel.setFrame(nextFrame, display: false)
                    fluentView.frame = NSRect(origin: .zero, size: displaySize)
                }
            }
            fluentView.present(image: cgImg, scaleFactor: lastScaleFactor)
            if !panel.isVisible {
                panel.orderFrontRegardless()
            }
        }

        if needsNext || metrics.needs_next_frame != 0 {
            ensureFrameTimerRunning()
        } else {
            stopFrameTimer()
        }
    }

    private func ensureFrameTimerRunning() {
        guard frameTimer == nil else { return }
        let timer = DispatchSource.makeTimerSource(queue: .main)
        // 8ms 帧间隔平滑适配 60Hz 与 120Hz ProMotion 屏幕，动效收敛后自动停止
        timer.schedule(deadline: .now() + .milliseconds(8), repeating: .milliseconds(8), leeway: .milliseconds(1))
        timer.setEventHandler { [weak self] in
            guard let self = self, self.usingFluentView, let renderer = self.fluentRenderer else {
                self?.stopFrameTimer()
                return
            }
            self.renderFluentFrame(renderer: renderer, nowMs: Self.monotonicNowMs(), freezePosition: self.fadingOut)
        }
        frameTimer = timer
        timer.resume()
    }

    private func stopFrameTimer() {
        frameTimer?.cancel()
        frameTimer = nil
    }

    private func handleFluentClick(logicalX: Float, logicalY: Float) {
        guard !lastReadonlyNotice, let renderer = fluentRenderer else { return }
        let invScale = Float(1.0 / Self.macOpticalScale)
        let hit = otoha_ui_hit_test(renderer, logicalX * invScale, logicalY * invScale)
        if hit >= 0 {
            onSelectIndex?(lastPageStart + Int(hit))
        } else if hit == -2 {
            onPageTurn?(-1)
        } else if hit == -3 {
            onPageTurn?(1)
        }
    }

    private func handleFluentHover(logicalX: Float, logicalY: Float) {
        guard usingFluentView, !fadingOut, !lastReadonlyNotice, let renderer = fluentRenderer else { return }
        let invScale = Float(1.0 / Self.macOpticalScale)
        let hit = otoha_ui_hit_test(renderer, logicalX * invScale, logicalY * invScale)
        if otoha_ui_set_hover(renderer, hit) {
            renderFluentFrame(renderer: renderer, nowMs: Self.monotonicNowMs(), freezePosition: true)
        }
    }

    private func handleFluentHoverClear() {
        guard usingFluentView, !fadingOut, let renderer = fluentRenderer else { return }
        if otoha_ui_set_hover(renderer, -1) {
            renderFluentFrame(renderer: renderer, nowMs: Self.monotonicNowMs(), freezePosition: true)
        }
    }

    private func handleFluentAppearanceChange() {
        guard usingFluentView, panel.isVisible, let renderer = fluentRenderer else { return }
        prefsWatcher.reloadIfChanged(force: false)
        let targetScreen = Self.bestScreen(for: lastAnchorRect)
        let backingScale = max(1.0, min(4.0, targetScreen?.backingScaleFactor ?? lastScaleFactor))
        lastScaleFactor = backingScale
        let visibleW = targetScreen?.visibleFrame.width ?? 1440
        let maxLogicalW = UInt32(max(480, min(920, Int((visibleW - 32.0) / Self.macOpticalScale))))
        let renderScale = Float(max(0.75, min(4.0, backingScale * Self.macOpticalScale)))
        var cfg = OtohaUiConfig(
            theme: prefsWatcher.settings.resolvedTheme(appearance: panel.effectiveAppearance, preferAppearance: true),
            reduced_motion: prefsWatcher.settings.reducedMotion ? 1 : 0,
            font_size_px: prefsWatcher.settings.fontSizePx,
            scale_factor: renderScale,
            max_logical_w: maxLogicalW
        )
        otoha_ui_set_config(renderer, &cfg)
        renderFluentFrame(renderer: renderer, nowMs: Self.monotonicNowMs(), freezePosition: fadingOut)
    }

    /// 选择最匹配目标光标矩形的屏幕（优先相交屏幕，其次按中心点距离取最近屏幕，零锚点时优先鼠标所在屏幕）。
    private static func bestScreen(for anchorRect: NSRect) -> NSScreen? {
        let screens = NSScreen.screens
        guard !screens.isEmpty else { return NSScreen.main }
        if anchorRect != .zero {
            let probe = NSRect(
                x: anchorRect.minX,
                y: anchorRect.minY,
                width: max(anchorRect.width, 1),
                height: max(anchorRect.height, 1)
            )
            if let hit = screens.first(where: { $0.frame.intersects(probe) }) {
                return hit
            }
            let cx = probe.midX
            let cy = probe.midY
            return screens.min(by: { a, b in
                let da = hypot(
                    max(a.frame.minX - cx, max(0, cx - a.frame.maxX)),
                    max(a.frame.minY - cy, max(0, cy - a.frame.maxY))
                )
                let db = hypot(
                    max(b.frame.minX - cx, max(0, cx - b.frame.maxX)),
                    max(b.frame.minY - cy, max(0, cy - b.frame.maxY))
                )
                return da < db
            })
        }
        return screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) })
            ?? NSScreen.main
            ?? screens.first
    }

    /// 根据宿主光标矩形、阴影外边距与所在屏幕边界计算候选窗最佳位置，避免卡片主体溢出屏幕边缘。
    private func computeOrigin(
        panelSize: NSSize,
        anchorRect: NSRect,
        anchorOffsetX: CGFloat,
        anchorOffsetY: CGFloat,
        shadowBottom: CGFloat
    ) -> NSPoint {
        let targetScreen = Self.bestScreen(for: anchorRect)
        let visible = targetScreen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let gap: CGFloat = 6
        let margin: CGFloat = 8

        var x: CGFloat
        var y: CGFloat
        if anchorRect == .zero {
            // 部分宿主（如 Electron / 终端窗口）会返回零锚点，优先贴近当前鼠标位置，仅在鼠标不在可见屏内时退化到屏幕中央。
            let mouse = NSEvent.mouseLocation
            if visible.contains(mouse) {
                x = mouse.x + 12 - anchorOffsetX
                let belowY = mouse.y - 14 - (panelSize.height - anchorOffsetY)
                if belowY + shadowBottom >= visible.minY + margin {
                    y = belowY
                } else {
                    y = mouse.y + 14 - shadowBottom
                }
            } else {
                x = visible.midX - panelSize.width / 2
                y = visible.midY - panelSize.height / 2
            }
        } else {
            x = anchorRect.minX - anchorOffsetX
            // 默认置于光标下方（卡片主体顶边对齐光标底边 - gap）；若下方空间不足则翻转至光标上方。
            let belowY = anchorRect.minY - gap - (panelSize.height - anchorOffsetY)
            if belowY + shadowBottom >= visible.minY + margin {
                y = belowY
            } else {
                y = anchorRect.maxY + gap - shadowBottom
            }
        }

        let maxX = visible.maxX - margin - (panelSize.width - anchorOffsetX)
        let minX = visible.minX + margin - anchorOffsetX
        if x > maxX {
            x = maxX
        }
        if x < minX {
            x = minX
        }

        let maxY = visible.maxY - margin - (panelSize.height - anchorOffsetY)
        let minY = visible.minY + margin - shadowBottom
        if y > maxY {
            y = maxY
        }
        if y < minY {
            y = minY
        }

        return NSPoint(x: floor(x), y: floor(y))
    }
}

private final class CandidateContentView: NSView {
    private struct ItemLayout {
        let globalIndex: Int
        let rect: NSRect
        let label: String
        let text: NSAttributedString
        let comment: String
        let highlighted: Bool
    }

    var onSelectIndex: ((Int) -> Void)?

    private var snapshot: CandidatePanelSnapshot?
    private var preeditAttr: NSAttributedString?
    private var preeditRect: NSRect = .zero
    private var preeditCaretX: CGFloat?
    private var pageBadgeText: String = ""
    private var pageBadgeRect: NSRect = .zero
    private var dividerY: CGFloat?
    private var items: [ItemLayout] = []
    private var hoveredGlobalIndex: Int?

    private let padX: CGFloat = 12
    private let padY: CGFloat = 9
    private let cornerRadius: CGFloat = 11

    private var uiSettings = FluentUiSettings()
    private var preferNotificationAppearance: Bool = false
    private var cachedFontScale: CGFloat = 1.0

    override var isFlipped: Bool { true }

    private var isDarkMode: Bool {
        let effective = window?.effectiveAppearance ?? effectiveAppearance
        return uiSettings.resolvedTheme(
            appearance: effective,
            preferAppearance: preferNotificationAppearance
        ) == UInt8(OTOHA_UI_THEME_DARK.rawValue)
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        preferNotificationAppearance = true
        if let snap = snapshot {
            _ = update(snapshot: snap)
        } else {
            needsDisplay = true
        }
    }

    func applyUiSettings(_ settings: FluentUiSettings) {
        preferNotificationAppearance = false
        let sizeChanged = abs(settings.fontSizePx - uiSettings.fontSizePx) > 0.01
        uiSettings = settings
        if sizeChanged {
            let scale = min(1.45, max(0.78, CGFloat(settings.fontSizePx / 17.5)))
            cachedFontScale = scale
            let roundHalf: (CGFloat) -> CGFloat = { ($0 * 2.0).rounded() / 2.0 }
            preeditFont = NSFont.systemFont(ofSize: max(10.0, roundHalf(13.5 * scale)), weight: .medium)
            labelFont = NSFont.monospacedDigitSystemFont(ofSize: max(9.5, roundHalf(12.0 * scale)), weight: .semibold)
            candFont = NSFont.systemFont(ofSize: max(11.5, roundHalf(15.0 * scale)), weight: .regular)
            candHighlightFont = NSFont.systemFont(ofSize: max(11.5, roundHalf(15.0 * scale)), weight: .medium)
            commentFont = NSFont.systemFont(ofSize: max(9.0, roundHalf(10.5 * scale)), weight: .regular)
        }
    }

    // 极光青蓝主题色板（与 Otoha Studio 及 Fcitx5 主题保持一致）
    private var bgColor: NSColor {
        isDarkMode
            ? NSColor(calibratedRed: 0.086, green: 0.102, blue: 0.133, alpha: 0.96)
            : NSColor(calibratedRed: 0.988, green: 0.992, blue: 0.998, alpha: 0.97)
    }

    private var borderColor: NSColor {
        isDarkMode
            ? NSColor(calibratedRed: 0.220, green: 0.741, blue: 0.973, alpha: 0.26)
            : NSColor(calibratedRed: 0.055, green: 0.647, blue: 0.914, alpha: 0.24)
    }

    private var dividerColor: NSColor {
        isDarkMode
            ? NSColor(white: 1.0, alpha: 0.09)
            : NSColor(white: 0.0, alpha: 0.07)
    }

    private var accentBgColor: NSColor {
        isDarkMode
            ? NSColor(calibratedRed: 0.055, green: 0.647, blue: 0.914, alpha: 0.24)
            : NSColor(calibratedRed: 0.055, green: 0.647, blue: 0.914, alpha: 0.14)
    }

    private var hoverBgColor: NSColor {
        isDarkMode ? NSColor(white: 1.0, alpha: 0.07) : NSColor(white: 0.0, alpha: 0.05)
    }

    private var accentColor: NSColor {
        isDarkMode
            ? NSColor(calibratedRed: 0.220, green: 0.741, blue: 0.973, alpha: 1.0)
            : NSColor(calibratedRed: 0.012, green: 0.518, blue: 0.780, alpha: 1.0)
    }

    private var primaryTextColor: NSColor {
        isDarkMode
            ? NSColor(calibratedRed: 0.945, green: 0.961, blue: 0.976, alpha: 1.0)
            : NSColor(calibratedRed: 0.071, green: 0.098, blue: 0.149, alpha: 1.0)
    }

    private var secondaryTextColor: NSColor {
        isDarkMode
            ? NSColor(calibratedRed: 0.580, green: 0.639, blue: 0.722, alpha: 1.0)
            : NSColor(calibratedRed: 0.392, green: 0.455, blue: 0.545, alpha: 1.0)
    }

    /// 候选注解（如 Tab 词位轮换差异提示）降低透明度，与主候选句保持视觉层级区分。
    private var commentTextColor: NSColor {
        secondaryTextColor.withAlphaComponent(0.55)
    }

    private var preeditFont = NSFont.systemFont(ofSize: 13.5, weight: .medium)
    private var labelFont = NSFont.monospacedDigitSystemFont(ofSize: 12.0, weight: .semibold)
    private var candFont = NSFont.systemFont(ofSize: 15.0, weight: .regular)
    private var candHighlightFont = NSFont.systemFont(ofSize: 15.0, weight: .medium)
    private var commentFont = NSFont.systemFont(ofSize: 10.5, weight: .regular)

    func update(snapshot: CandidatePanelSnapshot) -> NSSize {
        self.snapshot = snapshot
        self.hoveredGlobalIndex = nil
        self.items.removeAll(keepingCapacity: true)
        self.preeditAttr = nil
        self.preeditRect = .zero
        self.preeditCaretX = nil
        self.pageBadgeText = ""
        self.pageBadgeRect = .zero
        self.dividerY = nil

        let totalPages = max(1, (snapshot.totalCount + snapshot.pageSize - 1) / max(1, snapshot.pageSize))
        let currentPage = (snapshot.pageStart / max(1, snapshot.pageSize)) + 1
        if totalPages > 1 && !snapshot.readonlyNotice {
            pageBadgeText = "\(currentPage)/\(totalPages)"
        }

        var cursorY: CGFloat = padY
        var maxWidth: CGFloat = 120

        // 1. 预编辑栏（固定悬浮窗模式）
        if snapshot.showPreeditBar {
            let fullPreedit = NSMutableAttributedString()
            if !snapshot.preeditConfirmed.isEmpty {
                fullPreedit.append(NSAttributedString(
                    string: snapshot.preeditConfirmed,
                    attributes: [.font: preeditFont, .foregroundColor: primaryTextColor]
                ))
            }
            if !snapshot.preeditTail.isEmpty {
                fullPreedit.append(NSAttributedString(
                    string: snapshot.preeditTail,
                    attributes: [.font: preeditFont, .foregroundColor: accentColor]
                ))
            }
            if snapshot.preeditCursorUtf8 < snapshot.preeditTail.utf8.count {
                let confirmedW = snapshot.preeditConfirmed.isEmpty
                    ? 0
                    : (snapshot.preeditConfirmed as NSString).size(withAttributes: [.font: preeditFont]).width
                let utf16Len = OtohaText.utf16LengthForUtf8Prefix(
                    snapshot.preeditTail,
                    byteLimit: snapshot.preeditCursorUtf8
                )
                let tailPrefix = (snapshot.preeditTail as NSString).substring(to: utf16Len)
                let prefixW = tailPrefix.isEmpty
                    ? 0
                    : (tailPrefix as NSString).size(withAttributes: [.font: preeditFont]).width
                preeditCaretX = padX + confirmedW + prefixW
            }
            let pSize = fullPreedit.size()
            let badgeSize = pageBadgeText.isEmpty
                ? NSSize.zero
                : (pageBadgeText as NSString).size(withAttributes: [.font: commentFont])
            let headerWidth = pSize.width + (badgeSize.width > 0 ? badgeSize.width + 18 : 0)
            preeditAttr = fullPreedit
            preeditRect = NSRect(x: padX, y: cursorY, width: ceil(pSize.width), height: ceil(pSize.height))
            maxWidth = max(maxWidth, headerWidth + padX * 2)
            cursorY += ceil(pSize.height) + 7
            dividerY = cursorY
            cursorY += 7
        }

        // 2. 候选词排版（横向或纵向）
        let end = min(snapshot.candidates.count, snapshot.pageStart + snapshot.pageSize)
        let slice = snapshot.pageStart < end ? snapshot.candidates[snapshot.pageStart..<end] : []

        let itemPadX: CGFloat = 8
        let itemPadY: CGFloat = 4
        let itemGap: CGFloat = 6

        if snapshot.vertical {
            var badgeSize = NSSize.zero
            if !snapshot.showPreeditBar && !pageBadgeText.isEmpty {
                badgeSize = (pageBadgeText as NSString).size(withAttributes: [.font: commentFont])
            }
            var rowWidths: [CGFloat] = []
            var pending: [(Int, String, NSAttributedString, String, Bool, CGFloat, CGFloat)] = []
            for (offset, cand) in slice.enumerated() {
                let gIdx = snapshot.pageStart + offset
                let hi = (gIdx == snapshot.highlightedIndex) && !snapshot.readonlyNotice
                let label = snapshot.readonlyNotice ? "" : "\(offset + 1)"
                let attr = buildCandidateAttr(cand: cand, highlighted: hi, showUnderline: snapshot.showUnderline)
                let labelW = label.isEmpty ? 0 : ceil((label as NSString).size(withAttributes: [.font: labelFont]).width) + 6
                let textSize = attr.size()
                let commentW = cand.comment.isEmpty
                    ? 0
                    : ceil((cand.comment as NSString).size(withAttributes: [.font: commentFont]).width) + 7
                var rowW = itemPadX * 2 + labelW + ceil(textSize.width) + commentW
                if offset == 0 && badgeSize.width > 0 {
                    rowW += ceil(badgeSize.width) + 12
                }
                let rowH = ceil(max(textSize.height, 19 * cachedFontScale)) + itemPadY * 2
                rowWidths.append(rowW)
                pending.append((gIdx, label, attr, cand.comment, hi, rowW, rowH))
            }
            let contentW = max(maxWidth - padX * 2, rowWidths.max() ?? 100)
            maxWidth = max(maxWidth, contentW + padX * 2)
            for p in pending {
                let rect = NSRect(x: padX - 2, y: cursorY, width: contentW + 4, height: p.6)
                items.append(ItemLayout(
                    globalIndex: p.0,
                    rect: rect,
                    label: p.1,
                    text: p.2,
                    comment: p.3,
                    highlighted: p.4
                ))
                cursorY += p.6 + 2
            }
            if !pending.isEmpty {
                cursorY -= 2
            }
        } else {
            var x: CGFloat = padX
            var rowH: CGFloat = ceil(28 * min(1.0, cachedFontScale))
            for (offset, cand) in slice.enumerated() {
                let gIdx = snapshot.pageStart + offset
                let hi = (gIdx == snapshot.highlightedIndex) && !snapshot.readonlyNotice
                let label = snapshot.readonlyNotice ? "" : "\(offset + 1)"
                let attr = buildCandidateAttr(cand: cand, highlighted: hi, showUnderline: snapshot.showUnderline)
                let labelW = label.isEmpty ? 0 : ceil((label as NSString).size(withAttributes: [.font: labelFont]).width) + 5
                let textSize = attr.size()
                let commentW = cand.comment.isEmpty
                    ? 0
                    : ceil((cand.comment as NSString).size(withAttributes: [.font: commentFont]).width) + 7
                let itemW = itemPadX * 2 + labelW + ceil(textSize.width) + commentW
                let itemH = ceil(max(textSize.height, 19 * cachedFontScale)) + itemPadY * 2
                rowH = max(rowH, itemH)
                let rect = NSRect(x: x, y: cursorY, width: itemW, height: itemH)
                items.append(ItemLayout(
                    globalIndex: gIdx,
                    rect: rect,
                    label: label,
                    text: attr,
                    comment: cand.comment,
                    highlighted: hi
                ))
                x += itemW + itemGap
            }
            let rowTotalW = max(x - itemGap + padX, padX * 2 + 60)
            if !snapshot.showPreeditBar && !pageBadgeText.isEmpty {
                let badgeSize = (pageBadgeText as NSString).size(withAttributes: [.font: commentFont])
                maxWidth = max(maxWidth, rowTotalW + badgeSize.width + 12)
            } else {
                maxWidth = max(maxWidth, rowTotalW)
            }
            cursorY += rowH
        }

        // 右上角页码定位
        if !pageBadgeText.isEmpty {
            let bSize = (pageBadgeText as NSString).size(withAttributes: [.font: commentFont])
            let bY = snapshot.showPreeditBar ? preeditRect.minY + 1 : padY + 6
            pageBadgeRect = NSRect(
                x: maxWidth - padX - ceil(bSize.width),
                y: bY,
                width: ceil(bSize.width),
                height: ceil(bSize.height)
            )
        }

        let finalSize = NSSize(width: ceil(maxWidth), height: ceil(cursorY + padY))
        self.frame = NSRect(origin: .zero, size: finalSize)
        self.needsDisplay = true
        return finalSize
    }

    private func buildCandidateAttr(
        cand: ComposedCandidate,
        highlighted: Bool,
        showUnderline: Bool
    ) -> NSAttributedString {
        let font = highlighted ? candHighlightFont : candFont
        let color = highlighted ? accentColor : primaryTextColor
        let attr = NSMutableAttributedString(
            string: cand.text,
            attributes: [.font: font, .foregroundColor: color]
        )
        if showUnderline && cand.underlineBytes > 0 {
            let utf16Len = OtohaText.utf16LengthForUtf8Prefix(cand.text, byteLimit: cand.underlineBytes)
            if utf16Len > 0 {
                attr.addAttributes(
                    [
                        .underlineStyle: NSUnderlineStyle.single.rawValue,
                        .underlineColor: accentColor.withAlphaComponent(0.75),
                    ],
                    range: NSRange(location: 0, length: utf16Len)
                )
            }
        }
        return attr
    }

    override func draw(_ dirtyRect: NSRect) {
        let boundsPath = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: cornerRadius, yRadius: cornerRadius)
        bgColor.setFill()
        boundsPath.fill()
        borderColor.setStroke()
        boundsPath.lineWidth = 1.0
        boundsPath.stroke()

        if let p = preeditAttr {
            p.draw(in: preeditRect)
        }
        if let caretX = preeditCaretX {
            accentColor.setFill()
            NSRect(
                x: caretX,
                y: preeditRect.minY + 1,
                width: 1.5,
                height: max(12, preeditRect.height - 2)
            ).fill()
        }

        if let divY = dividerY {
            dividerColor.setFill()
            NSRect(x: padX, y: divY, width: bounds.width - padX * 2, height: 1).fill()
        }

        if !pageBadgeText.isEmpty {
            (pageBadgeText as NSString).draw(
                in: pageBadgeRect,
                withAttributes: [.font: commentFont, .foregroundColor: secondaryTextColor]
            )
        }

        for item in items {
            if item.highlighted {
                let pill = NSBezierPath(roundedRect: item.rect, xRadius: 7, yRadius: 7)
                accentBgColor.setFill()
                pill.fill()
            } else if hoveredGlobalIndex == item.globalIndex {
                let pill = NSBezierPath(roundedRect: item.rect, xRadius: 7, yRadius: 7)
                hoverBgColor.setFill()
                pill.fill()
            }

            var x = item.rect.minX + 8
            if !item.label.isEmpty {
                let lSize = (item.label as NSString).size(withAttributes: [.font: labelFont])
                let lY = item.rect.midY - lSize.height / 2 + 0.5
                (item.label as NSString).draw(
                    at: NSPoint(x: x, y: lY),
                    withAttributes: [
                        .font: labelFont,
                        .foregroundColor: item.highlighted ? accentColor : secondaryTextColor,
                    ]
                )
                x += ceil(lSize.width) + 5
            }

            let tSize = item.text.size()
            let tY = item.rect.midY - tSize.height / 2
            item.text.draw(at: NSPoint(x: x, y: tY))
            x += ceil(tSize.width)

            if !item.comment.isEmpty {
                x += 7
                let cSize = (item.comment as NSString).size(withAttributes: [.font: commentFont])
                let cY = item.rect.midY - cSize.height / 2 + 0.5
                (item.comment as NSString).draw(
                    at: NSPoint(x: x, y: cY),
                    withAttributes: [.font: commentFont, .foregroundColor: commentTextColor]
                )
            }
        }
    }

    override func mouseDown(with event: NSEvent) {
        if snapshot?.readonlyNotice == true { return }
        let pt = convert(event.locationInWindow, from: nil)
        if let hit = items.first(where: { $0.rect.contains(pt) }) {
            onSelectIndex?(hit.globalIndex)
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas {
            removeTrackingArea(area)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
    }

    override func mouseMoved(with event: NSEvent) {
        if snapshot?.readonlyNotice == true {
            if hoveredGlobalIndex != nil {
                hoveredGlobalIndex = nil
                needsDisplay = true
            }
            return
        }
        let pt = convert(event.locationInWindow, from: nil)
        let hit = items.first(where: { $0.rect.contains(pt) })?.globalIndex
        if hit != hoveredGlobalIndex {
            hoveredGlobalIndex = hit
            needsDisplay = true
        }
    }

    override func mouseExited(with event: NSEvent) {
        if hoveredGlobalIndex != nil {
            hoveredGlobalIndex = nil
            needsDisplay = true
        }
    }
}

/// 模式切换轻提示悬浮气泡（`中` / `英`），无焦点展示并在短时间后自动淡出。
final class ModeToastController {
    private let panel: NSPanel
    private let badgeView: ModeToastView
    private var dismissTimer: Timer?

    init() {
        let size = NSSize(width: 44, height: 34)
        let view = ModeToastView(frame: NSRect(origin: .zero, size: size))
        self.badgeView = view

        let p = NSPanel(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.hidesOnDeactivate = false
        p.ignoresMouseEvents = true
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        p.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()) + 1)
        p.contentView = view
        self.panel = p
    }

    func show(label: String, isChinese: Bool, anchorRect: NSRect) {
        dismissTimer?.invalidate()
        dismissTimer = nil

        badgeView.configure(label: label, isChinese: isChinese)
        let size = badgeView.frame.size
        let screens = NSScreen.screens
        let probe = NSRect(
            x: anchorRect.minX,
            y: anchorRect.minY,
            width: max(anchorRect.width, 1),
            height: max(anchorRect.height, 1)
        )
        let screen: NSScreen?
        if anchorRect != .zero {
            screen = screens.first(where: { $0.frame.intersects(probe) })
                ?? screens.min(by: { a, b in
                    let da = hypot(
                        max(a.frame.minX - probe.midX, max(0, probe.midX - a.frame.maxX)),
                        max(a.frame.minY - probe.midY, max(0, probe.midY - a.frame.maxY))
                    )
                    let db = hypot(
                        max(b.frame.minX - probe.midX, max(0, probe.midX - b.frame.maxX)),
                        max(b.frame.minY - probe.midY, max(0, probe.midY - b.frame.maxY))
                    )
                    return da < db
                })
                ?? NSScreen.main
                ?? screens.first
        } else {
            screen = screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) })
                ?? NSScreen.main
                ?? screens.first
        }
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        var x: CGFloat
        var y: CGFloat
        if anchorRect == .zero {
            let mouse = NSEvent.mouseLocation
            if visible.contains(mouse) {
                x = mouse.x + 12
                y = mouse.y - size.height - 14
            } else {
                x = visible.midX - size.width / 2
                y = visible.midY - size.height / 2
            }
        } else {
            x = anchorRect.minX
            let belowY = anchorRect.minY - size.height - 6
            y = (belowY >= visible.minY + 8) ? belowY : (anchorRect.maxY + 6)
        }
        x = min(max(x, visible.minX + 8), visible.maxX - size.width - 8)
        y = min(max(y, visible.minY + 8), visible.maxY - size.height - 8)

        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0
            panel.animator().alphaValue = 1.0
        }
        panel.setFrame(NSRect(x: floor(x), y: floor(y), width: size.width, height: size.height), display: true)
        panel.orderFrontRegardless()

        dismissTimer = Timer.scheduledTimer(withTimeInterval: 0.75, repeats: false) { [weak self] _ in
            guard let self = self else { return }
            NSAnimationContext.runAnimationGroup({ ctx in
                ctx.duration = 0.2
                self.panel.animator().alphaValue = 0.0
            }, completionHandler: {
                if self.panel.alphaValue <= 0.01 {
                    self.panel.orderOut(nil)
                }
            })
        }
    }

    func hide() {
        dismissTimer?.invalidate()
        dismissTimer = nil
        panel.orderOut(nil)
    }
}

private final class ModeToastView: NSView {
    private var label: String = "中"
    private var isChinese: Bool = true

    override var isFlipped: Bool { true }

    private var isDarkMode: Bool {
        effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    func configure(label: String, isChinese: Bool) {
        self.label = label
        self.isChinese = isChinese
        self.needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 9, yRadius: 9)
        let bg = isDarkMode
            ? NSColor(calibratedRed: 0.086, green: 0.102, blue: 0.133, alpha: 0.96)
            : NSColor(calibratedRed: 0.988, green: 0.992, blue: 0.998, alpha: 0.97)
        let border = isDarkMode
            ? NSColor(calibratedRed: 0.220, green: 0.741, blue: 0.973, alpha: 0.34)
            : NSColor(calibratedRed: 0.055, green: 0.647, blue: 0.914, alpha: 0.30)
        bg.setFill()
        path.fill()
        border.setStroke()
        path.lineWidth = 1.0
        path.stroke()

        let textColor: NSColor
        if isChinese {
            textColor = isDarkMode
                ? NSColor(calibratedRed: 0.220, green: 0.741, blue: 0.973, alpha: 1.0)
                : NSColor(calibratedRed: 0.012, green: 0.518, blue: 0.780, alpha: 1.0)
        } else {
            textColor = isDarkMode
                ? NSColor(calibratedRed: 0.945, green: 0.961, blue: 0.976, alpha: 1.0)
                : NSColor(calibratedRed: 0.071, green: 0.098, blue: 0.149, alpha: 1.0)
        }
        let font = NSFont.systemFont(ofSize: 15.0, weight: .semibold)
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: textColor]
        let tSize = (label as NSString).size(withAttributes: attrs)
        let pt = NSPoint(x: (bounds.width - tSize.width) / 2, y: (bounds.height - tSize.height) / 2)
        (label as NSString).draw(at: pt, withAttributes: attrs)
    }
}
