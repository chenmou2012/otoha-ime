//! 句中中英混输自动直通与神经分段解码编排。
//!
//! 仅在标准全拼切分未整串命中时触发，支持：
//! 1. 显式隔音引号包裹任意英文片段（如 `woyong'tokio'xie` -> `我用tokio写`）；
//! 2. 自动识别句中高频英文技术/日常词（如 `woyongrustxiedaima` -> `我用Rust写代码`），
//!    且强制要求自动识别的英文词本身不是合法全拼，绝不误抢正常纯中文输入或简拼。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ComposeOutcome,
    cache::ComposeLruCache,
    decode::predict_cached_path,
    ranker::apply_s2t_if_enabled,
};
use crate::{
    engine::{
        lexicon::LexiconQueryEngine,
        neural::Model,
        pinyin::{ParsedSyllable, PinyinEngine},
        tools::ToolCandidate,
    },
    package::rules::LexiconRulesOverlay,
    protocol::{ComposeRequest, ComposedCandidate},
    config::RuntimeConfig,
    learning::LearningIndex,
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// 句中自动直通的高频英文词表（小写键 -> 规范展示大小写）。
/// 自动匹配时会动态校验该键本身不是合法全拼串，避免误抢合法汉语拼音。
const BUILTIN_MIXED_ENGLISH: &[(&str, &str)] = &[
    ("android", "Android"),
    ("app", "App"),
    ("apple", "Apple"),
    ("arch", "Arch"),
    ("aur", "AUR"),
    ("bash", "bash"),
    ("bilibili", "Bilibili"),
    ("bluetooth", "Bluetooth"),
    ("bug", "bug"),
    ("build", "build"),
    ("cargo", "Cargo"),
    ("chatgpt", "ChatGPT"),
    ("clang", "Clang"),
    ("claude", "Claude"),
    ("cli", "CLI"),
    ("client", "client"),
    ("clippy", "Clippy"),
    ("cmake", "CMake"),
    ("code", "code"),
    ("cpp", "C++"),
    ("cpu", "CPU"),
    ("css", "CSS"),
    ("cuda", "CUDA"),
    ("debian", "Debian"),
    ("debug", "debug"),
    ("deepseek", "DeepSeek"),
    ("deploy", "deploy"),
    ("dns", "DNS"),
    ("docker", "Docker"),
    ("emoji", "emoji"),
    ("excel", "Excel"),
    ("fcitx", "Fcitx"),
    ("fedora", "Fedora"),
    ("file", "file"),
    ("font", "font"),
    ("gcc", "GCC"),
    ("gemini", "Gemini"),
    ("git", "git"),
    ("github", "GitHub"),
    ("gitlab", "GitLab"),
    ("gnome", "GNOME"),
    ("golang", "Golang"),
    ("google", "Google"),
    ("gpu", "GPU"),
    ("grpc", "gRPC"),
    ("gui", "GUI"),
    ("hdmi", "HDMI"),
    ("html", "HTML"),
    ("http", "HTTP"),
    ("https", "HTTPS"),
    ("hyprland", "Hyprland"),
    ("icon", "icon"),
    ("ide", "IDE"),
    ("ios", "iOS"),
    ("ipad", "iPad"),
    ("iphone", "iPhone"),
    ("java", "Java"),
    ("javascript", "JavaScript"),
    ("json", "JSON"),
    ("jwt", "JWT"),
    ("kde", "KDE"),
    ("kotlin", "Kotlin"),
    ("latex", "LaTeX"),
    ("linux", "Linux"),
    ("llm", "LLM"),
    ("llvm", "LLVM"),
    ("log", "log"),
    ("macbook", "MacBook"),
    ("macos", "macOS"),
    ("markdown", "Markdown"),
    ("microsoft", "Microsoft"),
    ("model", "model"),
    ("neovim", "Neovim"),
    ("nginx", "Nginx"),
    ("node", "Node"),
    ("nodejs", "Node.js"),
    ("npm", "npm"),
    ("nvidia", "NVIDIA"),
    ("oauth", "OAuth"),
    ("onnx", "ONNX"),
    ("openai", "OpenAI"),
    ("otoha", "Otoha"),
    ("pacman", "pacman"),
    ("pdf", "PDF"),
    ("plugin", "plugin"),
    ("pnpm", "pnpm"),
    ("ppt", "PPT"),
    ("prompt", "prompt"),
    ("python", "Python"),
    ("pytorch", "PyTorch"),
    ("ram", "RAM"),
    ("react", "React"),
    ("redis", "Redis"),
    ("rust", "Rust"),
    ("sdk", "SDK"),
    ("serde", "serde"),
    ("server", "server"),
    ("sql", "SQL"),
    ("sqlite", "SQLite"),
    ("ssd", "SSD"),
    ("ssh", "SSH"),
    ("ssl", "SSL"),
    ("steam", "Steam"),
    ("swift", "Swift"),
    ("systemd", "systemd"),
    ("tailwind", "Tailwind"),
    ("tauri", "Tauri"),
    ("test", "test"),
    ("theme", "theme"),
    ("tls", "TLS"),
    ("tmux", "tmux"),
    ("todo", "TODO"),
    ("token", "token"),
    ("tokio", "Tokio"),
    ("toml", "TOML"),
    ("typescript", "TypeScript"),
    ("ubuntu", "Ubuntu"),
    ("url", "URL"),
    ("usb", "USB"),
    ("vim", "Vim"),
    ("vite", "Vite"),
    ("vpn", "VPN"),
    ("vscode", "VSCode"),
    ("vue", "Vue"),
    ("wasm", "Wasm"),
    ("wayland", "Wayland"),
    ("wechat", "WeChat"),
    ("wifi", "Wi-Fi"),
    ("windows", "Windows"),
    ("word", "Word"),
    ("yaml", "YAML"),
    ("youtube", "YouTube"),
    ("zsh", "zsh"),
];

#[derive(Debug, Clone)]
enum MixedSeg {
    Zh(Vec<ParsedSyllable>),
    En {
        raw: String,
        display: String,
        start: usize,
    },
}

#[derive(Debug, Clone)]
struct MixedPlan {
    segs: Vec<MixedSeg>,
    /// 若末尾挂有未完拼音前缀，记录其起止位置，避免打字中途闪烁
    trailing_tail: String,
    matched_end: usize,
}

fn lookup_builtin_english(key: &str) -> Option<&'static str> {
    BUILTIN_MIXED_ENGLISH
        .binary_search_by_key(&key, |&(k, _)| k)
        .ok()
        .map(|i| BUILTIN_MIXED_ENGLISH[i].1)
}

