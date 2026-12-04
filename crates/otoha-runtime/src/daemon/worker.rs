//! 单槽最新优先（latest-wins）推理工作线程与原子模型热切换执行器。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    composer::run_compose,
    daemon::state::{ActiveModelMeta, JobPayload, RuntimeState, reply_superseded, send_json},
    inference::{Model, merge_multi_path_hypotheses_with_penalty},
    protocol::{ComposeResult, ComposedCandidate, Hypothesis, PredictResult, VERSION, validate},
};
use anyhow::Result;
use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

fn apply_pending_swap(
    model: &mut Option<Model>,
    loaded_meta: &mut ActiveModelMeta,
    shared: &RuntimeState,
) {
    if let Some(swap) = shared.pending_swap.lock().unwrap().take() {
        *model = Some(*swap.model);
        *loaded_meta = swap.pack.meta.clone();
        *shared.active_pack.write().unwrap() = Some(swap.pack);
        shared.clear_all_caches();
        shared.sync_scheme_semicolon_flag();
        shared.sync_decoding_derived_flags();
        let _ = swap.applied_tx.send(());
    }
}

pub fn spawn_inference_worker(
    mut model: Option<Model>,
    mut loaded_meta: ActiveModelMeta,
    shared: Arc<RuntimeState>,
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
                    apply_pending_swap(&mut model, &mut loaded_meta, &shared);
                    if let Some(j) = pending.take() {
                        break j;
                    }
                    pending = wake.wait(pending).unwrap();
                }
            };
            if shared.shutdown_flag.load(Ordering::SeqCst) {
                return;
            }
            apply_pending_swap(&mut model, &mut loaded_meta, &shared);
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
                            comment: "请在 Otoha Studio 导入 .omp 模型包（按 Enter 直出英文）"
                                .into(),
                            preedit: req.raw.clone(),
                            start: req.seg_start,
                            end: req.seg_start.saturating_add(req.raw.len()),
                            source: "otoha_no_model".into(),
                            underline_bytes: 0,
                            canonical_text: None,
                            learned_pinyin_key: None,
                            learned_word: None,
                        };
                        send_json(
                            &job.sink,
                            &ComposeResult {
                                version: VERSION,
                                session: req.session,
                                request: req.request,
                                candidates: vec![standby_cand],
                                display_preedit: Some(req.raw.clone()),
                                prev_syllable_cut: Some(0),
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
            active_model.apply_runtime_config(&cfg);

            match &job.payload {
                JobPayload::Compose(req) => {
                    let meta = loaded_meta.clone();
                    let attach_cfg = req.client_config_version != cfg_ver;
                    let pack_guard = shared.active_pack.read().unwrap();
                    let Some(active_pack) = pack_guard.as_ref() else {
                        drop(pack_guard);
                        send_json(
                            &job.sink,
                            &ComposeResult {
                                version: VERSION,
                                session: req.session,
                                request: req.request,
                                candidates: vec![],
                                display_preedit: Some(req.raw.clone()),
                                prev_syllable_cut: Some(0),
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

                    let learning_guard = if !job.private && cfg.learning_active() {
                        shared.learning_store.read_index()
                    } else {
                        None
                    };
                    let mut lru = shared.cache.lock().unwrap();
                    let mut sess_map = shared.compose_sessions.lock().unwrap();
                    let outcome = run_compose(
                        req,
                        &cfg,
                        job.private,
                        active_model,
                        &active_pack.lexicon,
                        &active_pack.pinyin,
                        &active_pack.rules,
                        &active_pack.policy,
                        &shared.user_phrases,
                        learning_guard.as_deref(),
                        &mut lru,
                        &mut sess_map,
                        job.received_at,
                        &|| job.is_cancelled(),
                    );
                    drop(sess_map);
                    drop(lru);
                    drop(learning_guard);
                    drop(pack_guard);

                    if job.is_cancelled() {
                        reply_superseded(&job, &shared);
                        continue;
                    }
                    let elapsed_ms = job.received_at.elapsed().as_secs_f64() * 1000.0;
                    let app_stats_excluded = req
                        .app
                        .as_deref()
                        .is_some_and(|a| cfg.is_stats_excluded(a));
                    let stats_active = cfg.stats_active()
                        && !app_stats_excluded
                        && !shared.learning_store.is_privacy_blocked();
                    let learning_active =
                        cfg.learning_active() && !shared.learning_store.is_privacy_blocked();
                    let active_scheme = cfg.input_scheme.clone();
                    // 在发出回包前记录展示首选基线，避免紧随回包的 CommitLearn 抢先到达漏掉纠错对比
                    if learning_active
                        && !job.private
                        && req.seg_start == 0
                        && req.cycle_index == 0
                        && !outcome.is_partial
                        && let Some(first) = outcome.candidates.first()
                        && !crate::storage::learning::types::is_non_learnable_source(&first.source)
                    {
                        let txt = first
                            .canonical_text
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&first.text);
                        if let Some(syls) =
                            crate::storage::learning::types::normalize_pinyin_syllables(&first.preedit)
                        {
                            shared
                                .learning_store
                                .record_shown_top1(req.session, syls, txt.to_owned());
                        }
                    }
                    // 优先向客户端回包，再记录零明文聚合遥测数据。
                    send_json(
                        &job.sink,
                        &ComposeResult {
                            version: VERSION,
                            session: req.session,
                            request: req.request,
                            candidates: outcome.candidates,
                            display_preedit: outcome.display_preedit,
                            prev_syllable_cut: outcome.prev_syllable_cut,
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
                    if outcome.ran_neural && stats_active && !job.private {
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
                        let no_cache = private || cfg.privacy_mode;
                        if !no_cache
                            && let Some(hit) = shared.cache.lock().unwrap().get(0, 0, py, prefix)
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
                        if !no_cache && !job.is_cancelled() {
                            shared.cache.lock().unwrap().insert(
                                (0, 0, py.to_vec(), prefix.map(ToOwned::to_owned)),
                                out.hypotheses.clone(),
                            );
                        }
                        Ok(out.hypotheses)
                    };

                    let predicted = validate(req, active_model.manifest.config.max_length).and_then(
                        |_| {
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
                            let mp_threshold = active_model.recommended_multipath_threshold();
                            let extra_penalty = active_model.recommended_extra_syllable_penalty();
                            let mut paths = Vec::with_capacity(1 + req.alternatives.len());
                            paths.push((0usize, primary_len, primary));
                            let alt_budget = Duration::from_millis(35);
                            for (idx, alt) in req.alternatives.iter().take(max_extra).enumerate() {
                                if alt.len() > primary_len && primary_score >= mp_threshold {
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
                            Ok(merge_multi_path_hypotheses_with_penalty(
                                paths,
                                keep,
                                extra_penalty,
                            ))
                        },
                    );

                    if job.is_cancelled() {
                        reply_superseded(&job, &shared);
                        continue;
                    }
                    let elapsed_ms = job.received_at.elapsed().as_secs_f64() * 1000.0;
                    let compute_ms = start.elapsed().as_secs_f64() * 1000.0;
                    let meta = loaded_meta.clone();
                    let app_stats_excluded = req
                        .app
                        .as_deref()
                        .is_some_and(|a| cfg.is_stats_excluded(a));
                    let stats_active = cfg.stats_active()
                        && !app_stats_excluded
                        && !shared.learning_store.is_privacy_blocked();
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
                    if succeeded && stats_active && !job.private {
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
