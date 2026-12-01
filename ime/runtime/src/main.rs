//! OtohaRuntime 守护进程与 CLI 入口。
//!
//! 许可证：GPL-3.0-or-later
//! 统一承接拼音/多双拼切分、常驻二进制词库、神经整句推理、实用工具、用户短语与零明文统计。

use anyhow::{Result, ensure};
use otoha_runtime::{
    composer::{ComposeLruCache, SessionComposeState, run_compose},
    config::{ConfigStore, default_config_path, default_data_dir},
    inference::{
        MULTIPATH_PRIMARY_SCORE_THRESHOLD, Model, list_models_multi, merge_multi_path_hypotheses,
        probe_ort_info,
    },
    lexicon::{Lexicon, LexiconInfo, default_lexicon_path},
    pinyin::{
        PinyinEngine, default_custom_keymap_path, load_custom_double_pinyin,
        save_custom_double_pinyin,
    },
    protocol::*,
    stats::{StatsStore, default_stats_path},
    transport,
    user_dict::{UserPhraseStore, default_user_phrases_path},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroize;

const LRU_CAPACITY: usize = 256;

fn reply_writer<W: Write>(stream: &Arc<Mutex<W>>, v: &impl serde::Serialize) {
    if let Ok(mut b) = serde_json::to_vec(v) {
        b.push(b'\n');
        let _ = stream.lock().unwrap().write_all(&b);
        let _ = stream.lock().unwrap().flush();
    }
}

trait ReplySink: Send + Sync {
    fn send_bytes(&self, bytes: &[u8]);
}

impl<W: Write + Send> ReplySink for Mutex<W> {
    fn send_bytes(&self, bytes: &[u8]) {
        if let Ok(mut w) = self.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }
}

struct ChannelSink(Mutex<Option<mpsc::SyncSender<Vec<u8>>>>);

impl ReplySink for ChannelSink {
    fn send_bytes(&self, bytes: &[u8]) {
        if let Ok(mut guard) = self.0.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(bytes.to_vec());
        }
    }
}

fn send_json(sink: &Arc<dyn ReplySink>, v: &impl serde::Serialize) {
    if let Ok(mut b) = serde_json::to_vec(v) {
        b.push(b'\n');
        sink.send_bytes(&b);
    }
}

enum JobPayload {
    Predict(PredictRequest),
    Compose(ComposeRequest),
}

struct Job {
    payload: JobPayload,
    sink: Arc<dyn ReplySink>,
    cancelled: Arc<AtomicBool>,
    client_alive: Arc<AtomicBool>,
    received_at: Instant,
    private: bool,
}

impl Job {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || !self.client_alive.load(Ordering::Relaxed)
    }
}

fn reply_superseded(job: &Job, shared: &SharedState) {
    if !job.client_alive.load(Ordering::Relaxed) {
        return;
    }
    let (cfg_ver, cfg_now) = shared.config_store.snapshot();
    let meta = shared.active_meta.lock().unwrap().clone();
    match &job.payload {
        JobPayload::Predict(req) => {
            let attach_cfg = req.client_config_version != cfg_ver;
            send_json(
                &job.sink,
                &PredictResult {
                    version: VERSION,
                    session: req.session,
                    request: req.request,
                    hypotheses: vec![],
                    elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                    error: Some("superseded".into()),
                    config_version: Some(cfg_ver),
                    config: if attach_cfg { Some(cfg_now) } else { None },
                    model_version: Some(meta.model_version),
                    vocabulary_version: Some(meta.vocabulary_version),
                },
            );
        }
        JobPayload::Compose(req) => {
            let attach_cfg = req.client_config_version != cfg_ver;
            send_json(
                &job.sink,
                &ComposeResult {
                    version: VERSION,
                    session: req.session,
                    request: req.request,
                    candidates: vec![],
                    sentence_count: 0,
                    hint_eligible: false,
                    hint_delay_ms: cfg_now.sentence_cycle_hint_delay_ms,
                    is_partial: false,
                    top1_margin: None,
                    elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                    error: Some("superseded".into()),
                    config_version: Some(cfg_ver),
                    config: if attach_cfg { Some(cfg_now) } else { None },
                    model_version: Some(meta.model_version),
                    vocabulary_version: Some(meta.vocabulary_version),
                },
            );
        }
    }
}

struct ModelSwap {
    model: Box<Model>,
    meta: ActiveModelMeta,
}

#[derive(Clone, Default)]
struct ActiveModelMeta {
    ready: bool,
    model_id: String,
    model_version: String,
    vocabulary_version: String,
    format_version: u32,
    step: u64,
}

fn compute_vocab_version(model: &Model) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&json!({
            "tokens": model.manifest.tokens,
            "syllables": model.manifest.syllables,
        }))?)
    ))
}

/// 返回用户可写模型仓库目录（支持 `OTOHA_MODELS_DIR` 覆盖）。
fn user_models_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_MODELS_DIR").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    default_data_dir().join("models")
}

/// 返回按优先级排列的只读系统模型目录（Windows 安装目录与 Unix 共享目录）。
fn system_models_dirs() -> Vec<PathBuf> {
    if std::env::var("OTOHA_NO_SYSTEM_MODELS").as_deref() == Ok("1") {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        dirs.push(exe_dir.join("../models"));
        dirs.push(exe_dir.join("../share/otoha/models"));
    }
    #[cfg(unix)]
    {
        dirs.push(PathBuf::from("/usr/share/otoha/models"));
        dirs.push(PathBuf::from("/usr/local/share/otoha/models"));
    }
    dirs
}

/// 构造按优先级去重后的模型搜索目录列表：用户可写目录最先，随后可选附加目录与系统只读目录。
fn build_model_search_dirs(user_dir: &Path, extra_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push_unique = |cand: PathBuf| {
        let key = fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
        let dup = out.iter().any(|existing| {
            fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == key
        });
        if !dup {
            out.push(cand);
        }
    };
    push_unique(user_dir.to_path_buf());
    if let Some(extra) = extra_dir {
        push_unique(extra.to_path_buf());
    }
    for sys in system_models_dirs() {
        push_unique(sys);
    }
    out
}

/// 在多目录模型列表中按优先级定位指定模型包目录。
fn find_model_dir_by_id(search_dirs: &[PathBuf], model_id: &str) -> Option<PathBuf> {
    for dir in search_dirs {
        let cand = dir.join(model_id);
        if cand.join("COMPLETE").is_file() && cand.join("manifest.json").is_file() {
            return Some(cand);
        }
    }
    None
}

/// 校验路径是否包含完整模型包。
fn is_valid_model_dir(dir: &Path) -> bool {
    dir.is_dir() && dir.join("COMPLETE").is_file() && dir.join("manifest.json").is_file()
}

fn resolve_model_id_and_dir(model_arg: &Path) -> (String, PathBuf, Option<PathBuf>) {
    let resolved = fs::canonicalize(model_arg).unwrap_or_else(|_| model_arg.to_path_buf());
    let model_id = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("default")
        .to_owned();
    let extra_dir = resolved
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(user_models_dir);
    let symlink_path = if fs::symlink_metadata(model_arg)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        Some(model_arg.to_path_buf())
    } else {
        None
    };
    (model_id, extra_dir, symlink_path)
}

