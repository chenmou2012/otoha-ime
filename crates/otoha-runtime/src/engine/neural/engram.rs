//! Engram 哈希计算、向量点积、KV 行重排与多切分路径假说合并。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    package::manifest::{EncoderEngramSpec as EncoderEngram, EngramSpec as Engram},
    protocol::Hypothesis,
};
use std::collections::HashMap;

#[inline]
pub(super) fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let (a_chunks, a_rem) = a.as_chunks::<4>();
    let (b_chunks, b_rem) = b.as_chunks::<4>();
    for (ac, bc) in a_chunks.iter().zip(b_chunks.iter()) {
        s0 += ac[0] * bc[0];
        s1 += ac[1] * bc[1];
        s2 += ac[2] * bc[2];
        s3 += ac[3] * bc[3];
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    for (&x, &y) in a_rem.iter().zip(b_rem.iter()) {
        sum += x * y;
    }
    sum
}

#[inline]
pub(super) fn hashes_into(
    history: &[usize],
    step: usize,
    token: usize,
    e: &Engram,
    max: usize,
    heads: usize,
    out: &mut Vec<i64>,
) {
    let prev_len = if step == 0 {
        0
    } else {
        1 + history.len().saturating_sub(1)
    };
    let lag = |i: usize| -> i64 {
        if i == 0 {
            token as i64
        } else if i <= prev_len {
            let idx = prev_len - i;
            if idx == 0 {
                1
            } else {
                history[idx - 1] as i64
            }
        } else {
            0
        }
    };
    let l0 = lag(0);
    for order in 2..=max {
        let row_offset = (order - 2) * heads;
        for h in 0..heads {
            let coeffs = &e.coefficients[h];
            let mut hash = l0 * coeffs[0];
            for (i, &coeff) in coeffs.iter().enumerate().take(order).skip(1) {
                hash ^= lag(i) * coeff;
            }
            let col = row_offset + h;
            out.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
        }
    }
}

#[inline]
pub(super) fn dual_modal_hashes_into(
    history: &[usize],
    step: usize,
    token: usize,
    curr_syl: i64,
    e: &Engram,
    heads: usize,
    out: &mut Vec<i64>,
) {
    let lag0 = token as i64;
    let lag1 = if step == 0 {
        0i64
    } else if history.len() < 2 {
        1i64
    } else {
        history[history.len() - 2] as i64
    };
    for h in 0..heads {
        let coeffs = &e.coefficients[h];
        let hash = (lag0 * coeffs[0]) ^ (lag1 * coeffs[1]);
        out.push(hash.rem_euclid(e.bucket_sizes[h]) + e.offsets[h]);
    }
    for h in 0..heads {
        let coeffs = &e.coefficients[h];
        let hash = (lag0 * coeffs[0]) ^ (curr_syl * coeffs[1]);
        let col = heads + h;
        out.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
    }
}

#[inline]
pub(super) fn encoder_hashes_into(ids: &[i64], ee: &EncoderEngram, out: &mut Vec<i64>) {
    out.clear();
    let len = ids.len() as isize;
    let bos = ee.syllables as i64;
    let eos = (ee.syllables + 1) as i64;
    for pos in 0..len {
        for (w_idx, window) in ee.windows.iter().enumerate() {
            for h in 0..ee.heads {
                let coeffs = &ee.coefficients[h];
                let mut hash = 0i64;
                for (lag_i, &lag) in window.iter().enumerate() {
                    let idx = pos + lag;
                    let tok = if idx < 0 {
                        bos
                    } else if idx >= len {
                        eos
                    } else {
                        ids[idx as usize]
                    };
                    let term = tok * coeffs[lag_i];
                    hash = if lag_i == 0 { term } else { hash ^ term };
                }
                let col = w_idx * ee.heads + h;
                out.push(hash.rem_euclid(ee.bucket_sizes[col]) + ee.offsets[col]);
            }
        }
    }
}

pub fn hashes(history: &[usize], token: usize, e: &Engram, max: usize, heads: usize) -> Vec<i64> {
    let lag = |i: usize| -> i64 {
        if i == 0 {
            token as i64
        } else if i <= history.len() {
            history[history.len() - i] as i64
        } else {
            0
        }
    };
    let l0 = lag(0);
    let mut result = Vec::with_capacity((max - 1) * heads);
    for order in 2..=max {
        let row_offset = (order - 2) * heads;
        for h in 0..heads {
            let coeffs = &e.coefficients[h];
            let mut hash = l0 * coeffs[0];
            for (i, &coeff) in coeffs.iter().enumerate().take(order).skip(1) {
                hash ^= lag(i) * coeff;
            }
            let col = row_offset + h;
            result.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
        }
    }
    result
}

pub(super) fn gather_rows(src: &[f32], row_stride: usize, parents: &[usize], dst: &mut Vec<f32>) {
    dst.clear();
    dst.reserve(row_stride * parents.len());
    for &p in parents {
        let off = p * row_stride;
        dst.extend_from_slice(&src[off..off + row_stride]);
    }
}

/// 主路径对数概率低于该阈值时才触发 +1 音节拆分路径；等长切分路径始终参与评估。
pub const MULTIPATH_PRIMARY_SCORE_THRESHOLD: f32 = -0.20;

/// 跨切分路径比较时的额外音节对数先验惩罚，避免同分时把合法短词错误拆细。
pub const EXTRA_SYLLABLE_PENALTY: f32 = 0.15;
pub const ALT_EQUAL_LEN_TIEBREAK: f32 = 0.002;

pub fn merge_multi_path_hypotheses(
    path_results: Vec<(usize, usize, Vec<Hypothesis>)>,
    max_keep: usize,
) -> Vec<Hypothesis> {
    let Some(min_len) = path_results.iter().map(|&(_, len, _)| len).min() else {
        return Vec::new();
    };
    let mut best_by_text: HashMap<String, Hypothesis> = HashMap::new();
    for (path_idx, path_len, hyps) in path_results {
        let extra = path_len.saturating_sub(min_len) as f32;
        let penalty = extra * EXTRA_SYLLABLE_PENALTY
            + if path_idx > 0 && extra == 0.0 {
                ALT_EQUAL_LEN_TIEBREAK
            } else {
                0.0
            };
        for mut h in hyps {
            h.score -= penalty;
            h.path_index = path_idx;
            match best_by_text.get(&h.text) {
                Some(prev)
                    if prev.score > h.score
                        || (prev.score == h.score && prev.path_index <= h.path_index) => {}
                _ => {
                    best_by_text.insert(h.text.clone(), h);
                }
            }
        }
    }
    let mut merged: Vec<Hypothesis> = best_by_text.into_values().collect();
    merged.sort_unstable_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.path_index.cmp(&b.path_index))
            .then_with(|| a.text.cmp(&b.text))
    });
    merged.truncate(max_keep);
    merged
}
