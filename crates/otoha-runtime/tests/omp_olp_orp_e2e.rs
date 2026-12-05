//! OMP v2.0 + OLP v1.0（OLEX v2）+ ORP v1.0（Rhai）三标准跨包协同端到端集成测试。
//!
//! 许可证：GPL-3.0-or-later

use otoha_runtime::{
    engine::{
        lexicon::{
            LexiconStack,
            olex_v2::{
                BuilderPhraseEntry, BuilderSingleEntry, BuilderTombstoneEntry, FLAG_PROPER_NOUN,
                OlexV2Builder,
            },
        },
        neural::{BackendMode, LoadedPack},
        rules::{
            OrpCandidateFlags, OrpCandidateSnapshot, OrpCommitInput, OrpRuleStack, OrpRuntimeEnv,
        },
    },
    package::olp::OlpLoadMode,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

fn locate_local_test_model() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OTOHA_TEST_MODEL") {
        let pb = PathBuf::from(p);
        if pb.join("COMPLETE").is_file() {
            return Some(pb);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let pb = PathBuf::from(home).join(".local/share/otoha/model");
        if pb.join("COMPLETE").is_file() {
            return Some(pb);
        }
    }
    None
}

fn write_olp(dir: &Path) {
    let mut b = OlexV2Builder::new();
    b.singles.push(BuilderSingleEntry {
        syllable: "miao".into(),
        text: "喵".into(),
        weight: 500,
        entry_flags: 0,
        tags: vec!["acg".into()],
    });
    b.phrases_2_4.push(BuilderPhraseEntry {
        syllables: vec!["er".into(), "ci".into(), "yuan".into()],
        text: "二次元".into(),
        weight: 800,
        entry_flags: FLAG_PROPER_NOUN,
        tags: vec!["acg".into()],
    });
    b.long_phrases.push(BuilderPhraseEntry {
        syllables: vec![
            "wo".into(),
            "de".into(),
            "qing".into(),
            "chun".into(),
            "lian".into(),
            "ai".into(),
        ],
        text: "我的青春恋爱".into(),
        weight: 600,
        entry_flags: FLAG_PROPER_NOUN,
        tags: vec!["acg".into()],
    });
    b.s2t_map.push(("二次元".into(), "二次元".into()));
    b.s2t_map.push(("软件".into(), "軟體".into()));
    b.emoji_map.push(("喵".into(), "🐱 🐾".into()));
    b.tombstones.push(BuilderTombstoneEntry {
        text: "测试屏蔽".into(),
        syllables: None,
    });
    let olex = b.build_bytes().unwrap();
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("lexicon.olex"), &olex).unwrap();
    let sha = format!("{:x}", Sha256::digest(&olex));
    let manifest = serde_json::json!({
        "spec_version": "olp/1.0",
        "lexicon_id": "otoha-acg-e2e",
        "version": "1.0.0",
        "role": "domain",
        "required_capabilities": [
            "olex_v2",
            "abbr_index",
            "phrase_block_index",
            "long_phrases",
            "entry_tags",
            "tombstones",
            "s2t_map",
            "emoji_map"
        ],
        "compatibility": {
            "min_runtime_version": "0.4.2-rc.1",
            "syllable_normalization": "otoha_pinyin_v1"
        },
        "storage": {
            "file": "lexicon.olex",
            "olex_version": 2,
            "size_bytes": olex.len(),
            "sha256": sha,
            "page_align": 4096,
            "recommended_load_mode": "paged",
            "present_sections": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]
        },
        "weight_scale": {
            "norm_mode": "relative_boost",
            "default_priority": 200,
            "log_bias": 0.2,
            "max_boost": 2.0,
            "domain_tags": ["acg"]
        },
        "policy": null,
        "metadata": {
            "name": "ACG E2E",
            "license": "MIT"
        }
    });
    let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
    fs::write(dir.join("manifest.json"), &m_bytes).unwrap();
    fs::write(
        dir.join("COMPLETE"),
        format!("spec=olp/1.0\nmanifest_sha256={m_sha}\n"),
    )
    .unwrap();
}

fn write_orp(dir: &Path) {
    let lib_src = r#"
fn wants_meow(ctx) {
    ctx.env.app_category == "chat"
}
"#;
    let entry_src = r#"
import "lib/helper" as h;

fn on_init(cfg) {
    let cfg_data = pack_read_json("boost.json");
    #{ tag: cfg_data.tag, extra: cfg_data.extra }
}

fn on_decode_bias(ctx, req) {
    if !h::wants_meow(ctx) { return (); }
    let n = req.syllables.len();
    if n == 0 || req.syllables[n - 1] != "miao" { return (); }
    // 验证通过 lexicon_query 跨标准查询 OLP 词库栈
    let has_er = lex_has_word(["er", "ci", "yuan"], "二次元");
    let boost = if has_er { ctx.config.meow_boost } else { 0.0 };
    #{
        token_biases: [
            #{ pos: -1, char: "喵", delta: boost }
        ]
    }
}

