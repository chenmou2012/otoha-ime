//! 纯 Rust SIMD 原生推理后端与 ONNX Runtime 端到端数值等价性集成测试。
//!
//! 需通过环境变量 `OTOHA_TEST_MODEL` 指定已导出的 `context_v2` OMP 模型包目录；
//! 未设置该环境变量时测试自动跳过，确保无模型权重的 CI 环境稳定通过。
//!
//! 许可证：GPL-3.0-or-later

use otoha_runtime::engine::neural::{BackendMode, LoadedPack};
use std::{path::Path, time::Instant};

fn split_py(s: &str) -> Vec<String> {
    s.split_whitespace().map(ToOwned::to_owned).collect()
}

fn load_with_backend(
    dir: &Path,
    mode: BackendMode,
    beam: usize,
) -> (otoha_runtime::engine::neural::Model, f64) {
    let t0 = Instant::now();
    let mut pack = LoadedPack::load_with_backend(dir, mode).expect("加载 OMP 模型包失败");
    pack.model.set_beam_width(beam);
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        pack.model.backend_name(),
        mode.as_str(),
        "预期后端 {}，实际激活 {}",
        mode.as_str(),
        pack.model.backend_name()
    );
    (pack.model, load_ms)
}

#[test]
fn native_matches_ort_across_all_v2_scenarios() {
    let Ok(model_dir_str) = std::env::var("OTOHA_TEST_MODEL") else {
        eprintln!("跳过 native_parity：未设置 OTOHA_TEST_MODEL");
        return;
    };
    let model_dir = Path::new(&model_dir_str);
    assert!(model_dir.is_dir(), "OTOHA_TEST_MODEL 目录不存在：{model_dir_str}");

    let (mut ort_model, ort_load_ms) = load_with_backend(model_dir, BackendMode::Ort, 3);
    let (mut native_model, native_load_ms) = load_with_backend(model_dir, BackendMode::Native, 3);
    eprintln!(
        "[LOAD] ORT={ort_load_ms:.2} ms | Native={native_load_ms:.2} ms (提速 {:.2}x)",
        ort_load_ms / native_load_ms.max(0.001)
    );

    // 1. 0-ctx / C>0 冷预填 / 增量追加 / 退格截断 / 长文档迟滞滑窗全场景
    let long_ctx_a = "今天下午两点半在三楼会议室召开本季度的架构评审会，请各位后端和前端工程师提前把接口变更清单和压测报告整理好发到群里，方便大家提前阅读讨论。";
    let long_ctx_b = format!("{long_ctx_a}另外测试环境已经升级到最新版本，");
    let cases: Vec<(&str, u64, Option<&str>, &str, bool)> = vec![
        ("0-ctx 短句", 1, None, "ni hao shi jie", false),
        ("0-ctx 中句", 1, None, "jin tian tian qi zhen bu cuo", false),
        ("0-ctx 长句", 1, None, "wo men ming tian shang wu qu kai hui tao lun fang an", false),
        ("C>0 首次冷预填", 2, Some("我昨天刚买了一台新电脑，"), "xian zai zhun bei an zhuang xi tong", false),
        ("C>0 增量追加", 2, Some("我昨天刚买了一台新电脑，运行速度非常快，"), "xian zai zhun bei an zhuang xi tong", false),
        ("C>0 退格截断", 2, Some("我昨天刚买了一台新电脑，"), "xian zai zhun bei an zhuang xi tong", false),
        ("C>0 繁体归一", 3, Some("電腦硬體升級之後，"), "xing neng ti sheng hen ming xian", false),
        ("C>0 含标点与英文", 4, Some("在 Linux 下编译 Rust 项目时，"), "xu yao jian cha yi lai ban ben", false),
        ("C>0 长文档首次(>64)", 5, Some(long_ctx_a), "qing da jia zhun shi can jia", false),
        ("C>0 长文档增量(>64)", 5, Some(long_ctx_b.as_str()), "ke yi zhi jie kai shi yan zheng", false),
        ("0-ctx 切回", 2, None, "gong si jin tian fa gong zi le", true),
    ];

    let mut max_score_diff = 0.0f32;
    let mut top1_matches = 0usize;
    let total_cases = cases.len();

    for (label, sid, ctx, py_str, reset) in &cases {
        if *reset {
            ort_model.clear_context_session(*sid);
            native_model.clear_context_session(*sid);
        }
        let py = split_py(py_str);
        let ort_out = ort_model
            .predict_with_context(*sid, *ctx, &py, None, None, None, None, || false)
            .expect("ORT 推理失败");
        let nat_out = native_model
            .predict_with_context(*sid, *ctx, &py, None, None, None, None, || false)
            .expect("Native 推理失败");
        let o0 = &ort_out.hypotheses[0];
        let n0 = &nat_out.hypotheses[0];
        let diff = (o0.score - n0.score).abs();
        if diff > max_score_diff {
            max_score_diff = diff;
        }
        if o0.text == n0.text {
            top1_matches += 1;
        }
        eprintln!(
            "[CASE] {label:22} | ORT='{}' ({:.4}) | Native='{}' ({:.4}) | Δscore={:.5}",
            o0.text, o0.score, n0.text, n0.score, diff
        );
        assert!(
            diff < 0.25,
            "场景 [{label}] 分数偏差过大：ORT={} ({:.4}) vs Native={} ({:.4}), Δ={:.5}",
            o0.text,
            o0.score,
            n0.text,
            n0.score,
            diff
        );
    }
    assert_eq!(
        top1_matches, total_cases,
        "Top-1 文本一致率不足：{top1_matches}/{total_cases}"
    );

    // 2. 验证 B=1 / B=3 / B=5 三档束宽与预热/清零接口
    for beam in [1usize, 3, 5] {
        ort_model.set_beam_width(beam);
        native_model.set_beam_width(beam);
        let py = split_py("wo men jin tian qu chi huo guo");
        let ctx_text = "下班以后大家打算一起聚餐，";
        let ctx = Some(ctx_text);
        ort_model.warmup_context(99, ctx_text).unwrap();
        native_model.warmup_context(99, ctx_text).unwrap();

        let t_o = Instant::now();
        let mut o_res = None;
        for _ in 0..10 {
            o_res = Some(
                ort_model
                    .predict_with_context(99, ctx, &py, None, None, None, None, || false)
                    .unwrap(),
            );
        }
        let ort_ms = t_o.elapsed().as_secs_f64() * 1000.0 / 10.0;

        let t_n = Instant::now();
        let mut n_res = None;
        for _ in 0..10 {
            n_res = Some(
                native_model
                    .predict_with_context(99, ctx, &py, None, None, None, None, || false)
                    .unwrap(),
            );
        }
        let nat_ms = t_n.elapsed().as_secs_f64() * 1000.0 / 10.0;

        let o0 = &o_res.unwrap().hypotheses[0];
        let n0 = &n_res.unwrap().hypotheses[0];
        let diff = (o0.score - n0.score).abs();
        eprintln!(
            "[BEAM={beam}] ORT={ort_ms:.2} ms ('{}' {:.4}) | Native={nat_ms:.2} ms ('{}' {:.4}) | 提速={:.2}x | Δscore={:.5}",
            o0.text,
            o0.score,
            n0.text,
            n0.score,
            ort_ms / nat_ms.max(0.001),
            diff
        );
        assert_eq!(o0.text, n0.text, "B={beam} Top-1 不一致");
        assert!(diff < 0.25, "B={beam} 分数偏差过大：{diff}");
    }

    // 3. 回归验证：clear_all_context_caches() 擦除缓存后再次推理（0-ctx 与 C>0）不得越界且仍与 ORT 一致
    ort_model.clear_all_context_caches();
    native_model.clear_all_context_caches();
    let py_after = split_py("ni hao shi jie");
    let ort_after_0 = ort_model
        .predict_with_context(10, None, &py_after, None, None, None, None, || false)
        .expect("清零后 ORT 0-ctx 推理失败");
    let nat_after_0 = native_model
        .predict_with_context(10, None, &py_after, None, None, None, None, || false)
        .expect("清零后 Native 0-ctx 推理失败");
    assert_eq!(
        ort_after_0.hypotheses[0].text, nat_after_0.hypotheses[0].text,
        "清零后 0-ctx 推理结果不一致"
    );
    let ctx_after = Some("我们在化学实验室里做");
    let py_ctx_after = split_py("shi yan");
    let ort_after_ctx = ort_model
        .predict_with_context(11, ctx_after, &py_ctx_after, None, None, None, None, || false)
        .expect("清零后 ORT C>0 推理失败");
    let nat_after_ctx = native_model
        .predict_with_context(11, ctx_after, &py_ctx_after, None, None, None, None, || false)
        .expect("清零后 Native C>0 推理失败");
    assert_eq!(
        ort_after_ctx.hypotheses[0].text, nat_after_ctx.hypotheses[0].text,
        "清零后 C>0 推理结果不一致"
    );

    eprintln!("[PASS] 全部 {total_cases} 组场景、B=1/3/5 与清零后复推等价性通过，最大 Δscore={max_score_diff:.5}");
}
