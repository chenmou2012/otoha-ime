//! Linux 环境体检（守护进程、OMP v2.0 模型包、内嵌词库、纯 Rust 原生 SIMD 推理引擎、Fcitx5 插件、后台轮询更新器与本地存储）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    daemon::state::RuntimeState,
    inference::list_models_multi,
    model_spec::RUNTIME_VERSION,
    stats::default_stats_path,
};
use serde_json::{Value, json};
use std::path::PathBuf;

/// 生成供 Otoha Studio 与 CLI 展示的结构化系统体检报告。
pub fn build_diagnostics(shared: &RuntimeState) -> Value {
    let (_, cfg) = shared.config_store.snapshot();
    let meta = shared.snapshot_meta();
    let models = list_models_multi(
        &shared.model_search_dirs,
        &meta.model_id,
        &meta.model_version,
    );
    let (lex_info, has_rules) = shared.snapshot_lexicon_info();
    let compat_count = models.iter().filter(|m| m.compatible).count();
    let phrase_count = shared.user_phrases.list().len();
    let stats_path = default_stats_path();
    let stats_ok = stats_path.is_file();
    let learning_status = shared
        .learning_store
        .status(cfg.learning_enabled, cfg.privacy_mode);

    let (adapter_ok, adapter_detail, adapter_hint, schema_ok, schema_detail, schema_hint) = {
        let home = std::env::var("HOME").unwrap_or_default();
        let native_candidates = [
            PathBuf::from(&home).join(".otoha/fcitx5/libotoha.so"),
            PathBuf::from(&home).join(".local/lib/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib64/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib/x86_64-linux-gnu/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib/aarch64-linux-gnu/fcitx5/libotoha.so"),
            PathBuf::from("/usr/local/lib/fcitx5/libotoha.so"),
        ];
        if let Some(native_so) = native_candidates.iter().find(|p| p.is_file()) {
            (
                true,
                format!("原生直连插件 fcitx5-otoha 已就绪（{}）", native_so.display()),
                String::new(),
                true,
                "使用原生 fcitx5-otoha 直连协议（免部署 Rime 方案，零冲突共存）".to_owned(),
                String::new(),
            )
        } else {
            (
                false,
                "未检测到原生 Fcitx5 插件 libotoha.so".to_owned(),
                "请通过系统软件源安装 fcitx5-otoha，或从 frontends/fcitx5 编译安装".to_owned(),
                false,
                "尚未安装原生 fcitx5-otoha 插件".to_owned(),
                "通过系统软件源安装 fcitx5-otoha，并在 fcitx5-configtool 中添加「Otoha（音羽）」"
                    .to_owned(),
            )
        }
    };

    let (model_status, model_detail, model_hint) = if meta.ready {
        (
            "ok",
            format!(
                "{}（OMP {} · RT>={} · 共 {} 个本地模型包，其中 {} 个兼容）",
                meta.model_id,
                meta.spec_version,
                meta.min_runtime_version,
                models.len(),
                compat_count
            ),
            "",
        )
    } else {
        (
            "warn",
            format!(
                "待机模式：当前未激活模型包（共发现 {} 个本地模型包，其中 {} 个兼容）",
                models.len(),
                compat_count
            ),
            "请在 Otoha Studio「推理引擎」页下载或导入 OMP v2.0 模型包",
        )
    };

    let (lex_status, lex_detail, lex_hint) = match &lex_info {
        Some(li) => (
            "ok",
            format!(
                "随 OMP v2.0 强制内嵌常驻内存 · {:.2} MiB · {} 单字 / {} 词组 / {} 简繁{}",
                li.size_bytes as f64 / 1048576.0,
                li.single_chars,
                li.phrases_2_4,
                li.s2t_entries,
                if has_rules { " · 含规则叠加" } else { "" }
            ),
            "",
        ),
        None if !meta.ready => (
            "warn",
            "待机模式：基础词库随 OMP v2.0 模型包强制一体化封装，导入模型包后自动就绪".to_owned(),
            "请在 Otoha Studio「推理引擎」页导入 OMP v2.0 模型包",
        ),
        None => (
            "error",
            "模型已激活但未加载内嵌 OLEX v1 词库".to_owned(),
            "请重新校验或重新导入当前 .omp 模型包",
        ),
    };

    let checks = vec![
        json!({
            "id": "daemon",
            "title": "OtohaRuntime 统一守护进程",
            "status": "ok",
            "detail": format!(
                "v{} · {}运行 {} 秒 · 端点 {} · 后台更新轮询 {}",
                RUNTIME_VERSION,
                if meta.ready { "在线" } else { "待机" },
                shared.started_at.elapsed().as_secs(),
                shared.endpoint,
                if shared.updater.is_background_poller_active() { "已激活（6h）" } else { "未启动" }
            ),
            "hint": ""
        }),
        json!({
            "id": "model",
            "title": "OMP v2.0 神经整句模型包",
            "status": model_status,
            "detail": model_detail,
            "hint": model_hint
        }),
        json!({
            "id": "lexicon",
            "title": "内嵌 OLEX v1 基础词库",
            "status": lex_status,
            "detail": lex_detail,
            "hint": lex_hint
        }),
        json!({
            "id": "native_engine",
            "title": "纯 Rust 原生 SIMD 推理引擎（otoha-rt）",
            "status": "ok",
            "detail": "原生 AVX2/NEON Safetensors + W4A8/W8 推理内核（零 ONNX Runtime 外部依赖）",
            "hint": ""
        }),
        json!({
            "id": "scheme",
            "title": "输入方案与切分器",
            "status": "ok",
            "detail": format!(
                "当前方案：{} · 繁体输出：{}",
                cfg.input_scheme,
                if cfg.traditional_chinese { "开启" } else { "关闭" }
            ),
            "hint": ""
        }),
        json!({
            "id": "rime_schema",
            "title": "输入法前端协议",
            "status": if schema_ok { "ok" } else { "warn" },
            "detail": schema_detail,
            "hint": schema_hint
        }),
        json!({
            "id": "rime_adapter",
            "title": "前端输入法接入层",
            "status": if adapter_ok { "ok" } else { "warn" },
            "detail": adapter_detail,
            "hint": adapter_hint
        }),
        json!({
            "id": "storage",
            "title": "本地隐私、习惯学习与用户短语",
            "status": if stats_ok || learning_status.privacy_mode { "ok" } else { "warn" },
            "detail": if learning_status.privacy_mode {
                format!(
                    "隐私模式（严格无痕 ZDR）已开启 · 自定义短语 {} 条",
                    phrase_count
                )
            } else {
                format!(
                    "零明文统计 {} · 自动学习{}（已生效 {} / 观察中 {}）· 自定义短语 {} 条",
                    if stats_ok { "就绪" } else { "待首次写入" },
                    if learning_status.learning_enabled { "开启" } else { "已停用" },
                    learning_status.active_count,
                    learning_status.observing_count,
                    phrase_count
                )
            },
            "hint": ""
        }),
    ];

    json!({
        "type": "diagnostics",
        "ok": true,
        "lexicon": lex_info,
        "checks": checks,
    })
}
