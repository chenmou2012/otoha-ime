//! 单音节有前文 V2 神经 Top-K 置顶 + 词典去重补全端到端集成测试。
//!
//! 使用纯内存合成的极小 OMP v2.0 SafeTensors (`context_v2`) 模型包与 OLEX v1 词库，
//! 不依赖本机外部模型目录即可完整验证：
//! 1. 无前文 / 隐私态 / 关闭上下文消歧时保持零推理经典词库快路径；
//! 2. 有前文时触发单音节 V2 神经推理，Top-1 标记 `otoha`、其余标记 `otoha_alt`，
//!    随后由词库去重补全其余同音字，同时正确记录 `top1_margin`、`context_trace` 与 `neural_hypotheses`；
//! 3. 用户自定义短语与模型提权规则仍优先于神经候选；二次同输入命中 LRU 缓存。
//!
//! 许可证：GPL-3.0-or-later

use otoha_runtime::{
    engine::{
        compose::{ComposeLruCache, run_compose},
        lexicon::Lexicon,
        neural::{BackendMode, LoadedPack},
        pinyin::PinyinEngine,
    },
    protocol::ComposeRequest,
    storage::{config::RuntimeConfig, user_phrases::UserPhraseStore},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::Arc,
    time::Instant,
};

fn build_safetensors_bytes(tensors: &[(&str, &[usize], Vec<f32>)]) -> Vec<u8> {
    let mut header = serde_json::Map::new();
    let mut data = Vec::<u8>::new();
    for (name, shape, vals) in tensors {
        let start = data.len();
        for &v in vals {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let end = data.len();
        header.insert(
            (*name).to_owned(),
            serde_json::json!({
                "dtype": "F32",
                "shape": shape,
                "data_offsets": [start, end],
            }),
        );
    }
    let header_bytes = serde_json::to_vec(&serde_json::Value::Object(header)).unwrap();
    let mut out = Vec::with_capacity(8 + header_bytes.len() + data.len());
    out.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(&data);
    out
}

/// 构造最小合规 OLEX v1 词库（含音节 `de` / `pao` 与单字 `的`(1000) > `得`(500) > `地`(200)）。
fn build_minimal_olex_v1() -> Vec<u8> {
    const HEADER_SIZE: usize = 64;
    const DIR_ENTRY_SIZE: usize = 24;
    let mut pool = Vec::<u8>::new();
    let mut add_str = |s: &str| -> (u32, u16) {
        let off = pool.len() as u32;
        pool.extend_from_slice(s.as_bytes());
        (off, s.len() as u16)
    };

    let s_de = add_str("de");
    let s_pao = add_str("pao");
    let c_de1 = add_str("的");
    let c_de2 = add_str("得");
    let c_de3 = add_str("地");
    let c_pao = add_str("跑");

    // 段 1：音节表（索引 0 留空，1="de", 2="pao"）
    let mut sec1 = vec![0u8; 8];
    for (off, len) in [s_de, s_pao] {
        sec1.extend_from_slice(&off.to_le_bytes());
        sec1.extend_from_slice(&(len as u32).to_le_bytes());
    }

    // 段 2：单字索引（0 留空，1=de[0..3], 2=pao[3..4]）
    let mut sec2 = vec![0u8; 8];
    for (start, count) in [(0u32, 3u32), (3, 1)] {
        sec2.extend_from_slice(&start.to_le_bytes());
        sec2.extend_from_slice(&count.to_le_bytes());
    }

    // 段 3：单字表（的:1000 > 得:500 > 地:200, 跑:900）
    let mut sec3 = Vec::new();
    for ((off, len), weight) in [(c_de1, 1000u32), (c_de2, 500), (c_de3, 200), (c_pao, 900)] {
        sec3.extend_from_slice(&off.to_le_bytes());
        sec3.extend_from_slice(&len.to_le_bytes());
        sec3.extend_from_slice(&0u16.to_le_bytes());
        sec3.extend_from_slice(&weight.to_le_bytes());
    }

    let mut body = vec![0u8; 4 * DIR_ENTRY_SIZE];
    let mut push_sec = |data: &[u8]| -> (u64, u64) {
        let off = (HEADER_SIZE + body.len()) as u64;
        body.extend_from_slice(data);
        (off, data.len() as u64)
    };
    let (s1_off, s1_len) = push_sec(&sec1);
    let (s2_off, s2_len) = push_sec(&sec2);
    let (s3_off, s3_len) = push_sec(&sec3);
    let (pool_off, pool_len) = push_sec(&pool);

    let entries: [(u32, u64, u64, u32); 4] = [
        (1, s1_off, s1_len, 3),
        (2, s2_off, s2_len, 3),
        (3, s3_off, s3_len, 4),
        (7, pool_off, pool_len, pool.len() as u32),
    ];
    for (i, (k, off, len, cnt)) in entries.into_iter().enumerate() {
        let b = i * DIR_ENTRY_SIZE;
        body[b..b + 4].copy_from_slice(&k.to_le_bytes());
        body[b + 4..b + 12].copy_from_slice(&off.to_le_bytes());
        body[b + 12..b + 20].copy_from_slice(&len.to_le_bytes());
        body[b + 20..b + 24].copy_from_slice(&cnt.to_le_bytes());
    }

    let digest = Sha256::digest(&body);
    let mut out = Vec::with_capacity(HEADER_SIZE + body.len());
    out.extend_from_slice(b"OLEX");
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 12]);
    out.extend_from_slice(digest.as_slice());
    out.extend_from_slice(&body);
    out
}

