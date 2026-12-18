//! 守护进程编排层：统一管理生命周期、活跃 OMP v2.0 模型包快照、Per-OMP SAE 补丁、抢占式推理线程、6h 后台更新轮询器与 Unix Socket IPC 路由。
//!
//! 许可证：GPL-3.0-or-later

pub mod diagnostics;
pub mod router;
pub mod state;
pub mod worker;

use crate::{
    composer::ComposeLruCache,
    config::{ConfigStore, RuntimeConfig, default_config_path, default_data_dir},
    inference::{LoadedPack, list_models_multi},
    ipc,
    learning::{LearningStore, default_learning_db_path},
    model_spec::RUNTIME_VERSION,
    omp_archive::is_omp_archive,
    package::{
        manifest::is_valid_model_id,
        pack_store::{
            install_olp_into, install_orp_into, list_installed_lexicon_packs,
            list_installed_rule_packs, user_lexicons_dir, user_rules_dir,
        },
        store::{
            build_model_search_dirs, find_model_dir_by_id, install_omp_into, is_valid_model_dir,
            resolve_model_id_and_dir, unpack_pending_omp_in_dir, update_model_symlink,
            user_models_dir,
        },
    },
    paths::default_sae_patches_dir,
    pinyin::default_custom_keymap_path,
    sae_patches::resolve_active_sae_patch_for_model,
    stats::{StatsStore, default_stats_path},
    updater::{UpdaterService, poller::{UpdaterHostCallbacks, spawn_background_poller}},
    user_dict::{UserPhraseStore, default_user_phrases_path},
};
use anyhow::Result;
use state::{LRU_CAPACITY, ModelSwap, RuntimeState, SaePatchSwap, unpack_loaded_pack};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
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
        let _ = libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let _ = libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }
}

/// 将 `RuntimeState` 适配为 `otoha-updater` 后台轮询器的宿主回调。
pub(crate) struct RuntimeUpdaterHost(pub(crate) Arc<RuntimeState>);

impl UpdaterHostCallbacks for RuntimeUpdaterHost {
    fn runtime_identity(&self) -> (String, String) {
        let meta = self.0.snapshot_meta();
        (meta.model_id, RUNTIME_VERSION.to_owned())
    }

    fn installed_pack_versions(&self) -> (Vec<(String, String)>, Vec<(String, String)>) {
        let (_, cfg) = self.0.config_store.snapshot();
        let lex = list_installed_lexicon_packs(&self.0.user_lexicons_dir, &cfg.enabled_lexicon_packs)
            .into_iter()
            .map(|p| (p.lexicon_id, p.version))
            .collect();
        let health = self.0.snapshot_rule_health();
        let rules = list_installed_rule_packs(
            &self.0.user_rules_dir,
            &cfg.enabled_rule_packs,
            &cfg.rule_pack_settings,
            &health,
        )
        .into_iter()
        .map(|p| (p.rule_id, p.version))
        .collect();
        (lex, rules)
    }

    fn import_and_switch_model(&self, omp_path: &Path) -> Result<(Option<String>, String)> {
        let prev_id = {
            let meta = self.0.snapshot_meta();
            if meta.ready && !meta.model_id.is_empty() {
                Some(meta.model_id)
            } else {
                None
            }
        };
        let (pack, model_id, dst) = install_omp_into(omp_path, &self.0.user_models_dir)?;
        self.0.apply_swap_blocking(pack, model_id.clone(), &dst)?;
        Ok((prev_id, model_id))
    }

    fn import_lexicon_pack(&self, olp_path: &Path) -> Result<()> {
        let _ = install_olp_into(olp_path, &self.0.user_lexicons_dir)?;
        self.0.reload_extension_stacks();
        Ok(())
    }

    fn import_rule_pack(&self, orp_path: &Path) -> Result<()> {
        let _ = install_orp_into(orp_path, &self.0.user_rules_dir)?;
        self.0.reload_extension_stacks();
        Ok(())
    }
}

