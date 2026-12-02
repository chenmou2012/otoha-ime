// Otoha macOS 原生前端共享数据结构、配置镜像、标点映射与文本辅助函数。
//
// 许可证：GPL-3.0-or-later

import Foundation

enum OtohaNotice {
    static let offlineLabel = "OtohaRuntime 离线"
    static let offlineComment = "按 Enter 直出英文"
    static let offlineType = "otoha_offline"
    static let noModelLabel = "Otoha 未安装模型包"
    static let noModelComment = "请在 Otoha Studio 导入模型包"
    static let noModelType = "otoha_no_model"

    static func isReadonlyType(_ source: String) -> Bool {
        source == offlineType || source == noModelType || source == "otoha_notice"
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
    var commaPeriodPaging: Bool = false
    var selectCharBrackets: Bool = true
    var candidateNavMode: String = "horizontal"
    var candidatePageSize: Int = 7
    var inlinePreedit: Bool = false
    var candidateUnderline: Bool = true
    var toolsCalculator: Bool = true
    var toolsUnicode: Bool = true
    var statsEnabled: Bool = true
    var excludedApps: Set<String> = []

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
            if let v = tools["calculator"] as? Bool { toolsCalculator = v }
            if let v = tools["unicode"] as? Bool { toolsUnicode = v }
        }
        if let v = json["stats_enabled"] as? Bool { statsEnabled = v }
        if let arr = json["excluded_apps"] as? [String] {
            excludedApps = Set(arr)
        }
    }
}

/// 后端组句返回的单条候选词。
struct ComposedCandidate {
    let text: String
    let comment: String
    let preedit: String
    let source: String
    let start: Int
    let end: Int
    let underlineBytes: Int
}

/// 前缀选词后已锁定的分段记录，供退格回退与来源归类使用。
struct ConfirmedPiece {
    let text: String
    let codeStart: Int
    let codeEnd: Int
    let source: String
    let candidateIndex: Int
}

/// 文本、标点、编码字符与方案名辅助函数。
enum OtohaText {
    static let autoCommitCandidateKeys: Set<String> = [",", ".", ";", ":", "!", "?", "\\", "^"]

    static func normalizeCycleKey(_ raw: String) -> String {
        switch raw.lowercased() {
        case "grave": return "grave"
        case "off": return "off"
        default: return "tab"
        }
    }

    static func schemeDisplayName(_ id: String) -> String {
        switch id {
        case "flypy": return "小鹤双拼"
        case "zrm": return "自然码双拼"
        case "mspy": return "微软双拼"
        case "sogou": return "搜狗双拼"
        case "abc": return "智能 ABC"
        case "ziguang": return "紫光双拼"
        case "jiajia": return "拼音加加"
        case "custom": return "自定义双拼"
        default: return "全拼"
        }
    }

    static func isOtohaNeuralSource(_ src: String) -> Bool {
        src == "otoha" || src == "otoha_alt" || src == "otoha_partial" || src == "otoha_word"
    }

    static func isCalcChar(_ ch: Character) -> Bool {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1 else { return false }
        let v = scalar.value
        if v >= 0x30 && v <= 0x39 { return true }
        return "+-*/().%^ ".unicodeScalars.contains(scalar)
    }

    static func isHexChar(_ ch: Character) -> Bool {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1 else { return false }
        let v = scalar.value
        return (v >= 0x30 && v <= 0x39)
            || (v >= 0x41 && v <= 0x46)
            || (v >= 0x61 && v <= 0x66)
    }

    static func hasAnyHanzi(_ text: String) -> Bool {
        for scalar in text.unicodeScalars {
            let v = scalar.value
            if (v >= 0x4E00 && v <= 0x9FFF)
                || (v >= 0x3400 && v <= 0x4DBF)
                || (v >= 0x20000 && v <= 0x2EBEF)
                || (v >= 0xF900 && v <= 0xFAFF)
            {
                return true
            }
        }
        return false
    }

    static func firstChar(_ text: String) -> String {
        guard let first = text.first else { return "" }
        return String(first)
    }

    static func lastChar(_ text: String) -> String {
        guard let last = text.last else { return "" }
        return String(last)
    }

    /// 按 UTF-8 字节前缀长度安全截断至合法字符边界，返回对应的 `NSRange` 长度（UTF-16 单元数）。
    static func utf16LengthForUtf8Prefix(_ text: String, byteLimit: Int) -> Int {
        guard byteLimit > 0 else { return 0 }
        let utf8 = text.utf8
        if byteLimit >= utf8.count {
            return (text as NSString).length
        }
        var consumed = 0
        var endIndex = text.startIndex
        for idx in text.indices {
            let nextIdx = text.index(after: idx)
            let charBytes = text[idx..<nextIdx].utf8.count
            if consumed + charBytes > byteLimit {
                break
            }
            consumed += charBytes
            endIndex = nextIdx
        }
        return (String(text[..<endIndex]) as NSString).length
    }

    /// 映射中文全角标点（中英文成对引号状态由调用方维护）。
    static func mapPunctuation(
        _ ch: Character,
        doubleQuoteOpen: inout Bool,
        singleQuoteOpen: inout Bool
    ) -> String? {
        switch ch {
        case ",": return "，"
        case ".": return "。"
        case "?": return "？"
        case "!": return "！"
        case ":": return "："
        case ";": return "；"
        case "(": return "（"
        case ")": return "）"
        case "[": return "【"
        case "]": return "】"
        case "<": return "《"
        case ">": return "》"
        case "\\": return "、"
        case "^": return "……"
        case "_": return "——"
        case "$": return "￥"
        case "`": return "·"
        case "\"":
            doubleQuoteOpen.toggle()
            return doubleQuoteOpen ? "“" : "”"
        case "'":
            singleQuoteOpen.toggle()
            return singleQuoteOpen ? "‘" : "’"
        default:
            return nil
        }
    }
}