/// 构造最小 OMP v2.0 (`context_v2`, 1E1D `d=4`, `beam_width=2`) 模型目录。
/// `lm_head.bias` 将 `de` 三个合法字打分设为：`得 (5.0) > 地 (3.0) > 的 (1.0)`，
/// 与词库字频顺序 `的 > 得 > 地` 相反，便于精确验证单音节上下文神经置顶与词库补全。
fn write_synthetic_v2_context_pack(dir: &Path) -> Arc<Lexicon> {
    fs::create_dir_all(dir).unwrap();
    let olex_bytes = build_minimal_olex_v1();
    let lex_path = dir.join("lexicon.olex");
    fs::write(&lex_path, &olex_bytes).unwrap();
    let lex_sha = format!("{:x}", Sha256::digest(&olex_bytes));
    let lex = Arc::new(
        Lexicon::open_verified(&lex_path, olex_bytes.len() as u64, &lex_sha).unwrap(),
    );

    let hidden = 4usize;
    let heads = 2usize;
    let hd = hidden / heads;
    let ffn = 4usize;
    let vocab = 16usize;
    let syllables = 4usize; // <pad>, <eos>, de, pao

    let mut tensors: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
    let mut add = |name: &str, shape: &[usize], vals: Vec<f32>| {
        tensors.push((name.to_owned(), shape.to_vec(), vals));
    };
    let zeros = |n: usize| vec![0.0f32; n];
    let ones = |n: usize| vec![1.0f32; n];

    // 编码器权重
    add("enc.embed.weight", &[syllables, hidden], zeros(syllables * hidden));
    add("enc.source_in.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("enc.final_norm.weight", &[hidden], ones(hidden));
    add("enc.final_norm.bias", &[hidden], zeros(hidden));
    add("enc.layers.0.norm1.weight", &[hidden], ones(hidden));
    add("enc.layers.0.norm1.bias", &[hidden], zeros(hidden));
    add("enc.layers.0.attn.qkv.weight", &[hidden, 3 * hidden], zeros(hidden * 3 * hidden));
    add("enc.layers.0.attn.out.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("enc.layers.0.norm2.weight", &[hidden], ones(hidden));
    add("enc.layers.0.norm2.bias", &[hidden], zeros(hidden));
    add("enc.layers.0.ffn.gate_up.weight", &[hidden, 2 * ffn], zeros(hidden * 2 * ffn));
    add("enc.layers.0.ffn.down.weight", &[ffn, hidden], zeros(ffn * hidden));
    add("enc.ctx_inj.0.norm_q.weight", &[hidden], ones(hidden));
    add("enc.ctx_inj.0.norm_q.bias", &[hidden], zeros(hidden));
    add("enc.ctx_inj.0.q_proj.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("enc.ctx_inj.0.out_proj.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("enc.cross_kv.0.weight", &[hidden, 2 * hidden], zeros(hidden * 2 * hidden));

    // 解码器权重
    add("dec.final_norm.weight", &[hidden], ones(hidden));
    add("dec.final_norm.bias", &[hidden], zeros(hidden));
    add("dec.layers.0.norm1.weight", &[hidden], ones(hidden));
    add("dec.layers.0.norm1.bias", &[hidden], zeros(hidden));
    add("dec.layers.0.self_attn.qkv.weight", &[hidden, 3 * hidden], zeros(hidden * 3 * hidden));
    add("dec.layers.0.self_attn.out.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("dec.layers.0.norm_ca.weight", &[hidden], ones(hidden));
    add("dec.layers.0.norm_ca.bias", &[hidden], zeros(hidden));
    add("dec.layers.0.cross_attn.q.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("dec.layers.0.cross_attn.out.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("dec.layers.0.norm2.weight", &[hidden], ones(hidden));
    add("dec.layers.0.norm2.bias", &[hidden], zeros(hidden));
    add("dec.layers.0.ffn.gate_up.weight", &[hidden, 2 * ffn], zeros(hidden * 2 * ffn));
    add("dec.layers.0.ffn.down.weight", &[ffn, hidden], zeros(ffn * hidden));

    // 前文编码器权重
    add("ctx_cenc.extra_embed", &[2, hidden], zeros(2 * hidden));
    add("ctx_cenc.layers.0.norm1.weight", &[hidden], ones(hidden));
    add("ctx_cenc.layers.0.norm1.bias", &[hidden], zeros(hidden));
    add("ctx_cenc.layers.0.attn.qkv.weight", &[hidden, 3 * hidden], zeros(hidden * 3 * hidden));
    add("ctx_cenc.layers.0.attn.gate.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("ctx_cenc.layers.0.attn.out.weight", &[hidden, hidden], zeros(hidden * hidden));
    add("ctx_cenc.layers.0.norm2.weight", &[hidden], ones(hidden));
    add("ctx_cenc.layers.0.norm2.bias", &[hidden], zeros(hidden));
    add("ctx_cenc.layers.0.ffn.gate_up.weight", &[hidden, 2 * ffn], zeros(hidden * 2 * ffn));
    add("ctx_cenc.layers.0.ffn.down.weight", &[ffn, hidden], zeros(ffn * hidden));
    add("ctx_cenc.final_norm.weight", &[hidden], ones(hidden));
    add("ctx_cenc.final_norm.bias", &[hidden], zeros(hidden));
    add("ctx_cenc.enc_kv_projs.0.weight", &[hidden, 2 * hidden], zeros(hidden * 2 * hidden));
    add("ctx_cenc.null_k", &[1, heads, hd], zeros(heads * hd));

    // LM Head：token 4="的"(1.0), 5="得"(5.0), 6="地"(3.0), 7="跑"(0.0)
    add("lm_head.weight", &[vocab, hidden], zeros(vocab * hidden));
    let mut lm_bias = zeros(vocab);
    lm_bias[4] = 1.0;
    lm_bias[5] = 5.0;
    lm_bias[6] = 3.0;
    add("lm_head.bias", &[vocab], lm_bias);

    let refs: Vec<(&str, &[usize], Vec<f32>)> = tensors
        .iter()
        .map(|(n, s, v)| (n.as_str(), s.as_slice(), v.clone()))
        .collect();
    let st_bytes = build_safetensors_bytes(&refs);
    let st_path = dir.join("weights.safetensors");
    fs::write(&st_path, &st_bytes).unwrap();
    let st_sha = format!("{:x}", Sha256::digest(&st_bytes));

    let mut tokens = vec![
        "[PAD]".to_owned(),
        "[BOS]".to_owned(),
        "[EOS]".to_owned(),
        "[UNK]".to_owned(),
        "的".to_owned(),
        "得".to_owned(),
        "地".to_owned(),
        "跑".to_owned(),
    ];
    while tokens.len() < vocab {
        tokens.push(format!("字{}", tokens.len()));
    }

    let manifest = serde_json::json!({
        "spec_version": "2.0",
        "package_kind": "model",
        "min_runtime_version": "0.4.2-rc.1",
        "required_capabilities": ["omp_v2_safetensors", "context_v2", "olex_v1"],
        "syllable_scheme": "otoha_pinyin_v1",
        "metadata": {
            "model_id": "otoha-v2-single-syl-test",
            "display_name": "V2 Single Syllable Test",
            "license": "Apache-2.0"
        },
        "checkpoint_sha256": "0".repeat(64),
        "components": {
            "neural_license": "Apache-2.0",
            "weights": {
                "path": "weights.safetensors",
                "sha256": st_sha,
                "size_bytes": st_bytes.len(),
                "format": "safetensors"
            }
        },
        "lexicon": {
            "path": "lexicon.olex",
            "sha256": lex_sha,
            "size_bytes": olex_bytes.len(),
            "olex_version": 1,
            "required_sections": [1, 2, 3, 7],
            "syllable_normalization": "otoha_pinyin_v1",
            "license": "GPL-3.0-or-later"
        },
        "recommended_decoding": {
            "beam_width": 2
        },
        "arch": {
            "family": "otoha_seq2seq_v2",
            "hidden": hidden,
            "vocab_size": vocab,
            "syllable_vocab_size": syllables,
            "max_length": 16,
            "encoder": {
                "layers": 1,
                "heads": heads,
                "ffn_dim": ffn,
                "gated_attention": false,
                "value_residual": false,
                "engram_layer": -1
            },
            "decoder": {
                "layers": 1,
                "heads": heads,
                "ffn_dim": ffn,
                "gated_attention": false,
                "value_residual": false,
                "engram_layer": -1
            }
        },
        "context": {
            "ctx_layers": 1,
            "ctx_hidden": hidden,
            "ctx_heads": heads,
            "max_ctx_len": 16,
            "enc_ctx_layers": [0],
            "dec_ctx_layers": [],
            "cross_attn_null_kv": true,
            "base_vocab_size": vocab,
            "extra_tokens": ["<TURN>", "<UNK_CTX>"]
        },
        "tokens": tokens,
        "syllables": ["<pad>", "<eos>", "de", "pao"],
        "legal": {
            "2": [4, 5, 6],
            "3": [7]
        }
    });
    let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
    fs::write(dir.join("manifest.json"), &m_bytes).unwrap();
    fs::write(
        dir.join("COMPLETE"),
        format!("spec=omp/2.0\nmanifest_sha256={m_sha}\n"),
    )
    .unwrap();
    lex
}

fn make_single_de_request(ctx: Option<&str>) -> ComposeRequest {
    ComposeRequest {
        version: 1,
        request: 1,
        session: 7,
        raw: "de".into(),
        full_raw: "de".into(),
        seg_start: 0,
        confirmed: String::new(),
        scheme: Some("full_pinyin".into()),
        cycle_index: 0,
        allow_hint: false,
        client_config_version: 0,
        context_before_cursor: ctx.map(ToOwned::to_owned),
        app: Some("editor".into()),
        trace_context: None,
    }
}

#[test]
fn single_syllable_v2_uses_neural_topk_with_context_and_classic_without_context() {
    let tmp = std::env::temp_dir().join(format!(
        "otoha-single-syl-v2-{}",
        uuid::Uuid::new_v4()
    ));
    let _ = write_synthetic_v2_context_pack(&tmp);
    let mut pack = LoadedPack::load_with_backend(&tmp, BackendMode::Native).unwrap();
    assert!(pack.model.supports_context());

    let pinyin = PinyinEngine::build(
        &pack.lexicon,
        otoha_runtime::engine::pinyin::builtin_double_pinyin_defs()[0].clone(),
    );
    let mut cfg = RuntimeConfig::default();
    cfg.sanitize();
    let user_phrases = UserPhraseStore::load(tmp.join("user_phrases.json"));
    let mut lru = ComposeLruCache::new(64);
    let mut sessions = HashMap::new();

    // 1. 无前文：保持零推理经典词库快路径（的 > 得 > 地）
    let out_no_ctx = run_compose(
        &make_single_de_request(None),
        &cfg,
        false,
        &mut pack.model,
        &pack.lexicon,
        &pinyin,
        &pack.rules,
        &pack.policy,
        &user_phrases,
        None,
        &mut lru,
        &mut sessions,
        Instant::now(),
        &|| false,
    );
    assert!(!out_no_ctx.ran_neural);
    let texts_no_ctx: Vec<&str> = out_no_ctx.candidates.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts_no_ctx, vec!["的", "得", "地"]);
    assert!(out_no_ctx.top1_margin.is_none());

    // 2. 有有效前文且开启加密诊断追踪：触发单音节 V2 神经推理 Top-K 置顶（beam_width=2 -> 得, 地）并由词库去重补齐「的」
    cfg.trace_capture.enabled = true;
    cfg.trace_capture.recipient_public_key = "dummy-key-for-active-flag".into();
    cfg.trace_capture.recipient_fingerprint = "0".repeat(40);
    cfg.trace_capture.consent_manifest_version =
        otoha_protocol::types::TRACE_CONSENT_MANIFEST_VERSION;
    cfg.trace_capture.consented_at = Some("2026-12-12T00:00:00Z".into());
    let out_with_ctx = run_compose(
        &make_single_de_request(Some("跑")),
        &cfg,
        false,
        &mut pack.model,
        &pack.lexicon,
        &pinyin,
        &pack.rules,
        &pack.policy,
        &user_phrases,
        None,
        &mut lru,
        &mut sessions,
        Instant::now(),
        &|| false,
    );
    assert!(out_with_ctx.ran_neural);
    assert!(!out_with_ctx.all_cache_hit);
    let texts_with_ctx: Vec<&str> = out_with_ctx
        .candidates
        .iter()
        .map(|c| c.text.as_str())
        .collect();
    let sources_with_ctx: Vec<&str> = out_with_ctx
        .candidates
        .iter()
        .map(|c| c.source.as_str())
        .collect();
    assert_eq!(texts_with_ctx, vec!["得", "地", "的"]);
    assert_eq!(sources_with_ctx, vec!["otoha", "otoha_alt", "otoha_lex"]);
    assert!(
        out_with_ctx
            .top1_margin
            .is_some_and(|m| (m - 2.0).abs() < 1e-3),
        "单音节神经分差应约为 2.0，实际：{:?}",
        out_with_ctx.top1_margin
    );
    assert!(out_with_ctx.context_trace.is_some());
    assert_eq!(
        out_with_ctx
            .neural_hypotheses
            .as_ref()
            .map(Vec::len)
            .unwrap_or(0),
        2
    );

    // 3. 相同前文与音节二次请求应命中 LRU 缓存，结果保持一致
    let out_cached = run_compose(
        &make_single_de_request(Some("跑")),
        &cfg,
        false,
        &mut pack.model,
        &pack.lexicon,
        &pinyin,
        &pack.rules,
        &pack.policy,
        &user_phrases,
        None,
        &mut lru,
        &mut sessions,
        Instant::now(),
        &|| false,
    );
    assert!(out_cached.ran_neural);
    assert!(out_cached.all_cache_hit);
    assert_eq!(out_cached.candidates[0].text, "得");

    // 4. 隐私态必须强制跳过单音节神经上下文推理，退回经典词库顺序且不留追踪
    let out_private = run_compose(
        &make_single_de_request(Some("跑")),
        &cfg,
        true,
        &mut pack.model,
        &pack.lexicon,
        &pinyin,
        &pack.rules,
        &pack.policy,
        &user_phrases,
        None,
        &mut lru,
        &mut sessions,
        Instant::now(),
        &|| false,
    );
    assert!(!out_private.ran_neural);
    assert_eq!(out_private.candidates[0].text, "的");
    assert!(out_private.context_trace.is_none());
    assert!(out_private.neural_hypotheses.is_none());

    // 5. 用户自定义短语仍优先于单音节神经 Top-K
    let override_path = tmp.join("user_phrases_override.json");
    fs::write(
        &override_path,
        serde_json::to_vec(&vec![otoha_protocol::types::UserPhrase {
            id: "u1".into(),
            code: "de".into(),
            text: "自定义得".into(),
            weight: 100,
            scheme_filter: String::new(),
            enabled: true,
        }])
        .unwrap(),
    )
    .unwrap();
    let custom_store = UserPhraseStore::load(override_path);
    let out_user = run_compose(
        &make_single_de_request(Some("跑")),
        &cfg,
        false,
        &mut pack.model,
        &pack.lexicon,
        &pinyin,
        &pack.rules,
        &pack.policy,
        &custom_store,
        None,
        &mut lru,
        &mut sessions,
        Instant::now(),
        &|| false,
    );
    assert_eq!(out_user.candidates[0].text, "自定义得");
    assert_eq!(out_user.candidates[0].source, "otoha_user");
    assert_eq!(out_user.candidates[1].text, "得");
    assert_eq!(out_user.candidates[1].source, "otoha");

    let _ = fs::remove_dir_all(&tmp);
}
