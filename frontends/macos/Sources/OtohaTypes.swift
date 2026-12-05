// Otoha macOS 原生前端共享数据结构、配置镜像、标点映射与文本辅助函数。
//
// 许可证：GPL-3.0-or-later

import Foundation

enum OtohaNotice {
    static let offlineLabel = "OtohaRuntime 离线"
    static let offlineComment = "按 Enter 直出英文"
    static let offlineType = "otoha_offline"
    static let busyLabel = "OtohaRuntime 响应繁忙"
    static let busyComment = "按 Enter 直出英文"
    static let busyType = "otoha_busy"
    static let noModelLabel = "Otoha 未安装模型包"
    static let noModelComment = "请在 Otoha Studio 导入模型包"
    static let noModelType = "otoha_no_model"

    static func isReadonlyType(_ source: String) -> Bool {
        source.withCString { ptr in
            otoha_is_readonly_notice_type(ptr, source.utf8.count)
        }
    }
}

/// 与 `otoha-runtime` 实时同步的配置镜像。
struct LiveConfig {
    var enabled: Bool = true
    var inputScheme: String = "full_pinyin"
    var schemeUsesSemicolon: Bool = false
    var sentenceCycleKey: String = "tab"
    var sentenceCycleHintDelayMs: Int = 400
    var punctAutoCommit: Bool = true
    var punctAutoCommitKeys: Set<String> = [",", ".", ";", ":", "!", "?", "\\", "^"]
    var smartNumberPunct: Bool = true
    var bracePunctMode: UInt8 = 0
    var commaPeriodPaging: Bool = false
    var selectCharBrackets: Bool = true
    var candidateNavMode: String = "horizontal"
    var candidatePageSize: Int = 7
    var inlinePreedit: Bool = false
    var candidateUnderline: Bool = true
    var toolsCalculator: Bool = true
    var toolsUnicode: Bool = true
    var statsEnabled: Bool = true
    var learningEnabled: Bool = true
    var contextDisambiguationEnabled: Bool = true
    var privacyMode: Bool = false
    var traceCaptureActive: Bool = false
    var autoAppModeEnabled: Bool = true
    var appModeOverrides: [String: String] = [:]
    var excludedApps: Set<String> = []
    /// 仅排除本地打字统计的应用集合（照常使用中文输入）。
    var statsExcludedApps: Set<String> = []

    mutating func apply(json: [String: Any]) {
        if let v = json["enabled"] as? Bool { enabled = v }
        if let v = json["input_scheme"] as? String, !v.isEmpty { inputScheme = v }
        if let v = json["scheme_uses_semicolon"] as? Bool { schemeUsesSemicolon = v }
        if let v = json["sentence_cycle_key"] as? String {
            sentenceCycleKey = OtohaText.normalizeCycleKey(v)
        }
        if let v = json["sentence_cycle_hint_delay_ms"] as? Int {
            sentenceCycleHintDelayMs = min(max(v, 0), 2000)
        }
        if let v = json["punct_auto_commit"] as? Bool { punctAutoCommit = v }
        if let arr = json["punct_auto_commit_keys"] as? [String] {
            punctAutoCommitKeys = Set(arr)
        }
        if let v = json["smart_number_punct"] as? Bool { smartNumberPunct = v }
        if let mode = json["brace_punct_mode"] as? String {
            switch mode {
            case "double_corner": bracePunctMode = UInt8(OTOHA_BRACE_PUNCT_DOUBLE_CORNER.rawValue)
            case "halfwidth": bracePunctMode = UInt8(OTOHA_BRACE_PUNCT_HALFWIDTH.rawValue)
            default: bracePunctMode = UInt8(OTOHA_BRACE_PUNCT_CORNER.rawValue)
            }
        }
        if let v = json["comma_period_paging"] as? Bool { commaPeriodPaging = v }
        if let v = json["select_char_brackets"] as? Bool { selectCharBrackets = v }
        if let v = json["candidate_nav_mode"] as? String {
            candidateNavMode = (v == "vertical") ? "vertical" : "horizontal"
        }
        if let v = json["candidate_page_size"] as? Int {
            candidatePageSize = min(max(v, 3), 9)
        }
        if let v = json["inline_preedit"] as? Bool { inlinePreedit = v }
        if let v = json["candidate_underline"] as? Bool { candidateUnderline = v }
        if let tools = json["tools_enabled"] as? [String: Any] {
            let calc = (tools["calculator"] as? Bool) ?? toolsCalculator
            let conv = (tools["converter"] as? Bool) ?? calc
            let sym = (tools["symbols"] as? Bool) ?? calc
            let dt = (tools["datetime"] as? Bool) ?? calc
            let lun = (tools["lunar"] as? Bool) ?? calc
            let rnd = (tools["random"] as? Bool) ?? calc
            toolsCalculator = calc || conv || sym || dt || lun || rnd
            if let v = tools["unicode"] as? Bool { toolsUnicode = v }
        }
        if let v = json["stats_enabled"] as? Bool { statsEnabled = v }
        if let v = json["learning_enabled"] as? Bool { learningEnabled = v }
        if let v = json["context_disambiguation_enabled"] as? Bool { contextDisambiguationEnabled = v }
        if let v = json["privacy_mode"] as? Bool { privacyMode = v }
        if let v = json["trace_capture_active"] as? Bool {
            traceCaptureActive = v && !privacyMode
        } else if privacyMode {
            traceCaptureActive = false
        }
        if let v = json["auto_app_mode_enabled"] as? Bool { autoAppModeEnabled = v }
        if let dict = json["app_mode_overrides"] as? [String: String] {
            var next: [String: String] = [:]
            for (k, v) in dict {
                let app = k.trimmingCharacters(in: .whitespacesAndNewlines)
                let mode = v.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                if !app.isEmpty && (mode == "zh" || mode == "en") {
                    next[app] = mode
                }
            }
            appModeOverrides = next
        }
        if let arr = json["excluded_apps"] as? [String] {
            excludedApps = Set(
                arr.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            )
        }
        if let arr = json["stats_excluded_apps"] as? [String] {
            statsExcludedApps = Set(
                arr.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            )
        }
    }

