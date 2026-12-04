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
    cache::{ComposeLruCache, fuzzy_config_mask},
    decode::predict_cached_path,
    ranker::apply_s2t_if_enabled,
};
use crate::{
    engine::{
        lexicon::Lexicon,
        neural::Model,
        pinyin::{ParsedSyllable, PinyinEngine},
        tools::ToolCandidate,
    },
    package::rules::LexiconRulesOverlay,
    protocol::{ComposeRequest, ComposedCandidate},
    storage::{config::RuntimeConfig, learning::LearningIndex},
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

/// 切分中英混排片段：要求同时包含至少 1 段合法中文拼音与至少 1 段英文直通词。
fn split_mixed_segments(
    raw: &str,
    base: usize,
    allow_auto_en: bool,
    pinyin: &PinyinEngine,
    lex: &Lexicon,
) -> Option<MixedPlan> {
    let bytes = raw.as_bytes();
    let n = bytes.len();
    if !(4..=96).contains(&n)
        || !bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b == b'\'')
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

    // 尝试完整切分或剥离末尾 1..=5 字节合法拼音未完尾段后再切分
    let mut split_points: Vec<usize> = vec![n];
    if allow_auto_en {
        for tail_len in 1..=n.min(5) {
            let sp = n - tail_len;
            if sp >= 4
                && raw.is_char_boundary(sp)
                && !pinyin
                    .collect_tail_syllable_ids("full_pinyin", &raw[sp..])
                    .is_empty()
            {
                split_points.push(sp);
            }
        }
    }

    for matched_len in split_points {
        if let Some(segs) =
            dp_split_mixed(&raw[..matched_len], base, allow_auto_en, pinyin, lex)
        {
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
    allow_auto_en: bool,
    pinyin: &PinyinEngine,
    lex: &Lexicon,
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
            // 1. 检查显式 `'english'` 或末尾 `'english`（至少 2 字母，且本身不是合法单段全拼或显式成对闭合）
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_lowercase() {
                j += 1;
            }
            let word = &raw[i + 1..j];
            let closed = j < n && bytes[j] == b'\'';
            let next_pos = if closed { j + 1 } else { j };
            if (2..=24).contains(&word.len())
                && (closed || (next_pos == n && cur_zh && pinyin.parse_paths("full_pinyin", word, 0, 1, lex).is_empty()))
            {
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

        // 2. 自动匹配内置高频英文词（禁止抢占合法全拼词，禁止与上一段英文直接粘连）
        let prev_is_en = matches!(cur_segs.last(), Some(MixedSeg::En { .. }));
        if allow_auto_en && !prev_is_en {
            let max_en_end = (i + 12).min(n);
            for end in (i + 3..=max_en_end).rev() {
                if bytes[i..end].contains(&b'\'') {
                    continue;
                }
                let word = &raw[i..end];
                if let Some(display) = lookup_builtin_english(word)
                    && pinyin.parse_paths("full_pinyin", word, 0, 1, lex).is_empty()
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

        // 3. 匹配合法中文全拼连续段（禁止与上一段中文直接拆分粘连）
        let prev_is_zh = matches!(cur_segs.last(), Some(MixedSeg::Zh(_)));
        if !prev_is_zh {
            let mut zh_limit = i;
            while zh_limit < n && bytes[zh_limit] != b'\'' {
                zh_limit += 1;
            }
            // 从 i 到 zh_limit 枚举合法全拼后缀切点（允许切到内置英文词起点或结尾/引号处）
            for end in (i + 1..=zh_limit).rev() {
                if end < zh_limit && !allow_auto_en {
                    continue;
                }
                if end < zh_limit && !has_english_at(raw, end) {
                    continue;
                }
                let chunk = &raw[i..end];
                let paths = pinyin.parse_paths("full_pinyin", chunk, base + i, 1, lex);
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
    is_double_pinyin: bool,
    private: bool,
    model: &mut Model,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    rules: &LexiconRulesOverlay,
    learning: Option<&crate::storage::learning::LearningIndex>,
    lru: &mut ComposeLruCache,
    user_head: &[ComposedCandidate],
    tool_cands: &[ToolCandidate],
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> bool {
    if is_double_pinyin {
        return false;
    }
    let Some(plan) = split_mixed_segments(&req.raw, req.seg_start, true, pinyin, lex) else {
        return false;
    };

    let no_cache = private || !cfg.enabled;
    let fuzzy_mask = fuzzy_config_mask(cfg);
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
                    preedit_parts.push(s.pinyin.clone());
                }
                let zh_text = decode_zh_segment(
                    syls,
                    max_model_len,
                    cfg,
                    no_cache,
                    fuzzy_mask,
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

#[allow(clippy::too_many_arguments)]
fn decode_zh_segment(
    syls: &[ParsedSyllable],
    max_model_len: usize,
    cfg: &RuntimeConfig,
    no_cache: bool,
    fuzzy_mask: u64,
    model: &mut Model,
    lex: &Lexicon,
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
    if syls.len() == 1 || !cfg.enabled || syls.len() > max_model_len {
        let mut s = String::new();
        for item in syls {
            let py = [item.pinyin.clone()];
            if let Some(ch) = lex
                .query_phrases(&[item.lex_id], 6)
                .into_iter()
                .find(|e| !rules.is_blocked(&py, e.text))
            {
                s.push_str(ch.text);
            }
        }
        return s;
    }
    if let Ok(hyps) = predict_cached_path(
        syls,
        None,
        Duration::from_millis(80),
        cfg,
        no_cache,
        fuzzy_mask,
        model,
        lex,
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
    let ids: Vec<u16> = syls.iter().map(|s| s.lex_id).collect();
    if (2..=4).contains(&ids.len())
        && let Some(p) = lex.query_phrases(&ids, 1).first()
    {
        return p.text.to_owned();
    }
    let mut fallback = String::new();
    for item in syls {
        if let Some(ch) = lex.query_phrases(&[item.lex_id], 1).first() {
            fallback.push_str(ch.text);
        }
    }
    fallback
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
}
