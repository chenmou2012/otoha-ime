// Otoha macOS 原生 InputMethodKit 控制器主类：生命周期、菜单栏扩展与会话隐私辅助。
//
// 许可证：GPL-3.0-or-later
// 直接通过本地 Unix Domain Socket 与 otoha-runtime 通信，不依赖第三方输入法框架；
// 键盘分发与面板/遥测实现位于同模块扩展文件 OtohaKeyHandler.swift 与 OtohaPanelAndTelemetry.swift。

import Carbon
import Cocoa
import InputMethodKit

@objc(OtohaInputController)
final class OtohaInputController: IMKInputController {
    let shared = OtohaSharedEngine.shared
    let wireId: UInt64

    // 会话组句状态
    var raw: String = ""
    var confirmed: String = ""
    var confirmedPieces: [ConfirmedPiece] = []
    var segStart: Int = 0
    var cursor: Int = 0
    var displayPreedit: String = ""
    var prevSyllableCut: Int?
    var candidates: [ComposedCandidate] = []
    var readonlyNotice: Bool = false
    var sentenceCount: Int = 0
    var cycleIndex: Int = 0
    var pageStart: Int = 0
    var highlightedIndex: Int = 0

    // 停手提示定时器（Tab 整句轮换轻提示）
    var hintEligible: Bool = false
    var hintRevealed: Bool = false
    var hintDelayMs: Int = 400
    var hintTimer: Timer?
    var hintGeneration: UInt64 = 0

    // 模式与按键辅助状态
    var lastKeyWasDigit: Bool = false
    var doubleQuoteOpen: Bool = false
    var singleQuoteOpen: Bool = false
    var recentAsciiTail: String = ""

    // 按应用自动学习初始中英文态的会话跟踪字段（零明文）
    var activeAppId: String = ""
    var appActivatedTime: TimeInterval = 0
    var appHadInput: Bool = false
    var pendingEarlySwitch: Int = 0
    var enTurn = OtohaEnTurnState(chars: 0, last_us: 0)

    // 隐私同步与零明文计数
    var syncedPrivacyEpoch: UInt64 = 0
    var lastSensitive: Bool = false
    var lastExcluded: Bool = false
    var ctxFrozen: Bool = false
    var sawSelectAll: Bool = false
    var keystrokes: UInt64 = 0
    var backspaces: UInt64 = 0
    var tabCycles: UInt64 = 0
    var sawHintShown: Bool = false

