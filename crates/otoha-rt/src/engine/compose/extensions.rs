//! 实时组句引擎的 OLP v1.0 词库栈与 ORP v1.0 规则栈桥接层。
//!
//! 当未启用任何 OLP / ORP 扩展包时，全部入口零分配立即短路。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    engine::{
        lexicon::{LexiconQueryEngine, stack::LexiconStack},
        rules::{
            OrpCandidateFlags, OrpCandidateSnapshot, OrpDecodeBiasPlan, OrpRuleStack,
            OrpRuntimeEnv,
        },
    },
    package::olp::OlpRole,
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    config::RuntimeConfig,
};
use chrono::Local;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// 根据应用标识推断粗粒度应用分类，供 ORP `app_categories` 声明式过滤使用。
pub fn classify_app_category(app: &str) -> &'static str {
    let lower = app.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return "other";
    }
    if lower.contains("qq")
        || lower.contains("wechat")
        || lower.contains("weixin")
        || lower.contains("telegram")
        || lower.contains("discord")
        || lower.contains("slack")
        || lower.contains("feishu")
        || lower.contains("lark")
        || lower.contains("dingtalk")
        || lower.contains("element")
    {
        return "chat";
    }
    if lower.contains("code")
        || lower.contains("idea")
        || lower.contains("nvim")
        || lower.contains("vim")
        || lower.contains("emacs")
        || lower.contains("terminal")
        || lower.contains("alacritty")
        || lower.contains("kitty")
        || lower.contains("wezterm")
        || lower.contains("konsole")
        || lower.contains("iterm")
        || lower.contains("zed")
    {
        return "code";
    }
    if lower.contains("chrome")
        || lower.contains("firefox")
        || lower.contains("edge")
        || lower.contains("safari")
        || lower.contains("brave")
        || lower.contains("zen")
    {
        return "browser";
    }
    if lower.contains("obsidian")
        || lower.contains("siyuan")
        || lower.contains("notion")
        || lower.contains("word")
        || lower.contains("wps")
        || lower.contains("libreoffice")
        || lower.contains("typora")
        || lower.contains("kate")
    {
        return "document";
    }
    "other"
}

/// 构造传给 `OrpRuleStack` 的当前按键环境快照（隐私模式下彻底剥离应用名与前文）。
pub fn build_orp_runtime_env(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    scheme: &str,
    private: bool,
) -> OrpRuntimeEnv {
    let now = Local::now();
    let strict_private = private || cfg.privacy_mode;
    let focused_app = if strict_private {
        String::new()
    } else {
        req.app.clone().unwrap_or_default()
    };
    let app_category = classify_app_category(&focused_app).to_owned();
    let allow_surrounding = !strict_private && cfg.context_disambiguation_active();
    let surrounding_before = if allow_surrounding {
        req.context_before_cursor.clone().unwrap_or_default()
    } else {
        String::new()
    };
    OrpRuntimeEnv {
        focused_app,
        app_category,
        surrounding_before,
        allow_surrounding_globally: allow_surrounding,
        timestamp_ms: now.timestamp_millis(),
        local_date: now.format("%Y-%m-%d").to_string(),
        local_time: now.format("%H:%M:%S").to_string(),
        mode: if cfg.traditional_chinese {
            "zh_hant".to_owned()
        } else {
            "zh_hans".to_owned()
        },
        scheme: scheme.to_owned(),
    }
}

