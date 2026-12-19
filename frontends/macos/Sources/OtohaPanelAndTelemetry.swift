// Otoha macOS 组句 IPC 请求、候选面板渲染、停手轻提示与零明文上屏遥测。
//
// 许可证：GPL-3.0-or-later

import Cocoa
import InputMethodKit

extension OtohaInputController {
    func composeAndRender(client: (any IMKTextInput)?, isCycleOrHint: Bool) {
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
            shared.modeToast.hide()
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
        if let store = shared.ctxStore, isContextAllowed(appId: appId) {
            var ctxBuf = [CChar](repeating: 0, count: 512)
            let ctxLen: Int
            let wantTrace = isTraceAllowed(appId: appId)
            if !ctxFrozen && segStart == 0 {
                let host = extractHostContextLeft(client: client)
                if wantTrace {
                    ctxLen = appId.withCString { aPtr in
                        host.text.withCString { hPtr in
                            ctxBuf.withUnsafeMutableBufferPointer { dst in
                                otoha_ctx_store_begin_sentence_traced(
                                    store, aPtr, appId.utf8.count, wireId,
                                    host.hasHost, host.hasHost ? hPtr : nil,
                                    host.hasHost ? host.text.utf8.count : 0,
                                    0, dst.baseAddress, dst.count
                                )
                            }
                        }
                    }
                    var tr = OtohaContextTraceOut()
                    if otoha_ctx_store_read_last_trace(store, &tr) {
                        let rightText = extractHostContextRight(client: client)
                        msg["trace_context"] = buildTraceContextDict(tr: tr, hostRight: rightText)
                    }
                    memset(&tr, 0, MemoryLayout<OtohaContextTraceOut>.size)
                } else {
                    ctxLen = appId.withCString { aPtr in
                        host.text.withCString { hPtr in
                            ctxBuf.withUnsafeMutableBufferPointer { dst in
                                otoha_ctx_store_begin_sentence(
                                    store, aPtr, appId.utf8.count, wireId,
                                    host.hasHost, host.hasHost ? hPtr : nil,
                                    host.hasHost ? host.text.utf8.count : 0,
                                    0, dst.baseAddress, dst.count
                                )
                            }
                        }
                    }
                }
                ctxFrozen = true
            } else {
                ctxLen = appId.withCString { aPtr in
                    ctxBuf.withUnsafeMutableBufferPointer { dst in
                        otoha_ctx_store_get_frozen(store, aPtr, appId.utf8.count, wireId, dst.baseAddress, dst.count)
                    }
                }
            }
            if ctxLen > 0 {
                msg["context_before_cursor"] = String(
                    decoding: ctxBuf.prefix(ctxLen).map { UInt8(bitPattern: $0) },
                    as: UTF8.self
                )
                for i in 0..<ctxLen { ctxBuf[i] = 0 }
            }
        }

        let timeout = OtohaIPCClient.syncTimeoutMs(forSyllables: max(2, tail.utf8.count / 2))
        let res: [String: Any]
        switch shared.ipc.roundtripResult(msg, timeoutMs: timeout) {
        case .ok(let dict):
            res = dict
        case .timedOut:
            shared.onDisconnect()
            showNotice(label: OtohaNotice.busyLabel, comment: OtohaNotice.busyComment, client: client)
            return
        case .disconnected:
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

        var parsedVer: UInt64?
        if let ver = res["config_version"] as? UInt64 {
            parsedVer = ver
        } else if let ver = res["config_version"] as? Int {
            parsedVer = UInt64(max(0, ver))
        }
        if let cfgObj = res["config"] as? [String: Any] {
            shared.applyConfig(json: cfgObj, version: parsedVer)
        } else if let ver = parsedVer {
            shared.configVersion = ver
        }

        if let err = res["error"] as? String, !err.isEmpty {
            if err == "private" {
                clearSession(client: client, sendClear: false)
            } else if err == "no_model" {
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
                    canonicalText: item["canonical_text"] as? String,
                    comment: (item["comment"] as? String) ?? "",
                    preedit: (item["preedit"] as? String) ?? tail,
                    source: (item["source"] as? String) ?? "otoha_lex",
                    start: (item["start"] as? Int) ?? segStart,
                    end: (item["end"] as? Int) ?? raw.utf8.count,
                    underlineBytes: (item["underline_bytes"] as? Int) ?? 0,
                    learnedPinyinKey: item["learned_pinyin_key"] as? String,
                    learnedWord: item["learned_word"] as? String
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

    func selectCandidate(
        at globalIndex: Int,
        client: (any IMKTextInput)?,
        trailingPunct: String = "",
        punctAutoCommit: Bool = false
    ) {
        guard !readonlyNotice, globalIndex >= 0, globalIndex < candidates.count else { return }
        let picked = candidates[globalIndex]

        // 选中前缀词组且后方仍有未确认编码：锁定前半段继续解码尾段（要求 picked.end > segStart 保证单调收敛）
        if picked.end > segStart && picked.end < raw.utf8.count && trailingPunct.isEmpty {
            confirmedPieces.append(ConfirmedPiece(
                text: picked.text,
                canonicalText: picked.canonicalText,
                preedit: picked.preedit,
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

        let unconfirmedTail = (picked.end > segStart && picked.end < raw.utf8.count) ? rawSuffix(from: picked.end) : ""
        let fullText = confirmed + picked.text + unconfirmedTail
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
            picked: picked,
            client: client
        )
    }

    private func commitWithTelemetry(
        text: String,
        primarySource: String,
        candidateIndex: Int,
        trailingPunct: String,
        punctAutoCommit: Bool,
        picked: ComposedCandidate,
        client: (any IMKTextInput)?
    ) {
        let finalCommit = text + trailingPunct
        let appId = clientBundleId(client)
        let basePrivate = isSensitiveInput() || shared.config.privacyMode || isExcludedApp(appId)
        let statsBlocked = basePrivate || isStatsExcludedApp(appId)
        let charsCount = OtohaText.utf8Count(text)
        let shouldRecord = !text.isEmpty
            && (OtohaText.hasAnyHanzi(text) || primarySource == "otoha_user" || primarySource == "otoha_tool")

        var notifiedBackend = false
        if !basePrivate && shared.config.learningEnabled && !text.isEmpty && shared.ipc.isConnected {
            var pieces: [[String: Any]] = []
            pieces.reserveCapacity(confirmedPieces.count + 1)
            for piece in confirmedPieces {
                var obj: [String: Any] = [
                    "text": piece.text,
                    "preedit": piece.preedit,
                    "source": piece.source,
                    "candidate_index": piece.candidateIndex,
                ]
                if let ct = piece.canonicalText, !ct.isEmpty {
                    obj["canonical_text"] = ct
                }
                pieces.append(obj)
            }
            var lastObj: [String: Any] = [
                "text": picked.text,
                "preedit": picked.preedit,
                "source": picked.source,
                "candidate_index": candidateIndex,
            ]
            if let ct = picked.canonicalText, !ct.isEmpty {
                lastObj["canonical_text"] = ct
            }
            pieces.append(lastObj)
            var learnEv: [String: Any] = [
                "session": wireId,
                "pieces": pieces,
                "input_scheme": shared.config.inputScheme,
            ]
            if !appId.isEmpty {
                learnEv["app"] = appId
            }
            if !shared.ipc.sendOnly(["type": "commit_learn", "event": learnEv]) {
                shared.onDisconnect()
            } else {
                notifiedBackend = true
            }
        }

        if !statsBlocked && shared.config.statsEnabled && shouldRecord && shared.ipc.isConnected {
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
            } else {
                notifiedBackend = true
            }
        }

        if !text.isEmpty && OtohaText.hasAnyHanzi(text) {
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

        let unconfirmedTail = (picked.end > segStart && picked.end < raw.utf8.count) ? rawSuffix(from: picked.end) : ""
        if let store = shared.ctxStore, isContextAllowed(appId: appId), !finalCommit.isEmpty {
            var ctxCommit = ""
            for piece in confirmedPieces {
                if let ct = piece.canonicalText, !ct.isEmpty {
                    ctxCommit += ct
                } else {
                    ctxCommit += piece.text
                }
            }
            if let ct = picked.canonicalText, !ct.isEmpty {
                ctxCommit += ct
            } else {
                ctxCommit += picked.text
            }
            ctxCommit += unconfirmedTail
            ctxCommit += trailingPunct
            let wasTop1 = confirmedPieces.isEmpty && candidateIndex == 0 && tabCycles == 0
            let isZh = OtohaText.hasAnyHanzi(text)
            appId.withCString { aPtr in
                ctxCommit.withCString { cPtr in
                    otoha_ctx_store_on_commit(
                        store, aPtr, appId.utf8.count, wireId,
                        cPtr, ctxCommit.utf8.count, wasTop1, isZh, 0
                    )
                }
            }
        }

        if isTraceAllowed(appId: appId) && shared.ipc.isConnected {
            var canonicalAll = ""
            for piece in confirmedPieces {
                if let ct = piece.canonicalText, !ct.isEmpty {
                    canonicalAll += ct
                } else {
                    canonicalAll += piece.text
                }
            }
            if let ct = picked.canonicalText, !ct.isEmpty {
                canonicalAll += ct
            } else {
                canonicalAll += picked.text
            }
            canonicalAll += unconfirmedTail
            canonicalAll += trailingPunct
            let wasTop1 = confirmedPieces.isEmpty && candidateIndex == 0 && tabCycles == 0
            sendTraceCommit(
                appId: appId,
                commitKind: punctAutoCommit ? "punct_auto_commit" : "candidate",
                committedText: finalCommit,
                canonicalText: canonicalAll == finalCommit ? nil : canonicalAll,
                candidateIndex: candidateIndex,
                wasTop1: wasTop1,
                picked: picked
            )
        }

        clearSession(client: client, sendClear: !notifiedBackend, clearMarked: finalCommit.isEmpty)
        insertCommitted(finalCommit, client: client)
    }

    func isTraceAllowed(appId: String) -> Bool {
        shared.config.traceCaptureActive
            && !shared.config.privacyMode
            && !isSensitiveInput()
            && !isExcludedApp(appId)
            && !isStatsExcludedApp(appId)
    }

    func extractHostContextRight(client: (any IMKTextInput)?) -> String? {
        guard let client = client else { return nil }
        let sel = client.selectedRange()
        if sel.location == NSNotFound || sel.length == NSNotFound || sel.location < 0 || sel.length < 0 {
            return nil
        }
        let (start, overflow) = sel.location.addingReportingOverflow(sel.length)
        if overflow || start < 0 { return nil }
        var attr: NSAttributedString?
        for tryLen in [96, 48, 16, 4] {
            if let s = client.attributedSubstring(from: NSRange(location: start, length: tryLen)) {
                attr = s
                break
            }
        }
        guard let str = attr?.string, !str.isEmpty else { return nil }
        var bytes = Array(str.utf8)
        if bytes.count > 256 {
            var cut = 256
            while cut > 0 && (bytes[cut] & 0xC0) == 0x80 { cut -= 1 }
            bytes = Array(bytes.prefix(cut))
        }
        return String(decoding: bytes, as: UTF8.self)
    }

    func buildTraceContextDict(tr: OtohaContextTraceOut, hostRight: String?) -> [String: Any] {
        func readFixed<T>(_ tuple: T, len: Int) -> String {
            guard len > 0 else { return "" }
            return withUnsafeBytes(of: tuple) { raw in
                let clamped = min(len, raw.count)
                return String(decoding: raw.prefix(clamped), as: UTF8.self)
            }
        }
        let stateBefore = otoha_draft_state_name(tr.draft_state_before).map { String(cString: $0) } ?? "empty"
        let stateAfter = otoha_draft_state_name(tr.draft_state_after).map { String(cString: $0) } ?? "empty"
        let arbRule = otoha_arbitration_rule_name(tr.arbitration_rule).map { String(cString: $0) } ?? "none"
        var d: [String: Any] = [
            "has_host_surrounding": tr.has_host_param,
            "ring_history_before": readFixed(tr.ring_history_before, len: tr.ring_history_before_len),
            "ring_draft_before": readFixed(tr.ring_draft_before, len: tr.ring_draft_before_len),
            "ring_history_after": readFixed(tr.ring_history_after, len: tr.ring_history_after_len),
            "ring_draft_after": readFixed(tr.ring_draft_after, len: tr.ring_draft_after_len),
            "draft_state_before": stateBefore,
            "draft_state_after": stateAfter,
            "arbitration_rule": arbRule,
            "host_ever_echoed": tr.host_ever_echoed,
            "bs_streak": tr.bs_streak,
            "miss_streak": tr.miss_streak,
        ]
        if tr.has_host_param {
            d["host_surrounding_left"] = readFixed(tr.host_surrounding_raw, len: tr.host_surrounding_len)
        }
        if let hr = hostRight, !hr.isEmpty {
            d["host_surrounding_right"] = hr
        }
        return d
    }

    func sendTraceCommit(
        appId: String,
        commitKind: String,
        committedText: String,
        canonicalText: String?,
        candidateIndex: Int?,
        wasTop1: Bool,
        picked: ComposedCandidate?
    ) {
        guard isTraceAllowed(appId: appId), shared.ipc.isConnected else { return }
        var pieces: [[String: Any]] = []
        for piece in confirmedPieces {
            var p: [String: Any] = [
                "text": piece.text,
                "preedit": piece.preedit,
                "source": piece.source,
                "candidate_index": piece.candidateIndex,
            ]
            if let ct = piece.canonicalText, !ct.isEmpty { p["canonical_text"] = ct }
            pieces.append(p)
        }
        if let pk = picked {
            var p: [String: Any] = [
                "text": pk.text,
                "preedit": pk.preedit,
                "source": pk.source,
                "candidate_index": candidateIndex ?? 0,
            ]
            if let ct = pk.canonicalText, !ct.isEmpty { p["canonical_text"] = ct }
            pieces.append(p)
        }
        let sawAlt = (picked?.source == "otoha_alt") || confirmedPieces.contains { $0.source == "otoha_alt" }
        var ev: [String: Any] = [
            "session": wireId,
            "input_scheme": shared.config.inputScheme,
            "commit_kind": commitKind,
            "committed_text": committedText,
            "pieces": pieces,
            "was_top1": wasTop1,
            "keystrokes": keystrokes,
            "backspaces": backspaces,
            "tab_cycles": tabCycles,
            "tab_rescued": tabCycles > 0 && sawAlt,
        ]
        if !appId.isEmpty { ev["app"] = appId }
        if let ct = canonicalText, !ct.isEmpty { ev["canonical_text"] = ct }
        if let idx = candidateIndex { ev["candidate_index"] = idx }
        if !shared.ipc.sendOnly(["type": "trace_commit", "event": ev]) {
            shared.onDisconnect()
        }
    }

    func reportAbortTelemetry(appId: String) {
        sendTraceCommit(
            appId: appId,
            commitKind: "abort",
            committedText: "",
            canonicalText: nil,
            candidateIndex: nil,
            wasTop1: false,
            picked: nil
        )
        let blocked = isSensitiveInput() || shared.config.privacyMode
            || isExcludedApp(appId) || isStatsExcludedApp(appId)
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

    /// 对当前高亮候选执行原地遗忘（仅当候选带有自学习词条标记时生效，绝不误删系统词库词）。
    @discardableResult
    func forgetHighlightedCandidate(client: (any IMKTextInput)?) -> Bool {
        guard !readonlyNotice, highlightedIndex >= 0, highlightedIndex < candidates.count else {
            return false
        }
        let item = candidates[highlightedIndex]
        guard let pyKey = item.learnedPinyinKey, !pyKey.isEmpty,
              let word = item.learnedWord, !word.isEmpty
        else {
            return false
        }
        guard shared.ensureSynced(forcePoll: true) else {
            return false
        }
        let appId = clientBundleId(client)
        guard !isSensitiveInput(), !shared.config.privacyMode, !isExcludedApp(appId) else {
            return false
        }
        let msg: [String: Any] = [
            "type": "forget_learned_entry",
            "pinyin_key": pyKey,
            "word": word,
        ]
        let res: [String: Any]
        switch shared.ipc.roundtripResult(msg, timeoutMs: OtohaIPCClient.defaultSyncTimeoutMs()) {
        case .ok(let dict):
            res = dict
        case .timedOut:
            shared.onDisconnect()
            return false
        case .disconnected:
            shared.onDisconnect()
            return false
        }
        if (res["ok"] as? Bool) == true {
            cycleIndex = 0
            composeAndRender(client: client, isCycleOrHint: false)
            return true
        }
        return false
    }

    func showNotice(label: String, comment: String, client: (any IMKTextInput)?) {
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

    func renderPanel(client: (any IMKTextInput)?) {
        if raw.isEmpty {
            clearMarkedText(client: client)
            if shared.activeController === self || shared.activeController == nil {
                shared.panel.hide()
            }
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

        // 行内预编辑模式在宿主内展示带下划线的编码；非行内模式仅保留最小占位或已确认前缀以固定候选窗位置
        if let client = client {
            let markedStr: String
            let caretLoc: Int
            if inline {
                markedStr = confirmed + tail
                caretLoc = (confirmed as NSString).length
                    + OtohaText.utf16LengthForUtf8Prefix(tail, byteLimit: preeditMapped.cursorUtf8)
            } else {
                // 非行内模式写入零宽空格 U+200B 作为非空标记文本：既避免可见空格导致光标抖动，
                // 又能确保微信（Qt6）/ Electron / 终端等宿主维持活跃组合态，不漏出原始拼音字母。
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

    func queryAnchorRect(client: (any IMKTextInput)?) -> NSRect {
        guard let client = client else { return .zero }
        var lineRect = NSRect.zero
        _ = client.attributes(forCharacterIndex: 0, lineHeightRectangle: &lineRect)
        if lineRect == .zero {
            let sel = client.selectedRange()
            let idx = (sel.location == NSNotFound) ? 0 : sel.location
            _ = client.attributes(forCharacterIndex: idx, lineHeightRectangle: &lineRect)
        }
        return lineRect
    }

    func scheduleHintTimer(client: (any IMKTextInput)?) {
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
            self.composeAndRender(client: self.activeClient ?? self.client(), isCycleOrHint: true)
        }
    }

    func cancelHintTimer() {
        hintTimer?.invalidate()
        hintTimer = nil
        hintGeneration &+= 1
    }
}