fn update_model_symlink(link: &Path, target: &Path) {
    #[cfg(unix)]
    {
        let tmp = link.with_extension("new");
        let _ = fs::remove_file(&tmp);
        if std::os::unix::fs::symlink(target, &tmp).is_ok() {
            let _ = fs::rename(&tmp, link);
        }
    }
    #[cfg(windows)]
    {
        let _ = (link, target);
    }
}

/// 递归复制本地模型目录到受管的用户可写模型目录。
fn copy_model_dir(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_file() {
            fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// 触发本地端点唤醒连接，使 `run_server` 阻塞接收循环立即感知退出标志。
fn wake_server_endpoint(endpoint: String) {
    thread::spawn(move || {
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&endpoint);
        }
        #[cfg(windows)]
        {
            let _ = fs::OpenOptions::new().read(true).write(true).open(&endpoint);
        }
    });
}

struct SharedState {
    endpoint: String,
    queue: Arc<(Mutex<Option<Job>>, Condvar)>,
    pending_swap: Arc<Mutex<Option<ModelSwap>>>,
    cache: Arc<Mutex<ComposeLruCache>>,
    compose_sessions: Arc<Mutex<HashMap<u64, SessionComposeState>>>,
    config_store: Arc<ConfigStore>,
    stats_store: Arc<StatsStore>,
    user_phrases: Arc<UserPhraseStore>,
    lexicon: Option<Arc<Lexicon>>,
    pinyin: Option<Arc<RwLock<PinyinEngine>>>,
    custom_keymap_path: PathBuf,
    active_meta: Arc<Mutex<ActiveModelMeta>>,
    user_models_dir: PathBuf,
    model_search_dirs: Vec<PathBuf>,
    model_symlink: Option<PathBuf>,
    shutdown_flag: Arc<AtomicBool>,
    started_at: Instant,
}

impl SharedState {
    fn sync_scheme_semicolon_flag(&self) {
        let (_, cfg) = self.config_store.snapshot();
        let uses = self
            .pinyin
            .as_ref()
            .map(|p| p.read().unwrap().scheme_uses_semicolon(&cfg.input_scheme))
            .unwrap_or(false);
        self.config_store.set_scheme_uses_semicolon(uses);
    }

    fn clear_session_compose(&self, session: u64) {
        if let Some(mut st) = self.compose_sessions.lock().unwrap().remove(&session) {
            st.clear_zeroize();
        }
    }

    fn clear_all_caches(&self) {
        self.cache.lock().unwrap().clear_zeroize();
        let mut sessions = self.compose_sessions.lock().unwrap();
        for st in sessions.values_mut() {
            st.clear_zeroize();
        }
        sessions.clear();
    }
}

fn enqueue_job(shared: &SharedState, job: Job) {
    let displaced = {
        let mut pending = shared.queue.0.lock().unwrap();
        pending.replace(job)
    };
    if let Some(prev) = displaced {
        prev.cancelled.store(true, Ordering::Relaxed);
        reply_superseded(&prev, shared);
    }
    shared.queue.1.notify_one();
}

fn cancel_client_job(shared: &SharedState, last_cancel: &mut Option<Arc<AtomicBool>>) {
    if let Some(flag) = last_cancel.take() {
        flag.store(true, Ordering::Relaxed);
    }
    let displaced = {
        let mut pending = shared.queue.0.lock().unwrap();
        if pending.as_ref().is_some_and(Job::is_cancelled) {
            pending.take()
        } else {
            None
        }
    };
    if let Some(prev) = displaced {
        reply_superseded(&prev, shared);
    }
    shared.queue.1.notify_one();
}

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

