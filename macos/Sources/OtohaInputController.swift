// Otoha macOS 原生 InputMethodKit 控制器实现。
//
// 许可证：GPL-3.0-or-later
// 直接通过本地 Unix Domain Socket 与 otoha-runtime 通信，零第三方输入法框架依赖，
// 支持全拼/双拼/模糊音、Tab 整句轮换、以词定字、智能标点、离线/无模型引导与隐私零明文。

import Carbon
import Cocoa
import InputMethodKit

/// 全局共享 IPC 客户端、配置镜像与候选悬浮窗（IMKit 同一进程内所有控制器均运行在主线程）。
final class OtohaSharedEngine {
    static let shared = OtohaSharedEngine()

    let ipc = OtohaIPCClient()
    let panel = CandidatePanelController()
    let modeToast = ModeToastController()

    var config = LiveConfig()
    var configVersion: UInt64 = 0
    var connectedSynced = false
    var lastConfigPollTime: TimeInterval = 0
    /// 全局共享的中英文模式标志（跨窗口保持一致；macOS 遵循系统输入法习惯，不使用裸 Shift 触发切换）。
    var asciiMode = false
    /// 全局共享的中/英半角标点标志（Control+. 或菜单栏切换，对齐 Linux/Windows 端）。
    var asciiPunct = false
    /// 记录最近一次系统级输入法切换时间戳，用于在切入 Otoha 时于光标旁展示「中 / 英」轻提示气泡。
    var pendingInputSourceSwitchTime: TimeInterval = 0
    weak var activeController: OtohaInputController?

    private var nextWireId: UInt64 = 1
    private var nextRequestId: UInt64 = 1

    private init() {
        // 前端加载时异步探测并自动拉起 otoha-runtime（连续失败超过 3 次触发系统通知）。
        OtohaIPCClient.startRuntimeBootstrapAsync(endpoint: ipc.endpoint)
        let notifName = Notification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String)
        DistributedNotificationCenter.default().addObserver(
            forName: notifName,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.handleSystemInputSourceChanged()
        }
    }

    private func handleSystemInputSourceChanged() {
        guard let src = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let rawPtr = TISGetInputSourceProperty(src, kTISPropertyInputSourceID)
        else {
            return
        }
        let sourceId = Unmanaged<CFString>.fromOpaque(rawPtr).takeUnretainedValue() as String
        guard sourceId.hasPrefix("dev.otoha.inputmethod.Otoha") else {
            return
        }
        pendingInputSourceSwitchTime = ProcessInfo.processInfo.systemUptime
        if let ctrl = activeController {
            ctrl.showModeToastIfPendingSwitch()
        }
    }

    func allocateWireId() -> UInt64 {
        let id = nextWireId
        nextWireId += 1
        return id
    }

    func allocateRequestId() -> UInt64 {
        let id = nextRequestId
        nextRequestId += 1
        return id
    }

    func onDisconnect() {
        connectedSynced = false
    }

    func ensureSynced(forcePoll: Bool) -> Bool {
        if !ipc.isConnected {
            onDisconnect()
        }
        guard ipc.ensureConnected() else { return false }

        let now = ProcessInfo.processInfo.systemUptime
        if !connectedSynced || (forcePoll && now - lastConfigPollTime >= 0.5) {
            guard let reply = ipc.roundtrip(["type": "get_config"], timeoutMs: 40) else {
                onDisconnect()
                return false
            }
            if let cfgObj = reply["config"] as? [String: Any] {
                config.apply(json: cfgObj)
            }
            if let ver = reply["config_version"] as? UInt64 {
                configVersion = ver
            } else if let ver = reply["config_version"] as? Int {
                configVersion = UInt64(max(0, ver))
            }
            connectedSynced = true
            lastConfigPollTime = now
        }
        return true
    }

    func openStudio() {
        let fm = FileManager.default
        let home = NSHomeDirectory()
        let appCandidates = [
            "/Applications/Otoha Studio.app",
            "\(home)/Applications/Otoha Studio.app",
        ]
        for app in appCandidates where fm.fileExists(atPath: app) {
            NSWorkspace.shared.open(URL(fileURLWithPath: app))
            return
        }
        let binCandidates = [
            "\(home)/.local/bin/otoha-studio",
            "/usr/local/bin/otoha-studio",
            "/opt/homebrew/bin/otoha-studio",
        ]
        for bin in binCandidates where fm.isExecutableFile(atPath: bin) {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: bin)
            try? p.run()
            return
        }
    }

    func restartRuntime() {
        if ipc.isConnected {
            _ = ipc.roundtrip(["type": "shutdown"], timeoutMs: 300)
            ipc.disconnect(backoffSeconds: 0)
        }
        onDisconnect()
        _ = ipc.spawnRuntimeDaemon()
    }
}

@objc(OtohaInputController)
final class OtohaInputController: IMKInputController {
    private let shared = OtohaSharedEngine.shared
    private let wireId: UInt64