/// 切分中英混排片段：要求同时包含至少 1 段合法中文拼音（支持全拼与双拼）与至少 1 段英文直通词。
/// 双拼下 `allow_auto_en` 强制为 `false`，仅由显式单引号 `'...'` 触发英文段，绝不误抢合法双拼编码。
fn split_mixed_segments(
    raw: &str,
    base: usize,
    scheme: &str,
    is_double_pinyin: bool,
    allow_auto_en: bool,
    pinyin: &PinyinEngine,
    lex: LexiconQueryEngine<'_>,
) -> Option<MixedPlan> {
    let bytes = raw.as_bytes();
    let n = bytes.len();
    if !(4..=96).contains(&n)
        || !bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b == b'\'' || (is_double_pinyin && b == b';'))
    {
        return None;
    }

    // 若不含显式引号且禁用自动英文匹配，直接早退
    let has_quote = bytes.contains(&b'\'');
    if !allow_auto_en && !has_quote {
        return None;
    }

    // 快速剪枝：若不含引号，先检查是否存在任意内置英文词子串，避免无意义的 DP 分配
    if !has_quote && !BUILTIN_MIXED_ENGLISH.iter().any(|&(k, _)| raw.contains(k)) {
        return None;
    }

    // 尝试完整切分或剥离末尾合法拼音未完尾段后再切分（双拼仅允许剥离 1 字节未完声母）
    let mut split_points: Vec<usize> = vec![n];
    let max_tail = if is_double_pinyin { 1 } else { 5 };
    if allow_auto_en || is_double_pinyin {
        for tail_len in 1..=n.min(max_tail) {
            let sp = n - tail_len;
            if sp >= 4
                && raw.is_char_boundary(sp)
                && !raw[sp..].contains('\'')
                && !pinyin
                    .collect_tail_syllable_ids(scheme, &raw[sp..])
                    .is_empty()
            {
                split_points.push(sp);
            }
        }
    }

    for matched_len in split_points {
        if let Some(segs) = dp_split_mixed(
            &raw[..matched_len],
            base,
            scheme,
            is_double_pinyin,
            allow_auto_en,
            pinyin,
            lex,
        ) {
            return Some(MixedPlan {
                segs,
                trailing_tail: raw[matched_len..].to_owned(),
                matched_end: base + matched_len,
            });
        }
    }
    None
}

