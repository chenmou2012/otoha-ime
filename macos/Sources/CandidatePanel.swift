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
        // 使用 CGShieldingWindowLevel（高于聚焦搜索 Spotlight、Raycast、弹出菜单与全屏辅助窗），
        // 确保候选窗在聚焦搜索等系统悬浮输入框前始终可见，不被遮挡。
        p.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.isFloatingPanel = true
        p.hidesOnDeactivate = false
        p.ignoresMouseEvents = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        p.contentView = view
        self.panel = p
    }

    func update(snapshot: CandidatePanelSnapshot, anchorRect: NSRect) {
        let screen = targetScreen(for: anchorRect)
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let maxAllowedWidth = max(360, floor(visible.width * 0.85))
        let size = contentView.update(snapshot: snapshot, maxAllowedWidth: maxAllowedWidth)
        let origin = computeOrigin(panelSize: size, anchorRect: anchorRect, visible: visible)
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFrontRegardless()
    }

    func hide() {
        if panel.isVisible {
            panel.orderOut(nil)
        }
    }

    private func targetScreen(for anchorRect: NSRect) -> NSScreen? {
        let screens = NSScreen.screens
        let refPoint = (anchorRect == .zero) ? NSEvent.mouseLocation : anchorRect.origin
        return screens.first(where: { $0.frame.contains(refPoint) })
            ?? NSScreen.main
            ?? screens.first
    }

    /// 根据宿主光标矩形与所在屏幕边界计算候选窗最佳位置，避免溢出屏幕边缘。
    private func computeOrigin(panelSize: NSSize, anchorRect: NSRect, visible: NSRect) -> NSPoint {
        let gap: CGFloat = 6
        let margin: CGFloat = 8

        var x: CGFloat
        var y: CGFloat
        if anchorRect == .zero {
            // 部分非原生宿主未返回光标坐标时回退至鼠标指针附近，避免弹窗遮挡屏幕正中内容。
            let mouse = NSEvent.mouseLocation
            x = mouse.x + 12
            y = mouse.y - panelSize.height - 16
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
        let textWidth: CGFloat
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

    private let preeditFont = NSFont.systemFont(ofSize: 13.5, weight: .medium)
    private let labelFont = NSFont.monospacedDigitSystemFont(ofSize: 12.0, weight: .semibold)
    private let candFont = NSFont.systemFont(ofSize: 15.0, weight: .regular)
    private let candHighlightFont = NSFont.systemFont(ofSize: 15.0, weight: .medium)
    private let commentFont = NSFont.systemFont(ofSize: 11.5, weight: .regular)

    func update(snapshot: CandidatePanelSnapshot, maxAllowedWidth: CGFloat = 960) -> NSSize {
        self.snapshot = snapshot
        self.hoveredGlobalIndex = nil
        self.items.removeAll(keepingCapacity: true)
        self.preeditAttr = nil
        self.preeditRect = .zero
        self.preeditCaretX = nil
        self.pageBadgeText = ""
        self.pageBadgeRect = .zero
        self.dividerY = nil

        let clampedMaxPanelW = max(320, maxAllowedWidth)
        let maxInnerW = clampedMaxPanelW - padX * 2

        let totalPages = max(1, (snapshot.totalCount + snapshot.pageSize - 1) / max(1, snapshot.pageSize))
        let currentPage = (snapshot.pageStart / max(1, snapshot.pageSize)) + 1
        if totalPages > 1 && !snapshot.readonlyNotice {
            pageBadgeText = "\(currentPage)/\(totalPages)"
        }

        var cursorY: CGFloat = padY
        var maxWidth: CGFloat = 120

        // 1. 预编辑栏（固定悬浮窗模式）
        if snapshot.showPreeditBar {
            let pStyle = NSMutableParagraphStyle()
            pStyle.lineBreakMode = .byTruncatingHead
            let fullPreedit = NSMutableAttributedString()
            if !snapshot.preeditConfirmed.isEmpty {
                fullPreedit.append(NSAttributedString(
                    string: snapshot.preeditConfirmed,
                    attributes: [
                        .font: preeditFont,
                        .foregroundColor: primaryTextColor,
                        .paragraphStyle: pStyle,
                    ]
                ))
            }
            if !snapshot.preeditTail.isEmpty {
                fullPreedit.append(NSAttributedString(
                    string: snapshot.preeditTail,
                    attributes: [
                        .font: preeditFont,
                        .foregroundColor: accentColor,
                        .paragraphStyle: pStyle,
                    ]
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
            let badgeReserve = badgeSize.width > 0 ? ceil(badgeSize.width) + 18 : 0
            let clampedPreeditW = min(ceil(pSize.width), max(80, maxInnerW - badgeReserve))
            let headerWidth = clampedPreeditW + badgeReserve
            preeditAttr = fullPreedit
            preeditRect = NSRect(x: padX, y: cursorY, width: clampedPreeditW, height: ceil(pSize.height))
            if let cx = preeditCaretX {
                preeditCaretX = min(cx, preeditRect.maxX)
            }
            maxWidth = max(maxWidth, headerWidth + padX * 2)
            cursorY += ceil(pSize.height) + 7
            dividerY = cursorY
            cursorY += 7
        }

        // 2. 候选词排版（横向支持自动折行与单条省略，防止超长句溢出屏幕宽度；纵向亦限宽防溢出）
        let end = min(snapshot.candidates.count, snapshot.pageStart + snapshot.pageSize)
        let slice = snapshot.pageStart < end ? snapshot.candidates[snapshot.pageStart..<end] : []

        let itemPadX: CGFloat = 8
        let itemPadY: CGFloat = 4
        let itemGap: CGFloat = 6
        let rowGap: CGFloat = 4

        if snapshot.vertical {
            var rowWidths: [CGFloat] = []
            var pending: [(Int, String, NSAttributedString, CGFloat, String, Bool, CGFloat, CGFloat)] = []
            for (offset, cand) in slice.enumerated() {
                let gIdx = snapshot.pageStart + offset
                let hi = (gIdx == snapshot.highlightedIndex) && !snapshot.readonlyNotice
                let label = snapshot.readonlyNotice ? "" : "\(offset + 1)"
                let attr = buildCandidateAttr(cand: cand, highlighted: hi, showUnderline: snapshot.showUnderline)
                let labelW = label.isEmpty ? 0 : ceil((label as NSString).size(withAttributes: [.font: labelFont]).width) + 6
                let textSize = attr.size()
                let commentW = cand.comment.isEmpty
                    ? 0
                    : ceil((cand.comment as NSString).size(withAttributes: [.font: commentFont]).width) + 6
                let maxTextW = max(120, maxInnerW - itemPadX * 2 - labelW - commentW)
                let clampedTextW = min(ceil(textSize.width), maxTextW)
                let rowW = itemPadX * 2 + labelW + clampedTextW + commentW
                let rowH = ceil(max(textSize.height, 19)) + itemPadY * 2
                rowWidths.append(rowW)
                pending.append((gIdx, label, attr, clampedTextW, cand.comment, hi, rowW, rowH))
            }
            let contentW = min(maxInnerW, max(maxWidth - padX * 2, rowWidths.max() ?? 100))
            maxWidth = max(maxWidth, contentW + padX * 2)
            for p in pending {
                let rect = NSRect(x: padX - 2, y: cursorY, width: contentW + 4, height: p.7)
                items.append(ItemLayout(
                    globalIndex: p.0,
                    rect: rect,
                    label: p.1,
                    text: p.2,
                    textWidth: p.3,
                    comment: p.4,
                    highlighted: p.5
                ))
                cursorY += p.7 + 2
            }
            if !pending.isEmpty {
                cursorY -= 2
            }
        } else {
            let badgeExtra: CGFloat = (!snapshot.showPreeditBar && !pageBadgeText.isEmpty)
                ? ceil((pageBadgeText as NSString).size(withAttributes: [.font: commentFont]).width) + 12
                : 0
            let firstRowRightLimit = clampedMaxPanelW - padX - badgeExtra
            let normalRowRightLimit = clampedMaxPanelW - padX

            var x: CGFloat = padX
            var rowH: CGFloat = 28
            var rowIndex = 0
            var firstRowEnd: CGFloat = padX + 60
            var laterRowsMaxEnd: CGFloat = padX + 60

            for (offset, cand) in slice.enumerated() {
                let gIdx = snapshot.pageStart + offset
                let hi = (gIdx == snapshot.highlightedIndex) && !snapshot.readonlyNotice
                let label = snapshot.readonlyNotice ? "" : "\(offset + 1)"
                let attr = buildCandidateAttr(cand: cand, highlighted: hi, showUnderline: snapshot.showUnderline)
                let labelW = label.isEmpty ? 0 : ceil((label as NSString).size(withAttributes: [.font: labelFont]).width) + 5
                let textSize = attr.size()
                let commentW = cand.comment.isEmpty
                    ? 0
                    : ceil((cand.comment as NSString).size(withAttributes: [.font: commentFont]).width) + 5
                let rowLimit = (rowIndex == 0) ? firstRowRightLimit : normalRowRightLimit
                let maxItemW = max(140, rowLimit - padX)
                let maxTextW = max(80, maxItemW - itemPadX * 2 - labelW - commentW)
                let clampedTextW = min(ceil(textSize.width), maxTextW)
                let itemW = itemPadX * 2 + labelW + clampedTextW + commentW
                let itemH = ceil(max(textSize.height, 19)) + itemPadY * 2

                if x > padX && x + itemW > rowLimit {
                    if rowIndex == 0 {
                        firstRowEnd = max(firstRowEnd, x - itemGap)
                    } else {
                        laterRowsMaxEnd = max(laterRowsMaxEnd, x - itemGap)
                    }
                    cursorY += rowH + rowGap
                    rowIndex += 1
                    x = padX
                    rowH = 28
                }
                rowH = max(rowH, itemH)
                let rect = NSRect(x: x, y: cursorY, width: itemW, height: itemH)
                items.append(ItemLayout(
                    globalIndex: gIdx,
                    rect: rect,
                    label: label,
                    text: attr,
                    textWidth: clampedTextW,
                    comment: cand.comment,
                    highlighted: hi
                ))
                x += itemW + itemGap
            }
            if rowIndex == 0 {
                firstRowEnd = max(firstRowEnd, x - itemGap)
            } else {
                laterRowsMaxEnd = max(laterRowsMaxEnd, x - itemGap)
            }
            let firstRowTotalW = firstRowEnd + badgeExtra + padX
            let laterRowsTotalW = laterRowsMaxEnd + padX
            let rowTotalW = max(max(firstRowTotalW, laterRowsTotalW), padX * 2 + 60)
            maxWidth = min(clampedMaxPanelW, max(maxWidth, rowTotalW))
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
        let pStyle = NSMutableParagraphStyle()
        pStyle.lineBreakMode = .byTruncatingTail
        let attr = NSMutableAttributedString(
            string: cand.text,
            attributes: [
                .font: font,
                .foregroundColor: color,
                .paragraphStyle: pStyle,
            ]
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
            item.text.draw(in: NSRect(x: x, y: tY, width: item.textWidth, height: ceil(tSize.height)))
            x += item.textWidth

            if !item.comment.isEmpty {
                x += 5
                let cSize = (item.comment as NSString).size(withAttributes: [.font: commentFont])
                let cY = item.rect.midY - cSize.height / 2 + 0.5
                (item.comment as NSString).draw(
                    at: NSPoint(x: x, y: cY),
                    withAttributes: [.font: commentFont, .foregroundColor: secondaryTextColor]
                )
            }
        }
    }

    override func mouseDown(with event: NSEvent) {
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
        p.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()) + 1)
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.isFloatingPanel = true
        p.hidesOnDeactivate = false
        p.ignoresMouseEvents = true
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        p.contentView = view
        self.panel = p
    }

    func show(label: String, isChinese: Bool, anchorRect: NSRect) {
        dismissTimer?.invalidate()
        dismissTimer = nil

        badgeView.configure(label: label, isChinese: isChinese)
        let size = badgeView.frame.size
        let screens = NSScreen.screens
        let screen = screens.first(where: { $0.frame.contains(anchorRect.origin) })
            ?? NSScreen.main
            ?? screens.first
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