/// 将 `OrpDecodeBiasPlan` 的逐字偏置与临时屏蔽字应用到神经整句候选分值并重新稳定排序。
pub fn apply_orp_decode_bias_to_hypotheses(hyps: &mut Vec<Hypothesis>, plan: &OrpDecodeBiasPlan) {
    if plan.is_empty() || hyps.is_empty() {
        return;
    }
    if !plan.ban_chars.is_empty() {
        let filtered: Vec<Hypothesis> = hyps
            .iter()
            .filter(|h| {
                !h.text.chars().enumerate().any(|(idx, ch)| {
                    let mut buf = [0u8; 4];
                    let ch_str = ch.encode_utf8(&mut buf);
                    plan.ban_chars
                        .iter()
                        .any(|(pos, banned)| banned == ch_str && pos.is_none_or(|p| p == idx))
                })
            })
            .cloned()
            .collect();
        if !filtered.is_empty() {
            *hyps = filtered;
        }
    }
    if !plan.token_biases.is_empty() {
        for h in hyps.iter_mut() {
            let mut delta = 0.0f32;
            for (idx, ch) in h.text.chars().enumerate() {
                let mut buf = [0u8; 4];
                let ch_str = ch.encode_utf8(&mut buf);
                if let Some(&b) = plan.token_biases.get(&(idx, ch_str.to_owned())) {
                    delta += b;
                }
            }
            h.score += delta;
        }
        hyps.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
}

/// 将已挂载的 OLP 扩展词库层词条合并进候选列表（高优词库词条排在神经首选后或置顶，同时支持 5–32 字长词）。
#[allow(clippy::too_many_arguments)]
pub fn overlay_olp_lexicon_candidates(
    candidates: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    syls: &[&str],
    preedit: &str,
    seg_start: usize,
    target_end: usize,
    stack: &LexiconStack,
) {
    if syls.is_empty() {
        return;
    }
    let hits = stack.query_words(syls, 8);
    let mut pinned = Vec::new();
    let mut normal = Vec::new();
    for h in hits {
        if h.source_role == OlpRole::Base && syls.len() < 5 {
            continue;
        }
        if !seen.insert(h.text.clone()) {
            continue;
        }
        let item = ComposedCandidate {
            text: h.text,
            comment: String::new(),
            preedit: preedit.to_owned(),
            start: seg_start,
            end: target_end,
            source: "otoha_lex".into(),
            underline_bytes: 0,
            canonical_text: None,
            learned_pinyin_key: None,
            learned_word: None,
        };
        if h.pin_top_hint {
            pinned.push(item);
        } else {
            normal.push(item);
        }
    }
    if pinned.is_empty() && normal.is_empty() {
        return;
    }
    // 置顶提示词插在用户自定义短语之后、神经首选之前；其余领域扩展词插在神经首选之后第 2 位起
    let user_prefix_len = candidates
        .iter()
        .take_while(|c| c.source == "otoha_user")
        .count();
    let pinned_len = pinned.len();
    if pinned_len > 0 {
        candidates.splice(user_prefix_len..user_prefix_len, pinned);
    }
    if !normal.is_empty() {
        let insert_at = (user_prefix_len + pinned_len + 1).min(candidates.len());
        candidates.splice(insert_at..insert_at, normal);
    }
}

/// 当启用 Emoji 联想时，经由统一词库查询引擎（优先活跃 OLP 栈）为首候选叠加 Emoji 候选。
///
/// 注：经典词条融合（含置顶与长词）与简繁转换均已由 `LexiconQueryEngine` 在 `ranker` 阶段单次完成，
/// 此处仅补充 OLP Emoji 联想，避免重复查栈。
pub fn apply_olp_emoji_overlay(
    candidates: &mut Vec<ComposedCandidate>,
    cfg: &RuntimeConfig,
    lex: LexiconQueryEngine<'_>,
) {
    if cfg.tools_enabled.emoji
        && let Some(first) = candidates.first().cloned()
        && first.text.chars().count() <= 4
    {
        let existing: HashSet<String> = candidates.iter().map(|c| c.text.clone()).collect();
        let mut to_add = Vec::new();
        for em in lex.lookup_emoji(&first.text) {
            if !existing.contains(&em) {
                to_add.push(ComposedCandidate {
                    text: em,
                    comment: first.text.clone(),
                    preedit: first.preedit.clone(),
                    start: first.start,
                    end: first.end,
                    source: "otoha_emoji".into(),
                    underline_bytes: 0,
                    canonical_text: None,
                    learned_pinyin_key: None,
                    learned_word: None,
                });
                if to_add.len() >= 2 {
                    break;
                }
            }
        }
        if !to_add.is_empty() {
            let insert_at = 1.min(candidates.len());
            for (i, item) in to_add.into_iter().enumerate() {
                candidates.insert(insert_at + i, item);
            }
        }
    }
}

/// 当启用 OLP 词库栈且存在繁体开关或 Emoji 联想时，叠加 OLP 层的 `s2t_map` 与 `emoji_map`。
pub fn apply_olp_emoji_and_s2t(
    candidates: &mut Vec<ComposedCandidate>,
    cfg: &RuntimeConfig,
    stack: &LexiconStack,
) {
    if cfg.tools_enabled.emoji
        && let Some(first) = candidates.first().cloned()
        && first.text.chars().count() <= 4
    {
        let existing: HashSet<String> = candidates.iter().map(|c| c.text.clone()).collect();
        let mut to_add = Vec::new();
        for em in stack.lookup_emoji(&first.text) {
            if !existing.contains(&em) {
                to_add.push(ComposedCandidate {
                    text: em,
                    comment: first.text.clone(),
                    preedit: first.preedit.clone(),
                    start: first.start,
                    end: first.end,
                    source: "otoha_emoji".into(),
                    underline_bytes: 0,
                    canonical_text: None,
                    learned_pinyin_key: None,
                    learned_word: None,
                });
                if to_add.len() >= 2 {
                    break;
                }
            }
        }
        if !to_add.is_empty() {
            let insert_at = 1.min(candidates.len());
            for (i, item) in to_add.into_iter().enumerate() {
                candidates.insert(insert_at + i, item);
            }
        }
    }
    if cfg.traditional_chinese {
        for c in candidates.iter_mut() {
            if c.source == "otoha_tool" || c.source == "otoha_emoji" {
                continue;
            }
            let base = c.canonical_text.as_deref().unwrap_or(&c.text);
            let converted = stack.convert_s2t(base, 0);
            if converted != c.text {
                if c.canonical_text.is_none() {
                    c.canonical_text = Some(c.text.clone());
                }
                c.text = converted;
            }
        }
    }
}

/// 调用 `OrpRuleStack::run_on_candidates` 对候选列表执行管道式精修并还原为 `ComposedCandidate`。
#[allow(clippy::too_many_arguments)]
pub fn apply_orp_candidates_hook(
    candidates: Vec<ComposedCandidate>,
    rule_stack: &OrpRuleStack,
    env: &OrpRuntimeEnv,
    raw: &str,
    syllables: &[String],
    partial_tail: &str,
    request_tags: &[String],
    lexicon_stack: Option<Arc<LexiconStack>>,
    seg_start: usize,
    target_end: usize,
) -> Vec<ComposedCandidate> {
    if rule_stack.is_empty() || candidates.is_empty() {
        return candidates;
    }
    let mut originals: HashMap<i64, ComposedCandidate> = HashMap::with_capacity(candidates.len());
    let mut snapshots = Vec::with_capacity(candidates.len());
    let syl_refs: Vec<&str> = syllables.iter().map(String::as_str).collect();

    for (idx, cand) in candidates.into_iter().enumerate() {
        let id = idx as i64;
        let orp_src = match cand.source.as_str() {
            "otoha_user" => "user",
            "otoha" | "otoha_alt" | "otoha_word" => "neural",
            "otoha_rule" => "rule",
            _ => "lexicon",
        };
        let tags = lexicon_stack
            .as_ref()
            .map(|ls| ls.lex_tags(&syl_refs, &cand.text))
            .unwrap_or_default();
        let snap = OrpCandidateSnapshot {
            id,
            text: cand.text.clone(),
            source: orp_src.to_owned(),
            consumed_syllables: syllables.len(),
            score: (1000.0 - idx as f64).max(0.0),
            tags,
            flags: OrpCandidateFlags {
                symbol_or_kaomoji: cand.source == "otoha_emoji",
                ..OrpCandidateFlags::default()
            },
            comment: cand.comment.clone(),
            pin_rank: None,
        };
        originals.insert(id, cand);
        snapshots.push(snap);
    }

    let refined = rule_stack.run_on_candidates(
        env,
        raw,
        syllables,
        partial_tail,
        request_tags,
        snapshots,
        lexicon_stack,
    );

    let default_preedit = if syllables.is_empty() {
        raw.to_owned()
    } else {
        syllables.join(" ")
    };
    let mut out = Vec::with_capacity(refined.len());
    for snap in refined {
        if let Some(mut orig) = originals.remove(&snap.id) {
            if orig.text != snap.text {
                if orig.canonical_text.is_none() {
                    orig.canonical_text = Some(orig.text.clone());
                }
                orig.text = snap.text;
            }
            orig.comment = snap.comment;
            out.push(orig);
        } else {
            out.push(ComposedCandidate {
                text: snap.text,
                comment: snap.comment,
                preedit: default_preedit.clone(),
                start: seg_start,
                end: target_end,
                source: "otoha_rule".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
        }
    }
    out
}