    // 会话组句状态
    private var raw: String = ""
    private var confirmed: String = ""
    private var confirmedPieces: [ConfirmedPiece] = []
    private var segStart: Int = 0
    private var cursor: Int = 0
    private var displayPreedit: String = ""
    private var prevSyllableCut: Int?
    private var candidates: [ComposedCandidate] = []
    private var readonlyNotice: Bool = false
    private var sentenceCount: Int = 0
    private var cycleIndex: Int = 0
    private var pageStart: Int = 0
    private var highlightedIndex: Int = 0

    // 停手提示定时器（Tab 整句轮换轻提示）
    private var hintEligible: Bool = false
    private var hintRevealed: Bool = false
    private var hintDelayMs: Int = 400
    private var hintTimer: Timer?
    private var hintGeneration: UInt64 = 0

    // 模式与按键辅助状态
    private var lastKeyWasDigit: Bool = false
    private var doubleQuoteOpen: Bool = false
    private var singleQuoteOpen: Bool = false

    // 隐私同步与零明文计数
    private var privacySynced: Bool = false
    private var lastSensitive: Bool = false
    private var lastExcluded: Bool = false
    private var keystrokes: UInt64 = 0
    private var backspaces: UInt64 = 0
    private var tabCycles: UInt64 = 0
    private var sawHintShown: Bool = false