type MixedDpState = (i32, bool, bool, Vec<MixedSeg>);

fn dp_split_mixed(
    raw: &str,
    base: usize,
    scheme: &str,
    is_double_pinyin: bool,
    allow_auto_en: bool,
    pinyin: &PinyinEngine,
    lex: LexiconQueryEngine<'_>,
) -> Option<Vec<MixedSeg>> {
    let bytes = raw.as_bytes();
    let n = bytes.len();
    // dp[i] = Some((cost, has_zh, has_en, segs))
    // 代价设计：尽量合并长中文段与长英文词，优先少段数；显式引号英文段优先级高于自动词表
    let mut dp: Vec<Option<MixedDpState>> = vec![None; n + 1];
    dp[0] = Some((0, false, false, Vec::new()));

    for i in 0..n {
        let Some((cur_cost, cur_zh, cur_en, cur_segs)) = dp[i].clone() else {
            continue;
        };

        // 跳过隔音符作为普通分隔
        if bytes[i] == b'\'' {
            // 1. 检查显式 `'english'` 或末尾未闭合 `'english`（至少 2 字母）
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_lowercase() {
                j += 1;
            }
            let word = &raw[i + 1..j];
            let closed = j < n && bytes[j] == b'\'';
            let next_pos = if closed { j + 1 } else { j };
            let allow_unclosed = next_pos == n
                && cur_zh
                && (is_double_pinyin
                    || pinyin
                        .parse_paths_with_query(scheme, word, 0, 1, lex)
                        .0
                        .is_empty());
            if (2..=24).contains(&word.len()) && (closed || allow_unclosed) {
                let display = lookup_builtin_english(word).unwrap_or(word).to_owned();
                let mut next_segs = cur_segs.clone();
                next_segs.push(MixedSeg::En {
                    raw: word.to_owned(),
                    display,
                    start: base + i,
                });
                let cand = (cur_cost + 8, cur_zh, true, next_segs);
                replace_if_better(&mut dp[next_pos], cand);
            }
            continue;
        }

        // 2. 自动匹配内置高频英文词（仅全拼启用，禁止抢占合法全拼词，禁止与上一段英文直接粘连）
        let prev_is_en = matches!(cur_segs.last(), Some(MixedSeg::En { .. }));
        if allow_auto_en && !prev_is_en {
            let max_en_end = (i + 12).min(n);
            for end in (i + 3..=max_en_end).rev() {
                if bytes[i..end].contains(&b'\'') {
                    continue;
                }
                let word = &raw[i..end];
                if let Some(display) = lookup_builtin_english(word)
                    && pinyin
                        .parse_paths_with_query(scheme, word, 0, 1, lex)
                        .0
                        .is_empty()
                {
                    let mut next_segs = cur_segs.clone();
                    next_segs.push(MixedSeg::En {
                        raw: word.to_owned(),
                        display: display.to_owned(),
                        start: base + i,
                    });
                    let cand = (cur_cost + 10, cur_zh, true, next_segs);
                    replace_if_better(&mut dp[end], cand);
                }
            }
        }

        // 3. 匹配合法中文连续段（全拼或当前双拼方案；禁止与上一段中文直接拆分粘连）
        let prev_is_zh = matches!(cur_segs.last(), Some(MixedSeg::Zh(_)));
        if !prev_is_zh {
            let mut zh_limit = i;
            while zh_limit < n && bytes[zh_limit] != b'\'' {
                zh_limit += 1;
            }
            // 从 i 到 zh_limit 枚举合法中文后缀切点（允许切到内置英文词起点或结尾/引号处）
            for end in (i + 1..=zh_limit).rev() {
                if end < zh_limit && !allow_auto_en {
                    continue;
                }
                if end < zh_limit && !has_english_at(raw, end) {
                    continue;
                }
                let chunk = &raw[i..end];
                let paths = pinyin
                    .parse_paths_with_query(scheme, chunk, base + i, 1, lex)
                    .0;
                if let Some(primary) = paths.into_iter().next()
                    && !primary.is_empty()
                {
                    let mut next_segs = cur_segs.clone();
                    let seg_cost = 12 + (primary.len() as i32);
                    next_segs.push(MixedSeg::Zh(primary));
                    let cand = (cur_cost + seg_cost, true, cur_en, next_segs);
                    replace_if_better(&mut dp[end], cand);
                }
            }
        }
    }

    let (_, has_zh, has_en, segs) = dp[n].take()?;
    if has_zh && has_en { Some(segs) } else { None }
}