/// 启动 `otoha-runtime serve` 统一守护进程（支持 `--auto` 自动发现/待机模式、模型目录或 `.omp` 归档）。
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

    let user_dir = user_models_dir();
    let user_sae_patches_dir = default_sae_patches_dir();
    let (model_search_dirs, model_symlink, mut model_opt, active_pack_opt, active_model_dir) =
        if auto_mode {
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

            let mut loaded_triple = None;
            for (mid, mdir) in candidates {
                match LoadedPack::load(&mdir)
                    .and_then(|pack| unpack_loaded_pack(pack, mid.clone(), &custom_keymap_path))
                {
                    Ok((mdl, pack)) => {
                        if let Some(ref link) = legacy_symlink {
                            update_model_symlink(link, &mdir);
                        }
                        loaded_triple = Some((mdl, pack, mdir));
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
            match loaded_triple {
                Some((mdl, pack, mdir)) => {
                    (search_dirs, legacy_symlink, Some(mdl), Some(pack), Some(mdir))
                }
                None => {
                    eprintln!(
                        "提示：未发现兼容当前 OtohaRuntime v{} 的 OMP v2.0 模型包，守护进程已进入无模型待机模式（请在 Otoha Studio 导入 .omp 模型包）",
                        RUNTIME_VERSION
                    );
                    (search_dirs, legacy_symlink, None, None, None)
                }
            }
        } else {
            let model_arg = PathBuf::from(target);
            if is_omp_archive(&model_arg) {
                let (pack, model_id, dst) = install_omp_into(&model_arg, &user_dir)?;
                let search_dirs = build_model_search_dirs(&user_dir, dst.parent());
                let (mdl, active_pack) =
                    unpack_loaded_pack(pack, model_id, &custom_keymap_path)?;
                (search_dirs, None, Some(mdl), Some(active_pack), Some(dst))
            } else {
                let (arg_model_id, extra_dir, model_symlink) = resolve_model_id_and_dir(&model_arg);
                let search_dirs = build_model_search_dirs(&user_dir, Some(&extra_dir));
                let (pack, model_id, chosen_dir) = if model_symlink.is_some()
                    && let Some(saved_id) = saved_model_id
                    && let Some(saved_dir) = find_model_dir_by_id(&search_dirs, &saved_id)
                    && let Ok(loaded) = LoadedPack::load(&saved_dir)
                {
                    if let Some(link) = &model_symlink {
                        update_model_symlink(link, &saved_dir);
                    }
                    (loaded, saved_id, saved_dir)
                } else {
                    (LoadedPack::load(&model_arg)?, arg_model_id, model_arg)
                };
                let (mdl, active_pack) =
                    unpack_loaded_pack(pack, model_id, &custom_keymap_path)?;
                (
                    search_dirs,
                    model_symlink,
                    Some(mdl),
                    Some(active_pack),
                    Some(chosen_dir),
                )
            }
        };

    let initial_model_id = active_pack_opt
        .as_ref()
        .map(|p| p.meta.model_id.clone())
        .unwrap_or_default();
    let config_store = Arc::new(ConfigStore::load(config_path, initial_model_id.clone()));
    let (_, initial_cfg) = config_store.snapshot();
    if let Some(ref mut mdl) = model_opt {
        mdl.apply_runtime_config(&initial_cfg);
        if let Some(ref mdir) = active_model_dir {
            match resolve_active_sae_patch_for_model(
                &user_sae_patches_dir,
                mdir,
                &initial_model_id,
                &mdl.manifest,
                &initial_cfg.active_sae_patches,
            ) {
                Ok((_, patch_opt)) => mdl.set_sae_patch(patch_opt),
                Err(e) => {
                    eprintln!("警告：启动时加载模型 {initial_model_id} 的活跃 SAE 补丁失败，已回退无补丁模式：{e}");
                }
            }
        }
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
    let updater = Arc::new(UpdaterService::new(endpoint.clone(), config_store.clone())?);
    let async_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("otoha-updater-rt")
            .enable_all()
            .build()?,
    );

    let initial_meta = active_pack_opt
        .as_ref()
        .map(|p| p.meta.clone())
        .unwrap_or_default();
    let shared = Arc::new(RuntimeState {
        endpoint: endpoint.clone(),
        queue: Arc::new((Mutex::new(None), Condvar::new())),
        pending_warmup: Arc::new(Mutex::new(None)),
        pending_swap: Arc::new(Mutex::new(None::<ModelSwap>)),
        pending_sae_patch: Arc::new(Mutex::new(None::<SaePatchSwap>)),
        swap_lock: Arc::new(Mutex::new(())),
        cache: Arc::new(Mutex::new(ComposeLruCache::new(LRU_CAPACITY))),
        compose_sessions: Arc::new(Mutex::new(HashMap::new())),
        ctx_clear_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ctx_clear_sessions: Arc::new(Mutex::new(Vec::new())),
        config_store,
        stats_store,
        learning_store,
        trace_recorder,
        user_phrases,
        updater,
        async_rt,
        active_pack: Arc::new(RwLock::new(active_pack_opt)),
        active_lexicon_stack: Arc::new(RwLock::new(None)),
        active_rule_stack: Arc::new(RwLock::new(Arc::new(
            crate::engine::rules::OrpRuleStack::empty(),
        ))),
        custom_keymap_path,
        user_models_dir: user_dir,
        user_sae_patches_dir,
        user_lexicons_dir: user_lexicons_dir(),
        user_rules_dir: user_rules_dir(),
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

    // 启动完全隔离于推理线程的 6h 周期后台更新轮询任务（测试可通过 OTOHA_DISABLE_BG_POLLER=1 禁用）
    let poller_handle = if std::env::var("OTOHA_DISABLE_BG_POLLER").is_ok_and(|v| v == "1") {
        None
    } else {
        let host = Arc::new(RuntimeUpdaterHost(shared.clone()));
        let svc = shared.updater.clone();
        let _guard = shared.async_rt.enter();
        Some(spawn_background_poller(svc, host, Duration::from_secs(60)))
    };

    let server_res = ipc::run_server(&endpoint, shared.clone());
    if let Some(h) = poller_handle {
        h.abort();
    }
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
