//! 守护进程编排层：统一管理生命周期、活跃模型包快照、抢占式推理线程与 IPC 路由。
//!
//! 许可证：GPL-3.0-or-later

pub mod diagnostics;
pub mod router;
pub mod state;
pub mod worker;

use crate::{
    composer::ComposeLruCache,
    config::{ConfigStore, RuntimeConfig, default_config_path, default_data_dir},
    inference::{BackendMode, LoadedPack, env_backend_override, list_models_multi, resolve_backend_mode},
    ipc,
    learning::{LearningStore, default_learning_db_path},
    model_spec::RUNTIME_VERSION,
    omp_archive::is_omp_archive,
    package::{
        manifest::is_valid_model_id,
        store::{
            build_model_search_dirs, find_model_dir_by_id, install_omp_into_with_backend,
            is_valid_model_dir, resolve_model_id_and_dir, unpack_pending_omp_in_dir,
            update_model_symlink, user_models_dir,
        },
    },
    pinyin::default_custom_keymap_path,
    stats::{StatsStore, default_stats_path},
    user_dict::{UserPhraseStore, default_user_phrases_path},
};
use anyhow::Result;
use state::{LRU_CAPACITY, ModelSwap, RuntimeState, unpack_loaded_pack};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, AtomicUsize},
    },
    time::{Duration, Instant},
};

/// 进程启动时在平台边界层施加防泄露原语（禁止 Core Dump 与同用户 ptrace 转储，失败不阻塞启动）。
fn harden_daemon_process_memory() {
    #[cfg(target_os = "linux")]
    unsafe {
        // PR_SET_DUMPABLE = 4：禁止同 UID ptrace 附加与生成核心转储
        let _ = libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let _ = libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }

    #[cfg(target_os = "macos")]
    unsafe {
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let _ = libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }
}

