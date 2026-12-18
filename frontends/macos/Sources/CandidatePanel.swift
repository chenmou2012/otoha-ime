// Otoha macOS 原生无焦点悬浮候选窗（支持横竖排版、极光青蓝主色、深浅色自适应、神经下划线与鼠标点选）。
//
// 许可证：GPL-3.0-or-later

import AppKit
import Foundation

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

final class CandidatePanelController {
    private let panel: NSPanel
    private let contentView: CandidateContentView

    var onSelectIndex: ((Int) -> Void)? {
        didSet { contentView.onSelectIndex = onSelectIndex }
    }

    init() {
        let view = CandidateContentView(frame: NSRect(x: 0, y: 0, width: 320, height: 64))
        self.contentView = view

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
        p.contentView = view
        self.panel = p
    }

    func update(snapshot: CandidatePanelSnapshot, anchorRect: NSRect) {
        let size = contentView.update(snapshot: snapshot)
        let origin = computeOrigin(panelSize: size, anchorRect: anchorRect)
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFrontRegardless()
    }

    func hide() {
        if panel.isVisible {
            panel.orderOut(nil)
        }
    }

    /// 选择最匹配目标光标矩形的屏幕（优先相交屏幕，其次按中心点距离取最近屏幕，兼容多显示器边缘与负坐标）。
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
        return NSScreen.main ?? screens.first
    }

    /// 根据宿主光标矩形与所在屏幕边界计算候选窗最佳位置，避免溢出屏幕边缘。
    private func computeOrigin(panelSize: NSSize, anchorRect: NSRect) -> NSPoint {
        let targetScreen = Self.bestScreen(for: anchorRect)
        let visible = targetScreen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let gap: CGFloat = 6
        let margin: CGFloat = 8

        var x: CGFloat
        var y: CGFloat
        if anchorRect == .zero {
            x = visible.midX - panelSize.width / 2
            y = visible.midY - panelSize.height / 2
        } else {
            x = anchorRect.minX
            // 默认置于光标下方；若下方空间不足则翻转至光标上方。
            let belowY = anchorRect.minY - panelSize.height - gap
            if belowY >= visible.minY + margin {
                y = belowY
            } else {
                y = anchorRect.maxY + gap
            }
        }

        if x + panelSize.width > visible.maxX - margin {
            x = visible.maxX - panelSize.width - margin
        }
        if x < visible.minX + margin {
            x = visible.minX + margin
        }
        if y + panelSize.height > visible.maxY - margin {
            y = visible.maxY - panelSize.height - margin
        }
        if y < visible.minY + margin {
            y = visible.minY + margin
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

    override var isFlipped: Bool { true }

    private var isDarkMode: Bool {
        let match = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua])
        return match == .darkAqua
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        if let snap = snapshot {
            _ = update(snapshot: snap)
        } else {
            needsDisplay = true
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

    private let preeditFont = NSFont.systemFont(ofSize: 13.5, weight: .medium)
    private let labelFont = NSFont.monospacedDigitSystemFont(ofSize: 12.0, weight: .semibold)
    private let candFont = NSFont.systemFont(ofSize: 15.0, weight: .regular)
    private let candHighlightFont = NSFont.systemFont(ofSize: 15.0, weight: .medium)
    private let commentFont = NSFont.systemFont(ofSize: 10.5, weight: .regular)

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
                let rowH = ceil(max(textSize.height, 19)) + itemPadY * 2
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
            var rowH: CGFloat = 28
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
                let itemH = ceil(max(textSize.height, 19)) + itemPadY * 2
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