    weak var activeClient: (any IMKTextInput)?

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        self.wireId = OtohaSharedEngine.shared.allocateWireId()
        super.init(server: server, delegate: delegate, client: inputClient)
    }

    deinit {
        cancelHintTimer()
        clearCompositionState()
    }

    // MARK: - IMK 生命周期

    override func activateServer(_ sender: Any!) {
        super.activateServer(sender)
        let client = sender as? (any IMKTextInput)
        activeClient = client
        shared.activeController = self
        shared.panel.onSelectIndex = { [weak self] index in
            guard let self = self, let c = self.activeClient ?? self.client() else {
                return
            }
            self.selectCandidate(at: index, client: c)
        }
        shared.panel.onPageTurn = { [weak self] delta in
            guard let self = self, let c = self.activeClient ?? self.client() else {
                return
            }
            let pageSize = max(3, min(self.shared.config.candidatePageSize, 9))
            if delta < 0, self.pageStart > 0 {
                self.pageStart = max(0, self.pageStart - pageSize)
                self.highlightedIndex = self.pageStart
                self.renderPanel(client: c)
            } else if delta > 0, self.pageStart + pageSize < self.candidates.count {
                self.pageStart += pageSize
                self.highlightedIndex = self.pageStart
                self.renderPanel(client: c)
            }
        }
        _ = shared.ensureSynced(forcePoll: true)
        let appId = clientBundleId(client)
        syncPrivacy(sensitive: isSensitiveInput(), excluded: isExcludedApp(appId))
        let now = ProcessInfo.processInfo.systemUptime
        let explicitSwitch = (shared.pendingInputSourceSwitchTime > 0
            && now >= shared.pendingInputSourceSwitchTime
            && now - shared.pendingInputSourceSwitchTime <= 0.6)
        applyAppInitialMode(client: client, forceChinese: explicitSwitch)
        showModeToastIfPendingSwitch()
    }

    override func deactivateServer(_ sender: Any!) {
        let client = (sender as? (any IMKTextInput)) ?? activeClient
        if shared.activeController === self {
            shared.activeController = nil
        }
        flushEnTurnIfPending()
        if let store = shared.ctxStore {
            let appId = activeAppId.isEmpty ? clientBundleId(client) : activeAppId
            appId.withCString { aPtr in
                otoha_ctx_store_focus_out(store, aPtr, appId.utf8.count, wireId, 0)
            }
        }
        sawSelectAll = false
        activeAppId.removeAll()
        appActivatedTime = 0
        appHadInput = false
        pendingEarlySwitch = 0
        resetQuotes()
        clearSession(client: client, sendClear: true, immediateHide: true)
        super.deactivateServer(sender)
    }

    func resetQuotes() {
        doubleQuoteOpen = false
        singleQuoteOpen = false
    }

    func flushEnTurnIfPending() {
        guard enTurn.chars > 0 else { return }
        let chars = enTurn.chars
        let strong = (pendingEarlySwitch == 1)
        _ = otoha_en_turn_flush(&enTurn)
        if chars >= 2 || (strong && chars >= 1) {
            pendingEarlySwitch = 0
            appHadInput = true
            shared.reportAppModeEvent(
                appId: activeAppId,
                sensitive: isSensitiveInput() || lastSensitive,
                isEn: true,
                strong: strong
            )
        }
    }

    func applyAppInitialMode(client: (any IMKTextInput)?, forceChinese: Bool = false) {
        flushEnTurnIfPending()
        if !raw.isEmpty {
            clearSession(client: client, sendClear: true)
        }
        resetQuotes()
        recentAsciiTail.removeAll()
        lastKeyWasDigit = false

        _ = shared.ensureSynced(forcePoll: false)
        let prevAppId = activeAppId
        let appId = clientBundleId(client)
        if let store = shared.ctxStore, !prevAppId.isEmpty, prevAppId != appId {
            prevAppId.withCString { pPtr in
                otoha_ctx_store_focus_out(store, pPtr, prevAppId.utf8.count, wireId, 0)
            }
        }
        let sensitive = isSensitiveInput()
        let excluded = isExcludedApp(appId)
        syncPrivacy(sensitive: sensitive, excluded: excluded)
        if appId.isEmpty || sensitive || excluded {
            if let store = shared.ctxStore, (sensitive || excluded) {
                appId.withCString { aPtr in
                    otoha_ctx_store_clear_session(store, aPtr, appId.utf8.count, wireId)
                }
            }
            activeAppId.removeAll()
            appActivatedTime = 0
            appHadInput = false
            pendingEarlySwitch = 0
            if forceChinese && !sensitive && !excluded {
                shared.asciiMode = false
            }
            return
        }

        activeAppId = appId
        appActivatedTime = ProcessInfo.processInfo.systemUptime
        appHadInput = false
        pendingEarlySwitch = 0

        if forceChinese {
            // 用户从外部输入源（如 ABC）显式切入 Otoha，强制进入中文拼音态并刷新 10 分钟手动记忆，
            // 避免陷入 ABC ↔ Otoha（英）循环；后续上屏按普通中文回合上报，不误触强纠偏。
            shared.asciiMode = false
            shared.recordManualAppMode(appId: appId, asciiMode: false)
        } else if let targetAscii = shared.resolveInitialAsciiMode(appId: appId) {
            shared.asciiMode = targetAscii
        }
        shared.sendContextWarmup(appId: appId, wireId: wireId, sensitive: sensitive)
    }

    /// 处理分布式输入源切换通知略晚于 activateServer 到达的情形：若用户尚未键入内容，立即复位为中文态并弹出「中」气泡。
    func handleExplicitInputSourceSwitch() {
        let client = activeClient ?? self.client()
        if raw.isEmpty && !appHadInput {
            let appId = activeAppId.isEmpty ? clientBundleId(client) : activeAppId
            let sensitive = isSensitiveInput()
            let excluded = isExcludedApp(appId)
            if !sensitive && !excluded {
                shared.asciiMode = false
                if !appId.isEmpty {
                    shared.recordManualAppMode(appId: appId, asciiMode: false)
                }
            }
        }
        showModeToastIfPendingSwitch()
    }

    /// 检测到通过系统快捷键（中/英键、Control+Space、地球键）切入 Otoha 时，在光标旁短暂展示当前模式气泡。
    func showModeToastIfPendingSwitch() {
        let now = ProcessInfo.processInfo.systemUptime
        guard now - shared.pendingInputSourceSwitchTime <= 0.6 else { return }
        shared.pendingInputSourceSwitchTime = 0
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.03) { [weak self] in
            guard let self = self, self.shared.activeController === self, self.raw.isEmpty else {
                return
            }
            let targetClient = self.activeClient ?? self.client()
            let anchor = self.queryAnchorRect(client: targetClient)
            self.shared.modeToast.show(
                label: self.shared.asciiMode ? "英" : "中",
                isChinese: !self.shared.asciiMode,
                anchorRect: anchor
            )
        }
    }

    override func commitComposition(_ sender: Any!) {
        let client = (sender as? (any IMKTextInput)) ?? activeClient
        if !raw.isEmpty {
            let pureRawAscii = confirmed.isEmpty
            let tail = rawSuffix(from: segStart)
            let text = pureRawAscii ? raw : (confirmed + tail)
            let canonicalText = pureRawAscii ? raw : (confirmedCanonicalPrefix() + tail)
            let appId = clientBundleId(client)
            let hasHanzi = OtohaText.hasAnyHanzi(text)
            if !pureRawAscii && hasHanzi {
                let strongZh = (pendingEarlySwitch == -1)
                pendingEarlySwitch = 0
                appHadInput = true
                shared.reportAppModeEvent(
                    appId: activeAppId,
                    sensitive: isSensitiveInput(),
                    isEn: false,
                    strong: strongZh
                )
            }
            if let store = shared.ctxStore, isContextAllowed(appId: appId), !text.isEmpty {
                let ctxCommit = canonicalText.isEmpty ? text : canonicalText
                appId.withCString { aPtr in
                    ctxCommit.withCString { tPtr in
                        otoha_ctx_store_on_commit(
                            store, aPtr, appId.utf8.count, wireId,
                            tPtr, ctxCommit.utf8.count, false, hasHanzi, 0
                        )
                    }
                }
            }
            // 切焦点/强制提交已有输入时同步收尾输入追踪回合，避免遗漏待落盘记录。
            sendTraceCommit(
                appId: appId,
                commitKind: "raw_ascii",
                committedText: text,
                canonicalText: (canonicalText != text) ? canonicalText : nil,
                candidateIndex: nil,
                wasTop1: false,
                picked: nil
            )
            clearSession(client: client, sendClear: true)
            insertCommitted(text, client: client)
        } else {
            clearCompositionState()
            lastKeyWasDigit = false
            recentAsciiTail.removeAll()
        }
    }

    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        handleKeyEvent(event, client: sender)
    }

    // MARK: - 菜单栏扩展

    override func menu() -> NSMenu! {
        let menu = NSMenu(title: "Otoha 音羽")

        let modeTitle = shared.asciiMode
            ? "切换为中文输入（当前：英文）"
            : "切换为英文输入（当前：\(OtohaText.schemeDisplayName(shared.config.inputScheme))）"
        // IMKInputController 菜单通过 XPC 转发，target 留空由系统路由至当前活跃控制器实例。
        let modeItem = NSMenuItem(title: modeTitle, action: #selector(toggleAsciiModeMenu(_:)), keyEquivalent: "")
        menu.addItem(modeItem)

        let punctTitle = shared.asciiPunct
            ? "切换为中文标点（当前：半角标点）"
            : "切换为半角标点（当前：中文标点）"
        let punctItem = NSMenuItem(title: punctTitle, action: #selector(toggleAsciiPunctMenu(_:)), keyEquivalent: "")
        menu.addItem(punctItem)

        menu.addItem(.separator())

        let studioItem = NSMenuItem(title: "打开 Otoha 控制面板", action: #selector(openStudioMenu(_:)), keyEquivalent: "")
        menu.addItem(studioItem)

        let restartItem = NSMenuItem(title: "重启 OtohaRuntime 后端", action: #selector(restartRuntimeMenu(_:)), keyEquivalent: "")
        menu.addItem(restartItem)

        return menu
    }

    @objc func toggleAsciiModeMenu(_ sender: Any?) {
        let cmdClient = (sender as? [AnyHashable: Any])?[kIMKCommandClientName] as? (any IMKTextInput)
        let client = cmdClient ?? activeClient ?? self.client()
        flushEnTurnIfPending()
        if !raw.isEmpty {
            commitComposition(client)
        }
        shared.asciiMode.toggle()
        lastKeyWasDigit = false
        // 同窗口内临时切英文再切回中文（如输入「“Word”」）保留引号配对状态，与 Linux/Windows 端对齐。
        recentAsciiTail.removeAll()
        let appId = activeAppId.isEmpty ? clientBundleId(client) : activeAppId
        if !appId.isEmpty && !isSensitiveInput() && !isExcludedApp(appId) {
            let now = ProcessInfo.processInfo.systemUptime
            shared.recordManualAppMode(appId: appId, asciiMode: shared.asciiMode)
            if !appHadInput && appActivatedTime > 0 && now >= appActivatedTime
                && now - appActivatedTime <= OtohaText.earlyAppModeSwitchWindowSec
            {
                pendingEarlySwitch = shared.asciiMode ? 1 : -1
            }
        }
        let anchor = queryAnchorRect(client: client)
        shared.modeToast.show(
            label: shared.asciiMode ? "英" : "中",
            isChinese: !shared.asciiMode,
            anchorRect: anchor
        )
    }

    @objc func toggleAsciiPunctMenu(_ sender: Any?) {
        let cmdClient = (sender as? [AnyHashable: Any])?[kIMKCommandClientName] as? (any IMKTextInput)
        let client = cmdClient ?? activeClient ?? self.client()
        shared.asciiPunct.toggle()
        lastKeyWasDigit = false
        resetQuotes()
        recentAsciiTail.removeAll()
        let anchor = queryAnchorRect(client: client)
        shared.modeToast.show(
            label: shared.asciiPunct ? "." : "。",
            isChinese: !shared.asciiPunct,
            anchorRect: anchor
        )
    }

    @objc func openStudioMenu(_ sender: Any?) {
        shared.openStudio()
    }

    @objc func restartRuntimeMenu(_ sender: Any?) {
        shared.restartRuntime()
    }

    // MARK: - 会话清理、隐私同步与字符串切片辅助

    func clearCompositionState() {
        cancelHintTimer()
        raw.removeAll(keepingCapacity: false)
        confirmed.removeAll(keepingCapacity: false)
        confirmedPieces.removeAll(keepingCapacity: false)
        displayPreedit.removeAll(keepingCapacity: false)
        candidates.removeAll(keepingCapacity: false)
        segStart = 0
        cursor = 0
        prevSyllableCut = nil
        readonlyNotice = false
        sentenceCount = 0
        cycleIndex = 0
        pageStart = 0
        highlightedIndex = 0
        hintEligible = false
        hintRevealed = false
        keystrokes = 0
        backspaces = 0
        tabCycles = 0
        sawHintShown = false
        ctxFrozen = false
    }

    func isContextAllowed(appId: String) -> Bool {
        guard shared.ctxStore != nil,
              shared.config.contextDisambiguationEnabled,
              !shared.config.privacyMode,
              !isSensitiveInput(),
              !isExcludedApp(appId)
        else { return false }
        return true
    }

    /// 按 macOS UTF-16 码元单位采集光标左侧（选区起点 `sel.location` 左侧）最多 200 码元正文。
    func extractHostContextLeft(client: (any IMKTextInput)?) -> (hasHost: Bool, text: String) {
        guard let client = client else { return (false, "") }
        let sel = client.selectedRange()
        if sel.location == NSNotFound || sel.length == NSNotFound || sel.location < 0 {
            return (false, "")
        }
        if sel.location == 0 {
            return (true, "")
        }
        let maxUnits = 200
        let start = (sel.location > maxUnits) ? (sel.location - maxUnits) : 0
        let len = sel.location - start
        if let attr = client.attributedSubstring(from: NSRange(location: start, length: len)) {
            return (true, attr.string)
        }
        // 若 start 恰好落在 UTF-16 代理对中间，严格宿主会返回 nil；向右退 1 码元重试。
        if start > 0 && len > 1,
           let attr = client.attributedSubstring(from: NSRange(location: start + 1, length: len - 1))
        {
            return (true, attr.string)
        }
        return (false, "")
    }

    func clearSession(
        client: (any IMKTextInput)?,
        sendClear: Bool,
        clearMarked: Bool = true,
        immediateHide: Bool = false
    ) {
        // 退格或前向删除清空 raw 后，ctxFrozen/candidates/confirmed 仍残留上一轮状态，需一并判定以通知后端清理会话缓存。
        let hadActiveSession = !raw.isEmpty || ctxFrozen || !candidates.isEmpty || !confirmed.isEmpty
        clearCompositionState()
        lastKeyWasDigit = false
        recentAsciiTail.removeAll()
        if sendClear && hadActiveSession && shared.ipc.isConnected {
            if !shared.ipc.sendOnly(["type": "session_clear", "session": wireId]) {
                shared.onDisconnect()
            }
        }
        if clearMarked {
            clearMarkedText(client: client)
        }
        if shared.activeController === self || shared.activeController == nil {
            shared.panel.hide(immediate: immediateHide)
        }
    }

    func clearMarkedText(client: (any IMKTextInput)?) {
        guard let client = client else { return }
        client.setMarkedText(
            "",
            selectionRange: NSRange(location: 0, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: NSNotFound)
        )
    }

    func insertCommitted(_ text: String, client: (any IMKTextInput)?) {
        guard let client = client, !text.isEmpty else { return }
        client.insertText(text, replacementRange: NSRange(location: NSNotFound, length: NSNotFound))
    }

    func syncPrivacy(sensitive: Bool, excluded: Bool) {
        if syncedPrivacyEpoch == shared.connectionEpoch && lastSensitive == sensitive && lastExcluded == excluded {
            return
        }
        lastSensitive = sensitive
        lastExcluded = excluded
        if shared.ipc.isConnected {
            if shared.ipc.sendOnly([
                "type": "privacy",
                "session": wireId,
                "sensitive": sensitive,
                "excluded": excluded,
            ]) {
                syncedPrivacyEpoch = shared.connectionEpoch
            } else {
                shared.onDisconnect()
                syncedPrivacyEpoch = 0
            }
        } else {
            syncedPrivacyEpoch = 0
        }
    }

    func isSensitiveInput() -> Bool {
        IsSecureEventInputEnabled()
    }

    func clientBundleId(_ client: (any IMKTextInput)?) -> String {
        client?.bundleIdentifier() ?? ""
    }

    func isExcludedApp(_ bundleId: String) -> Bool {
        shared.config.isAppExcluded(bundleId)
    }

    func isStatsExcludedApp(_ bundleId: String) -> Bool {
        shared.config.isStatsExcluded(bundleId)
    }

    func rawSuffix(from byteOffset: Int) -> String {
        let utf8 = raw.utf8
        let clamped = min(max(0, byteOffset), utf8.count)
        let idx = utf8.index(utf8.startIndex, offsetBy: clamped)
        return String(raw[idx...])
    }

    func truncateUtf8(_ s: String, toByteCount count: Int) -> String {
        let bytes = Array(s.utf8)
        var clamped = min(max(0, count), bytes.count)
        while clamped > 0 && clamped < bytes.count && (bytes[clamped] & 0xC0) == 0x80 {
            clamped -= 1
        }
        return String(decoding: bytes.prefix(clamped), as: UTF8.self)
    }

    func confirmedCanonicalPrefix() -> String {
        if confirmedPieces.isEmpty {
            return confirmed
        }
        var out = ""
        for piece in confirmedPieces {
            if let ct = piece.canonicalText, !ct.isEmpty {
                out += ct
            } else {
                out += piece.text
            }
        }
        return out
    }

    func dropConfirmedSuffix(_ piece: String) {
        if confirmed.hasSuffix(piece) {
            confirmed.removeLast(piece.count)
        } else {
            confirmed.removeAll()
        }
    }
}