    func isAppExcluded(_ app: String) -> Bool {
        excludedApps.contains { OtohaText.appIdMatches($0, app) }
    }

    func isStatsExcluded(_ app: String) -> Bool {
        isAppExcluded(app) || statsExcludedApps.contains { OtohaText.appIdMatches($0, app) }
    }

    func lookupAppModeOverride(_ app: String) -> String? {
        if let exact = appModeOverrides[app] {
            return exact
        }
        for (rule, mode) in appModeOverrides where OtohaText.appIdMatches(rule, app) {
            return mode
        }
        return nil
    }
}

/// 后端组句返回的单条候选词。
struct ComposedCandidate {
    let text: String
    let canonicalText: String?
    let comment: String
    let preedit: String
    let source: String
    let start: Int
    let end: Int
    let underlineBytes: Int
    let learnedPinyinKey: String?
    let learnedWord: String?

    init(
        text: String,
        canonicalText: String? = nil,
        comment: String,
        preedit: String,
        source: String,
        start: Int,
        end: Int,
        underlineBytes: Int,
        learnedPinyinKey: String? = nil,
        learnedWord: String? = nil
    ) {
        self.text = text
        self.canonicalText = canonicalText
        self.comment = comment
        self.preedit = preedit
        self.source = source
        self.start = start
        self.end = end
        self.underlineBytes = underlineBytes
        self.learnedPinyinKey = learnedPinyinKey
        self.learnedWord = learnedWord
    }
}

/// 前缀选词后已锁定的分段记录，供退格回退、来源归类与本地习惯学习使用。
struct ConfirmedPiece {
    let text: String
    let canonicalText: String?
    let preedit: String
    let codeStart: Int
    let codeEnd: Int
    let source: String
    let candidateIndex: Int
}

/// 文本、标点、编码字符与方案名辅助函数。
enum OtohaText {
    static let autoCommitCandidateKeys: Set<String> = [",", ".", ";", ":", "!", "?", "\\", "^"]
    /// 切入应用后认定为强纠偏主动切换的时间窗口（5 秒）。
    static let earlyAppModeSwitchWindowSec: TimeInterval = 5.0
    /// 英文态下连续击键之间判定为新回合的静默间隔（1.5 秒）。
    static let enTurnIdleGapSec: TimeInterval = 1.5

    /// 记录刚上屏或透传的极短 ASCII 尾部（最多 16 字节，委托共享 Rust 核心 otoha-session）。
    static func recordRecentAsciiTail(_ tail: inout String, committedAscii: String) {
        var buf = [CChar](repeating: 0, count: 32)
        let initBytes = Array(tail.utf8.suffix(buf.count))
        for (i, b) in initBytes.enumerated() {
            buf[i] = CChar(bitPattern: b)
        }
        let outLen = committedAscii.withCString { cPtr in
            buf.withUnsafeMutableBufferPointer { dst in
                otoha_record_recent_ascii_tail(
                    dst.baseAddress,
                    initBytes.count,
                    dst.count,
                    cPtr,
                    committedAscii.utf8.count
                )
            }
        }
        if outLen == 0 {
            tail.removeAll()
        } else {
            tail = String(decoding: buf.prefix(outLen).map { UInt8(bitPattern: $0) }, as: UTF8.self)
        }
    }

    static func isProtocolColonPrefix(_ recentAsciiTail: String) -> Bool {
        recentAsciiTail.withCString { ptr in
            otoha_is_protocol_colon_prefix(ptr, recentAsciiTail.utf8.count)
        }
    }

    /// 跨平台应用标识归一化匹配（委托共享 Rust 核心 otoha-session）。
    static func appIdMatches(_ rule: String, _ app: String) -> Bool {
        rule.withCString { rPtr in
            app.withCString { aPtr in
                otoha_app_id_matches(rPtr, rule.utf8.count, aPtr, app.utf8.count)
            }
        }
    }