fn on_candidates(ctx, candidates) {
    let adjs = [];
    for c in candidates {
        let tags = lex_tags(["er", "ci", "yuan"], c.text);
        if tags.contains(ctx.state.tag) {
            let em = lex_emoji("喵");
            let cmt = if em.len() > 0 { em[0] } else { "" };
            adjs.push(#{ id: c.id, score_delta: ctx.state.extra, comment: cmt });
        }
    }
    if adjs.is_empty() { () } else { #{ adjustments: adjs } }
}

fn on_commit(ctx, commit) {
    if ends_with(commit.text, "喵") {
        return commit.text + "~";
    }
    ()
}
"#;
    let data_json = r#"{"tag":"acg","extra":0.8}"#;
    fs::create_dir_all(dir.join("scripts/lib")).unwrap();
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("scripts/lib/helper.rhai"), lib_src).unwrap();
    fs::write(dir.join("scripts/meow.rhai"), entry_src).unwrap();
    fs::write(dir.join("data/boost.json"), data_json).unwrap();

    let mut files = serde_json::Map::new();
    for (rel, body) in [
        ("scripts/lib/helper.rhai", lib_src),
        ("scripts/meow.rhai", entry_src),
        ("data/boost.json", data_json),
    ] {
        files.insert(
            rel.to_owned(),
            serde_json::Value::String(format!("{:x}", Sha256::digest(body.as_bytes()))),
        );
    }

    let manifest = serde_json::json!({
        "spec_version": "orp/1.0",
        "rule_id": "otoha-meow-e2e",
        "version": "1.0.0",
        "required_capabilities": [
            "rhai_otoha_v1",
            "hook_decode_bias",
            "hook_candidates",
            "hook_commit",
            "lexicon_query",
            "pack_data"
        ],
        "compatibility": {
            "min_runtime_version": "0.4.2-rc.1",
            "rhai_api_version": 1,
            "syllable_normalization": "otoha_pinyin_v1"
        },
        "default_priority": 200,
        "permissions": ["read_app_context", "rewrite_commit"],
        "settings": [
            { "key": "meow_boost", "type": "float", "default": 6.0, "min": 0.0, "max": 8.0, "label": "喵偏置" }
        ],
        "scripts": [{
            "id": "meow",
            "path": "scripts/meow.rhai",
            "enabled_by_default": true,
            "priority": 100,
            "hooks": ["on_init", "on_decode_bias", "on_candidates", "on_commit"]
        }],
        "files": files,
        "metadata": {
            "name": "Meow E2E",
            "license": "MIT"
        }
    });
    let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
    fs::write(dir.join("manifest.json"), &m_bytes).unwrap();
    fs::write(
        dir.join("COMPLETE"),
        format!("spec=orp/1.0\nmanifest_sha256={m_sha}\n"),
    )
    .unwrap();
}

#[test]
fn olp_v1_and_orp_v1_cooperate_with_neural_beam_decode() {
    let tmp = std::env::temp_dir().join(format!("otoha-tri-e2e-{}", uuid::Uuid::new_v4()));
    let olp_dir = tmp.join("olp");
    let orp_dir = tmp.join("orp");
    write_olp(&olp_dir);
    write_orp(&orp_dir);

    let mut lex_stack = LexiconStack::empty();
    lex_stack
        .mount_olp_dir(&olp_dir, Some(OlpLoadMode::Paged), None, 0.0, true, true)
        .unwrap();
    let lex_arc = Arc::new(lex_stack);

    let mut rule_stack = OrpRuleStack::empty();
    rule_stack
        .mount_orp_dir(&orp_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();

    let env = OrpRuntimeEnv {
        focused_app: "wechat".into(),
        app_category: "chat".into(),
        ..OrpRuntimeEnv::default()
    };
    let syls: Vec<String> = ["jin", "tian", "hao", "lei", "miao"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let plan = rule_stack.run_on_decode_bias(
        &env,
        "jintianhaoleimiao",
        &syls,
        "",
        &[],
        3,
        Some(Arc::clone(&lex_arc)),
    );
    assert!((plan.token_biases[&(4, "喵".to_owned())] - 6.0).abs() < 1e-4);

    // 验证 ORP 经 lex_tags + lex_emoji 联动 OLP 词库栈精修候选
    let cands = vec![OrpCandidateSnapshot {
        id: 0,
        text: "二次元".into(),
        source: "lexicon".into(),
        consumed_syllables: 3,
        score: 2.0,
        tags: vec![],
        flags: OrpCandidateFlags::default(),
        comment: String::new(),
        pin_rank: None,
    }];
    let out_cands = rule_stack.run_on_candidates(
        &env,
        "erciyuan",
        &["er".into(), "ci".into(), "yuan".into()],
        "",
        &[],
        cands,
        Some(Arc::clone(&lex_arc)),
    );
    assert!((out_cands[0].score - 2.8).abs() < 1e-6);
    assert_eq!(out_cands[0].comment, "🐱");

    // 验证 rewrite_commit 权限生效
    let final_commit = rule_stack.run_on_commit(
        &env,
        &OrpCommitInput {
            text: "今天好累喵".into(),
            source: "neural".into(),
            raw_input: "jintianhaoleimiao".into(),
        },
        Some(Arc::clone(&lex_arc)),
    );
    assert_eq!(final_commit, "今天好累喵~");

    // 若本机存在真实模型，端到端验证 ORP on_decode_bias 真实驱动神经网络束搜索将尾字偏向「喵」
    if let Some(model_dir) = locate_local_test_model() {
        let mut pack = LoadedPack::load_with_backend(&model_dir, BackendMode::Native).unwrap();
        let res = pack
            .model
            .predict_with_context_and_orp(
                0,
                None,
                &syls,
                None,
                None,
                None,
                None,
                Some(&plan),
                || false,
            )
            .unwrap();
        assert!(!res.hypotheses.is_empty());
        assert!(
            res.hypotheses[0].score.is_finite(),
            "ORP 偏置注入后得分必须有限无 NaN"
        );
        assert!(
            res.hypotheses[0].text.ends_with('喵'),
            "注入 +6.0 Logit 偏置后 Top-1 应以「喵」结尾，实际：{}",
            res.hypotheses[0].text
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}
