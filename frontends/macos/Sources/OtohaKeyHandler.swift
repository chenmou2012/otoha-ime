// Otoha macOS 键盘事件分发与预编辑光标、退格、选词翻页及标点顶屏处理。
//
// 许可证：GPL-3.0-or-later

import Cocoa
import InputMethodKit

extension OtohaInputController {
    func handleKeyEvent(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event else { return false }
        let client: (any IMKTextInput)? = (sender as? (any IMKTextInput)) ?? self.client()
        activeClient = client

        // 1. 密码框 / 排除应用立即透传并清理会话
        let appId = clientBundleId(client)
        let sensitive = isSensitiveInput()
        let excluded = isExcludedApp(appId)
        if sensitive || excluded {
            syncPrivacy(sensitive: sensitive, excluded: excluded)
            shared.modeToast.hide()
            if let store = shared.ctxStore {
                appId.withCString { aPtr in
                    otoha_ctx_store_clear_session(store, aPtr, appId.utf8.count, wireId)
                }
            }
            resetQuotes()
            enTurn = OtohaEnTurnState(chars: 0, last_us: 0)
            pendingEarlySwitch = 0
            recentAsciiTail.removeAll()
            activeAppId.removeAll()
            if !raw.isEmpty {
                clearSession(client: client, sendClear: true)
            }
            return false
        }

        guard event.type == .keyDown else { return false }

        if appId != activeAppId {
            applyAppInitialMode(client: client)
        }

        let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
        let capsLock = event.modifierFlags.contains(.capsLock)
        let keyCode = event.keyCode
        let chars = event.characters ?? ""
        let charsIgnoring = event.charactersIgnoringModifiers ?? ""
        let hasShift = mods.contains(.shift)

        if shared.asciiMode {
            lastKeyWasDigit = false
            recordDirectContextKey(appId: appId, keyCode: keyCode, mods: mods, chars: chars, charsIgnoring: charsIgnoring)
            if mods.intersection([.command, .control, .option]).isEmpty {
                let nowUs = UInt64(max(0.0, ProcessInfo.processInfo.systemUptime * 1_000_000.0))
                if keyCode == 36 || keyCode == 76 { // Return / Numpad Enter
                    flushEnTurnIfPending()
                    recentAsciiTail.removeAll()
                } else if keyCode == 53 { // Escape
                    _ = otoha_en_turn_on_key(&enTurn, OTOHA_EN_KEY_ESCAPE, nowUs)
                    recentAsciiTail.removeAll()
                } else if keyCode == 49 { // Space
                    _ = otoha_en_turn_on_key(&enTurn, OTOHA_EN_KEY_SPACE, nowUs)
                    recentAsciiTail.removeAll()
                } else if keyCode == 51 { // Backspace
                    _ = otoha_en_turn_on_key(&enTurn, OTOHA_EN_KEY_BACKSPACE, nowUs)
                    recentAsciiTail.removeAll()
                } else if chars.count == 1, let ch = chars.first, ch.isASCII,
                          let ascii = ch.asciiValue, ascii >= 0x21 && ascii < 0x7F
                {
                    let prevChars = enTurn.chars
                    if otoha_en_turn_on_key(&enTurn, OTOHA_EN_KEY_PRINTABLE, nowUs) {
                        let flushedChars = (enTurn.chars == 0) ? (prevChars + 1) : prevChars
                        let strong = (pendingEarlySwitch == 1)
                        if flushedChars >= 2 || (strong && flushedChars >= 1) {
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
                }
            }
            return false
        }

        // 2. Control+. 快速切换中文/半角英文标点（对齐 Linux/Windows 端）
        if mods == [.control] && (keyCode == 47 || charsIgnoring == ".") {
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
            return true
        }

        let isBackspace = (keyCode == 51)
        let isForwardDelete = (keyCode == 117)
        let isWordBackspace = !raw.isEmpty && isBackspace && (mods == [.control] || mods == [.option])
        // 原地遗忘自学习候选快捷键：Control+ForwardDelete、Shift+ForwardDelete、Control+Shift+ForwardDelete 或 Shift+Backspace
        let isForwardDeleteForget = !raw.isEmpty && isForwardDelete
            && (mods == [.control] || mods == [.shift] || mods == [.control, .shift])
        let isShiftBackspaceForget = !raw.isEmpty && isBackspace && mods == [.shift]
        let isForgetCandidateKey = isForwardDeleteForget || isShiftBackspaceForget
        let isCtrlCursorMove = !raw.isEmpty && mods == [.control]
            && (keyCode == 123 || keyCode == 124 || keyCode == 115 || keyCode == 119)

        // 存在 Command / Control / Option 快捷键时（除组句期按音节退格、原地遗忘与 Ctrl 光标移动外）直接透传给宿主应用
        if !mods.intersection([.command, .control, .option]).isEmpty
            && !isWordBackspace && !isForgetCandidateKey && !isCtrlCursorMove
        {
            if raw.isEmpty {
                recordDirectContextKey(appId: appId, keyCode: keyCode, mods: mods, chars: chars, charsIgnoring: charsIgnoring)
            }
            lastKeyWasDigit = false
            recentAsciiTail.removeAll()
            return false
        }

        // 3. 空输入态
        if raw.isEmpty {
            // 大写锁定激活时（长按 CapsLock 进入全大写模式），字母与标点统一直通并更新前文池，对齐 Linux 端。
            if capsLock {
                recordDirectContextKey(appId: appId, keyCode: keyCode, mods: mods, chars: chars, charsIgnoring: charsIgnoring)
                lastKeyWasDigit = false
                recentAsciiTail.removeAll()
                return false
            }
            _ = shared.ensureSynced(forcePoll: true)
            if isExcludedApp(appId) {
                if let store = shared.ctxStore {
                    appId.withCString { aPtr in
                        otoha_ctx_store_clear_session(store, aPtr, appId.utf8.count, wireId)
                    }
                }
                resetQuotes()
                activeAppId.removeAll()
                lastKeyWasDigit = false
                recentAsciiTail.removeAll()
                syncPrivacy(sensitive: false, excluded: true)
                shared.modeToast.hide()
                return false
            }

            if !hasShift, chars.count == 1, let ch = chars.first, ch >= "0", ch <= "9" {
                lastKeyWasDigit = true
                OtohaText.recordRecentAsciiTail(&recentAsciiTail, committedAscii: chars)
                recordDirectCommit(appId: appId, text: chars)
                return false
            }

            if !shared.asciiPunct && shared.config.smartNumberPunct
                && ((lastKeyWasDigit && (chars == "." || chars == ":"))
                    || (chars == ":" && OtohaText.isProtocolColonPrefix(recentAsciiTail)))
            {
                lastKeyWasDigit = false
                recentAsciiTail.removeAll()
                recordDirectCommit(appId: appId, text: chars)
                insertCommitted(chars, client: client)
                return true
            }
            lastKeyWasDigit = false

            if chars == "=" && !hasShift && shared.config.toolsCalculator {
                recentAsciiTail.removeAll()
                raw.append("=")
                cursor = raw.utf8.count
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }

            if !hasShift, chars.count == 1, let ch = chars.first, ch >= "a", ch <= "z" {
                recentAsciiTail.removeAll()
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
                    singleQuoteOpen: &singleQuoteOpen,
                    bracePunctMode: shared.config.bracePunctMode
                ) {
                    recentAsciiTail.removeAll()
                    recordDirectCommit(appId: appId, text: mapped)
                    insertCommitted(mapped, client: client)
                    return true
                }
            }
            recordDirectContextKey(appId: appId, keyCode: keyCode, mods: mods, chars: chars, charsIgnoring: charsIgnoring)
            if chars.count == 1, let ch = chars.first, ch.isASCII,
               let ascii = ch.asciiValue, ascii >= 0x20 && ascii < 0x7F
            {
                OtohaText.recordRecentAsciiTail(&recentAsciiTail, committedAscii: chars)
            } else {
                recentAsciiTail.removeAll()
            }
            return false
        }

        // 4. 组句中：Esc / Backspace / Forward Delete / Return
        if keyCode == 53 { // Escape
            reportAbortTelemetry(appId: appId)
            clearSession(client: client, sendClear: true)
            return true
        }

        if isForwardDeleteForget {
            _ = forgetHighlightedCandidate(client: client)
            return true
        }
        if isShiftBackspaceForget {
            // 仅当当前高亮候选为自学习词条时原地遗忘，否则平滑退化为普通退格
            if !readonlyNotice, highlightedIndex >= 0, highlightedIndex < candidates.count,
               let pyKey = candidates[highlightedIndex].learnedPinyinKey, !pyKey.isEmpty,
               let word = candidates[highlightedIndex].learnedWord, !word.isEmpty
            {
                _ = forgetHighlightedCandidate(client: client)
                return true
            }
            handleBackspace(wordDelete: false, client: client)
            return true
        }

        if isBackspace {
            handleBackspace(wordDelete: isWordBackspace, client: client)
            return true
        }

        if isForwardDelete { // Forward Delete
            handleForwardDelete(client: client)
            return true
        }

        if keyCode == 36 || keyCode == 76 { // Return / Numpad Enter
            let pureRawAscii = confirmed.isEmpty
            let tail = rawSuffix(from: segStart)
            let commitText = pureRawAscii ? raw : (confirmed + tail)
            let canonicalCommit = pureRawAscii ? raw : (confirmedCanonicalPrefix() + tail)
            let hasHanzi = OtohaText.hasAnyHanzi(commitText)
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
            if let store = shared.ctxStore, isContextAllowed(appId: appId), !commitText.isEmpty {
                let ctxCommit = canonicalCommit.isEmpty ? commitText : canonicalCommit
                appId.withCString { aPtr in
                    ctxCommit.withCString { tPtr in
                        otoha_ctx_store_on_commit(
                            store, aPtr, appId.utf8.count, wireId,
                            tPtr, ctxCommit.utf8.count, false, hasHanzi, 0
                        )
                    }
                }
            }
            sendTraceCommit(
                appId: appId,
                commitKind: "raw_ascii",
                committedText: commitText,
                canonicalText: (canonicalCommit != commitText) ? canonicalCommit : nil,
                candidateIndex: nil,
                wasTop1: false,
                picked: nil
            )
            clearSession(client: client, sendClear: true)
            if pureRawAscii {
                OtohaText.recordRecentAsciiTail(&recentAsciiTail, committedAscii: commitText)
            }
            insertCommitted(commitText, client: client)
            return true
        }

        // 4.5 预编辑光标移动（对齐 Linux fcitx5-otoha）：
        // - 竖排模式下 Left/Right/Home/End 直接移动光标；
        // - 横排模式下 Home/End 与 Control+Left/Control+Right 移动光标（普通 Left/Right 仍选候选）。
        let horiz = shared.config.candidateNavMode != "vertical"
        do {
            let clampedSegStart = min(segStart, raw.utf8.count)
            var minCursor = clampedSegStart
            if clampedSegStart == 0 && raw.hasPrefix("=") {
                minCursor = 1
            } else if clampedSegStart == 0 && (raw.hasPrefix("u+") || raw.hasPrefix("U+")) {
                minCursor = 2
            }
            let cur = min(max(cursor, minCursor), raw.utf8.count)
            let allowLrCursor = !horiz || mods == [.control]
            if allowLrCursor && keyCode == 123 { // Left
                if cur > minCursor {
                    cursor = cur - 1
                    renderPanel(client: client)
                }
                return true
            }
            if allowLrCursor && keyCode == 124 { // Right
                if cur < raw.utf8.count {
                    cursor = cur + 1
                    renderPanel(client: client)
                }
                return true
            }
            if keyCode == 115 { // Home
                if cur != minCursor {
                    cursor = minCursor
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
        let inCalcMode = (raw.first == "=" && shared.config.toolsCalculator)
        let inUnicodeMode = (shared.config.toolsUnicode && raw.count >= 2 && (raw.hasPrefix("u+") || raw.hasPrefix("U+")))
        let inToolMode = inCalcMode || inUnicodeMode
        let inSymPanel = inCalcMode && OtohaText.isEqSymbolPanel(raw)
        let isPanelSelectOrPage = inSymPanel && !hasShift && chars.count == 1 && (
            (chars >= "1" && chars <= "9") || chars == "-" || chars == "="
        )
        if inCalcMode && !isPanelSelectOrPage, chars.count == 1, let ch = chars.first,
           OtohaText.isCalcChar(ch)
        {
            insertAsciiAtCursor(ch)
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }
        if shared.config.toolsUnicode {
            if (raw == "u" || raw == "U") && cursor == raw.utf8.count && chars == "+" {
                insertAsciiAtCursor("+")
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }
            if inUnicodeMode,
               chars.count == 1, let ch = chars.first, OtohaText.isHexChar(ch)
            {
                if let lower = String(ch).lowercased().first {
                    insertAsciiAtCursor(lower)
                }
                composeAndRender(client: client, isCycleOrHint: false)
                return true
            }
        }

        // 6. 双拼分号键与常规编码字母（按当前光标位置插入；工具模式下屏蔽 `;` 与 `'`）
        if !inToolMode && chars == ";" && !hasShift && shared.config.schemeUsesSemicolon {
            insertAsciiAtCursor(";")
            keystrokes += 1
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }
        if !hasShift, chars.count == 1, let ch = chars.first,
           (ch >= "a" && ch <= "z") || (!inToolMode && ch == "'")
        {
            insertAsciiAtCursor(ch)
            keystrokes += 1
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }

        // 7. 离线 / 无模型只读提示态下拦截空格和数字，避免提示文案误上屏
        if readonlyNotice {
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

            // 数字键 1..=9（含小键盘）选当前页候选（仅匹配纯 ASCII 数字避免组合字符强制解包崩溃）
            if !hasShift,
               charsIgnoring.count == 1,
               let ch = charsIgnoring.first,
               ch.isASCII,
               let ascii = ch.asciiValue,
               ascii >= 0x31 && ascii <= 0x39
            {
                let idxInPage = Int(ascii - 0x31)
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
                if highlightedIndex >= 0 && highlightedIndex < candidates.count {
                    let pickedCand = candidates[highlightedIndex]
                    let word = pickedCand.text
                    let picked = (chars == "[") ? OtohaText.firstChar(word) : OtohaText.lastChar(word)
                    if !picked.isEmpty {
                        let canonicalPicked: String
                        if let ct = pickedCand.canonicalText, !ct.isEmpty {
                            let cp = (chars == "[") ? OtohaText.firstChar(ct) : OtohaText.lastChar(ct)
                            canonicalPicked = cp.isEmpty ? picked : cp
                        } else {
                            canonicalPicked = picked
                        }
                        let finalText = confirmed + picked
                        let canonicalCommit = confirmedCanonicalPrefix() + canonicalPicked
                        let hasHanzi = OtohaText.hasAnyHanzi(finalText)
                        if hasHanzi {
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
                        if let store = shared.ctxStore, isContextAllowed(appId: appId), !finalText.isEmpty {
                            let ctxCommit = canonicalCommit.isEmpty ? finalText : canonicalCommit
                            appId.withCString { aPtr in
                                ctxCommit.withCString { tPtr in
                                    otoha_ctx_store_on_commit(
                                        store, aPtr, appId.utf8.count, wireId,
                                        tPtr, ctxCommit.utf8.count, false, hasHanzi, 0
                                    )
                                }
                            }
                        }
                        sendTraceCommit(
                            appId: appId,
                            commitKind: "candidate",
                            committedText: finalText,
                            canonicalText: (canonicalCommit != finalText) ? canonicalCommit : nil,
                            candidateIndex: highlightedIndex,
                            wasTop1: false,
                            picked: pickedCand
                        )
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
                    singleQuoteOpen: &singleQuoteOpen,
                    bracePunctMode: shared.config.bracePunctMode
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
                OtohaText.recordRecentAsciiTail(&recentAsciiTail, committedAscii: String(ch))
                return true
            }
        }

        // 组句期间吞掉未映射字符，避免漏字打断编码
        return true
    }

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

    func recordDirectCommit(appId: String, text: String) {
        guard let store = shared.ctxStore, isContextAllowed(appId: appId), !text.isEmpty else {
            return
        }
        appId.withCString { aPtr in
            text.withCString { tPtr in
                otoha_ctx_store_on_commit(store, aPtr, appId.utf8.count, wireId, tPtr, text.utf8.count, true, false, 0)
            }
        }
    }

    func recordDirectContextKey(
        appId: String,
        keyCode: UInt16,
        mods: NSEvent.ModifierFlags,
        chars: String,
        charsIgnoring: String
    ) {
        guard let store = shared.ctxStore, isContextAllowed(appId: appId) else { return }
        let lower = charsIgnoring.lowercased()
        // Command+A 武装全选删除检测
        if mods == [.command] && lower == "a" {
            sawSelectAll = true
            return
        }
        let wasSelectAll = sawSelectAll
        sawSelectAll = false

        // Return / Numpad Enter（含 Command/Control/Shift+Enter）触发轮次归档
        if keyCode == 36 || keyCode == 76 {
            appId.withCString { aPtr in
                otoha_ctx_store_on_enter(store, aPtr, appId.utf8.count, wireId, 0)
            }
            return
        }

        // Backspace：无修饰键时仅弹出末尾 1 字；Option/Command/Control+Backspace 或全选删视作清空草稿
        if keyCode == 51 {
            if !mods.intersection([.command, .control, .option]).isEmpty || wasSelectAll {
                appId.withCString { aPtr in
                    otoha_ctx_store_on_cursor_break(store, aPtr, appId.utf8.count, wireId, wasSelectAll, 0)
                }
            } else {
                appId.withCString { aPtr in
                    otoha_ctx_store_on_bare_backspace(store, aPtr, appId.utf8.count, wireId, 0)
                }
            }
            return
        }

        // ForwardDelete、方向键、Home/End/PageUp/PageDown 与粘贴/撤销/剪切清空 current_draft 保留历史
        if keyCode == 117
            || keyCode == 123 || keyCode == 124 || keyCode == 125 || keyCode == 126
            || keyCode == 115 || keyCode == 119 || keyCode == 116 || keyCode == 121
        {
            appId.withCString { aPtr in
                otoha_ctx_store_on_cursor_break(store, aPtr, appId.utf8.count, wireId, keyCode == 117 && wasSelectAll, 0)
            }
            return
        }
        let isCmdEdit = mods == [.command] && (lower == "v" || lower == "z" || lower == "x" || lower == "y")
        let isCmdRedo = mods == [.command, .shift] && lower == "z"
        let isCocoaEmacsNav = mods == [.control]
            && (lower == "a" || lower == "e" || lower == "k" || lower == "u" || lower == "w"
                || lower == "d" || lower == "h" || lower == "b" || lower == "f" || lower == "p" || lower == "n")
        if isCmdEdit || isCmdRedo || isCocoaEmacsNav {
            appId.withCString { aPtr in
                otoha_ctx_store_on_cursor_break(store, aPtr, appId.utf8.count, wireId, false, 0)
            }
            return
        }

        // 直出空格与可见 ASCII
        if mods.intersection([.command, .control, .option]).isEmpty,
           chars.count == 1, let ch = chars.first, ch.isASCII,
           let ascii = ch.asciiValue, ascii >= 0x20 && ascii < 0x7F
        {
            recordDirectCommit(appId: appId, text: chars)
        }
    }
}