    private weak var activeClient: (any IMKTextInput)?
    private var lastValidAnchorRect: NSRect = .zero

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
        _ = shared.ensureSynced(forcePoll: true)
        let appId = clientBundleId(client)
        syncPrivacy(sensitive: isSensitiveInput(), excluded: isExcludedApp(appId))
        showModeToastIfPendingSwitch()
    }

    override func deactivateServer(_ sender: Any!) {
        let client = (sender as? (any IMKTextInput)) ?? activeClient
        if shared.activeController === self {
            shared.activeController = nil
        }
        clearSession(client: client, sendClear: true)
        super.deactivateServer(sender)
    }

    /// 检测到通过系统快捷键（中/英键、Control+Space、地球键）切入 Otoha 时，在光标旁短暂展示当前模式气泡。
    func showModeToastIfPendingSwitch() {
        let now = ProcessInfo.processInfo.systemUptime
        guard now - shared.pendingInputSourceSwitchTime <= 0.6 else { return }
        shared.pendingInputSourceSwitchTime = 0
        let client = activeClient ?? self.client()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.03) { [weak self] in
            guard let self = self, self.raw.isEmpty else { return }
            let targetClient = client ?? self.activeClient ?? self.client()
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
            let tail = rawSuffix(from: segStart)
            let text = confirmed.isEmpty ? raw : (confirmed + tail)
            clearSession(client: client, sendClear: true)
            insertCommitted(text, client: client)
        } else {
            clearSession(client: client, sendClear: false)
        }
    }

    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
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
        if !raw.isEmpty {
            commitComposition(client)
        }
        shared.asciiMode.toggle()
        lastKeyWasDigit = false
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

    // MARK: - 键盘事件主入口

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event else { return false }
        let client: (any IMKTextInput)? = (sender as? (any IMKTextInput)) ?? self.client()
        activeClient = client

        // 1. 密码框 / 排除应用立即透传并清理会话
        let appId = clientBundleId(client)
        let sensitive = isSensitiveInput()
        let excluded = isExcludedApp(appId)
        if sensitive || excluded {
            syncPrivacy(sensitive: sensitive, excluded: excluded)
            if !raw.isEmpty {
                clearSession(client: client, sendClear: true)
            }
            return false
        }

        guard event.type == .keyDown else { return false }

        if shared.asciiMode {
            lastKeyWasDigit = false
            return false
        }

        let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
        let keyCode = event.keyCode
        let chars = event.characters ?? ""
        let charsIgnoring = event.charactersIgnoringModifiers ?? ""
        let hasShift = mods.contains(.shift)

        // 2.5 Control+. 快速切换中文/半角英文标点（对齐 Linux/Windows 端）
        if mods == [.control] && (keyCode == 47 || charsIgnoring == ".") {
            shared.asciiPunct.toggle()
            lastKeyWasDigit = false
            let anchor = queryAnchorRect(client: client)
            shared.modeToast.show(
                label: shared.asciiPunct ? "." : "。",
                isChinese: !shared.asciiPunct,
                anchorRect: anchor
            )
            return true
        }

        let isBackspace = (keyCode == 51)
        let isWordBackspace = !raw.isEmpty && isBackspace && (mods == [.control] || mods == [.option])

        // 存在 Command / Control / Option 快捷键时（除组句期 Ctrl/Option+Backspace 外）直接透传给宿主应用
        if !mods.intersection([.command, .control, .option]).isEmpty && !isWordBackspace {
            lastKeyWasDigit = false
            return false
        }

        // 3. 空输入态
        if raw.isEmpty {
            _ = shared.ensureSynced(forcePoll: true)
            if isExcludedApp(appId) {
                lastKeyWasDigit = false
                syncPrivacy(sensitive: false, excluded: true)
                return false
            }

            if !hasShift, chars.count == 1, let ch = chars.first, ch >= "0", ch <= "9" {
                lastKeyWasDigit = true
                return false
            }

            if !shared.asciiPunct && shared.config.smartNumberPunct && lastKeyWasDigit && (chars == "." || chars == ":") {
                lastKeyWasDigit = false
                insertCommitted(chars, client: client)
                return true
            }
            lastKeyWasDigit = false

            if chars == "=" && !hasShift && shared.config.toolsCalculator {
                raw.append("=")
                cursor = raw.utf8.count
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }

            if !hasShift, chars.count == 1, let ch = chars.first, ch >= "a", ch <= "z" {
                raw.append(ch)
                cursor = raw.utf8.count
                keystrokes += 1
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }

            if !shared.asciiPunct, chars.count == 1, let ch = chars.first, ch.isASCII {
                if let mapped = OtohaText.mapPunctuation(
                    ch,
                    doubleQuoteOpen: &doubleQuoteOpen,
                    singleQuoteOpen: &singleQuoteOpen
                ) {
                    insertCommitted(mapped, client: client)
                    return true
                }
            }
            return false
        }

        // 4. 组句中：Esc / Backspace / Forward Delete / Return
        if keyCode == 53 { // Escape
            reportAbortTelemetry(appId: appId)
            clearSession(client: client, sendClear: true)
            return true
        }

        if isBackspace {
            handleBackspace(wordDelete: isWordBackspace, client: client)
            return true
        }

        if keyCode == 117 { // Forward Delete
            handleForwardDelete(client: client)
            return true
        }

        if keyCode == 36 || keyCode == 76 { // Return / Numpad Enter
            let tail = rawSuffix(from: segStart)
            let commitText = confirmed.isEmpty ? raw : (confirmed + tail)
            clearSession(client: client, sendClear: true)
            insertCommitted(commitText, client: client)
            return true
        }

        // 4.5 竖排候选模式下，Left/Right/Home/End 直接移动预编辑光标以便修改中间拼写
        let horiz = shared.config.candidateNavMode != "vertical"
        if !horiz {
            let clampedSegStart = min(segStart, raw.utf8.count)
            let cur = min(max(cursor, clampedSegStart), raw.utf8.count)
            if keyCode == 123 { // Left
                if cur > clampedSegStart {
                    cursor = cur - 1
                    renderPanel(client: client)
                }
                return true
            }
            if keyCode == 124 { // Right
                if cur < raw.utf8.count {
                    cursor = cur + 1
                    renderPanel(client: client)
                }
                return true
            }
            if keyCode == 115 { // Home
                if cur != clampedSegStart {
                    cursor = clampedSegStart
                    renderPanel(client: client)
                }
                return true
            }
            if keyCode == 119 { // End
                if cur != raw.utf8.count {
                    cursor = raw.utf8.count
                    renderPanel(client: client)
                }
                return true
            }
        }

        // 5. 计算器与 Unicode `u+` 编码续写（按当前光标位置插入）
        if raw.first == "=", shared.config.toolsCalculator, chars.count == 1, let ch = chars.first,
           OtohaText.isCalcChar(ch)
        {
            insertAsciiAtCursor(ch)
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }
        if shared.config.toolsUnicode {
            if (raw == "u" || raw == "U") && chars == "+" {
                insertAsciiAtCursor("+")
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }
            if raw.count >= 2 && (raw.hasPrefix("u+") || raw.hasPrefix("U+")),
               chars.count == 1, let ch = chars.first, OtohaText.isHexChar(ch)
            {
                if let lower = String(ch).lowercased().first {
                    insertAsciiAtCursor(lower)
                }
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }
        }

        // 6. 双拼分号键与常规编码字母（按当前光标位置插入）
        if chars == ";" && !hasShift && shared.config.schemeUsesSemicolon {
            insertAsciiAtCursor(";")
            keystrokes += 1
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }
        if !hasShift, chars.count == 1, let ch = chars.first, (ch >= "a" && ch <= "z") || ch == "'" {
            insertAsciiAtCursor(ch)
            keystrokes += 1
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }

        // 7. 离线 / 无模型只读提示态下拦截空格和数字，避免提示文案误上屏
        if readonlyNotice {
            if keyCode == 49 || (chars.count == 1 && chars >= "1" && chars <= "9") {
                return true
            }
            return true
        }

        // 8. 候选选词、翻页、方向键导航、以词定字与 Tab 整句轮换
        if !candidates.isEmpty {
            let pageSize = max(3, min(shared.config.candidatePageSize, 9))

            // 空格选择当前高亮候选
            if keyCode == 49 {
                selectCandidate(at: highlightedIndex, client: client)
                return true
            }

            // 数字键 1..=9（含小键盘）选当前页候选
            if !hasShift, charsIgnoring.count == 1, let ch = charsIgnoring.first, ch >= "1", ch <= "9" {
                let idxInPage = Int(ch.asciiValue! - Character("1").asciiValue!)
                if idxInPage < pageSize {
                    let globalIdx = pageStart + idxInPage
                    if globalIdx < candidates.count {
                        selectCandidate(at: globalIdx, client: client)
                    }
                }
                return true
            }

            // 翻页：PageUp/PageDown、-/=、可选 ,/.
            let isPagePrev = keyCode == 116 || (!hasShift && chars == "-")
                || (shared.config.commaPeriodPaging && !hasShift && chars == ",")
            let isPageNext = keyCode == 121 || (!hasShift && chars == "=")
                || (shared.config.commaPeriodPaging && !hasShift && chars == ".")
            if isPagePrev {
                if pageStart > 0 {
                    pageStart = max(0, pageStart - pageSize)
                    highlightedIndex = pageStart
                    renderPanel(client: client)
                }
                return true
            }
            if isPageNext {
                if pageStart + pageSize < candidates.count {
                    pageStart += pageSize
                    highlightedIndex = pageStart
                    renderPanel(client: client)
                }
                return true
            }

            // 方向键导航（Left=123, Right=124, Down=125, Up=126）
            let movePrev = (horiz && (keyCode == 123 || keyCode == 126)) || (!horiz && keyCode == 126)
            let moveNext = (horiz && (keyCode == 124 || keyCode == 125)) || (!horiz && keyCode == 125)
            if movePrev {
                if highlightedIndex > 0 {
                    highlightedIndex -= 1
                    pageStart = (highlightedIndex / pageSize) * pageSize
                    renderPanel(client: client)
                }
                return true
            }
            if moveNext {
                if highlightedIndex + 1 < candidates.count {
                    highlightedIndex += 1
                    pageStart = (highlightedIndex / pageSize) * pageSize
                    renderPanel(client: client)
                }
                return true
            }

            // `[` / `]` 以词定字
            if shared.config.selectCharBrackets && !hasShift && (chars == "[" || chars == "]") {
                if highlightedIndex < candidates.count {
                    let word = candidates[highlightedIndex].text
                    let picked = (chars == "[") ? OtohaText.firstChar(word) : OtohaText.lastChar(word)
                    if !picked.isEmpty {
                        let finalText = confirmed + picked
                        clearSession(client: client, sendClear: true)
                        insertCommitted(finalText, client: client)
                        return true
                    }
                }
            }

            // Tab / 反引号整句原地轮换
            let cycleDir = matchCycleKey(keyCode: keyCode, chars: chars, hasShift: hasShift)
            if cycleDir != 0 {
                if sentenceCount >= 2 {
                    cycleIndex = (cycleDir > 0)
                        ? ((cycleIndex + 1) % sentenceCount)
                        : ((cycleIndex + sentenceCount - 1) % sentenceCount)
                    tabCycles += 1
                    composeAndRender(client: client, isCycleOrHint: true)
                }
                return true
            }

            // 标点一键顶屏与半角符号/大写字母自动顶屏（半角标点态下直接原样输出 ASCII 标点）
            if chars.count == 1, let ch = chars.first, ch.isASCII, let ascii = ch.asciiValue, ascii >= 0x20 && ascii < 0x7F {
                if !shared.asciiPunct, let punct = OtohaText.mapPunctuation(
                    ch,
                    doubleQuoteOpen: &doubleQuoteOpen,
                    singleQuoteOpen: &singleQuoteOpen
                ) {
                    let keyStr = String(ch)
                    if OtohaText.autoCommitCandidateKeys.contains(keyStr) {
                        if !shared.config.punctAutoCommit || !shared.config.punctAutoCommitKeys.contains(keyStr) {
                            return true
                        }
                        selectCandidate(at: highlightedIndex, client: client, trailingPunct: punct, punctAutoCommit: true)
                        return true
                    }
                    selectCandidate(at: highlightedIndex, client: client, trailingPunct: punct, punctAutoCommit: false)
                    return true
                }
                selectCandidate(at: highlightedIndex, client: client, trailingPunct: String(ch), punctAutoCommit: false)
                lastKeyWasDigit = (ch >= "0" && ch <= "9")
                return true
            }
        }

        // 组句期间吞掉未映射字符，避免漏字打断编码
        return true
    }

    // MARK: - 内部核心逻辑

    private func matchCycleKey(keyCode: UInt16, chars: String, hasShift: Bool) -> Int {
        switch shared.config.sentenceCycleKey {
        case "off":
            return 0
        case "tab":
            if keyCode == 48 { // Tab (Shift+Tab 在 macOS keyCode 仍为 48)
                return hasShift ? -1 : 1
            }
            return 0
        case "grave":
            if chars == "~" { return -1 }
            if chars == "`" { return hasShift ? -1 : 1 }
            return 0
        default:
            return 0
        }
    }

    private func insertAsciiAtCursor(_ ch: Character) {
        let clampedSegStart = min(segStart, raw.utf8.count)
        let cur = min(max(cursor, clampedSegStart), raw.utf8.count)
        let utf8 = raw.utf8
        let idx = utf8.index(utf8.startIndex, offsetBy: cur)
        raw.insert(ch, at: idx)
        cursor = cur + String(ch).utf8.count
    }

    private func handleBackspace(wordDelete: Bool, client: (any IMKTextInput)?) {
        backspaces += 1
        let clampedSegStart = min(segStart, raw.utf8.count)
        let cur = min(max(cursor, clampedSegStart), raw.utf8.count)
        if cur > clampedSegStart {
            if wordDelete && cur == raw.utf8.count, let cut = prevSyllableCut {
                let tailLen = raw.utf8.count - clampedSegStart
                let nextTail = (cut < tailLen) ? cut : max(0, tailLen - 1)
                raw = truncateUtf8(raw, toByteCount: clampedSegStart + nextTail)
                cursor = raw.utf8.count
            } else {
                let utf8 = raw.utf8
                let removeIdx = utf8.index(utf8.startIndex, offsetBy: cur - 1)
                raw.remove(at: removeIdx)
                cursor = cur - 1
            }
            if segStart == raw.utf8.count, let last = confirmedPieces.popLast() {
                dropConfirmedSuffix(last.text)
                segStart = last.codeStart
                cursor = raw.utf8.count
            }
        } else if let last = confirmedPieces.popLast() {
            dropConfirmedSuffix(last.text)
            segStart = last.codeStart
            cursor = min(last.codeEnd, raw.utf8.count)
        }

        if raw.isEmpty {
            clearSession(client: client, sendClear: true)
        } else {
            composeAndRender(client: client, isCycleOrHint: false)
        }
    }

    private func handleForwardDelete(client: (any IMKTextInput)?) {
        let clampedSegStart = min(segStart, raw.utf8.count)
        let cur = min(max(cursor, clampedSegStart), raw.utf8.count)
        guard cur < raw.utf8.count else { return }
        backspaces += 1
        let utf8 = raw.utf8
        let removeIdx = utf8.index(utf8.startIndex, offsetBy: cur)
        raw.remove(at: removeIdx)
        cursor = min(cur, raw.utf8.count)
        if segStart == raw.utf8.count, let last = confirmedPieces.popLast() {
            dropConfirmedSuffix(last.text)
            segStart = last.codeStart
            cursor = raw.utf8.count
        }
        if raw.isEmpty {
            clearSession(client: client, sendClear: true)
        } else {
            composeAndRender(client: client, isCycleOrHint: false)
        }
    }

    private func composeAndRender(client: (any IMKTextInput)?, isCycleOrHint: Bool) {
        if raw.isEmpty {
            clearSession(client: client, sendClear: true)
            return
        }
        let tail = rawSuffix(from: segStart)
        if tail.isEmpty {
            clearSession(client: client, sendClear: true)
            return
        }

        if !shared.ensureSynced(forcePoll: false) {
            showNotice(label: OtohaNotice.offlineLabel, comment: OtohaNotice.offlineComment, client: client)
            return
        }

        let appId = clientBundleId(client)
        let sensitive = isSensitiveInput()
        let excluded = isExcludedApp(appId)
        syncPrivacy(sensitive: sensitive, excluded: excluded)
        if sensitive || excluded {
            clearSession(client: client, sendClear: true)
            return
        }

        if !isCycleOrHint {
            cycleIndex = 0
            hintRevealed = false
        }
        let allowHint = hintRevealed || (shared.config.sentenceCycleHintDelayMs == 0)
        let reqId = shared.allocateRequestId()

        var msg: [String: Any] = [
            "type": "compose",
            "version": 1,
            "session": wireId,
            "request": reqId,
            "raw": tail,
            "seg_start": segStart,
            "confirmed": confirmed,
            "full_raw": raw,
            "cycle_index": cycleIndex,
            "allow_hint": allowHint,
            "client_config_version": shared.configVersion,
        ]
        if !appId.isEmpty {
            msg["app"] = appId
        }

        let timeout = OtohaIPCClient.syncTimeoutMs(forSyllables: max(2, tail.utf8.count / 2))
        guard let res = shared.ipc.roundtrip(msg, timeoutMs: timeout) else {
            shared.onDisconnect()
            showNotice(label: OtohaNotice.offlineLabel, comment: OtohaNotice.offlineComment, client: client)
            return
        }

        let resVersion = (res["version"] as? Int) ?? 0
        let resReq = (res["request"] as? UInt64) ?? UInt64(max(0, (res["request"] as? Int) ?? 0))
        if resVersion != 1 || resReq != reqId {
            shared.ipc.disconnect(backoffSeconds: 0.25)
            shared.onDisconnect()
            showNotice(label: OtohaNotice.offlineLabel, comment: OtohaNotice.offlineComment, client: client)
            return
        }

        if let cfgObj = res["config"] as? [String: Any] {
            shared.config.apply(json: cfgObj)
        }
        if let ver = res["config_version"] as? UInt64 {
            shared.configVersion = ver
        } else if let ver = res["config_version"] as? Int {
            shared.configVersion = UInt64(max(0, ver))
        }

        if let err = res["error"] as? String, !err.isEmpty {
            if err == "no_model" {
                showNotice(label: OtohaNotice.noModelLabel, comment: OtohaNotice.noModelComment, client: client)
            } else if err == "lexicon_unavailable" {
                showNotice(label: OtohaNotice.offlineLabel, comment: OtohaNotice.offlineComment, client: client)
            } else {
                candidates.removeAll()
                readonlyNotice = false
                renderPanel(client: client)
            }
            return
        }

        readonlyNotice = false
        displayPreedit = (res["display_preedit"] as? String) ?? tail
        if let cut = res["prev_syllable_cut"] as? Int {
            prevSyllableCut = cut
        } else {
            prevSyllableCut = nil
        }

        candidates.removeAll(keepingCapacity: true)
        if let arr = res["candidates"] as? [[String: Any]] {
            for item in arr {
                guard let text = item["text"] as? String, !text.isEmpty else { continue }
                candidates.append(ComposedCandidate(
                    text: text,
                    comment: (item["comment"] as? String) ?? "",
                    preedit: (item["preedit"] as? String) ?? tail,
                    source: (item["source"] as? String) ?? "otoha_lex",
                    start: (item["start"] as? Int) ?? segStart,
                    end: (item["end"] as? Int) ?? raw.utf8.count,
                    underlineBytes: (item["underline_bytes"] as? Int) ?? 0
                ))
            }
        }

        sentenceCount = (res["sentence_count"] as? Int) ?? 0
        hintEligible = (res["hint_eligible"] as? Bool) ?? false
        let rawDelay = (res["hint_delay_ms"] as? Int) ?? shared.config.sentenceCycleHintDelayMs
        hintDelayMs = min(max(rawDelay, 0), 2000)
        if sentenceCount >= 2 && !isCycleOrHint {
            hintRevealed = hintEligible && (hintDelayMs == 0)
            if hintRevealed { sawHintShown = true }
        } else if sentenceCount < 2 {
            hintEligible = false
            hintRevealed = false
        }

        pageStart = 0
        highlightedIndex = 0
        renderPanel(client: client)
        scheduleHintTimer(client: client)
    }

    private func selectCandidate(
        at globalIndex: Int,
        client: (any IMKTextInput)?,
        trailingPunct: String = "",
        punctAutoCommit: Bool = false
    ) {
        guard !readonlyNotice, globalIndex >= 0, globalIndex < candidates.count else { return }
        let picked = candidates[globalIndex]

        // 选中前缀词组且后方仍有未确认编码：锁定前半段继续解码尾段
        if picked.end < raw.utf8.count && trailingPunct.isEmpty {
            confirmedPieces.append(ConfirmedPiece(
                text: picked.text,
                codeStart: picked.start,
                codeEnd: picked.end,
                source: picked.source,
                candidateIndex: globalIndex
            ))
            confirmed += picked.text
            segStart = picked.end
            cursor = raw.utf8.count
            cycleIndex = 0
            sentenceCount = 0
            composeAndRender(client: client, isCycleOrHint: false)
            return
        }

        let fullText = confirmed + picked.text
        var sawUser = picked.source == "otoha_user"
        var sawTool = picked.source == "otoha_tool" || picked.source == "otoha_emoji"
        var sawWord = picked.source == "otoha_word"
        var sawAlt = picked.source == "otoha_alt"
        var sawNeural = OtohaText.isOtohaNeuralSource(picked.source)
        for piece in confirmedPieces {
            if piece.source == "otoha_user" { sawUser = true }
            if piece.source == "otoha_tool" || piece.source == "otoha_emoji" { sawTool = true }
            if piece.source == "otoha_word" { sawWord = true }
            if piece.source == "otoha_alt" { sawAlt = true }
            if OtohaText.isOtohaNeuralSource(piece.source) { sawNeural = true }
        }
        let primarySource: String
        if sawUser {
            primarySource = "otoha_user"
        } else if sawTool {
            primarySource = "otoha_tool"
        } else if sawWord {
            primarySource = "otoha_word"
        } else if sawAlt {
            primarySource = "otoha_alt"
        } else if sawNeural {
            primarySource = "otoha"
        } else {
            primarySource = "otoha_lex"
        }

        commitWithTelemetry(
            text: fullText,
            primarySource: primarySource,
            candidateIndex: globalIndex,
            trailingPunct: trailingPunct,
            punctAutoCommit: punctAutoCommit,
            client: client
        )
    }

    private func commitWithTelemetry(
        text: String,
        primarySource: String,
        candidateIndex: Int,
        trailingPunct: String,
        punctAutoCommit: Bool,
        client: (any IMKTextInput)?
    ) {
        let finalCommit = text + trailingPunct
        let appId = clientBundleId(client)
        let blocked = isSensitiveInput() || isExcludedApp(appId) || isStatsExcludedApp(appId)
        let charsCount = text.count
        let shouldRecord = !text.isEmpty
            && (OtohaText.hasAnyHanzi(text) || primarySource == "otoha_user" || primarySource == "otoha_tool")

        if !blocked && shared.config.statsEnabled && shouldRecord && shared.ipc.isConnected {
            var ev: [String: Any] = [
                "session": wireId,
                "chars": charsCount,
                "syllables": charsCount,
                "source": primarySource,
                "candidate_index": candidateIndex,
                "input_scheme": shared.config.inputScheme,
                "keystrokes": keystrokes,
                "backspaces": backspaces,
                "aborts": 0,
                "punct_auto_commit": punctAutoCommit,
                "tab_cycles": tabCycles,
                "tab_rescued": tabCycles > 0 && primarySource == "otoha_alt",
                "hint_shown": sawHintShown,
            ]
            if !appId.isEmpty {
                ev["app"] = appId
            }
            if !shared.ipc.sendOnly(["type": "commit_stats", "event": ev]) {
                shared.onDisconnect()
            }
            clearSession(client: client, sendClear: false, clearMarked: finalCommit.isEmpty)
        } else {
            clearSession(client: client, sendClear: true, clearMarked: finalCommit.isEmpty)
        }

        insertCommitted(finalCommit, client: client)
    }

    private func reportAbortTelemetry(appId: String) {
        let blocked = isSensitiveInput() || isExcludedApp(appId) || isStatsExcludedApp(appId)
        guard !blocked && shared.config.statsEnabled && shared.ipc.isConnected else { return }
        var ev: [String: Any] = [
            "session": wireId,
            "keystrokes": keystrokes,
            "backspaces": backspaces,
            "aborts": 1,
            "input_scheme": shared.config.inputScheme,
        ]
        if !appId.isEmpty {
            ev["app"] = appId
        }
        if !shared.ipc.sendOnly(["type": "key_telemetry", "event": ev]) {
            shared.onDisconnect()
        }
    }

    private func showNotice(label: String, comment: String, client: (any IMKTextInput)?) {
        cancelHintTimer()
        let tail = rawSuffix(from: segStart)
        candidates = [
            ComposedCandidate(
                text: label,
                comment: comment,
                preedit: tail,
                source: "otoha_notice",
                start: segStart,
                end: raw.utf8.count,
                underlineBytes: 0
            )
        ]
        readonlyNotice = true
        sentenceCount = 0
        cycleIndex = 0
        hintEligible = false
        hintRevealed = false
        displayPreedit = tail
        prevSyllableCut = nil
        pageStart = 0
        highlightedIndex = 0
        renderPanel(client: client)
    }

    private func renderPanel(client: (any IMKTextInput)?) {
        if raw.isEmpty {
            clearMarkedText(client: client)
            shared.panel.hide()
            return
        }

        let clampedSegStart = min(segStart, raw.utf8.count)
        let rawTail = rawSuffix(from: clampedSegStart)
        let clampedCursor = min(max(cursor, clampedSegStart), raw.utf8.count)
        let preeditMapped = OtohaText.computePreeditDisplayAndCursor(
            tail: rawTail,
            displayTail: displayPreedit,
            relCursorUtf8: clampedCursor - clampedSegStart
        )
        let tail = preeditMapped.text
        let inline = shared.config.inlinePreedit

        // 行内预编辑模式在宿主内展示带下划线的编码；非行内模式写入零宽空格 U+200B 作为非空标记文本，
        // 既避免可见空格引起宿主光标抖动，又能确保 Qt6（微信）/ Electron / 终端等宿主维持活跃组合态，不漏出原始拼音字母。
        if let client = client {
            let markedStr: String
            let caretLoc: Int
            if inline {
                markedStr = confirmed + tail
                caretLoc = (confirmed as NSString).length
                    + OtohaText.utf16LengthForUtf8Prefix(tail, byteLimit: preeditMapped.cursorUtf8)
            } else {
                markedStr = confirmed.isEmpty ? "\u{200B}" : confirmed
                caretLoc = (markedStr as NSString).length
            }
            let attr = NSAttributedString(
                string: markedStr,
                attributes: [
                    .underlineStyle: inline ? NSUnderlineStyle.single.rawValue : 0,
                    .markedClauseSegment: 0,
                ]
            )
            client.setMarkedText(
                attr,
                selectionRange: NSRange(location: caretLoc, length: 0),
                replacementRange: NSRange(location: NSNotFound, length: NSNotFound)
            )
        }

        let snapshot = CandidatePanelSnapshot(
            preeditConfirmed: confirmed,
            preeditTail: tail,
            preeditCursorUtf8: preeditMapped.cursorUtf8,
            showPreeditBar: !inline,
            candidates: candidates,
            pageStart: pageStart,
            pageSize: max(3, min(shared.config.candidatePageSize, 9)),
            highlightedIndex: highlightedIndex,
            totalCount: candidates.count,
            vertical: shared.config.candidateNavMode == "vertical",
            showUnderline: shared.config.candidateUnderline,
            readonlyNotice: readonlyNotice
        )

        let anchorRect = queryAnchorRect(client: client)
        shared.modeToast.hide()
        shared.panel.update(snapshot: snapshot, anchorRect: anchorRect)
    }

    private func queryAnchorRect(client: (any IMKTextInput)?) -> NSRect {
        guard let client = client else { return lastValidAnchorRect }
        var lineRect = NSRect.zero
        _ = client.attributes(forCharacterIndex: 0, lineHeightRectangle: &lineRect)
        if lineRect == .zero {
            let sel = client.selectedRange()
            let idx = (sel.location == NSNotFound) ? 0 : sel.location
            _ = client.attributes(forCharacterIndex: idx, lineHeightRectangle: &lineRect)
        }
        if lineRect != .zero {
            lastValidAnchorRect = lineRect
            return lineRect
        }
        return lastValidAnchorRect
    }

    private func scheduleHintTimer(client: (any IMKTextInput)?) {
        cancelHintTimer()
        guard hintEligible, !hintRevealed, hintDelayMs > 0, cycleIndex == 0, !raw.isEmpty else {
            return
        }
        let targetGen = hintGeneration
        let delaySec = Double(min(max(hintDelayMs, 1), 2000)) / 1000.0
        hintTimer = Timer.scheduledTimer(withTimeInterval: delaySec, repeats: false) { [weak self] _ in
            guard let self = self, self.hintGeneration == targetGen else { return }
            guard !self.raw.isEmpty, self.hintEligible, !self.hintRevealed, self.cycleIndex == 0 else {
                return
            }
            self.hintRevealed = true
            self.sawHintShown = true
            self.composeAndRender(client: client ?? self.activeClient, isCycleOrHint: true)
        }
    }

    private func cancelHintTimer() {
        hintTimer?.invalidate()
        hintTimer = nil
        hintGeneration &+= 1
    }

    private func clearCompositionState() {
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
    }

    private func clearSession(client: (any IMKTextInput)?, sendClear: Bool, clearMarked: Bool = true) {
        let hadRaw = !raw.isEmpty
        clearCompositionState()
        lastKeyWasDigit = false
        if sendClear && hadRaw && shared.ipc.isConnected {
            if !shared.ipc.sendOnly(["type": "session_clear", "session": wireId]) {
                shared.onDisconnect()
            }
        }
        if clearMarked {
            clearMarkedText(client: client)
        }
        shared.panel.hide()
    }

    private func clearMarkedText(client: (any IMKTextInput)?) {
        guard let client = client else { return }
        client.setMarkedText(
            "",
            selectionRange: NSRange(location: 0, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: NSNotFound)
        )
    }

    private func insertCommitted(_ text: String, client: (any IMKTextInput)?) {
        guard let client = client, !text.isEmpty else { return }
        client.insertText(text, replacementRange: NSRange(location: NSNotFound, length: NSNotFound))
    }

    private func syncPrivacy(sensitive: Bool, excluded: Bool) {
        if privacySynced && lastSensitive == sensitive && lastExcluded == excluded {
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
                privacySynced = true
            } else {
                shared.onDisconnect()
                privacySynced = false
            }
        } else {
            privacySynced = false
        }
    }

    private func isSensitiveInput() -> Bool {
        IsSecureEventInputEnabled()
    }

    private func clientBundleId(_ client: (any IMKTextInput)?) -> String {
        client?.bundleIdentifier() ?? ""
    }

    private func isExcludedApp(_ bundleId: String) -> Bool {
        guard !bundleId.isEmpty else { return false }
        let lower = bundleId.lowercased()
        if shared.config.excludedApps.contains(lower) {
            return true
        }
        // 同时支持用户在排除列表填写末尾应用名片段（例如 keepassxc）
        if let tail = lower.split(separator: ".").last {
            return shared.config.excludedApps.contains(String(tail))
        }
        return false
    }

    private func isStatsExcludedApp(_ bundleId: String) -> Bool {
        guard !bundleId.isEmpty else { return false }
        let lower = bundleId.lowercased()
        if shared.config.statsExcludedApps.contains(lower) {
            return true
        }
        if let tail = lower.split(separator: ".").last {
            return shared.config.statsExcludedApps.contains(String(tail))
        }
        return false
    }

    private func rawSuffix(from byteOffset: Int) -> String {
        let utf8 = raw.utf8
        let clamped = min(max(0, byteOffset), utf8.count)
        let idx = utf8.index(utf8.startIndex, offsetBy: clamped)
        return String(raw[idx...])
    }

    private func truncateUtf8(_ s: String, toByteCount count: Int) -> String {
        let utf8 = s.utf8
        let clamped = min(max(0, count), utf8.count)
        let idx = utf8.index(utf8.startIndex, offsetBy: clamped)
        return String(s[..<idx])
    }

    private func dropConfirmedSuffix(_ piece: String) {
        if confirmed.hasSuffix(piece) {
            confirmed.removeLast(piece.count)
        } else {
            confirmed.removeAll()
        }
    }
}