fn build_diagnostics(shared: &SharedState) -> Value {
    let (_, cfg) = shared.config_store.snapshot();
    let meta = shared.active_meta.lock().unwrap().clone();
    let models = list_models_multi(
        &shared.model_search_dirs,
        &meta.model_id,
        &meta.model_version,
    );
    let lex_info: Option<LexiconInfo> = shared.lexicon.as_ref().map(|l| l.info());
    let phrase_count = shared.user_phrases.list().len();
    let stats_path = default_stats_path();
    let stats_ok = stats_path.is_file();
    let ort_probe = probe_ort_info();

    #[cfg(unix)]
    let (adapter_ok, adapter_detail, adapter_hint, schema_ok, schema_detail, schema_hint) = {
        let home = std::env::var("HOME").unwrap_or_default();
        let native_candidates = [
            PathBuf::from("/usr/lib/fcitx5/libotoha.so"),
            PathBuf::from("/usr/lib64/fcitx5/libotoha.so"),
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
            let adp_so_local = PathBuf::from(&home).join(".local/lib/fcitx5/rime-otoha-adapter.so");
            let adp_so_sys = PathBuf::from("/usr/lib/fcitx5/rime-otoha-adapter.so");
            let has_rime_adapter =
                (mod_so_local.is_file() || mod_so_sys.is_file())
                    && (adp_so_local.is_file() || adp_so_sys.is_file());
            let schema_p = PathBuf::from(&home).join(".local/share/fcitx5/rime/otoha.schema.yaml");
            let legacy = PathBuf::from(&home)
                .join(".local/share/fcitx5/rime/otoha_double_pinyin_flypy.schema.yaml");
            let (s_ok, s_det, s_hint) = if schema_p.is_file() {
                (true, format!("独立 Rime 方案已就绪（{}）", schema_p.display()), String::new())
            } else if legacy.is_file() {
                (
                    false,
                    "检测到旧版雾凇派生方案，请重新部署新版独立 otoha.schema.yaml".to_owned(),
                    "安装 fcitx5-otoha 或运行 bash ime/install.sh".to_owned(),
                )
            } else {
                (
                    false,
                    format!("未找到原生 fcitx5-otoha 插件或 {}", schema_p.display()),
                    "安装 fcitx5-otoha（AUR）或在 fcitx5-configtool 添加 Otoha 音羽".to_owned(),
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
                    "安装 fcitx5-otoha（AUR）或运行 bash ime/build.sh && bash ime/install.sh"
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
        let otoha_schema = PathBuf::from(&appdata).join("OtohaRime").join("otoha.schema.yaml");
        let legacy_schema = PathBuf::from(&appdata).join("Rime").join("otoha.schema.yaml");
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
                "{}（v{} · 共发现 {} 个本地模型包）",
                meta.model_id,
                meta.format_version,
                models.len()
            ),
            "",
        )
    } else {
        (
            "warn",
            format!("待机模式：当前未激活模型包（共发现 {} 个本地模型包）", models.len()),
            "请在 Otoha Studio「本地模型」页导入本地模型目录，或在 Arch 安装 otoha-model-pro",
        )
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
                "{}运行 {} 秒 · 端点 {}",
                if meta.ready { "在线" } else { "待机" },
                shared.started_at.elapsed().as_secs(),
                shared.endpoint
            ),
            "hint": ""
        }),
        json!({
            "id": "model",
            "title": "神经整句模型包",
            "status": model_status,
            "detail": model_detail,
            "hint": model_hint
        }),
        json!({
            "id": "lexicon",
            "title": "OLEX v1 常驻词库",
            "status": if lex_info.is_some() { "ok" } else { "error" },
            "detail": match &lex_info {
                Some(li) => format!(
                    "已常驻内存 · {:.2} MiB · {} 单字 / {} 词组 / {} 简繁",
                    li.size_bytes as f64 / 1048576.0,
                    li.single_chars,
                    li.phrases_2_4,
                    li.s2t_entries
                ),
                None => format!("未加载词库文件（预期路径：{}）", default_lexicon_path().display()),
            },
            "hint": if lex_info.is_some() { "" } else { "请确认 otoha-lexicon.bin 已安装到共享目录或运行 ime/tools/build_lexicon.py" }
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
            "status": if shared.pinyin.is_some() { "ok" } else { "error" },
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

fn handle_client<R: Read, W: Write + Send + 'static>(
    reader: R,
    writer: Arc<Mutex<W>>,
    shared: Arc<SharedState>,
    sync_predict_reply: bool,
) {
    let sink: Arc<dyn ReplySink> = writer.clone();
    let mut reader = BufReader::new(reader);
    let mut sessions: HashMap<u64, bool> = HashMap::new();
    let client_alive = Arc::new(AtomicBool::new(true));
    let mut last_job_cancel: Option<Arc<AtomicBool>> = None;
    loop {
        let mut bytes = Vec::new();
        match reader.by_ref().take(65537).read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            _ => {}
        }
        if bytes.len() > 65536 || bytes.last() != Some(&b'\n') {
            break;
        }
        let Ok(message) = serde_json::from_slice::<Message>(&bytes) else {
            bytes.zeroize();
            continue;
        };
        bytes.zeroize();
        match message {
            Message::Predict { request } => {
                let (_, cfg) = shared.config_store.snapshot();
                let app_excluded = request
                    .app
                    .as_deref()
                    .is_some_and(|a| cfg.is_excluded(a));
                let session_private = *sessions.entry(request.session).or_insert(false);
                let private = session_private || app_excluded;
                if !cfg.enabled || private {
                    let (cfg_ver, cfg_now) = shared.config_store.snapshot();
                    let meta = shared.active_meta.lock().unwrap().clone();
                    let attach_cfg = request.client_config_version != cfg_ver;
                    reply_writer(
                        &writer,
                        &PredictResult {
                            version: VERSION,
                            session: request.session,
                            request: request.request,
                            hypotheses: vec![],
                            elapsed_ms: 0.0,
                            error: Some(if !cfg.enabled {
                                "disabled".into()
                            } else {
                                "private".into()
                            }),
                            config_version: Some(cfg_ver),
                            config: if attach_cfg { Some(cfg_now) } else { None },
                            model_version: Some(meta.model_version),
                            vocabulary_version: Some(meta.vocabulary_version),
                        },
                    );
                    continue;
                }
                if let Some(prev_flag) = last_job_cancel.take() {
                    prev_flag.store(true, Ordering::Relaxed);
                }
                let cancel_flag = Arc::new(AtomicBool::new(false));
                last_job_cancel = Some(cancel_flag.clone());
                let now = Instant::now();
                let job_payload = JobPayload::Predict(request);
                if sync_predict_reply {
                    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
                    let ch_sink: Arc<dyn ReplySink> = Arc::new(ChannelSink(Mutex::new(Some(tx))));
                    enqueue_job(
                        &shared,
                        Job {
                            payload: job_payload,
                            sink: ch_sink,
                            cancelled: cancel_flag,
                            client_alive: client_alive.clone(),
                            received_at: now,
                            private,
                        },
                    );
                    if let Ok(reply_bytes) = rx.recv()
                        && let Ok(mut w) = writer.lock()
                    {
                        let _ = w.write_all(&reply_bytes);
                        let _ = w.flush();
                    }
                } else {
                    enqueue_job(
                        &shared,
                        Job {
                            payload: job_payload,
                            sink: sink.clone(),
                            cancelled: cancel_flag,
                            client_alive: client_alive.clone(),
                            received_at: now,
                            private,
                        },
                    );
                }
            }
            Message::Compose { request } => {
                let (cfg_ver, cfg) = shared.config_store.snapshot();
                let app_excluded = request
                    .app
                    .as_deref()
                    .is_some_and(|a| cfg.is_excluded(a));
                let session_private = *sessions.entry(request.session).or_insert(false);
                let private = session_private || app_excluded;
                if private {
                    shared.clear_session_compose(request.session);
                    let meta = shared.active_meta.lock().unwrap().clone();
                    let attach_cfg = request.client_config_version != cfg_ver;
                    reply_writer(
                        &writer,
                        &ComposeResult {
                            version: VERSION,
                            session: request.session,
                            request: request.request,
                            candidates: vec![],
                            sentence_count: 0,
                            hint_eligible: false,
                            hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
                            is_partial: false,
                            top1_margin: None,
                            elapsed_ms: 0.0,
                            error: Some("private".into()),
                            config_version: Some(cfg_ver),
                            config: if attach_cfg { Some(cfg) } else { None },
                            model_version: Some(meta.model_version),
                            vocabulary_version: Some(meta.vocabulary_version),
                        },
                    );
                    continue;
                }
                if let Some(prev_flag) = last_job_cancel.take() {
                    prev_flag.store(true, Ordering::Relaxed);
                }
                let cancel_flag = Arc::new(AtomicBool::new(false));
                last_job_cancel = Some(cancel_flag.clone());
                let now = Instant::now();
                let job_payload = JobPayload::Compose(request);
                if sync_predict_reply {
                    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
                    let ch_sink: Arc<dyn ReplySink> = Arc::new(ChannelSink(Mutex::new(Some(tx))));
                    enqueue_job(
                        &shared,
                        Job {
                            payload: job_payload,
                            sink: ch_sink,
                            cancelled: cancel_flag,
                            client_alive: client_alive.clone(),
                            received_at: now,
                            private,
                        },
                    );
                    if let Ok(reply_bytes) = rx.recv()
                        && let Ok(mut w) = writer.lock()
                    {
                        let _ = w.write_all(&reply_bytes);
                        let _ = w.flush();
                    }
                } else {
                    enqueue_job(
                        &shared,
                        Job {
                            payload: job_payload,
                            sink: sink.clone(),
                            cancelled: cancel_flag,
                            client_alive: client_alive.clone(),
                            received_at: now,
                            private,
                        },
                    );
                }
            }
            Message::SessionClear { session } => {
                shared.clear_session_compose(session);
            }
            Message::Cancel { session } => {
                sessions.entry(session).or_insert(false);
                cancel_client_job(&shared, &mut last_job_cancel);
            }
            Message::CommitStats { mut event } => {
                let (_, cfg) = shared.config_store.snapshot();
                let session_private = *sessions.get(&event.session).unwrap_or(&false);
                let app_excluded = event.app.as_deref().is_some_and(|a| cfg.is_excluded(a));
                shared.clear_session_compose(event.session);
                if cfg.stats_enabled && !session_private && !app_excluded && event.chars <= 256 {
                    if event.input_scheme.is_empty() || event.input_scheme == "otoha" {
                        event.input_scheme = cfg.input_scheme.clone();
                    } else {
                        event.input_scheme =
                            otoha_runtime::config::normalize_input_scheme(&event.input_scheme);
                    }
                    let meta = shared.active_meta.lock().unwrap().clone();
                    shared.stats_store.record_commit_event(&meta.model_id, &event);
                }
            }
            Message::KeyTelemetry { event } => {
                let (_, cfg) = shared.config_store.snapshot();
                let session_private = *sessions.get(&event.session).unwrap_or(&false);
                let app_excluded = event.app.as_deref().is_some_and(|a| cfg.is_excluded(a));
                if cfg.stats_enabled && !session_private && !app_excluded {
                    let scheme = if event.input_scheme.is_empty() || event.input_scheme == "otoha" {
                        cfg.input_scheme.clone()
                    } else {
                        otoha_runtime::config::normalize_input_scheme(&event.input_scheme)
                    };
                    let meta = shared.active_meta.lock().unwrap().clone();
                    shared.stats_store.record_abort(
                        &meta.model_id,
                        &scheme,
                        event.keystrokes,
                        event.backspaces,
                        event.aborts,
                    );
                }
            }
            Message::Privacy {
                session,
                sensitive,
                excluded,
            } => {
                let is_private = sensitive || excluded;
                sessions.insert(session, is_private);
                if is_private {
                    shared.clear_all_caches();
                    cancel_client_job(&shared, &mut last_job_cancel);
                }
            }
            Message::Status => {
                let (cfg_ver, cfg) = shared.config_store.snapshot();
                let meta = shared.active_meta.lock().unwrap().clone();
                let lex_info = shared.lexicon.as_ref().map(|l| l.info());
                reply_writer(
                    &writer,
                    &json!({
                        "type": "status",
                        "model_ready": meta.ready,
                        "lexicon_ready": lex_info.is_some(),
                        "lexicon": lex_info,
                        "model_id": meta.model_id,
                        "model_version": meta.model_version,
                        "vocabulary_version": meta.vocabulary_version,
                        "format_version": meta.format_version,
                        "step": meta.step,
                        "enabled": cfg.enabled,
                        "input_scheme": cfg.input_scheme,
                        "scheme_uses_semicolon": cfg.scheme_uses_semicolon,
                        "traditional_chinese": cfg.traditional_chinese,
                        "config_version": cfg_ver,
                        "stats_enabled": cfg.stats_enabled,
                        "partial_completion_enabled": cfg.partial_completion_enabled,
                        "abbr_pinyin_enabled": cfg.abbr_pinyin_enabled,
                        "sentence_cycle_key": cfg.sentence_cycle_key,
                        "sentence_cycle_diff_badge": cfg.sentence_cycle_diff_badge,
                        "sentence_cycle_hint_margin": cfg.sentence_cycle_hint_margin,
                        "sentence_cycle_hint_delay_ms": cfg.sentence_cycle_hint_delay_ms,
                    }),
                );
            }
            Message::GetConfig => {
                let (cfg_ver, cfg) = shared.config_store.snapshot();
                let meta = shared.active_meta.lock().unwrap().clone();
                reply_writer(
                    &writer,
                    &json!({
                        "type": "config",
                        "config_version": cfg_ver,
                        "config": cfg,
                        "model_id": meta.model_id,
                        "model_version": meta.model_version,
                        "vocabulary_version": meta.vocabulary_version,
                    }),
                );
            }
            Message::UpdateConfig { patch } => {
                let prev = shared.config_store.snapshot().1;
                match shared.config_store.apply_patch(patch) {
                    Ok((_ver, _cfg)) => {
                        shared.sync_scheme_semicolon_flag();
                        let (cfg_ver, cfg) = shared.config_store.snapshot();
                        if cfg.beam_width != prev.beam_width
                            || (cfg.beam_prune_gap - prev.beam_prune_gap).abs() > 1e-5
                            || cfg.fuzzy_pinyin != prev.fuzzy_pinyin
                            || cfg.input_scheme != prev.input_scheme
                        {
                            shared.clear_all_caches();
                        }
                        reply_writer(
                            &writer,
                            &json!({"type": "config", "ok": true, "config_version": cfg_ver, "config": cfg}),
                        );
                    }
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "config", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ListModels => {
                let meta = shared.active_meta.lock().unwrap().clone();
                let models = list_models_multi(
                    &shared.model_search_dirs,
                    &meta.model_id,
                    &meta.model_version,
                );
                reply_writer(
                    &writer,
                    &json!({"type": "models", "active_model_id": meta.model_id, "models": models}),
                );
            }
            Message::SwitchModel { model_id } => {
                let safe = !model_id.is_empty()
                    && !model_id.contains('/')
                    && !model_id.contains('\\')
                    && !model_id.contains("..");
                if !safe {
                    reply_writer(
                        &writer,
                        &json!({"type": "switch_model", "ok": false, "error": "非法模型标识"}),
                    );
                    continue;
                }
                let result = (|| -> Result<ActiveModelMeta> {
                    let target_dir = find_model_dir_by_id(&shared.model_search_dirs, &model_id)
                        .ok_or_else(|| anyhow::anyhow!("未找到指定模型目录：{model_id}"))?;
                    let mut new_model = Model::load(&target_dir)?;
                    let (_, cfg) = shared.config_store.snapshot();
                    new_model.set_beam_width(cfg.beam_width);
                    new_model.set_beam_prune_gap(cfg.beam_prune_gap);
                    let model_version = new_model.manifest.checkpoint_sha256.clone();
                    let vocabulary_version = compute_vocab_version(&new_model)?;
                    let format_version = new_model.manifest.format_version;
                    let step = new_model.manifest.step;
                    let meta = ActiveModelMeta {
                        ready: true,
                        model_id: model_id.clone(),
                        model_version: model_version.clone(),
                        vocabulary_version: vocabulary_version.clone(),
                        format_version,
                        step,
                    };
                    {
                        let mut slot = shared.pending_swap.lock().unwrap();
                        *slot = Some(ModelSwap {
                            model: Box::new(new_model),
                            meta: meta.clone(),
                        });
                    }
                    shared.queue.1.notify_one();
                    shared.clear_all_caches();
                    *shared.active_meta.lock().unwrap() = meta.clone();
                    let _ = shared.config_store.set_active_model_id(model_id.clone());
                    if let Some(link) = &shared.model_symlink {
                        update_model_symlink(link, &target_dir);
                    }
                    Ok(meta)
                })();
                match result {
                    Ok(meta) => reply_writer(
                        &writer,
                        &json!({
                            "type": "switch_model",
                            "ok": true,
                            "model_id": meta.model_id,
                            "model_version": meta.model_version,
                            "vocabulary_version": meta.vocabulary_version,
                            "format_version": meta.format_version,
                            "step": meta.step,
                        }),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "switch_model", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ImportModel { source_path } => {
                let res = (|| -> Result<(String, bool)> {
                    let src = PathBuf::from(source_path.trim());
                    ensure!(src.is_dir(), "所选路径不是有效目录");
                    ensure!(
                        src.join("COMPLETE").is_file() && src.join("manifest.json").is_file(),
                        "目录缺少 COMPLETE 或 manifest.json，不是合法 Otoha 模型包"
                    );
                    // 提前校验完整性与 ONNX 图接口；若当前处于无模型待机态则直接复用实例热激活。
                    let mut verified = Model::load(&src)?;
                    let model_id = src
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("imported-model")
                        .to_owned();
                    ensure!(
                        !model_id.is_empty() && !model_id.starts_with('.'),
                        "模型目录名不合法"
                    );
                    fs::create_dir_all(&shared.user_models_dir)?;
                    let dst = shared.user_models_dir.join(&model_id);
                    if fs::canonicalize(&src).ok() != fs::canonicalize(&dst).ok() {
                        let tmp = shared.user_models_dir.join(format!(".{model_id}.importing"));
                        let _ = fs::remove_dir_all(&tmp);
                        copy_model_dir(&src, &tmp)?;
                        if dst.exists() {
                            fs::remove_dir_all(&dst)?;
                        }
                        fs::rename(&tmp, &dst)?;
                    }
                    let was_standby = !shared.active_meta.lock().unwrap().ready;
                    if was_standby {
                        let (_, cfg) = shared.config_store.snapshot();
                        verified.set_beam_width(cfg.beam_width);
                        verified.set_beam_prune_gap(cfg.beam_prune_gap);
                        let meta = ActiveModelMeta {
                            ready: true,
                            model_id: model_id.clone(),
                            model_version: verified.manifest.checkpoint_sha256.clone(),
                            vocabulary_version: compute_vocab_version(&verified)?,
                            format_version: verified.manifest.format_version,
                            step: verified.manifest.step,
                        };
                        {
                            let mut slot = shared.pending_swap.lock().unwrap();
                            *slot = Some(ModelSwap {
                                model: Box::new(verified),
                                meta: meta.clone(),
                            });
                        }
                        shared.queue.1.notify_one();
                        shared.clear_all_caches();
                        *shared.active_meta.lock().unwrap() = meta;
                        let _ = shared.config_store.set_active_model_id(model_id.clone());
                        if let Some(link) = &shared.model_symlink {
                            update_model_symlink(link, &dst);
                        }
                    }
                    Ok((model_id, was_standby))
                })();
                match res {
                    Ok((id, auto_activated)) => reply_writer(
                        &writer,
                        &json!({
                            "type": "import_model",
                            "ok": true,
                            "model_id": id,
                            "auto_activated": auto_activated,
                        }),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "import_model", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ListSchemes => {
                let (_, cfg) = shared.config_store.snapshot();
                let schemes = shared
                    .pinyin
                    .as_ref()
                    .map(|p| p.read().unwrap().list_schemes().to_vec())
                    .unwrap_or_default();
                reply_writer(
                    &writer,
                    &json!({
                        "type": "schemes",
                        "ok": true,
                        "active_scheme": cfg.input_scheme,
                        "schemes": schemes,
                    }),
                );
            }
            Message::GetCustomKeymap => {
                let def = shared
                    .pinyin
                    .as_ref()
                    .map(|p| p.read().unwrap().custom_def().clone())
                    .unwrap_or_else(|| load_custom_double_pinyin(&shared.custom_keymap_path));
                reply_writer(
                    &writer,
                    &json!({"type": "custom_keymap", "ok": true, "keymap": def}),
                );
            }
            Message::SaveCustomKeymap { keymap } => {
                match save_custom_double_pinyin(&shared.custom_keymap_path, keymap) {
                    Ok(saved) => {
                        if let (Some(lex), Some(py)) = (&shared.lexicon, &shared.pinyin) {
                            py.write().unwrap().reload_custom(lex, saved.clone());
                        }
                        shared.sync_scheme_semicolon_flag();
                        shared.clear_all_caches();
                        reply_writer(
                            &writer,
                            &json!({"type": "custom_keymap", "ok": true, "keymap": saved}),
                        );
                    }
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "custom_keymap", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::GetUserPhrases => {
                let list = shared.user_phrases.list();
                reply_writer(
                    &writer,
                    &json!({"type": "user_phrases", "ok": true, "phrases": list}),
                );
            }
            Message::SaveUserPhrases { phrases } => match shared.user_phrases.replace_all(phrases) {
                Ok(saved) => reply_writer(
                    &writer,
                    &json!({"type": "user_phrases", "ok": true, "phrases": saved}),
                ),
                Err(e) => reply_writer(
                    &writer,
                    &json!({"type": "user_phrases", "ok": false, "error": e.to_string()}),
                ),
            },
            Message::ImportUserPhrases { raw_text, merge } => {
                let imported = UserPhraseStore::parse_import_text(&raw_text);
                let imported_count = imported.len();
                let mut next = if merge {
                    shared.user_phrases.list()
                } else {
                    Vec::new()
                };
                next.extend(imported);
                match shared.user_phrases.replace_all(next) {
                    Ok(saved) => reply_writer(
                        &writer,
                        &json!({
                            "type": "user_phrases",
                            "ok": true,
                            "imported_count": imported_count,
                            "phrases": saved,
                        }),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "user_phrases", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::GetStats { range } => match shared.stats_store.query_report(&range) {
                Ok(report) => reply_writer(&writer, &json!({"type": "stats", "report": report})),
                Err(e) => reply_writer(
                    &writer,
                    &json!({"type": "stats", "ok": false, "error": e.to_string()}),
                ),
            },
            Message::ExportStats { range, format } => {
                match shared.stats_store.export_report(&range, &format) {
                    Ok(content) => reply_writer(
                        &writer,
                        &json!({"type": "export_stats", "ok": true, "format": format, "content": content}),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "export_stats", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ResetStats => match shared.stats_store.reset_all() {
                Ok(()) => reply_writer(&writer, &json!({"type": "reset_stats", "ok": true})),
                Err(e) => reply_writer(
                    &writer,
                    &json!({"type": "reset_stats", "ok": false, "error": e.to_string()}),
                ),
            },
            Message::Diagnostics => {
                reply_writer(&writer, &build_diagnostics(&shared));
            }
            Message::Shutdown => {
                shared.shutdown_flag.store(true, Ordering::SeqCst);
                shared.stats_store.shutdown_flush();
                shared.clear_all_caches();
                shared.queue.1.notify_all();
                reply_writer(&writer, &json!({"type": "shutdown", "ok": true}));
                wake_server_endpoint(shared.endpoint.clone());
                break;
            }
        }
    }
    client_alive.store(false, Ordering::Relaxed);
    cancel_client_job(&shared, &mut last_job_cancel);
    for sid in sessions.keys() {
        shared.clear_session_compose(*sid);
    }
}

fn spawn_inference_worker(
    mut model: Option<Model>,
    mut loaded_meta: ActiveModelMeta,
    shared: Arc<SharedState>,
) {
    thread::spawn(move || {
        loop {
            let job = {
                let (lock, wake) = &*shared.queue;
                let mut pending = lock.lock().unwrap();
                loop {
                    if shared.shutdown_flag.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(swap) = shared.pending_swap.lock().unwrap().take() {
                        model = Some(*swap.model);
                        loaded_meta = swap.meta;
                        shared.clear_all_caches();
                    }
                    if let Some(j) = pending.take() {
                        break j;
                    }
                    pending = wake.wait(pending).unwrap();
                }
            };
            if shared.shutdown_flag.load(Ordering::SeqCst) {
                return;
            }
            if let Some(swap) = shared.pending_swap.lock().unwrap().take() {
                model = Some(*swap.model);
                loaded_meta = swap.meta;
                shared.clear_all_caches();
            }
            if job.is_cancelled() {
                reply_superseded(&job, &shared);
                continue;
            }
            let (cfg_ver, cfg) = shared.config_store.snapshot();
            let Some(active_model) = model.as_mut() else {
                // 无模型待机模式：显式返回待机错误码与只读引导候选，不崩溃也不静默失败。
                let meta = loaded_meta.clone();
                match &job.payload {
                    JobPayload::Compose(req) => {
                        let attach_cfg = req.client_config_version != cfg_ver;
                        let standby_cand = ComposedCandidate {
                            text: "Otoha 未安装模型包".into(),
                            comment: "请在 Otoha Studio 导入模型包（按 Enter 直出英文）".into(),
                            preedit: req.raw.clone(),
                            start: req.seg_start,
                            end: req.seg_start + req.raw.len(),
                            source: "otoha_no_model".into(),
                            underline_bytes: 0,
                        };
                        send_json(
                            &job.sink,
                            &ComposeResult {
                                version: VERSION,
                                session: req.session,
                                request: req.request,
                                candidates: vec![standby_cand],
                                sentence_count: 0,
                                hint_eligible: false,
                                hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
                                is_partial: false,
                                top1_margin: None,
                                elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                                error: Some("no_model".into()),
                                config_version: Some(cfg_ver),
                                config: if attach_cfg { Some(cfg) } else { None },
                                model_version: Some(meta.model_version),
                                vocabulary_version: Some(meta.vocabulary_version),
                            },
                        );
                    }
                    JobPayload::Predict(req) => {
                        let attach_cfg = req.client_config_version != cfg_ver;
                        send_json(
                            &job.sink,
                            &PredictResult {
                                version: VERSION,
                                session: req.session,
                                request: req.request,
                                hypotheses: vec![],
                                elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                                error: Some("no_model".into()),
                                config_version: Some(cfg_ver),
                                config: if attach_cfg { Some(cfg) } else { None },
                                model_version: Some(meta.model_version),
                                vocabulary_version: Some(meta.vocabulary_version),
                            },
                        );
                    }
                }
                continue;
            };
            active_model.set_beam_width(cfg.beam_width);
            active_model.set_beam_prune_gap(cfg.beam_prune_gap);

            match &job.payload {
                JobPayload::Compose(req) => {
                    let meta = loaded_meta.clone();
                    let attach_cfg = req.client_config_version != cfg_ver;
                    let (Some(lex), Some(py_lock)) = (&shared.lexicon, &shared.pinyin) else {
                        send_json(
                            &job.sink,
                            &ComposeResult {
                                version: VERSION,
                                session: req.session,
                                request: req.request,
                                candidates: vec![],
                                sentence_count: 0,
                                hint_eligible: false,
                                hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
                                is_partial: false,
                                top1_margin: None,
                                elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                                error: Some("lexicon_unavailable".into()),
                                config_version: Some(cfg_ver),
                                config: if attach_cfg { Some(cfg) } else { None },
                                model_version: Some(meta.model_version),
                                vocabulary_version: Some(meta.vocabulary_version),
                            },
                        );
                        continue;
                    };

                    let py_guard = py_lock.read().unwrap();
                    let mut lru = shared.cache.lock().unwrap();
                    let mut sess_map = shared.compose_sessions.lock().unwrap();
                    let outcome = run_compose(
                        req,
                        &cfg,
                        job.private,
                        active_model,
                        lex,
                        &py_guard,
                        &shared.user_phrases,
                        &mut lru,
                        &mut sess_map,
                        job.received_at,
                        &|| job.is_cancelled(),
                    );
                    drop(sess_map);
                    drop(lru);
                    drop(py_guard);

                    if job.is_cancelled() {
                        reply_superseded(&job, &shared);
                        continue;
                    }
                    let elapsed_ms = job.received_at.elapsed().as_secs_f64() * 1000.0;
                    let stats_enabled = cfg.stats_enabled;
                    let active_scheme = cfg.input_scheme.clone();
                    // 优先向同步客户端回包，再在内存中聚合遥测数据。
                    send_json(
                        &job.sink,
                        &ComposeResult {
                            version: VERSION,
                            session: req.session,
                            request: req.request,
                            candidates: outcome.candidates,
                            sentence_count: outcome.sentence_count,
                            hint_eligible: outcome.hint_eligible,
                            hint_delay_ms: outcome.hint_delay_ms,
                            is_partial: outcome.is_partial,
                            top1_margin: outcome.top1_margin,
                            elapsed_ms,
                            error: None,
                            config_version: Some(cfg_ver),
                            config: if attach_cfg { Some(cfg) } else { None },
                            model_version: Some(meta.model_version),
                            vocabulary_version: Some(meta.vocabulary_version),
                        },
                    );
                    if outcome.ran_neural && stats_enabled && !job.private {
                        shared.stats_store.record_predict_ext(
                            &meta.model_id,
                            &active_scheme,
                            outcome.compute_ms,
                            outcome.all_cache_hit,
                            outcome.ran_multipath,
                            outcome.top1_margin,
                            outcome.beam_steps_total,
                            outcome.beam_steps_pruned,
                        );
                    }
                }
                JobPayload::Predict(req) => {
                    let start = Instant::now();
                    let mut any_cache_hit = false;
                    let mut all_cache_hit = true;
                    let mut ran_multipath = false;
                    let mut steps_total = 0u64;
                    let mut steps_pruned = 0u64;
                    let predict_one = |model: &mut Model,
                                       py: &[String],
                                       prefix: Option<&str>,
                                       private: bool,
                                       budget: Duration,
                                       any_hit: &mut bool,
                                       all_hit: &mut bool,
                                       st: &mut u64,
                                       sp: &mut u64|
                     -> Result<Vec<Hypothesis>> {
                        if !private
                            && let Some(hit) = shared.cache.lock().unwrap().get(0, py, prefix)
                        {
                            *any_hit = true;
                            return Ok(hit);
                        }
                        *all_hit = false;
                        let out = model.predict_with_options(py, None, prefix, || {
                            job.is_cancelled() || job.received_at.elapsed() > budget
                        })?;
                        *st += out.beam_steps_total;
                        *sp += out.beam_steps_pruned;
                        if !private && !job.is_cancelled() {
                            shared.cache.lock().unwrap().insert(
                                (0, py.to_vec(), prefix.map(ToOwned::to_owned)),
                                out.hypotheses.clone(),
                            );
                        }
                        Ok(out.hypotheses)
                    };

                    let predicted = validate(req, 64).and_then(|_| {
                        let primary_t0 = Instant::now();
                        let primary = predict_one(
                            active_model,
                            &req.pinyin,
                            req.prefix.as_deref(),
                            job.private,
                            Duration::from_millis(120),
                            &mut any_cache_hit,
                            &mut all_cache_hit,
                            &mut steps_total,
                            &mut steps_pruned,
                        )?;
                        let primary_ms = primary_t0.elapsed();
                        let max_extra = cfg.max_segmentation_paths.saturating_sub(1);
                        if req.alternatives.is_empty() || max_extra == 0 {
                            return Ok(primary);
                        }
                        let primary_len = req.pinyin.len();
                        let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
                        let mut paths = Vec::with_capacity(1 + req.alternatives.len());
                        paths.push((0usize, primary_len, primary));
                        let alt_budget = Duration::from_millis(35);
                        for (idx, alt) in req.alternatives.iter().take(max_extra).enumerate() {
                            if alt.len() > primary_len
                                && primary_score >= MULTIPATH_PRIMARY_SCORE_THRESHOLD
                            {
                                continue;
                            }
                            let elapsed_total = job.received_at.elapsed();
                            if job.is_cancelled()
                                || elapsed_total >= alt_budget
                                || elapsed_total.saturating_add(primary_ms) > alt_budget
                            {
                                break;
                            }
                            ran_multipath = true;
                            if let Ok(ah) = predict_one(
                                active_model,
                                alt,
                                req.prefix.as_deref(),
                                job.private,
                                alt_budget,
                                &mut any_cache_hit,
                                &mut all_cache_hit,
                                &mut steps_total,
                                &mut steps_pruned,
                            ) {
                                paths.push((idx + 1, alt.len(), ah));
                            }
                        }
                        if paths.len() == 1 {
                            return Ok(paths.pop().unwrap().2);
                        }
                        let keep = active_model.beam_width() + req.alternatives.len();
                        Ok(merge_multi_path_hypotheses(paths, keep))
                    });

                    if job.is_cancelled() {
                        reply_superseded(&job, &shared);
                        continue;
                    }
                    let elapsed_ms = job.received_at.elapsed().as_secs_f64() * 1000.0;
                    let compute_ms = start.elapsed().as_secs_f64() * 1000.0;
                    let meta = loaded_meta.clone();
                    let stats_enabled = cfg.stats_enabled;
                    let (hypotheses, error, succeeded) = match predicted {
                        Ok(h) => (h, None, true),
                        Err(e) => (vec![], Some(e.to_string()), false),
                    };
                    let top1_margin = if hypotheses.len() >= 2 {
                        Some((hypotheses[0].score - hypotheses[1].score).max(0.0))
                    } else {
                        None
                    };
                    let attach_cfg = req.client_config_version != cfg_ver;
                    send_json(
                        &job.sink,
                        &PredictResult {
                            version: VERSION,
                            session: req.session,
                            request: req.request,
                            hypotheses,
                            elapsed_ms,
                            error,
                            config_version: Some(cfg_ver),
                            config: if attach_cfg { Some(cfg) } else { None },
                            model_version: Some(meta.model_version),
                            vocabulary_version: Some(meta.vocabulary_version),
                        },
                    );
                    if succeeded && stats_enabled && !job.private {
                        shared.stats_store.record_predict_ext(
                            &meta.model_id,
                            req.scheme.as_deref().unwrap_or("full_pinyin"),
                            compute_ms,
                            any_cache_hit && all_cache_hit,
                            ran_multipath,
                            top1_margin,
                            steps_total,
                            steps_pruned,
                        );
                    }
                }
            }
        }
    });
}

#[cfg(unix)]
fn run_server(endpoint: &str, shared: Arc<SharedState>) -> Result<()> {
    use std::os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    };
    let path = PathBuf::from(endpoint);
    if path.exists() {
        ensure!(
            UnixStream::connect(&path).is_err(),
            "OtohaRuntime 守护进程已在运行"
        );
        fs::remove_file(&path)?;
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    for stream in listener.incoming() {
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        let stream = stream?;
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            use std::os::fd::AsRawFd;
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        if rc != 0 || cred.uid != unsafe { libc::geteuid() } {
            continue;
        }
        let writer = Arc::new(Mutex::new(stream.try_clone()?));
        writer
            .lock()
            .unwrap()
            .set_write_timeout(Some(Duration::from_millis(100)))?;
        let s = shared.clone();
        thread::spawn(move || handle_client(stream, writer, s, false));
    }
    thread::sleep(Duration::from_millis(25));
    let _ = fs::remove_file(&path);
    Ok(())
}

#[cfg(windows)]
fn run_server(endpoint: &str, shared: Arc<SharedState>) -> Result<()> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        },
    };
    let wide: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();
    let mut first = true;
    loop {
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        let open_mode = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        first = false;
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                100,
                std::ptr::null(),
            )
        };
        ensure!(handle != INVALID_HANDLE_VALUE, "CreateNamedPipeW 失败");
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            let _ = unsafe { fs::File::from_raw_handle(handle as *mut _) };
            break;
        }
        if connected == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
            let _ = unsafe { fs::File::from_raw_handle(handle as *mut _) };
            continue;
        }
        let file = unsafe { fs::File::from_raw_handle(handle as *mut _) };
        let writer_file = file.try_clone()?;
        let writer = Arc::new(Mutex::new(writer_file));
        let s = shared.clone();
        // Windows 同步命名管道半双工等待，避免读写句柄并发死锁。
        thread::spawn(move || handle_client(file, writer, s, true));
    }
    thread::sleep(Duration::from_millis(25));
    Ok(())
}

fn main() -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }
    #[cfg(windows)]
    unsafe {
        // 提升输入法后端进程调度优先级，避免被系统后台节能策略降频或调度至低能效核心。
        use windows_sys::Win32::System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
        };
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    let args: Vec<String> = std::env::args().collect();
    ensure!(
        args.len() >= 2,
        "用法: otoha-runtime status|config|models|schemes|stats|diagnostics|compose|shutdown|switch-model|check|infer|serve ..."
    );
    match args[1].as_str() {
        "status" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res =
                transport::client_roundtrip(&ep, &json!({"type":"status"}), Duration::from_secs(2))?;
            println!("{res}");
            return Ok(());
        }
        "config" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"get_config"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            return Ok(());
        }
        "models" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"list_models"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            return Ok(());
        }
        "schemes" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"list_schemes"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            return Ok(());
        }
        "diagnostics" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"diagnostics"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            return Ok(());
        }
        "shutdown" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"shutdown"}),
                Duration::from_secs(3),
            )?;
            println!("{res}");
            return Ok(());
        }
        "compose" => {
            ensure!(args.len() >= 3, "用法: otoha-runtime compose RAW [ENDPOINT]");
            let raw = &args[2];
            let ep = args
                .get(3)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({
                    "type": "compose",
                    "version": VERSION,
                    "session": 1,
                    "request": 1,
                    "raw": raw,
                    "full_raw": raw,
                }),
                Duration::from_secs(5),
            )?;
            println!("{res}");
            return Ok(());
        }
        "switch-model" => {
            ensure!(args.len() == 4, "用法: otoha-runtime switch-model ENDPOINT MODEL_ID");
            let res = transport::client_roundtrip(
                &args[2],
                &json!({"type":"switch_model","model_id":args[3]}),
                Duration::from_secs(10),
            )?;
            println!("{res}");
            return Ok(());
        }
        "stats" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let range = args.get(3).cloned().unwrap_or_else(|| "today".into());
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"get_stats","range":range}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            return Ok(());
        }
        _ => {}
    }

    ensure!(args.len() >= 3, "缺少 MODEL_DIR 或 --auto 参数");
    if args[1] != "serve" {
        let model_arg = PathBuf::from(&args[2]);
        let mut model = Model::load(&model_arg)?;
        if args[1] == "check" {
            println!("模型包完整性与 ONNX 接口校验通过");
            return Ok(());
        }
        if args[1] == "infer" {
            for line in std::io::stdin().lock().lines() {
                let v: Value = serde_json::from_str(&line?)?;
                let py: Vec<String> = serde_json::from_value(v["pinyin"].clone())?;
                let prefix: Option<String> = v
                    .get("prefix")
                    .and_then(|p| p.as_str())
                    .map(ToOwned::to_owned);
                let alternatives: Vec<Vec<String>> = v
                    .get("alternatives")
                    .and_then(|a| serde_json::from_value(a.clone()).ok())
                    .unwrap_or_default();
                let start = Instant::now();
                let output = if alternatives.is_empty() {
                    match model.predict_with_prefix(&py, prefix.as_deref(), || false) {
                        Ok(h) => {
                            json!({"hypotheses":h,"elapsed_ms":start.elapsed().as_secs_f64()*1000.})
                        }
                        Err(e) => json!({"error":e.to_string()}),
                    }
                } else {
                    match model.predict_with_prefix(&py, prefix.as_deref(), || false) {
                        Ok(primary) => {
                            let primary_len = py.len();
                            let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
                            let mut paths = vec![(0usize, primary_len, primary)];
                            for (i, alt) in alternatives.iter().enumerate() {
                                if alt.len() > primary_len
                                    && primary_score >= MULTIPATH_PRIMARY_SCORE_THRESHOLD
                                {
                                    continue;
                                }
                                if let Ok(ah) =
                                    model.predict_with_prefix(alt, prefix.as_deref(), || false)
                                {
                                    paths.push((i + 1, alt.len(), ah));
                                }
                            }
                            let merged = if paths.len() == 1 {
                                paths.pop().unwrap().2
                            } else {
                                merge_multi_path_hypotheses(
                                    paths,
                                    model.beam_width() + alternatives.len(),
                                )
                            };
                            json!({"hypotheses":merged,"elapsed_ms":start.elapsed().as_secs_f64()*1000.})
                        }
                        Err(e) => json!({"error":e.to_string()}),
                    }
                };
                println!("{output}");
            }
            return Ok(());
        }
        anyhow::bail!("用法: otoha-runtime serve (--auto | MODEL_DIR) [ENDPOINT]");
    }

    ensure!(
        args.len() == 3 || args.len() == 4,
        "用法: otoha-runtime serve (--auto | MODEL_DIR) [ENDPOINT]"
    );
    let auto_mode = args[2] == "--auto";
    let endpoint = args
        .get(3)
        .cloned()
        .unwrap_or_else(transport::default_endpoint);
    let config_path = default_config_path();
    let saved_model_id = fs::read(&config_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<otoha_runtime::config::RuntimeConfig>(&b).ok())
        .map(|c| c.active_model_id)
        .filter(|id| {
            !id.is_empty() && !id.contains('/') && !id.contains('\\') && !id.contains("..")
        });

    let user_dir = user_models_dir();
    let (model_search_dirs, model_symlink, mut model_opt, active_meta) = if auto_mode {
        let legacy_link = default_data_dir().join("model");
        let legacy_symlink = if fs::symlink_metadata(&legacy_link)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            Some(legacy_link.clone())
        } else {
            None
        };
        let search_dirs = build_model_search_dirs(&user_dir, None);

        // 按优先级解析初始模型：config.json 记录 → 历史用户软链 → 多目录扫描首个合法模型。
        let mut chosen: Option<(String, PathBuf)> = None;
        if let Some(ref sid) = saved_model_id
            && let Some(dir) = find_model_dir_by_id(&search_dirs, sid)
        {
            chosen = Some((sid.clone(), dir));
        }
        if chosen.is_none()
            && legacy_symlink.is_some()
            && let Ok(target) = fs::canonicalize(&legacy_link)
            && is_valid_model_dir(&target)
            && let Some(id) = target.file_name().and_then(|s| s.to_str())
        {
            chosen = Some((id.to_owned(), target));
        }
        if chosen.is_none() {
            let discovered = list_models_multi(&search_dirs, "", "");
            if let Some(first) = discovered.into_iter().find(|m| m.valid) {
                chosen = Some((first.id, PathBuf::from(first.path)));
            }
        }

        match chosen {
            Some((mid, mdir)) => match Model::load(&mdir) {
                Ok(loaded) => {
                    if let Some(ref link) = legacy_symlink {
                        update_model_symlink(link, &mdir);
                    }
                    let meta = ActiveModelMeta {
                        ready: true,
                        model_id: mid,
                        model_version: loaded.manifest.checkpoint_sha256.clone(),
                        vocabulary_version: compute_vocab_version(&loaded)?,
                        format_version: loaded.manifest.format_version,
                        step: loaded.manifest.step,
                    };
                    (search_dirs, legacy_symlink, Some(loaded), meta)
                }
                Err(e) => {
                    eprintln!(
                        "警告：加载模型包 {} 失败（{e}），OtohaRuntime 进入无模型待机模式",
                        mdir.display()
                    );
                    (search_dirs, legacy_symlink, None, ActiveModelMeta::default())
                }
            },
            None => {
                eprintln!(
                    "提示：未发现本地模型包，OtohaRuntime 已进入无模型待机模式（请在 Otoha Studio 导入模型包或安装 otoha-model-pro）"
                );
                (search_dirs, legacy_symlink, None, ActiveModelMeta::default())
            }
        }
    } else {
        let model_arg = PathBuf::from(&args[2]);
        let (arg_model_id, extra_dir, model_symlink) = resolve_model_id_and_dir(&model_arg);
        let search_dirs = build_model_search_dirs(&user_dir, Some(&extra_dir));
        let (loaded, model_id) = if (cfg!(windows) || model_symlink.is_some())
            && let Some(saved_id) = saved_model_id
            && let Some(saved_dir) = find_model_dir_by_id(&search_dirs, &saved_id)
            && let Ok(loaded) = Model::load(&saved_dir)
        {
            if let Some(link) = &model_symlink {
                update_model_symlink(link, &saved_dir);
            }
            (loaded, saved_id)
        } else {
            (Model::load(&model_arg)?, arg_model_id)
        };
        let meta = ActiveModelMeta {
            ready: true,
            model_id,
            model_version: loaded.manifest.checkpoint_sha256.clone(),
            vocabulary_version: compute_vocab_version(&loaded)?,
            format_version: loaded.manifest.format_version,
            step: loaded.manifest.step,
        };
        (search_dirs, model_symlink, Some(loaded), meta)
    };

    let config_store = Arc::new(ConfigStore::load(
        config_path,
        active_meta.model_id.clone(),
    ));
    let (_, initial_cfg) = config_store.snapshot();
    if let Some(ref mut mdl) = model_opt {
        mdl.set_beam_width(initial_cfg.beam_width);
        mdl.set_beam_prune_gap(initial_cfg.beam_prune_gap);
    }

    let custom_keymap_path = default_custom_keymap_path();
    let lex_path = default_lexicon_path();
    let (lexicon, pinyin) = match Lexicon::open(&lex_path) {
        Ok(lex) => {
            let custom_def = load_custom_double_pinyin(&custom_keymap_path);
            let py_engine = PinyinEngine::build(&lex, custom_def);
            (
                Some(Arc::new(lex)),
                Some(Arc::new(RwLock::new(py_engine))),
            )
        }
        Err(e) => {
            eprintln!("警告：未加载 OLEX 词库（{}）：{e}", lex_path.display());
            (None, None)
        }
    };
    let user_phrases = Arc::new(UserPhraseStore::load(default_user_phrases_path()));
    let stats_store = Arc::new(StatsStore::open(&default_stats_path())?);
    StatsStore::spawn_periodic_flusher(stats_store.clone(), Duration::from_secs(5));

    let shared = Arc::new(SharedState {
        endpoint: endpoint.clone(),
        queue: Arc::new((Mutex::new(None::<Job>), Condvar::new())),
        pending_swap: Arc::new(Mutex::new(None::<ModelSwap>)),
        cache: Arc::new(Mutex::new(ComposeLruCache::new(LRU_CAPACITY))),
        compose_sessions: Arc::new(Mutex::new(HashMap::new())),
        config_store,
        stats_store,
        user_phrases,
        lexicon,
        pinyin,
        custom_keymap_path,
        active_meta: Arc::new(Mutex::new(active_meta.clone())),
        user_models_dir: user_dir,
        model_search_dirs,
        model_symlink,
        shutdown_flag: Arc::new(AtomicBool::new(false)),
        started_at: Instant::now(),
    });
    shared.sync_scheme_semicolon_flag();
    spawn_inference_worker(model_opt, active_meta, shared.clone());
    run_server(&endpoint, shared)
}
