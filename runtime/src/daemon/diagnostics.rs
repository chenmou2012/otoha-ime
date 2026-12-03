//! 跨平台环境体检（守护进程、OMP 模型包、内嵌词库、ONNX Runtime、输入法前端接入层与本地存储）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    daemon::state::RuntimeState,
    inference::{list_models_multi, probe_ort_info},
    model_spec::RUNTIME_VERSION,
    stats::default_stats_path,
};
use serde_json::{Value, json};
use std::path::PathBuf;

#[cfg(windows)]
fn has_windows_otoha_weasel_registry() -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW,
    };
    let subkey: Vec<u16> = "Software\\Otoha\\Weasel"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc == 0 {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            return true;
        }
    }
    false
}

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
    let ort_probe = probe_ort_info();

    #[cfg(target_os = "macos")]
    let (adapter_ok, adapter_detail, adapter_hint, schema_ok, schema_detail, schema_hint) = {
        let home = std::env::var("HOME").unwrap_or_default();
        let bundle_candidates = [
            PathBuf::from(&home).join("Library/Input Methods/Otoha.app"),
            PathBuf::from("/Library/Input Methods/Otoha.app"),
        ];
        if let Some(bundle) = bundle_candidates
            .iter()
            .find(|p| p.join("Contents/MacOS/Otoha").is_file())
        {
            (
                true,
                format!("原生 macOS InputMethodKit 前端已就绪（{}）", bundle.display()),
                String::new(),
                true,
                "使用原生 InputMethodKit 直连协议（免 Rime 部署，零冲突共存）".to_owned(),
                String::new(),
            )
        } else {
            (
                false,
                "未检测到 macOS 输入法组件 Otoha.app".to_owned(),
                "运行 bash macos/install.sh 安装至 ~/Library/Input Methods/Otoha.app 并在系统设置 → 键盘 → 输入法中添加 Otoha 音羽".to_owned(),
                false,
                "尚未安装 macOS 原生 InputMethodKit 前端".to_owned(),
                "运行 bash macos/install.sh".to_owned(),
            )
        }
    };

    #[cfg(all(unix, not(target_os = "macos")))]
    let (adapter_ok, adapter_detail, adapter_hint, schema_ok, schema_detail, schema_hint) = {
        let home = std::env::var("HOME").unwrap_or_default();
        let native_candidates = [
            PathBuf::from("/usr/lib/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib64/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib/x86_64-linux-gnu/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib/aarch64-linux-gnu/fcitx5/libotoha.so"),
            PathBuf::from(&home).join(".local/lib/fcitx5/libotoha.so"),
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
            let mod_so_local = PathBuf::from(&home).join(".local/lib/otoha/librime-otoha.so");
            let mod_so_sys = PathBuf::from("/usr/lib/otoha/librime-otoha.so");
            let adp_so_local =
                PathBuf::from(&home).join(".local/lib/fcitx5/rime-otoha-adapter.so");
            let adp_so_sys = PathBuf::from("/usr/lib/fcitx5/rime-otoha-adapter.so");
            let has_rime_adapter = (mod_so_local.is_file() || mod_so_sys.is_file())
                && (adp_so_local.is_file() || adp_so_sys.is_file());
            let schema_p = PathBuf::from(&home).join(".local/share/fcitx5/rime/otoha.schema.yaml");
            let legacy = PathBuf::from(&home)
                .join(".local/share/fcitx5/rime/otoha_double_pinyin_flypy.schema.yaml");
            let (s_ok, s_det, s_hint) = if schema_p.is_file() {
                (
                    true,
                    format!("独立 Rime 方案已就绪（{}）", schema_p.display()),
                    String::new(),
                )
            } else if legacy.is_file() {
                (
                    false,
                    "检测到旧版雾凇派生方案，请重新部署新版独立 otoha.schema.yaml".to_owned(),
                    "安装 fcitx5-otoha 或运行 bash install.sh".to_owned(),
                )
            } else {
                (
                    false,
                    format!("未找到原生 fcitx5-otoha 插件或 {}", schema_p.display()),
                    "通过系统软件源安装 fcitx5-otoha，并在 fcitx5-configtool 中添加「Otoha（音羽）」".to_owned(),
                )
            };
            if has_rime_adapter {
                (
                    true,
                    "librime-otoha.so 与 rime-otoha-adapter.so 均已安装".to_owned(),
                    String::new(),
                    s_ok,
                    s_det,
                    s_hint,
                )
            } else {
                (
                    false,
                    "未检测到 fcitx5-otoha 或 Rime 接入层动态库".to_owned(),
                    "通过系统软件源安装 fcitx5-otoha 或运行 bash build.sh && bash install.sh"
                        .to_owned(),
                    s_ok,
                    s_det,
                    s_hint,
                )
            }
        }
    };

    #[cfg(windows)]
    let (adapter_ok, adapter_detail, adapter_hint, schema_ok, schema_detail, schema_hint) = {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let otoha_schema = PathBuf::from(&appdata)
            .join("OtohaRime")
            .join("otoha.schema.yaml");
        let legacy_schema = PathBuf::from(&appdata)
            .join("Rime")
            .join("otoha.schema.yaml");
        let exe_weasel = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("../weasel/otoha_weaselx64.dll")));
        let reg_ok = has_windows_otoha_weasel_registry();
        let dll_ok = exe_weasel.as_ref().is_some_and(|p| p.is_file());
        let (a_ok, a_det, a_hint) = if reg_ok || dll_ok {
            (
                true,
                format!(
                    "Otoha 独立版 Rime + Weasel 已注册（注册表：{} · DLL：{}）",
                    if reg_ok { "已就绪" } else { "未写入" },
                    if dll_ok { "已就绪" } else { "未检出" }
                ),
                String::new(),
            )
        } else {
            (
                false,
                "未检测到独立版 Weasel 注册信息（Software\\Otoha\\Weasel）".to_owned(),
                "请运行 Otoha 安装程序或执行 OtohaWeaselSetup.exe /i".to_owned(),
            )
        };
        let (s_ok, s_det, s_hint) = if otoha_schema.is_file() {
            (
                true,
                format!("已就绪（{}）", otoha_schema.display()),
                String::new(),
            )
        } else if legacy_schema.is_file() {
            (
                true,
                format!("已就绪（兼容目录 {}）", legacy_schema.display()),
                String::new(),
            )
        } else {
            (
                false,
                format!("未找到 {}", otoha_schema.display()),
                "请执行 OtohaWeaselDeployer.exe /deploy 部署方案".to_owned(),
            )
        };
        (a_ok, a_det, a_hint, s_ok, s_det, s_hint)
    };

    #[cfg(not(any(unix, windows)))]
    let (adapter_ok, adapter_detail, adapter_hint, schema_ok, schema_detail, schema_hint) = (
        true,
        "当前平台未启用本地输入法前端探测".to_owned(),
        String::new(),
        true,
        "当前平台跳过方案部署检测".to_owned(),
        String::new(),
    );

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
            "请在 Otoha Studio「模型管理」页下载或导入 .omp 模型包",
        )
    };

    let (lex_status, lex_detail, lex_hint) = match &lex_info {
        Some(li) => (
            "ok",
            format!(
                "随模型包常驻内存 · {:.2} MiB · {} 单字 / {} 词组 / {} 简繁{}",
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
            "待机模式：经典词库已随 OMP 模型包一体化封装，导入模型包后自动就绪".to_owned(),
            "请在 Otoha Studio「本地模型」页导入 .omp 模型包",
        ),
        None => (
            "error",
            "模型已激活但未加载内嵌 OLEX v1 词库".to_owned(),
            "请重新校验或重新导入当前 .omp 模型包",
        ),
    };

    let (ort_status, ort_detail, ort_hint) = match &ort_probe {
        Ok(info) => ("ok", format!("ONNX Runtime {}（{}）", info.version, info.path), ""),
        Err(e) => (
            "error",
            format!("未找到兼容的 ONNX Runtime（需要 API >= 24）：{e}"),
            "请安装系统 onnxruntime 包（如 Arch extra/onnxruntime-cpu）或设置 ORT_DYLIB_PATH",
        ),
    };

    let checks = vec![
        json!({
            "id": "daemon",
            "title": "OtohaRuntime 守护进程",
            "status": "ok",
            "detail": format!(
                "v{} · {}运行 {} 秒 · 端点 {}",
                RUNTIME_VERSION,
                if meta.ready { "在线" } else { "待机" },
                shared.started_at.elapsed().as_secs(),
                shared.endpoint
            ),
            "hint": ""
        }),
        json!({
            "id": "model",
            "title": "OMP 神经整句模型包",
            "status": model_status,
            "detail": model_detail,
            "hint": model_hint
        }),
        json!({
            "id": "lexicon",
            "title": "内嵌 OLEX v1 经典词库",
            "status": lex_status,
            "detail": lex_detail,
            "hint": lex_hint
        }),
        json!({
            "id": "ort",
            "title": "ONNX Runtime 推理引擎",
            "status": ort_status,
            "detail": ort_detail,
            "hint": ort_hint
        }),
        json!({
            "id": "scheme",
            "title": "输入方案与切分器",
            "status": "ok",
            "detail": format!(
                "当前方案：{} · 模糊音：{} · 繁体输出：{}",
                cfg.input_scheme,
                if cfg.fuzzy_pinyin.is_active() { "已开启" } else { "关闭" },
                if cfg.traditional_chinese { "开启" } else { "关闭" }
            ),
            "hint": ""
        }),
        json!({
            "id": "rime_schema",
            "title": "输入法前端协议 / 方案部署",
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
            "title": "本地隐私统计与用户短语",
            "status": if stats_ok { "ok" } else { "warn" },
            "detail": format!(
                "SQLite 零明文库 {} · 自定义短语 {} 条",
                if stats_ok { "就绪" } else { "待首次写入" },
                phrase_count
            ),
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
