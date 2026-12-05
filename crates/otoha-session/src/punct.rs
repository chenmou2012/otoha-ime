//! 中文全角标点映射、成对引号状态机与 URL/主机协议冒号前缀识别。
//!
//! 许可证：GPL-3.0-or-later

/// 成对中文引号开闭状态（与 C 头文件 `OtohaQuoteState` 保持严格 ABI 一致）。
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OtohaQuoteState {
    pub double_open: bool,
    pub single_open: bool,
}

impl OtohaQuoteState {
    pub fn reset(&mut self) {
        self.double_open = false;
        self.single_open = false;
    }
}

/// 中文标点态下 `{` / `}`（`Shift+[` / `Shift+]`）的映射模式（与 C 头文件 `OTOHA_BRACE_PUNCT_*` 一致）。
#[repr(u8)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum OtohaBracePunctMode {
    /// 单直角引号「」
    #[default]
    Corner = 0,
    /// 双直角引号『』
    DoubleCorner = 1,
    /// 始终保持半角花括号 {}
    Halfwidth = 2,
}

impl OtohaBracePunctMode {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::DoubleCorner,
            2 => Self::Halfwidth,
            _ => Self::Corner,
        }
    }
}

/// 将 ASCII 标点字符映射为对应中文全角标点；双引号/单引号按 `quotes` 状态交替开闭，`{`/`}` 按 `brace_mode` 映射。
pub fn map_cn_punctuation_with_brace_mode(
    ascii_ch: u8,
    quotes: Option<&mut OtohaQuoteState>,
    brace_mode: OtohaBracePunctMode,
) -> Option<&'static str> {
    match ascii_ch {
        b',' => Some("，"),
        b'.' => Some("。"),
        b'?' => Some("？"),
        b'!' => Some("！"),
        b':' => Some("："),
        b';' => Some("；"),
        b'(' => Some("（"),
        b')' => Some("）"),
        b'[' => Some("【"),
        b']' => Some("】"),
        b'{' => match brace_mode {
            OtohaBracePunctMode::Corner => Some("「"),
            OtohaBracePunctMode::DoubleCorner => Some("『"),
            OtohaBracePunctMode::Halfwidth => None,
        },
        b'}' => match brace_mode {
            OtohaBracePunctMode::Corner => Some("」"),
            OtohaBracePunctMode::DoubleCorner => Some("』"),
            OtohaBracePunctMode::Halfwidth => None,
        },
        b'<' => Some("《"),
        b'>' => Some("》"),
        b'\\' => Some("、"),
        b'^' => Some("……"),
        b'_' => Some("——"),
        b'$' => Some("￥"),
        b'`' => Some("·"),
        b'"' => {
            let open = match quotes {
                Some(q) => {
                    q.double_open = !q.double_open;
                    q.double_open
                }
                None => true,
            };
            Some(if open { "“" } else { "”" })
        }
        b'\'' => {
            let open = match quotes {
                Some(q) => {
                    q.single_open = !q.single_open;
                    q.single_open
                }
                None => true,
            };
            Some(if open { "‘" } else { "’" })
        }
        _ => None,
    }
}

/// 将 ASCII 标点字符映射为对应中文全角标点（默认 `{`/`}` 映射为单直角引号 `「`/`」`）。
pub fn map_cn_punctuation(ascii_ch: u8, quotes: Option<&mut OtohaQuoteState>) -> Option<&'static str> {
    map_cn_punctuation_with_brace_mode(ascii_ch, quotes, OtohaBracePunctMode::Corner)
}

/// 判断 ASCII 标点键是否属于可配置的一键顶屏标点集合（`, . ; : ! ? \ ^`）。
pub fn is_auto_commit_punct_key(ascii_ch: u8) -> bool {
    matches!(ascii_ch, b',' | b'.' | b';' | b':' | b'!' | b'?' | b'\\' | b'^')
}

/// 更新刚上屏或透传的极短 ASCII 尾部（最多保留 16 字节，用于识别协议冒号前缀）。
pub fn record_recent_ascii_tail(tail: &mut Vec<u8>, committed_ascii: &[u8]) {
    if committed_ascii.is_empty() {
        tail.clear();
        return;
    }
    for &ch in committed_ascii {
        if ch >= 0x80 {
            tail.clear();
            return;
        }
        if ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-' {
            tail.push(ch.to_ascii_lowercase());
        } else {
            tail.clear();
        }
    }
    if tail.len() > 16 {
        let drop_n = tail.len() - 16;
        tail.drain(0..drop_n);
    }
}