/// 启动 `otoha-runtime serve` 守护进程（支持 `--auto` 自动发现/待机模式、模型目录或 `.omp` 归档）。
pub fn serve(target: &str, endpoint: String) -> Result<()> {
    harden_daemon_process_memory();
    let auto_mode = target == "--auto";
    let config_path = default_config_path();
    let custom_keymap_path = default_custom_keymap_path();
    let saved_cfg = fs::read(&config_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<RuntimeConfig>(&b).ok());
    let saved_model_id = saved_cfg
        .as_ref()
        .map(|c| c.active_model_id.clone())
        .filter(|id| is_valid_model_id(id));
    // 启动阶段按「环境变量 OTOHA_BACKEND → 持久化偏好（默认 native）」解析后端；
    // 若未设置环境变量且偏好为 native，则允许在不兼容的旧模型包上优雅回落至 ORT 避免进入待机。
    let startup_backend_mode = match env_backend_override() {
        Some(mode) => mode,
        None => match resolve_backend_mode(saved_cfg.as_ref().map(|c| c.inference_backend.as_str()))
        {
            BackendMode::Native => BackendMode::Auto,
            other => other,
        },
    };

    let user_dir = user_models_dir();
    let (model_search_dirs, model_symlink, mut model_opt, active_pack_opt) = if auto_mode {
        unpack_pending_omp_in_dir(&user_dir);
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

        // 按优先级组装候选队列：config.json 记录 → 软链目标 → 多目录扫描到的全部兼容 OMP 包。
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        let mut push_cand = |id: String, dir: PathBuf| {
            if !candidates.iter().any(|(existing, _)| existing == &id) {
                candidates.push((id, dir));
            }
        };
        if let Some(ref sid) = saved_model_id
            && let Some(dir) = find_model_dir_by_id(&search_dirs, sid)
        {
            push_cand(sid.clone(), dir);
        }
        if legacy_symlink.is_some()
            && let Ok(target_dir) = fs::canonicalize(&legacy_link)
            && is_valid_model_dir(&target_dir)
            && let Some(id) = target_dir.file_name().and_then(|s| s.to_str())
        {
            push_cand(id.to_owned(), target_dir);
        }
        for item in list_models_multi(&search_dirs, "", "")
            .into_iter()
            .filter(|m| m.compatible)
        {
            push_cand(item.id, PathBuf::from(item.path));
        }

        let mut loaded_pair = None;
        for (mid, mdir) in candidates {
            match LoadedPack::load_with_backend(&mdir, startup_backend_mode)
                .and_then(|pack| unpack_loaded_pack(pack, mid.clone(), &custom_keymap_path))
            {
                Ok(pair) => {
                    if let Some(ref link) = legacy_symlink {
                        update_model_symlink(link, &mdir);
                    }
                    loaded_pair = Some(pair);
                    break;
                }
                Err(e) => {
                    eprintln!(
                        "警告：跳过无法加载或版本不兼容的模型包 {}（{e}）",
                        mdir.display()
                    );
                }
            }
        }
        match loaded_pair {
            Some((mdl, pack)) => (search_dirs, legacy_symlink, Some(mdl), Some(pack)),
            None => {
                eprintln!(
                    "提示：未发现兼容当前 OtohaRuntime v{} 的 OMP（v1.0 / v2.0）模型包，守护进程已进入无模型待机模式（请在 Otoha Studio 导入 .omp 模型包）",
                    RUNTIME_VERSION
                );
                (search_dirs, legacy_symlink, None, None)
            }
        }
    } else {
        let model_arg = PathBuf::from(target);
        if is_omp_archive(&model_arg) {
            let (pack, model_id, dst) =
                install_omp_into_with_backend(&model_arg, &user_dir, startup_backend_mode)?;
            let search_dirs = build_model_search_dirs(&user_dir, dst.parent());
            let (mdl, active_pack) = unpack_loaded_pack(pack, model_id, &custom_keymap_path)?;
            (search_dirs, None, Some(mdl), Some(active_pack))
        } else {
            let (arg_model_id, extra_dir, model_symlink) = resolve_model_id_and_dir(&model_arg);
            let search_dirs = build_model_search_dirs(&user_dir, Some(&extra_dir));
            let (pack, model_id) = if (cfg!(windows) || model_symlink.is_some())
                && let Some(saved_id) = saved_model_id
                && let Some(saved_dir) = find_model_dir_by_id(&search_dirs, &saved_id)
                && let Ok(loaded) = LoadedPack::load_with_backend(&saved_dir, startup_backend_mode)
            {
                if let Some(link) = &model_symlink {
                    update_model_symlink(link, &saved_dir);
                }
                (loaded, saved_id)
            } else {
                (
                    LoadedPack::load_with_backend(&model_arg, startup_backend_mode)?,
                    arg_model_id,
                )
            };
            let (mdl, active_pack) = unpack_loaded_pack(pack, model_id, &custom_keymap_path)?;
            (search_dirs, model_symlink, Some(mdl), Some(active_pack))
        }
    };

    let initial_model_id = active_pack_opt
        .as_ref()
        .map(|p| p.meta.model_id.clone())
        .unwrap_or_default();
    let config_store = Arc::new(ConfigStore::load(config_path, initial_model_id));
    let (_, initial_cfg) = config_store.snapshot();
    if let Some(ref mut mdl) = model_opt {
        mdl.apply_runtime_config(&initial_cfg);
    }

    let user_phrases = Arc::new(UserPhraseStore::load(default_user_phrases_path()));
    let stats_store = Arc::new(StatsStore::open(&default_stats_path())?);
    StatsStore::spawn_periodic_flusher(stats_store.clone(), Duration::from_secs(5));
    let learning_store = Arc::new(LearningStore::open(
        default_learning_db_path(),
        initial_cfg.privacy_mode,
    ));
    let trace_recorder = Arc::new(crate::trace::TraceRecorder::open(
        crate::trace::default_trace_dir(),
        &initial_cfg,
    ));

    let initial_meta = active_pack_opt
        .as_ref()
        .map(|p| p.meta.clone())
        .unwrap_or_default();
    let shared = Arc::new(RuntimeState {
        endpoint: endpoint.clone(),
        queue: Arc::new((Mutex::new(None), Condvar::new())),
        pending_warmup: Arc::new(Mutex::new(None)),
        pending_swap: Arc::new(Mutex::new(None::<ModelSwap>)),
        cache: Arc::new(Mutex::new(ComposeLruCache::new(LRU_CAPACITY))),
        compose_sessions: Arc::new(Mutex::new(HashMap::new())),
        ctx_clear_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ctx_clear_sessions: Arc::new(Mutex::new(Vec::new())),
        config_store,
        stats_store,
        learning_store,
        trace_recorder,
        user_phrases,
        active_pack: Arc::new(RwLock::new(active_pack_opt)),
        active_lexicon_stack: Arc::new(RwLock::new(None)),
        active_rule_stack: Arc::new(RwLock::new(Arc::new(
            crate::engine::rules::OrpRuleStack::empty(),
        ))),
        custom_keymap_path,
        user_models_dir: user_dir,
        user_lexicons_dir: crate::package::pack_store::user_lexicons_dir(),
        user_rules_dir: crate::package::pack_store::user_rules_dir(),
        model_search_dirs,
        model_symlink,
        active_clients: Arc::new(AtomicUsize::new(0)),
        shutdown_flag: Arc::new(AtomicBool::new(false)),
        started_at: Instant::now(),
    });
    shared.sync_scheme_semicolon_flag();
    shared.sync_decoding_derived_flags();
    shared.reload_extension_stacks();
    worker::spawn_inference_worker(model_opt, initial_meta, shared.clone());
    let server_res = ipc::run_server(&endpoint, shared.clone());
    shared
        .shutdown_flag
        .store(true, std::sync::atomic::Ordering::SeqCst);
    shared.clear_all_caches();
    shared.queue.1.notify_all();
    shared.stats_store.shutdown_flush();
    shared.learning_store.shutdown_flush();
    shared.trace_recorder.shutdown_flush();
    server_res
}
