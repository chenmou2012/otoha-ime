//! 标准全拼加权词图切分器：字符级合法音节 DAG + 词级加权边（1–8 音节 + 词间局部 2-gram）
//! + 反向 Viterbi 精确上界启发函数 + 前向 A* Top-K 音节路径搜索。
//!
//! 特点：
//! - 通过 `LexiconQueryEngine` 统一查询单层 `OLEX v1` 或多层 `OLP v1.0` 词库栈（含 5–8 字长词与墓碑屏蔽）；
//! - 彻底解除旧版“仅单处 1 拆 2”与“`base_len > 14` 跳过”硬截断，长句多处歧义点可联合排进 Top-K；
//! - 严守最坏输入预算上限（状态弹出封顶 + 每位置边数裁剪），保证日常句子极低延迟且零 panic。
//!
//! 许可证：GPL-3.0-or-later

use super::{ParsedSyllable, PinyinEngine, path_signature};
use crate::engine::lexicon::LexiconQueryEngine;
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap, HashSet},
};

/// 单字边基线代价：平衡单个音节与合法多字词边的成词收益，避免常规单字或双字词被无词频支撑乱拆。
const LAMBDA_CHAR: f64 = 0.80;
/// 孤立单字母零声母惩罚（仅作用于单字边；若落入多字词边如 `xi'an` 则不受此惩罚）。
const LAMBDA_BARE_O: f64 = 4.50;
const LAMBDA_BARE_A: f64 = 3.20;
const LAMBDA_BARE_E: f64 = 1.50;
/// 未在词库单字表命中的合法音节保底对数概率。
const FALLBACK_SINGLE_LOG_PROB: f64 = -14.0;
/// 备选切分相对最优切分的对数先验差截断阈值（过滤诸如 `zhong'gu'o`、`jin'ti'an` 等极端低先验伪切分）。
const MAX_ALT_PRIOR_DROP: f64 = 6.50;

/// 词边间局部 2-gram 衔接奖励参数（复用活跃词库 2 字词频表，仅作用于相邻词边交界）。
const BI_FLOOR: f64 = -12.0;
const W_BI: f64 = 0.18;
const MAX_BI_BONUS: f64 = 1.10;

/// 单个位置递归枚举多音节词边的探索上限与保留边上限（防御全 `a/e/o` 病态输入组合爆炸）。
const MAX_SPAN_ENUM_PER_POS: usize = 64;
const MAX_MULTI_EDGES_PER_POS: usize = 16;

/// 多字词成词凝聚奖励（随词长递增，补偿 `log_z_phrase` 与单字分段数差异）。
#[inline]
fn span_cohesion_bonus(len: usize) -> f64 {
    match len {
        2 => 1.60,
        3 => 2.70,
        4 => 3.80,
        5 => 4.90,
        6 => 6.00,
        7 => 7.10,
        8 => 8.20,
        _ => 0.0,
    }
}

#[inline]
fn bare_vowel_penalty(syl: &str) -> f64 {
    match syl {
        "o" => LAMBDA_BARE_O,
        "a" => LAMBDA_BARE_A,
        "e" => LAMBDA_BARE_E,
        _ => 0.0,
    }
}

#[inline]
fn skip_apos(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos] == b'\'' {
        pos += 1;
    }
    pos
}

#[derive(Debug, Clone, Copy)]
struct SylSpan {
    lex_id: u16,
    start: u16,
    end: u16,
}

#[derive(Debug, Clone, Copy)]
struct WordEdge {
    next_pos: u16,
    len: u8,
    syls: [SylSpan; 8],
    base_score: f64,
}

impl WordEdge {
    #[inline]
    fn first_syl(&self) -> u16 {
        self.syls[0].lex_id
    }

    #[inline]
    fn last_syl(&self) -> u16 {
        self.syls[self.len as usize - 1].lex_id
    }
}

#[derive(Clone)]
struct AStarState {
    f_score: f64,
    g_score: f64,
    pos: usize,
    last_syl: u16,
    syls: Vec<SylSpan>,
}

impl PartialEq for AStarState {
    fn eq(&self, other: &Self) -> bool {
        self.f_score.to_bits() == other.f_score.to_bits()
            && self.g_score.to_bits() == other.g_score.to_bits()
            && self.pos == other.pos
            && self.last_syl == other.last_syl
            && self.syls.len() == other.syls.len()
    }
}

impl Eq for AStarState {}