/// 判断最近 ASCII 尾部是否命中常见 URL/主机协议前缀（命中时后续 `:` 保持半角冒号）。
pub fn is_protocol_colon_prefix(recent_ascii_tail: &[u8]) -> bool {
    matches!(
        recent_ascii_tail,
        b"http"
            | b"https"
            | b"ftp"
            | b"ftps"
            | b"ssh"
            | b"file"
            | b"ws"
            | b"wss"
            | b"mailto"
            | b"magnet"
            | b"data"
            | b"localhost"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_pairing_alternates_and_resets() {
        let mut q = OtohaQuoteState::default();
        assert_eq!(map_cn_punctuation(b'"', Some(&mut q)), Some("“"));
        assert_eq!(map_cn_punctuation(b'"', Some(&mut q)), Some("”"));
        assert_eq!(map_cn_punctuation(b'\'', Some(&mut q)), Some("‘"));
        assert_eq!(map_cn_punctuation(b'\'', Some(&mut q)), Some("’"));
        assert_eq!(map_cn_punctuation(b'"', Some(&mut q)), Some("“"));
        assert_eq!(map_cn_punctuation(b'\'', Some(&mut q)), Some("‘"));
        q.reset();
        assert_eq!(map_cn_punctuation(b'"', Some(&mut q)), Some("“"));
        assert_eq!(map_cn_punctuation(b'\'', Some(&mut q)), Some("‘"));
        // 未传入状态时默认返回左引号
        assert_eq!(map_cn_punctuation(b'"', None), Some("“"));
        assert_eq!(map_cn_punctuation(b'\'', None), Some("‘"));
        assert_eq!(map_cn_punctuation(b'a', Some(&mut q)), None);
    }

    #[test]
    fn recent_ascii_tail_recognizes_protocol_schemes_and_resets_on_non_ascii() {
        let mut tail = Vec::new();
        record_recent_ascii_tail(&mut tail, b"HTTPS");
        assert!(is_protocol_colon_prefix(&tail));
        record_recent_ascii_tail(&mut tail, &[0x80]);
        assert!(tail.is_empty());
        record_recent_ascii_tail(&mut tail, b"http");
        record_recent_ascii_tail(&mut tail, "中文".as_bytes());
        assert!(tail.is_empty());
        assert!(!is_protocol_colon_prefix(&tail));

        record_recent_ascii_tail(&mut tail, b"prefix localhost");
        assert!(is_protocol_colon_prefix(&tail));
        // 恰好 16 字节应完整保留，超过 16 字节截断头部
        tail.clear();
        record_recent_ascii_tail(&mut tail, b"0123456789abcdef");
        assert_eq!(tail.len(), 16);
        assert_eq!(&tail, b"0123456789abcdef");
        record_recent_ascii_tail(&mut tail, b"0123456789abcdefghij");
        assert_eq!(tail.len(), 16);
        assert_eq!(&tail, b"456789abcdefghij");
    }

    #[test]
    fn auto_commit_punct_keys_match_contract() {
        for &k in b",.;:!?\\^" {
            assert!(is_auto_commit_punct_key(k));
        }
        assert!(!is_auto_commit_punct_key(b'"'));
        assert!(!is_auto_commit_punct_key(b'('));
    }

    #[test]
    fn brace_punct_modes_map_corner_double_corner_and_halfwidth() {
        assert_eq!(map_cn_punctuation(b'{', None), Some("「"));
        assert_eq!(map_cn_punctuation(b'}', None), Some("」"));
        assert_eq!(
            map_cn_punctuation_with_brace_mode(b'{', None, OtohaBracePunctMode::DoubleCorner),
            Some("『")
        );
        assert_eq!(
            map_cn_punctuation_with_brace_mode(b'}', None, OtohaBracePunctMode::DoubleCorner),
            Some("』")
        );
        assert_eq!(
            map_cn_punctuation_with_brace_mode(b'{', None, OtohaBracePunctMode::Halfwidth),
            None
        );
        assert_eq!(
            map_cn_punctuation_with_brace_mode(b'}', None, OtohaBracePunctMode::Halfwidth),
            None
        );
    }
}
