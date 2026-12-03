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
    pub(super) cross_b1: Vec<Vec<f32>>,
    pub(super) cache: Vec<Vec<f32>>,
    pub(super) x_buf: Vec<f32>,
    pub(super) hash_ids: Vec<i64>,
    pub(super) cand_logits: Vec<f32>,
    pub(super) next_cands: Vec<(f32, usize, usize)>,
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
            cross_b1: (0..kv_count)
                .map(|_| Vec::with_capacity(max_length * hidden))
                .collect(),
            cache: (0..kv_count)
                .map(|_| Vec::with_capacity(beam_width * max_length * hidden))
                .collect(),
            x_buf: Vec::with_capacity(beam_width * hidden),
            hash_ids: Vec::with_capacity(beam_width * engram_cols),
            cand_logits: Vec::with_capacity(256),
            next_cands: Vec::with_capacity(beam_width * 128),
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