fn has_english_at(raw: &str, pos: usize) -> bool {
    let rest = &raw[pos..];
    BUILTIN_MIXED_ENGLISH
        .iter()
        .any(|&(k, _)| rest.starts_with(k))
}

fn replace_if_better(slot: &mut Option<MixedDpState>, cand: MixedDpState) {
    let better = match slot {
        None => true,
        Some((old_cost, old_zh, old_en, old_segs)) => {
            let cand_both = cand.1 && cand.2;
            let old_both = *old_zh && *old_en;
            (cand_both && !old_both)
                || (cand_both == old_both
                    && (cand.0 < *old_cost
                        || (cand.0 == *old_cost && cand.3.len() < old_segs.len())))
        }
    };
    if better {
        *slot = Some(cand);
    }
}

/// 尝试执行句中中英混输编排；命中并产出候选时返回 `true`，否则不改动 `out` 返回 `false`。
#[allow(clippy::too_many_arguments)]
pub(super) fn try_compose_mixed_zh_en(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    scheme: &str,
    is_double_pinyin: bool,
    expand_double_pinyin: bool,
    private: bool,
    model: &mut Model,
    lex: LexiconQueryEngine<'_>,
    pinyin: &PinyinEngine,
    rules: &LexiconRulesOverlay,
    learning: Option<&LearningIndex>,
    lru: &mut ComposeLruCache,
    user_head: &[ComposedCandidate],
    tool_cands: &[ToolCandidate],
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> bool {
    let allow_auto_en = !is_double_pinyin;
    let Some(plan) = split_mixed_segments(
        &req.raw,
        req.seg_start,
        scheme,
        is_double_pinyin,
        allow_auto_en,
        pinyin,
        lex,
    ) else {
        return false;
    };

    let no_cache = private || cfg.privacy_mode || !cfg.enabled;
    let max_model_len = model.manifest.config.max_length;

    // 逐段解码中文并保留英文段原样与规范大小写
    let mut decoded_parts: Vec<(String, String, bool)> = Vec::with_capacity(plan.segs.len());
    let mut preedit_parts: Vec<String> = Vec::with_capacity(plan.segs.len() + 1);
    let mut last_cut = req.seg_start;

    for seg in &plan.segs {
        match seg {
            MixedSeg::En {
                raw,
                display,
                start,
            } => {
                last_cut = *start;
                preedit_parts.push(display.clone());
                decoded_parts.push((display.clone(), raw.clone(), true));
            }
            MixedSeg::Zh(syls) => {
                if let Some(last_s) = syls.last() {
                    last_cut = last_s.start;
                }
                for s in syls {
                    if is_double_pinyin && !expand_double_pinyin {
                        let rs = s.start.saturating_sub(req.seg_start);
                        let re = s.end.saturating_sub(req.seg_start);
                        if rs < re
                            && re <= req.raw.len()
                            && req.raw.is_char_boundary(rs)
                            && req.raw.is_char_boundary(re)
                        {
                            preedit_parts.push(req.raw[rs..re].to_owned());
                            continue;
                        }
                    }
                    preedit_parts.push(s.pinyin.clone());
                }
                let zh_text = decode_zh_segment(
                    syls,
                    max_model_len,
                    cfg,
                    private,
                    no_cache,
                    model,
                    lex,
                    rules,
                    learning,
                    lru,
                    received_at,
                    is_cancelled,
                    out,
                );
                if zh_text.is_empty() {
                    return false;
                }
                decoded_parts.push((zh_text.clone(), zh_text, false));
            }
        }
    }

    if !plan.trailing_tail.is_empty() {
        last_cut = plan.matched_end;
        preedit_parts.push(plan.trailing_tail.clone());
        out.is_partial = true;
    }

    let tight_canon = join_mixed(&decoded_parts, false, false);
    let spaced_canon = join_mixed(&decoded_parts, false, true);
    let tight_lower = join_mixed(&decoded_parts, true, false);
    let display_preedit = preedit_parts.join(" ");

    let mut seen: HashSet<String> = HashSet::new();
    for up in user_head {
        if seen.insert(up.text.clone()) {
            out.candidates.push(up.clone());
        }
    }

    let cand_end = plan.matched_end;
    let push_mixed = |cands: &mut Vec<ComposedCandidate>,
                      seen: &mut HashSet<String>,
                      text: String,
                      source: &str| {
        if !text.is_empty() && seen.insert(text.clone()) {
            let ul = if source == "otoha" { text.len() } else { 0 };
            cands.push(ComposedCandidate {
                text,
                comment: String::new(),
                preedit: display_preedit.clone(),
                start: req.seg_start,
                end: cand_end,
                source: source.into(),
                underline_bytes: ul,
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
        }
    };

    push_mixed(&mut out.candidates, &mut seen, tight_canon, "otoha");
    push_mixed(&mut out.candidates, &mut seen, spaced_canon, "otoha_alt");
    push_mixed(&mut out.candidates, &mut seen, tight_lower, "otoha_alt");

    for tc in tool_cands {
        if seen.insert(tc.text.clone()) {
            out.candidates.push(ComposedCandidate {
                text: tc.text.clone(),
                comment: tc.comment.clone(),
                preedit: tc.preedit.clone(),
                start: 0,
                end: req.raw.len(),
                source: "otoha_tool".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
        }
    }

    // 保留原串回退候选，确保用户随时可直接上屏原 ASCII
    let target_end = req.seg_start.saturating_add(req.raw.len());
    if seen.insert(req.raw.clone()) {
        out.candidates.push(ComposedCandidate {
            text: req.raw.clone(),
            comment: String::new(),
            preedit: req.raw.clone(),
            start: req.seg_start,
            end: target_end,
            source: "otoha_lex".into(),
            underline_bytes: 0,
            canonical_text: None,
            learned_pinyin_key: None,
            learned_word: None,
        });
    }

    out.display_preedit = Some(display_preedit);
    out.prev_syllable_cut = Some(last_cut.saturating_sub(req.seg_start));
    apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
    true
}

fn decode_zh_segment_single_chars(
    syls: &[ParsedSyllable],
    lex: LexiconQueryEngine<'_>,
    rules: &LexiconRulesOverlay,
) -> String {
    let mut out = String::new();
    for item in syls {
        let py = [item.pinyin.clone()];
        if let Some(ch) = lex
            .query_single_chars(item.lex_id, 6)
            .into_iter()
            .find(|e| !rules.is_blocked(&py, &e.text))
        {
            out.push_str(&ch.text);
        }
    }
    out
}

fn decode_zh_segment_lexicon_fallback(
    syls: &[ParsedSyllable],
    lex: LexiconQueryEngine<'_>,
    rules: &LexiconRulesOverlay,
) -> String {
    let ids: Vec<u16> = syls.iter().map(|s| s.lex_id).collect();
    let full_py: Vec<String> = syls.iter().map(|s| s.pinyin.clone()).collect();
    if ids.len() >= 2
        && let Some(p) = lex
            .query_words_by_ids(&ids, 6)
            .into_iter()
            .find(|e| !rules.is_blocked(&full_py, &e.text))
    {
        return p.text;
    }
    decode_zh_segment_single_chars(syls, lex, rules)
}

#[allow(clippy::too_many_arguments)]
fn decode_zh_segment(
    syls: &[ParsedSyllable],
    max_model_len: usize,
    cfg: &RuntimeConfig,
    private: bool,
    no_cache: bool,
    model: &mut Model,
    lex: LexiconQueryEngine<'_>,
    rules: &LexiconRulesOverlay,
    learning: Option<&LearningIndex>,
    lru: &mut ComposeLruCache,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> String {
    if syls.is_empty() {
        return String::new();
    }
    if syls.len() == 1 || !cfg.enabled || private || syls.len() > max_model_len {
        return decode_zh_segment_lexicon_fallback(syls, lex, rules);
    }
    if let Ok(hyps) = predict_cached_path(
        0,
        None,
        0,
        syls,
        None,
        Duration::from_millis(80),
        no_cache,
        model,
        learning,
        lru,
        received_at,
        is_cancelled,
        out,
    ) && let Some(top) = hyps.first()
        && !top.text.is_empty()
    {
        return top.text.clone();
    }
    // 神经超时或失败时降级查词库短词/单字
    decode_zh_segment_lexicon_fallback(syls, lex, rules)
}

fn join_mixed(parts: &[(String, String, bool)], use_lower: bool, with_spaces: bool) -> String {
    let mut out = String::new();
    for (idx, (canon, raw, is_en)) in parts.iter().enumerate() {
        let piece = if *is_en && use_lower { raw } else { canon };
        if idx > 0 && with_spaces {
            let prev_is_en = parts[idx - 1].2;
            if prev_is_en != *is_en {
                out.push(' ');
            }
        }
        out.push_str(piece);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::manifest::{LexiconBundleSpec, LexiconPolicy};
    use sha2::{Digest, Sha256};

    /// 构造一份最小合法 OLEX v1 二进制词库，包含 `wo`(1)、`xie`(2)、`yong`(3) 三个音节及单字/双字词条。
    fn build_minimal_olex_v1() -> Vec<u8> {
        const HEADER_SIZE: usize = 64;
        const DIR_ENTRY_SIZE: usize = 24;
        let mut pool = Vec::new();
        let mut add_str = |s: &str| -> (u32, u16) {
            let off = pool.len() as u32;
            pool.extend_from_slice(s.as_bytes());
            (off, s.len() as u16)
        };

        let s_wo = add_str("wo");
        let s_xie = add_str("xie");
        let s_yong = add_str("yong");
        let c_wo = add_str("我");
        let c_xie1 = add_str("写");
        let c_xie2 = add_str("谢");
        let c_yong = add_str("用");
        let p_woyong1 = add_str("我用");
        let p_woyong2 = add_str("握拥");

        let mut sec1 = vec![0u8; 8];
        for (off, len) in [s_wo, s_xie, s_yong] {
            sec1.extend_from_slice(&off.to_le_bytes());
            sec1.extend_from_slice(&(len as u32).to_le_bytes());
        }

        // 单字索引（0 号空，1=wo[0..1], 2=xie[1..3], 3=yong[3..4]）
        let mut sec2 = vec![0u8; 8];
        for (start, cnt) in [(0u32, 1u32), (1, 2), (3, 1)] {
            sec2.extend_from_slice(&start.to_le_bytes());
            sec2.extend_from_slice(&cnt.to_le_bytes());
        }

        let mut sec3 = Vec::new();
        for ((off, len), weight) in [(c_wo, 2000u32), (c_xie1, 1000), (c_xie2, 500), (c_yong, 1500)] {
            sec3.extend_from_slice(&off.to_le_bytes());
            sec3.extend_from_slice(&len.to_le_bytes());
            sec3.extend_from_slice(&0u16.to_le_bytes());
            sec3.extend_from_slice(&weight.to_le_bytes());
        }

        // 2 字词键：使用词库统一的 pack_phrase_key（wo=1, yong=3）
        let key_woyong: u64 = crate::engine::lexicon::pack_phrase_key(&[1, 3]).unwrap();
        let mut sec4 = Vec::new();
        for ((off, len), weight) in [(p_woyong1, 1200u32), (p_woyong2, 300)] {
            sec4.extend_from_slice(&key_woyong.to_le_bytes());
            sec4.extend_from_slice(&off.to_le_bytes());
            sec4.extend_from_slice(&len.to_le_bytes());
            sec4.extend_from_slice(&0u16.to_le_bytes());
            sec4.extend_from_slice(&weight.to_le_bytes());
        }

        let mut body = vec![0u8; 6 * DIR_ENTRY_SIZE];
        let mut push_sec = |data: &[u8]| -> (u64, u64) {
            let off = (HEADER_SIZE + body.len()) as u64;
            body.extend_from_slice(data);
            (off, data.len() as u64)
        };
        let (s1_off, s1_len) = push_sec(&sec1);
        let (s2_off, s2_len) = push_sec(&sec2);
        let (s3_off, s3_len) = push_sec(&sec3);
        let (s4_off, s4_len) = push_sec(&sec4);
        let (pool_off, pool_len) = push_sec(&pool);
        let (s8_off, s8_len) = push_sec(&[]);

        let entries: [(u32, u64, u64, u32); 6] = [
            (1, s1_off, s1_len, 4),
            (2, s2_off, s2_len, 4),
            (3, s3_off, s3_len, 4),
            (4, s4_off, s4_len, 2),
            (7, pool_off, pool_len, pool.len() as u32),
            (8, s8_off, s8_len, 0),
        ];
        for (i, (k, off, len, cnt)) in entries.into_iter().enumerate() {
            let b = i * DIR_ENTRY_SIZE;
            body[b..b + 4].copy_from_slice(&k.to_le_bytes());
            body[b + 4..b + 12].copy_from_slice(&off.to_le_bytes());
            body[b + 12..b + 20].copy_from_slice(&len.to_le_bytes());
            body[b + 20..b + 24].copy_from_slice(&cnt.to_le_bytes());
        }

        let digest = Sha256::digest(&body);
        let mut raw = Vec::with_capacity(HEADER_SIZE + body.len());
        raw.extend_from_slice(b"OLEX");
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&3u32.to_le_bytes());
        raw.extend_from_slice(&6u32.to_le_bytes());
        raw.extend_from_slice(&[0u8; 12]);
        raw.extend_from_slice(digest.as_slice());
        raw.extend_from_slice(&body);
        raw
    }

    #[test]
    fn builtin_mixed_english_table_is_strictly_sorted() {
        for w in BUILTIN_MIXED_ENGLISH.windows(2) {
            assert!(
                w[0].0 < w[1].0,
                "内置混输英文词表必须严格按字典序递增以支持二分查找：{} >= {}",
                w[0].0,
                w[1].0
            );
        }
        assert_eq!(lookup_builtin_english("rust"), Some("Rust"));
        assert_eq!(lookup_builtin_english("docker"), Some("Docker"));
        assert_eq!(lookup_builtin_english("otoha"), Some("Otoha"));
    }

    #[test]
    fn decode_zh_segment_fallback_resolves_single_char_and_respects_blocked_rules() {
        let raw = build_minimal_olex_v1();
        let tmp = std::env::temp_dir().join(format!("otoha-mixed-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let olex_path = tmp.join("mixed-test.olex");
        std::fs::write(&olex_path, &raw).unwrap();
        let lex = crate::engine::lexicon::Lexicon::open(&olex_path).expect("加载测试词库失败");
        let lq = LexiconQueryEngine::from_lexicon(&lex);

        let xie_id = lex.syllable_id("xie").unwrap();
        let wo_id = lex.syllable_id("wo").unwrap();
        let yong_id = lex.syllable_id("yong").unwrap();

        let one_syl = [ParsedSyllable {
            pinyin: "xie".into(),
            lex_id: xie_id,
            start: 0,
            end: 3,
        }];
        let empty_rules = LexiconRulesOverlay::default();
        // 单音节必须经 single_chars 命中而非返回空串
        assert_eq!(
            decode_zh_segment_lexicon_fallback(&one_syl, lq, &empty_rules),
            "写"
        );

        let rules_json = r#"{
            "rules_version": 1,
            "blocked_phrases": [
                { "pinyin": "xie", "text": "写" },
                { "pinyin": "wo yong", "text": "我用" }
            ]
        }"#
        .as_bytes();
        let rules_path = tmp.join("lexicon_rules.json");
        std::fs::write(&rules_path, rules_json).unwrap();
        let rules_sha = format!("{:x}", Sha256::digest(rules_json));
        let spec = LexiconBundleSpec {
            path: "mixed-test.olex".into(),
            sha256: "0".repeat(64),
            size_bytes: raw.len() as u64,
            olex_version: 1,
            required_sections: Vec::new(),
            syllable_normalization: "otoha_pinyin_v1".into(),
            license: "GPL-3.0-or-later".into(),
            source: "test".into(),
            rules_path: Some("lexicon_rules.json".into()),
            rules_sha256: Some(rules_sha),
            policy: LexiconPolicy::default(),
        };
        let blocked_rules = LexiconRulesOverlay::load_and_verify(&tmp, &spec).unwrap();
        assert_eq!(
            decode_zh_segment_lexicon_fallback(&one_syl, lq, &blocked_rules),
            "谢"
        );

        let two_syls = [
            ParsedSyllable {
                pinyin: "wo".into(),
                lex_id: wo_id,
                start: 0,
                end: 2,
            },
            ParsedSyllable {
                pinyin: "yong".into(),
                lex_id: yong_id,
                start: 2,
                end: 6,
            },
        ];
        assert_eq!(
            decode_zh_segment_lexicon_fallback(&two_syls, lq, &empty_rules),
            "我用"
        );
        assert_eq!(
            decode_zh_segment_lexicon_fallback(&two_syls, lq, &blocked_rules),
            "握拥"
        );

        // 双拼显式单引号混输测试：小鹤 `woys'rust'xp` -> 中文 `wo yong` + 英文 `Rust` + 尾音节 `xie`
        let pinyin = PinyinEngine::build(
            &lex,
            crate::engine::pinyin::builtin_double_pinyin_defs().remove(0),
        );
        let plan_closed = split_mixed_segments("woys'rust'xp", 0, "flypy", true, false, &pinyin, lq)
            .expect("小鹤显式引号混输应命中");
        assert_eq!(plan_closed.segs.len(), 3);
        assert!(matches!(&plan_closed.segs[0], MixedSeg::Zh(v) if v.len() == 2));
        assert!(matches!(&plan_closed.segs[1], MixedSeg::En { display, .. } if display == "Rust"));
        assert!(matches!(&plan_closed.segs[2], MixedSeg::Zh(v) if v.len() == 1));
        assert!(plan_closed.trailing_tail.is_empty());

        // 双拼末尾未闭合引号 `'tokio` 实时预览 + 闭合后跟单声母尾键 `x`
        let plan_open = split_mixed_segments("woys'tokio", 0, "flypy", true, false, &pinyin, lq)
            .expect("小鹤未闭合引号应命中");
        assert!(matches!(&plan_open.segs[1], MixedSeg::En { raw, .. } if raw == "tokio"));
        let plan_tail = split_mixed_segments("woys'rust'x", 0, "flypy", true, false, &pinyin, lq)
            .expect("小鹤引号后单声母尾段应命中");
        assert_eq!(plan_tail.trailing_tail, "x");

        // 双拼无引号纯编码绝不触发自动英文抢占（零误触回退）
        assert!(split_mixed_segments("woysrustxp", 0, "flypy", true, false, &pinyin, lq).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
