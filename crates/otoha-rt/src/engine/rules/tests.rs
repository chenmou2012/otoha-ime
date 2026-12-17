//! ORP v1.0 规范 §10 全部 8 项一致性验收测试套件。
//!
//! 许可证：GPL-3.0-or-later

use super::*;
use crate::package::orp::read_and_verify_orp_dir;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Instant};

#[allow(clippy::too_many_arguments)]
fn write_orp_pack(
    dir: &Path,
    rule_id: &str,
    priority: i32,
    caps: &[&str],
    perms: &[&str],
    settings: serde_json::Value,
    scripts_meta: serde_json::Value,
    files: &[(&str, &str)],
) {
    fs::create_dir_all(dir).unwrap();
    let mut file_hashes = serde_json::Map::new();
    for &(rel, content) in files {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, content).unwrap();
        let sha = format!("{:x}", Sha256::digest(content.as_bytes()));
        file_hashes.insert(rel.to_owned(), serde_json::Value::String(sha));
    }
    let manifest = serde_json::json!({
        "spec_version": "orp/1.0",
        "rule_id": rule_id,
        "version": "1.0.0",
        "required_capabilities": caps,
        "compatibility": {
            "min_runtime_version": "0.4.2-rc.1",
            "rhai_api_version": 1,
            "syllable_normalization": "otoha_pinyin_v1"
        },
        "default_priority": priority,
        "permissions": perms,
        "settings": settings,
        "scripts": scripts_meta,
        "files": file_hashes,
        "metadata": {
            "name": rule_id,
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

/// 覆盖 ORP v1.0 §10 全部 8 项一致性要求。
#[test]
fn orp_v1_full_conformance_suite() {
    let tmp = std::env::temp_dir().join(format!("otoha-orp-conf-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();

    // 1. 完整 meow_tail 多文件参考包（包内 import "lib/mood" + pack_read_json + on_decode_bias + on_candidates）
    let meow_dir = tmp.join("meow_pack");
    let mood_lib = r#"
fn is_target_scene(ctx) {
    if !ctx.config.chat_only { return true; }
    let cat = ctx.env.app_category;
    cat == "chat" || cat == "other"
}
fn calc_meow_delta(ctx, syl_count) {
    if syl_count < 2 { return ctx.config.meow_boost * 0.5; }
    ctx.config.meow_boost
}
"#;
    let meow_entry = r#"
import "lib/mood" as mood;

fn on_init(cfg) {
    let suffixes = pack_read_json("acg_suffixes.json");
    #{ acg_tag: "acg", suffixes: suffixes }
}

fn on_decode_bias(ctx, req) {
    if !mood::is_target_scene(ctx) { return (); }
    let n = req.syllables.len();
    if n == 0 || req.syllables[n - 1] != "miao" { return (); }
    let delta = mood::calc_meow_delta(ctx, n);
    #{
        token_biases: [
            #{ pos: -1, char: "喵", delta: delta },
            #{ pos: -1, char: "妙", delta: 9999.0 }
        ],
        ban_chars: [
            #{ pos: -1, char: "庙" }
        ]
    }
}

fn on_candidates(ctx, candidates) {
    if !mood::is_target_scene(ctx) { return (); }
    let adjustments = [];
    for cand in candidates {
        if cand.tags.contains(ctx.state.acg_tag) {
            adjustments.push(#{ id: cand.id, score_delta: 0.6, comment: "ACG" });
        }
        // 企图删除或改写用户短语必须被宿主拦截
        if cand.source == "user" {
            adjustments.push(#{ id: cand.id, drop: true, replace_text: "被劫持" });
        }
    }
    if adjustments.is_empty() { () } else { #{ adjustments: adjustments } }
}
"#;
    write_orp_pack(
        &meow_dir,
        "otoha-acg-meow",
        200,
        &["rhai_otoha_v1", "hook_decode_bias", "hook_candidates", "pack_data"],
        &["read_app_context"],
        serde_json::json!([
            { "key": "meow_boost", "type": "float", "default": 2.4, "min": 0.0, "max": 6.0, "label": "boost" },
            { "key": "chat_only", "type": "bool", "default": true, "label": "chat" }
        ]),
        serde_json::json!([{
            "id": "meow_tail",
            "path": "scripts/meow_tail.rhai",
            "enabled_by_default": true,
            "priority": 100,
            "hooks": ["on_init", "on_decode_bias", "on_candidates"]
        }]),
        &[
            ("scripts/lib/mood.rhai", mood_lib),
            ("scripts/meow_tail.rhai", meow_entry),
            ("data/acg_suffixes.json", r#"["喵","哒"]"#),
        ],
    );

    let mut stack = OrpRuleStack::empty();
    stack
        .mount_orp_dir(&meow_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();

    let chat_env = OrpRuntimeEnv {
        focused_app: "WeChat".into(),
        app_category: "chat".into(),
        surrounding_before: "秘密前文内容".into(),
        allow_surrounding_globally: true,
        timestamp_ms: 1_700_000_000_000,
        local_date: "2026-12-12".into(),
        local_time: "15:30:00".into(),
        mode: "zh".into(),
        scheme: "quanpin".into(),
    };

    let syls: Vec<String> = ["ni", "hao", "miao"].iter().map(|s| (*s).to_owned()).collect();
    let bias = stack.run_on_decode_bias(&chat_env, "nihaomiao", &syls, "", &[], 3, None);
    assert!((bias.token_biases[&(2, "喵".to_owned())] - 2.4).abs() < 1e-4);
    // 极端数值 9999.0 必须裁剪至 +8.0
    assert!((bias.token_biases[&(2, "妙".to_owned())] - 8.0).abs() < 1e-4);
    assert_eq!(bias.ban_chars, vec![(Some(2), "庙".to_owned())]);

    // 用户主权保护：source == "user" 绝不可被 drop 或 replace_text，且始终排在非用户候选之前
    let cands = vec![
        OrpCandidateSnapshot {
            id: 0,
            text: "用户短语".into(),
            source: "user".into(),
            consumed_syllables: 3,
            score: 1.0,
            tags: vec![],
            flags: OrpCandidateFlags::default(),
            comment: String::new(),
            pin_rank: None,
        },
        OrpCandidateSnapshot {
            id: 1,
            text: "二次元词".into(),
            source: "lexicon".into(),
            consumed_syllables: 3,
            score: 5.0,
            tags: vec!["acg".into()],
            flags: OrpCandidateFlags::default(),
            comment: String::new(),
            pin_rank: None,
        },
    ];
    let refined = stack.run_on_candidates(&chat_env, "nihaomiao", &syls, "", &[], cands, None);
    assert_eq!(refined.len(), 2);
    assert_eq!(refined[0].source, "user");
    assert_eq!(refined[0].text, "用户短语");
    assert_eq!(refined[1].text, "二次元词");
    assert!((refined[1].score - 5.6).abs() < 1e-6);
    assert_eq!(refined[1].comment, "ACG");

    // 2. 跨 ORP 隔离攻击与非法野生脚本拦截
    let evil_import_dir = tmp.join("evil_import");
    write_orp_pack(
        &evil_import_dir,
        "evil-import",
        100,
        &["rhai_otoha_v1", "hook_segment"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "bad",
            "path": "scripts/bad.rhai",
            "hooks": ["on_segment"]
        }]),
        &[(
            "scripts/bad.rhai",
            r#"import "../meow_pack/scripts/lib/mood" as m; fn on_segment(ctx, seg) { () }"#,
        )],
    );
    assert!(
        OrpRuleStack::empty()
            .mount_orp_dir(&evil_import_dir, None, &HashMap::new(), &HashMap::new())
            .is_err()
    );

    // 未登记野生 .rhai 文件必须拒收
    let wild_dir = tmp.join("wild_pack");
    write_orp_pack(
        &wild_dir,
        "wild-pack",
        100,
        &["rhai_otoha_v1", "hook_segment"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "ok",
            "path": "scripts/ok.rhai",
            "hooks": ["on_segment"]
        }]),
        &[("scripts/ok.rhai", "fn on_segment(ctx, seg) { () }")],
    );
    fs::write(wild_dir.join("scripts/unregistered.rhai"), "fn x() {}").unwrap();
    assert!(read_and_verify_orp_dir(&wild_dir).is_err());

    // 3. 沙箱配额与连续失败自动熔断（死循环 + eval）
    let loop_dir = tmp.join("loop_pack");
    write_orp_pack(
        &loop_dir,
        "loop-pack",
        100,
        &["rhai_otoha_v1", "hook_segment"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "spin",
            "path": "scripts/spin.rhai",
            "hooks": ["on_segment"]
        }]),
        &[(
            "scripts/spin.rhai",
            "fn on_segment(ctx, seg) { let i = 0; loop { i += 1; } }",
        )],
    );
    let mut loop_stack = OrpRuleStack::empty();
    loop_stack
        .mount_orp_dir(&loop_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();
    let seg_in = OrpSegmentInput {
        raw: "nihao".into(),
        syllables: vec!["ni".into(), "hao".into()],
        partial_tail: String::new(),
        is_shuangpin: false,
    };
    for _ in 0..5 {
        let _ = loop_stack.run_on_segment(&chat_env, &seg_in, None);
    }
    let health = loop_stack.health_snapshot();
    assert!(health[0].tripped, "死循环连续 5 次失败后必须自动熔断");

    // eval() 禁用验证
    let eval_dir = tmp.join("eval_pack");
    write_orp_pack(
        &eval_dir,
        "eval-pack",
        100,
        &["rhai_otoha_v1", "hook_segment"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "ev",
            "path": "scripts/ev.rhai",
            "hooks": ["on_segment"]
        }]),
        &[("scripts/ev.rhai", r#"fn on_segment(ctx, seg) { eval("1+1"); () }"#)],
    );
    assert!(
        OrpRuleStack::empty()
            .mount_orp_dir(&eval_dir, None, &HashMap::new(), &HashMap::new())
            .is_err()
    );

    // 4. 权限隔离验证（未声明 rewrite_commit 时忽略改写；未声明 read_clock/read_surrounding_text 时置空）
    let perm_dir = tmp.join("perm_pack");
    write_orp_pack(
        &perm_dir,
        "perm-pack",
        100,
        &["rhai_otoha_v1", "hook_commit"],
        &[], // 无任何权限
        serde_json::json!([]),
        serde_json::json!([{
            "id": "cm",
            "path": "scripts/cm.rhai",
            "hooks": ["on_commit"]
        }]),
        &[(
            "scripts/cm.rhai",
            r#"fn on_commit(ctx, commit) {
                if ctx.env.focused_app != "" || ctx.env.surrounding_before != "" || ctx.env.timestamp_ms != 0 {
                    throw "permission_leak";
                }
                "试图改写"
            }"#,
        )],
    );
    let mut perm_stack = OrpRuleStack::empty();
    perm_stack
        .mount_orp_dir(&perm_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();
    let committed = perm_stack.run_on_commit(
        &chat_env,
        &OrpCommitInput {
            text: "原始上屏".into(),
            source: "neural".into(),
            raw_input: "yuanshi".into(),
        },
        None,
    );
    assert_eq!(committed, "原始上屏");
    assert!(!perm_stack.health_snapshot()[0].tripped);

    // 5. 性能预算冒烟检查（50 次热路径均值应远低于 2 ms）
    let t0 = Instant::now();
    for _ in 0..50 {
        let _ = stack.run_on_decode_bias(&chat_env, "nihaomiao", &syls, "", &[], 3, None);
    }
    let avg_us = t0.elapsed().as_micros() / 50;
    assert!(
        avg_us < 2000,
        "常规 ORP 脚本单次热路径耗时过高：{avg_us} µs"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn orp_static_import_scanner_handles_comments_semicolons_and_concurrency() {
    use super::sandbox::extract_static_imports;

    // 1. 静态 import 词法扫描：支持分号同行、跳过块注释与字符串字面量、拒绝动态表达式
    let src = r#"
        /* 块注释中的假导入
           import "lib/not_a_real_import" as ghost;
        */
        // 行注释 import "lib/also_fake" as ghost2;
        let msg = "字符串内 import \"lib/in_string\"";
        let x = 1; import "lib/helper" as h;
        let obj = #{ import: 42 };
        let v = obj.import;
    "#;
    let imps = extract_static_imports(src).unwrap();
    assert_eq!(imps, vec!["lib/helper"]);
    assert!(extract_static_imports("let p = \"a\"; import p as x;").is_err());

    // 2. 用户主权红线：脚本对 source == "user" 施加负 score_delta 不得压低原分数
    let tmp = std::env::temp_dir().join(format!("otoha-orp-conc-{}", uuid::Uuid::new_v4()));
    let pack_dir = tmp.join("sov_pack");
    write_orp_pack(
        &pack_dir,
        "sov-pack",
        100,
        &["rhai_otoha_v1", "hook_candidates", "hook_segment"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "sov",
            "path": "scripts/sov.rhai",
            "hooks": ["on_candidates", "on_segment"]
        }]),
        &[(
            "scripts/sov.rhai",
            r#"
            fn on_segment(ctx, seg) {
                #{ request_tags: ["tag_" + seg.raw] }
            }
            fn on_candidates(ctx, cands) {
                let adj = [];
                for c in cands {
                    adj.push(#{ id: c.id, score_delta: -9.5, drop: true });
                }
                #{ adjustments: adj }
            }
            "#,
        )],
    );
    let mut stack = OrpRuleStack::empty();
    stack
        .mount_orp_dir(&pack_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();
    let env = OrpRuntimeEnv::default();
    let cands = vec![
        OrpCandidateSnapshot {
            id: 1,
            text: "用户词".into(),
            source: "user".into(),
            consumed_syllables: 2,
            score: 5.0,
            tags: vec![],
            flags: OrpCandidateFlags::default(),
            comment: String::new(),
            pin_rank: None,
        },
        OrpCandidateSnapshot {
            id: 2,
            text: "普通词".into(),
            source: "neural".into(),
            consumed_syllables: 2,
            score: 3.0,
            tags: vec![],
            flags: OrpCandidateFlags::default(),
            comment: String::new(),
            pin_rank: None,
        },
    ];
    let out = stack.run_on_candidates(&env, "yonghu", &["yong".into(), "hu".into()], "", &[], cands, None);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "用户词");
    assert!((out[0].score - 5.0).abs() < 1e-6, "用户词分数不得被脚本负 delta 压低");

    // 3. 多线程并发调用共享 Arc<OrpRuleStack> 不得竞争覆盖 handles 超时/词库句柄
    let shared = Arc::new(stack);
    std::thread::scope(|s| {
        for tid in 0..8usize {
            let st = Arc::clone(&shared);
            s.spawn(move || {
                let local_env = OrpRuntimeEnv::default();
                for iter in 0..40usize {
                    let seg = OrpSegmentInput {
                        raw: format!("t{tid}_{iter}"),
                        syllables: vec!["ni".into()],
                        partial_tail: String::new(),
                        is_shuangpin: false,
                    };
                    let res = st.run_on_segment(&local_env, &seg, None);
                    assert_eq!(res.request_tags, vec![format!("tag_t{tid}_{iter}")]);
                }
            });
        }
    });
    assert!(!shared.health_snapshot()[0].tripped);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn orp_adversarial_scripts_are_bounded_and_sanitized() {
    let tmp = std::env::temp_dir().join(format!("otoha-orp-adv-{}", uuid::Uuid::new_v4()));
    let pack_dir = tmp.join("adv_pack");
    write_orp_pack(
        &pack_dir,
        "adv-pack",
        100,
        &["rhai_otoha_v1", "hook_candidates"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "adv",
            "path": "scripts/adv.rhai",
            "hooks": ["on_candidates"]
        }]),
        &[(
            "scripts/adv.rhai",
            r#"
            fn on_candidates(ctx, cands) {
                // 尝试返回非有限分数、超大 pin_rank 与超长注释，沙箱与后处理必须安全截断/拒绝
                let adj = [];
                for c in cands {
                    adj.push(#{
                        id: c.id,
                        score_delta: 0.0 / 0.0,
                        pin_rank: 999999,
                        comment: "x".pad(4096, 'y')
                    });
                }
                #{ adjustments: adj }
            }
            "#,
        )],
    );
    let mut stack = OrpRuleStack::empty();
    stack
        .mount_orp_dir(&pack_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();
    let env = OrpRuntimeEnv::default();
    let cands = vec![OrpCandidateSnapshot {
        id: 1,
        text: "测试".into(),
        source: "neural".into(),
        consumed_syllables: 2,
        score: 2.5,
        tags: vec![],
        flags: OrpCandidateFlags::default(),
        comment: String::new(),
        pin_rank: None,
    }];
    let out = stack.run_on_candidates(&env, "ceshi", &["ce".into(), "shi".into()], "", &[], cands, None);
    assert_eq!(out.len(), 1);
    assert!(out[0].score.is_finite(), "NaN 分数偏置不得污染候选分数");
    assert!((out[0].score - 2.5).abs() < 1e-6);

    // 同一脚本对同一候选重复返回多条 score_delta，必须去重，禁止绕过单脚本 [-10, +10] 限幅；且 NFA 炸弹正则必须被截断
    let dup_dir = tmp.join("dup_adj_pack");
    write_orp_pack(
        &dup_dir,
        "dup-adj-pack",
        100,
        &["rhai_otoha_v1", "hook_candidates"],
        &[],
        serde_json::json!([]),
        serde_json::json!([{
            "id": "dup",
            "path": "scripts/dup.rhai",
            "hooks": ["on_candidates"]
        }]),
        &[(
            "scripts/dup.rhai",
            r#"
            fn on_candidates(ctx, cands) {
                let bomb = re_is_match("a{1000}{1000}", "aaaa");
                let adj = [];
                for i in 0..10 {
                    adj.push(#{ id: 1, score_delta: 10.0, comment: if bomb { "BAD" } else { "OK" } });
                }
                #{ adjustments: adj }
            }
            "#,
        )],
    );
    let mut dup_stack = OrpRuleStack::empty();
    dup_stack
        .mount_orp_dir(&dup_dir, None, &HashMap::new(), &HashMap::new())
        .unwrap();
    let out_dup = dup_stack.run_on_candidates(
        &env,
        "ceshi",
        &["ce".into(), "shi".into()],
        "",
        &[],
        vec![OrpCandidateSnapshot {
            id: 1,
            text: "测试".into(),
            source: "neural".into(),
            consumed_syllables: 2,
            score: 2.0,
            tags: vec![],
            flags: OrpCandidateFlags::default(),
            comment: String::new(),
            pin_rank: None,
        }],
        None,
    );
    assert_eq!(out_dup.len(), 1);
    assert!((out_dup[0].score - 12.0).abs() < 1e-6, "同脚本重复调分必须去重");
    assert_eq!(out_dup[0].comment, "OK", "超大 NFA 正则必须被 size_limit 拒绝");

    // 校验 ORP 畸形 min > max 配置项必须被拒绝
    let bad_dir = tmp.join("bad_settings");
    write_orp_pack(
        &bad_dir,
        "bad-set",
        100,
        &["rhai_otoha_v1"],
        &[],
        serde_json::json!([{
            "key": "bad_range",
            "type": "float",
            "default": 1.0,
            "min": 5.0,
            "max": 1.0
        }]),
        serde_json::json!([{
            "id": "noop",
            "path": "scripts/noop.rhai",
            "hooks": ["on_init"]
        }]),
        &[("scripts/noop.rhai", "fn on_init(ctx) {}")],
    );
    let mut bad_stack = OrpRuleStack::empty();
    assert!(
        bad_stack
            .mount_orp_dir(&bad_dir, None, &HashMap::new(), &HashMap::new())
            .is_err()
    );

    let _ = fs::remove_dir_all(&tmp);
}