impl Ord for AStarState {
    fn cmp(&self, other: &Self) -> Ordering {
        self.f_score
            .total_cmp(&other.f_score)
            .then_with(|| self.g_score.total_cmp(&other.g_score))
            .then_with(|| other.syls.len().cmp(&self.syls.len()))
            .then_with(|| self.pos.cmp(&other.pos))
    }
}

impl PartialOrd for AStarState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PinyinEngine {
    /// 使用加权词图（反向 Viterbi 启发 + 前向 A*）切分标准全拼串，返回按词图先验降序排列的 Top-K 音节路径
    /// 及各路径相对首路径的对数先验差（`<= 0.0`）。
    pub(super) fn segment_full_pinyin_top_k(
        &self,
        raw: &str,
        base: usize,
        max_paths: usize,
        query: LexiconQueryEngine<'_>,
    ) -> (Vec<Vec<ParsedSyllable>>, Vec<f32>) {
        let bytes = raw.as_bytes();
        let n = bytes.len();
        if n == 0
            || n > 384
            || max_paths == 0
            || !bytes.iter().all(|&b| b.is_ascii_lowercase() || b == b'\'')
        {
            return (Vec::new(), Vec::new());
        }

        // 阶段 A：构造字符级合法音节 DAG（单个音节不可跨 `'` 隔音符）
        let mut syl_edges: Vec<Vec<SylSpan>> = vec![Vec::new(); n];
        for pos in 0..n {
            if bytes[pos] == b'\'' {
                continue;
            }
            let max_end = (pos + 6).min(n);
            for end in (pos + 1..=max_end).rev() {
                let seg = &raw[pos..end];
                if seg.contains('\'') {
                    continue;
                }
                if let Some(&lex_id) = self.full_syl_to_id.get(seg) {
                    syl_edges[pos].push(SylSpan {
                        lex_id,
                        start: pos as u16,
                        end: end as u16,
                    });
                }
            }
        }

        // 反向可达性剪枝，确保词图内所有出边均可完整到达终点
        let mut can_reach = vec![false; n + 1];
        can_reach[n] = true;
        for pos in (0..n).rev() {
            if bytes[pos] == b'\'' {
                can_reach[pos] = can_reach[pos + 1];
            } else {
                syl_edges[pos].retain(|e| can_reach[e.end as usize]);
                can_reach[pos] = !syl_edges[pos].is_empty();
            }
        }
        let start_pos = skip_apos(bytes, 0);
        if start_pos >= n || !can_reach[start_pos] {
            return (Vec::new(), Vec::new());
        }

        // 阶段 B：基于统一词库查询引擎构建词级加权边（单字边 + 2..=max_span 词边）
        let max_span = query.max_phrase_len().clamp(4, 8);
        let mut single_lp_cache: HashMap<u16, f64> = HashMap::new();
        let mut word_edges: Vec<Vec<WordEdge>> = vec![Vec::new(); n];

        for pos in 0..n {
            if bytes[pos] == b'\'' || !can_reach[pos] {
                continue;
            }
            let mut edges_at_pos: Vec<WordEdge> = Vec::with_capacity(syl_edges[pos].len() + 8);
            // 1. 必保留全部可达单字边（保障连通性不因边裁剪受损）
            for &sp in &syl_edges[pos] {
                let lp = *single_lp_cache.entry(sp.lex_id).or_insert_with(|| {
                    query
                        .top_single_log_prob(sp.lex_id)
                        .unwrap_or(FALLBACK_SINGLE_LOG_PROB)
                });
                let syl_str = query.syllable_str(sp.lex_id);
                let score = lp - LAMBDA_CHAR - bare_vowel_penalty(syl_str);
                let mut arr = [SylSpan {
                    lex_id: 0,
                    start: 0,
                    end: 0,
                }; 8];
                arr[0] = sp;
                edges_at_pos.push(WordEdge {
                    next_pos: skip_apos(bytes, sp.end as usize) as u16,
                    len: 1,
                    syls: arr,
                    base_score: score,
                });
            }

            // 2. 枚举 2..=max_span 连续合法音节，仅对活跃词库栈命中的真实词条建词边
            let mut multi_edges: Vec<WordEdge> = Vec::new();
            let mut stack_buf = [SylSpan {
                lex_id: 0,
                start: 0,
                end: 0,
            }; 8];
            let mut id_buf = [0u16; 8];
            let mut enum_count = 0usize;

            #[allow(clippy::too_many_arguments)]
            fn dfs_multi(
                cur_pos: usize,
                depth: usize,
                max_span: usize,
                bytes: &[u8],
                syl_edges: &[Vec<SylSpan>],
                query: LexiconQueryEngine<'_>,
                stack_buf: &mut [SylSpan; 8],
                id_buf: &mut [u16; 8],
                enum_count: &mut usize,
                out: &mut Vec<WordEdge>,
            ) {
                if depth >= max_span || *enum_count >= MAX_SPAN_ENUM_PER_POS {
                    return;
                }
                let p = skip_apos(bytes, cur_pos);
                if p >= bytes.len() {
                    return;
                }
                for &sp in &syl_edges[p] {
                    if *enum_count >= MAX_SPAN_ENUM_PER_POS {
                        break;
                    }
                    *enum_count += 1;
                    stack_buf[depth] = sp;
                    id_buf[depth] = sp.lex_id;
                    let new_len = depth + 1;
                    if new_len >= 2
                        && let Some(lp) = query.top_phrase_log_prob(&id_buf[..new_len])
                    {
                        out.push(WordEdge {
                            next_pos: skip_apos(bytes, sp.end as usize) as u16,
                            len: new_len as u8,
                            syls: *stack_buf,
                            base_score: lp + span_cohesion_bonus(new_len),
                        });
                    }
                    if new_len < max_span {
                        dfs_multi(
                            sp.end as usize,
                            new_len,
                            max_span,
                            bytes,
                            syl_edges,
                            query,
                            stack_buf,
                            id_buf,
                            enum_count,
                            out,
                        );
                    }
                }
            }

            dfs_multi(
                pos,
                0,
                max_span,
                bytes,
                &syl_edges,
                query,
                &mut stack_buf,
                &mut id_buf,
                &mut enum_count,
                &mut multi_edges,
            );
            if multi_edges.len() > MAX_MULTI_EDGES_PER_POS {
                multi_edges.sort_unstable_by(|a, b| b.base_score.total_cmp(&a.base_score));
                multi_edges.truncate(MAX_MULTI_EDGES_PER_POS);
            }
            edges_at_pos.extend(multi_edges);
            edges_at_pos.sort_unstable_by(|a, b| b.base_score.total_cmp(&a.base_score));
            word_edges[pos] = edges_at_pos;
        }

        // 阶段 C.1：收集每个位置的入边末音节集合，并做精确 `(pos, prev_syl)` 反向 Viterbi 启发计算。
        // 精确启发函数零松弛（h == h*），确保长句 A* 首条最优路径在线性步数内直达终点。
        let mut incoming_syls: Vec<Vec<u16>> = vec![Vec::new(); n + 1];
        incoming_syls[start_pos].push(0);
        for edges in &word_edges {
            for e in edges {
                incoming_syls[e.next_pos as usize].push(e.last_syl());
            }
        }
        for inc in &mut incoming_syls {
            inc.sort_unstable();
            inc.dedup();
        }

        let mut bi_cache: HashMap<(u16, u16), f64> = HashMap::new();
        let mut boundary_bonus = |prev_syl: u16, cur_first_syl: u16| -> f64 {
            if prev_syl == 0 {
                return 0.0;
            }
            *bi_cache.entry((prev_syl, cur_first_syl)).or_insert_with(|| {
                match query.top_phrase_log_prob(&[prev_syl, cur_first_syl]) {
                    Some(lp) => (W_BI * (lp - BI_FLOOR)).clamp(0.0, MAX_BI_BONUS),
                    None => 0.0,
                }
            })
        };

        let mut h_exact: HashMap<(usize, u16), f64> = HashMap::with_capacity(n * 2);
        let mut best_next_edge: HashMap<(usize, u16), usize> = HashMap::with_capacity(n * 2);
        for &prev in &incoming_syls[n] {
            h_exact.insert((n, prev), 0.0);
        }
        for pos in (0..n).rev() {
            if incoming_syls[pos].is_empty() || word_edges[pos].is_empty() {
                continue;
            }
            for &prev in &incoming_syls[pos] {
                let mut best = f64::NEG_INFINITY;
                let mut best_idx = None;
                for (ei, e) in word_edges[pos].iter().enumerate() {
                    let nxt = e.next_pos as usize;
                    let Some(&tail) = h_exact.get(&(nxt, e.last_syl())) else {
                        continue;
                    };
                    let cand = e.base_score + boundary_bonus(prev, e.first_syl()) + tail;
                    if cand > best {
                        best = cand;
                        best_idx = Some(ei);
                    }
                }
                if let Some(ei) = best_idx {
                    h_exact.insert((pos, prev), best);
                    best_next_edge.insert((pos, prev), ei);
                }
            }
        }
        let Some(&h0) = h_exact.get(&(start_pos, 0)) else {
            return (Vec::new(), Vec::new());
        };

        // 阶段 C.2：前向 A* 搜索 Top-K 唯一音节序列（结合前缀支配剪枝消除同一音节序列的重复词边界组合）
        let mut heap: BinaryHeap<AStarState> = BinaryHeap::new();
        heap.push(AStarState {
            f_score: h0,
            g_score: 0.0,
            pos: start_pos,
            last_syl: 0,
            syls: Vec::new(),
        });

        let max_pops = (max_paths.saturating_mul(160)).max(512);
        let max_visits_per_state = (max_paths.saturating_mul(4)).max(16);
        let mut state_visits: HashMap<(usize, u16), usize> = HashMap::new();
        let mut expanded_prefixes: HashSet<Vec<u16>> = HashSet::new();
        let mut seen_sigs: HashSet<String> = HashSet::new();
        let mut results: Vec<(f64, Vec<ParsedSyllable>)> = Vec::with_capacity(max_paths);
        let mut pops = 0usize;

        while let Some(st) = heap.pop() {
            pops += 1;
            if pops > max_pops {
                break;
            }
            let prefix_ids: Vec<u16> = st.syls.iter().map(|sp| sp.lex_id).collect();
            if !expanded_prefixes.insert(prefix_ids) {
                continue;
            }
            if st.pos == n {
                let parsed: Vec<ParsedSyllable> = st
                    .syls
                    .iter()
                    .map(|sp| ParsedSyllable {
                        pinyin: query.syllable_str(sp.lex_id).to_owned(),
                        lex_id: sp.lex_id,
                        start: sp.start as usize + base,
                        end: sp.end as usize + base,
                    })
                    .collect();
                let sig = path_signature(&parsed);
                if seen_sigs.insert(sig) {
                    results.push((st.g_score, parsed));
                    if results.len() >= max_paths {
                        break;
                    }
                }
                continue;
            }

            let vc = state_visits.entry((st.pos, st.last_syl)).or_insert(0);
            if *vc >= max_visits_per_state {
                continue;
            }
            *vc += 1;

            for e in &word_edges[st.pos] {
                let new_syl_len = st.syls.len() + e.len as usize;
                if new_syl_len > 64 {
                    continue;
                }
                let nxt = e.next_pos as usize;
                let Some(&h) = h_exact.get(&(nxt, e.last_syl())) else {
                    continue;
                };
                let bi = boundary_bonus(st.last_syl, e.first_syl());
                let new_g = st.g_score + e.base_score + bi;
                let new_f = new_g + h;
                let mut next_syls = Vec::with_capacity(new_syl_len);
                next_syls.extend_from_slice(&st.syls);
                next_syls.extend_from_slice(&e.syls[..e.len as usize]);
                heap.push(AStarState {
                    f_score: new_f,
                    g_score: new_g,
                    pos: nxt,
                    last_syl: e.last_syl(),
                    syls: next_syls,
                });
            }
        }

        // 防御性回退：若极端预算提前截断仍未弹出完整终点，沿精确反向 Viterbi 最优指针重建首路径
        if results.is_empty() {
            let mut cur = start_pos;
            let mut path = Vec::new();
            let mut score = 0.0f64;
            let mut prev = 0u16;
            while cur < n {
                let Some(&ei) = best_next_edge.get(&(cur, prev)) else {
                    break;
                };
                let e = &word_edges[cur][ei];
                if path.len() + e.len as usize > 64 {
                    break;
                }
                score += e.base_score + boundary_bonus(prev, e.first_syl());
                for sp in &e.syls[..e.len as usize] {
                    path.push(ParsedSyllable {
                        pinyin: query.syllable_str(sp.lex_id).to_owned(),
                        lex_id: sp.lex_id,
                        start: sp.start as usize + base,
                        end: sp.end as usize + base,
                    });
                }
                prev = e.last_syl();
                cur = e.next_pos as usize;
            }
            if cur == n && !path.is_empty() {
                results.push((score, path));
            }
        }

        if results.is_empty() {
            return (Vec::new(), Vec::new());
        }
        results.sort_by(|a, b| b.0.total_cmp(&a.0));
        let top_score = results[0].0;
        let mut paths = Vec::with_capacity(results.len());
        let mut prior_deltas = Vec::with_capacity(results.len());
        for (idx, (sc, p)) in results.into_iter().enumerate() {
            let delta = (sc - top_score).min(0.0);
            if idx > 0 && delta < -MAX_ALT_PRIOR_DROP {
                continue;
            }
            prior_deltas.push(delta as f32);
            paths.push(p);
        }
        (paths, prior_deltas)
    }
}
