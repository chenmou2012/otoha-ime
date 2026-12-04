//! 神经推理复用的 LmHead 权重与预分配工作缓冲区结构。
//!
//! 许可证：GPL-3.0-or-later

use crate::protocol::Hypothesis;

pub(super) struct LmHead {
    pub(super) weights: Vec<f32>, // [tokens * hidden]，行优先布局
    pub(super) bias: Vec<f32>,    // [tokens]
}

pub(super) struct Scratch {
    pub(super) ids: Vec<i64>,
    pub(super) enc_hash_ids: Vec<i64>,
    pub(super) aligned_b1: Vec<f32>,
    pub(super) cache: Vec<Vec<f32>>,
    pub(super) x_buf: Vec<f32>,
    pub(super) hash_ids: Vec<i64>,
    pub(super) cand_tokens: Vec<usize>,
    pub(super) cand_logits: Vec<f32>,
    pub(super) beam_max_logits: Vec<f32>,
    pub(super) next_cands: Vec<(f32, usize, usize)>,
    /// 扁平化束历史缓冲区（按 `beam_idx * seq_len + pos` 索引），避免解码循环内每步堆分配。
    pub(super) histories: Vec<usize>,
    pub(super) next_histories: Vec<usize>,
}

impl Scratch {
    pub(super) fn new(
        beam_width: usize,
        decoder_layers: usize,
        max_length: usize,
        hidden: usize,
        engram_cols: usize,
        enc_engram_cols: usize,
    ) -> Self {
        let kv_count = 2 * decoder_layers;
        Self {
            ids: Vec::with_capacity(max_length),
            enc_hash_ids: Vec::with_capacity(max_length * enc_engram_cols),
            aligned_b1: Vec::with_capacity((max_length + 1) * hidden),
            cache: (0..kv_count)
                .map(|_| Vec::with_capacity(beam_width * max_length * hidden))
                .collect(),
            x_buf: Vec::with_capacity(beam_width * hidden),
            hash_ids: Vec::with_capacity(beam_width * engram_cols),
            cand_tokens: Vec::with_capacity(256),
            cand_logits: Vec::with_capacity(beam_width * 256),
            beam_max_logits: Vec::with_capacity(beam_width),
            next_cands: Vec::with_capacity(beam_width * 128),
            histories: Vec::with_capacity(beam_width * max_length),
            next_histories: Vec::with_capacity(beam_width * max_length),
        }
    }
}

/// 单次神经推理的输出（含候选序列与自适应剪枝遥测计数）。
#[derive(Debug, Clone)]
pub struct PredictOutput {
    pub hypotheses: Vec<Hypothesis>,
    pub beam_steps_total: u64,
    pub beam_steps_pruned: u64,
}