    static func normalizeCycleKey(_ raw: String) -> String {
        let ptr = raw.withCString { rPtr in
            otoha_normalize_cycle_key(rPtr, raw.utf8.count)
        }
        return ptr.map { String(cString: $0) } ?? "tab"
    }

    static func schemeDisplayName(_ id: String) -> String {
        let ptr = id.withCString { idPtr in
            otoha_scheme_display_name(idPtr, id.utf8.count)
        }
        return ptr.map { String(cString: $0) } ?? id
    }

    static func utf8Count(_ text: String) -> Int {
        text.withCString { ptr in
            otoha_utf8_count(ptr, text.utf8.count)
        }
    }

    static func isOtohaNeuralSource(_ src: String) -> Bool {
        src.withCString { ptr in
            otoha_is_neural_source(ptr, src.utf8.count)
        }
    }

    static func isCalcChar(_ ch: Character) -> Bool {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1 else { return false }
        return otoha_is_calc_char(Int32(bitPattern: scalar.value))
    }

    static func isEqSymbolPanel(_ raw: String) -> Bool {
        raw.withCString { ptr in
            otoha_is_eq_symbol_panel(ptr, raw.utf8.count)
        }
    }

    static func isHexChar(_ ch: Character) -> Bool {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1 else { return false }
        return otoha_is_hex_char(Int32(bitPattern: scalar.value))
    }

    static func hasAnyHanzi(_ text: String) -> Bool {
        text.withCString { ptr in
            otoha_has_any_hanzi(ptr, text.utf8.count)
        }
    }

    static func firstChar(_ text: String) -> String {
        guard !text.isEmpty else { return "" }
        var buf = [CChar](repeating: 0, count: 8)
        let n = text.withCString { ptr in
            buf.withUnsafeMutableBufferPointer { dst in
                otoha_utf8_first_char(ptr, text.utf8.count, dst.baseAddress, dst.count)
            }
        }
        return n > 0 ? String(decoding: buf.prefix(n).map { UInt8(bitPattern: $0) }, as: UTF8.self) : ""
    }

    static func lastChar(_ text: String) -> String {
        guard !text.isEmpty else { return "" }
        var buf = [CChar](repeating: 0, count: 8)
        let n = text.withCString { ptr in
            buf.withUnsafeMutableBufferPointer { dst in
                otoha_utf8_last_char(ptr, text.utf8.count, dst.baseAddress, dst.count)
            }
        }
        return n > 0 ? String(decoding: buf.prefix(n).map { UInt8(bitPattern: $0) }, as: UTF8.self) : ""
    }

    /// 按 UTF-8 字节前缀长度安全截断至合法字符边界，返回对应的 `NSRange` 长度（UTF-16 单元数）。
    static func utf16LengthForUtf8Prefix(_ text: String, byteLimit: Int) -> Int {
        guard byteLimit > 0 else { return 0 }
        return text.withCString { ptr in
            otoha_utf8_prefix_to_utf16_len(ptr, text.utf8.count, byteLimit)
        }
    }

    /// 计算预编辑尾段的展示文本与视觉光标 UTF-8 字节偏移（委托共享 Rust 核心 otoha-session）。
    static func computePreeditDisplayAndCursor(
        tail: String,
        displayTail: String,
        relCursorUtf8: Int
    ) -> (text: String, cursorUtf8: Int) {
        let cap = max(tail.utf8.count, displayTail.utf8.count) + 1
        var buf = [CChar](repeating: 0, count: cap)
        let res = tail.withCString { tPtr in
            displayTail.withCString { dPtr in
                buf.withUnsafeMutableBufferPointer { dst in
                    otoha_compute_preedit_display_and_cursor(
                        tPtr,
                        tail.utf8.count,
                        dPtr,
                        displayTail.utf8.count,
                        max(0, relCursorUtf8),
                        dst.baseAddress,
                        dst.count
                    )
                }
            }
        }
        let text = String(decoding: buf.prefix(res.display_len).map { UInt8(bitPattern: $0) }, as: UTF8.self)
        return (text, res.mapped_cursor)
    }

    /// 映射中文全角标点（委托共享 Rust 核心 otoha-session，中英文成对引号状态由调用方维护，支持 `{`/`}` 直角引号模式）。
    static func mapPunctuation(
        _ ch: Character,
        doubleQuoteOpen: inout Bool,
        singleQuoteOpen: inout Bool,
        bracePunctMode: UInt8 = 0
    ) -> String? {
        guard ch.isASCII, let ascii = ch.asciiValue else { return nil }
        var q = OtohaQuoteState(double_open: doubleQuoteOpen, single_open: singleQuoteOpen)
        var buf = [CChar](repeating: 0, count: 16)
        let n = buf.withUnsafeMutableBufferPointer { dst in
            otoha_map_cn_punctuation_ex(ascii, &q, bracePunctMode, dst.baseAddress, dst.count)
        }
        doubleQuoteOpen = q.double_open
        singleQuoteOpen = q.single_open
        guard n > 0 else { return nil }
        return String(decoding: buf.prefix(n).map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }
}
