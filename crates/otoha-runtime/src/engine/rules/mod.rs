//! ORP v1.0 可编程规则引擎宿主（`OrpRuleStack`）：多包隔离、最小权限上下文与五大生命周期钩子。
//!
//! 严格遵循 `docs/RULE_STANDARD_V1.md` §6–§8：
//! - 每个 ORP 包持有独立的沙箱 `Engine` 与私有 `IntraPackModuleResolver`，物理杜绝跨包代码或状态共享；
//! - 严格落实 4 项最小权限门控（`read_app_context`、`read_surrounding_text`、`read_clock`、`rewrite_commit`）；
//! - 严格保护 `source == "user"` 用户主权红线，禁止脚本删除、改写或压低用户自定义短语；
//! - 单次脚本异常或超时仅隔离本次输出，连续失败 5 次或 1 分钟内超时超 10 次自动熔断。
//!
//! 许可证：GPL-3.0-or-later

pub mod circuit_breaker;
pub mod sandbox;
#[cfg(test)]
mod tests;

use crate::{
    engine::lexicon::LexiconStack,
    package::orp::{
        OrpHook, OrpManifest, OrpPermission, OrpScriptEntry, read_and_verify_orp_dir,
    },
};
use anyhow::Result;
use circuit_breaker::ScriptCircuitBreaker;
use rhai::{AST, Array, Dynamic, Engine, Map, Scope};
use sandbox::{
    HOT_HARD_TIMEOUT_US, INIT_HARD_TIMEOUT_US, SandboxRuntimeHandles, build_sandbox_engine,
    compile_intra_pack_modules,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};

/// 宿主提供的当前按键环境快照（按各 ORP 包权限裁剪后再注入 `ctx.env`）。
#[derive(Debug, Clone, Default)]
pub struct OrpRuntimeEnv {
    pub focused_app: String,
    pub app_category: String,
    pub surrounding_before: String,
    pub allow_surrounding_globally: bool,
    pub timestamp_ms: i64,
    pub local_date: String,
    pub local_time: String,
    pub mode: String,
    pub scheme: String,
}

/// `on_segment` 输入快照。
#[derive(Debug, Clone)]
pub struct OrpSegmentInput {
    pub raw: String,
    pub syllables: Vec<String>,
    pub partial_tail: String,
    pub is_shuangpin: bool,
}

/// 规则脚本直出或插入的候选条目。
#[derive(Debug, Clone)]
pub struct OrpDirectCandidate {
    pub text: String,
    pub comment: String,
    pub score_boost: f64,
    pub pin_rank: Option<usize>,
    pub no_s2t: bool,
}

/// `on_segment` 聚合输出。
#[derive(Debug, Clone, Default)]
pub struct OrpSegmentOutput {
    pub request_tags: Vec<String>,
    pub direct_candidates: Vec<OrpDirectCandidate>,
    pub skip_neural: bool,
}

/// `on_decode_bias` 聚合后的整句一次性解码偏置计划（绝不在逐字内循环调用脚本）。
#[derive(Debug, Clone, Default)]
pub struct OrpDecodeBiasPlan {
    /// `(pos, char) -> 裁剪至 [-8.0, +8.0] 的累计 Logit 偏置`。
    pub token_biases: HashMap<(usize, String), f32>,
    /// `(pos, char)` 本句临时放行的合法汉字。
    pub extra_legal: Vec<(usize, String)>,
    /// `(Option<pos>, char)` 本句临时屏蔽的汉字（`None` 表示全句禁止，优先级高于 `extra_legal`）。
    pub ban_chars: Vec<(Option<usize>, String)>,
    /// 供 LRU 缓存防碰撞使用的确定性指纹。
    pub fingerprint: u64,
}

impl OrpDecodeBiasPlan {
    pub fn is_empty(&self) -> bool {
        self.token_biases.is_empty() && self.extra_legal.is_empty() && self.ban_chars.is_empty()
    }

    fn recompute_fingerprint(&mut self) {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |bytes: &[u8]| {
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        let mut biases: Vec<(&(usize, String), &f32)> = self.token_biases.iter().collect();
        biases.sort_by(|a, b| a.0.cmp(b.0));
        for ((pos, ch), delta) in biases {
            mix(&(*pos as u64).to_le_bytes());
            mix(ch.as_bytes());
            mix(&delta.to_bits().to_le_bytes());
        }
        for (pos, ch) in &self.extra_legal {
            mix(b"E");
            mix(&(*pos as u64).to_le_bytes());
            mix(ch.as_bytes());
        }
        for (pos, ch) in &self.ban_chars {
            mix(b"B");
            mix(&pos.map(|p| p as i64).unwrap_or(-999).to_le_bytes());
            mix(ch.as_bytes());
        }
        self.fingerprint = h;
    }
}

/// 传给 `on_candidates` 的词条标志位。
#[derive(Debug, Clone, Copy, Default)]
pub struct OrpCandidateFlags {
    pub proper_noun: bool,
    pub case_sensitive_latin: bool,
    pub no_s2t: bool,
    pub symbol_or_kaomoji: bool,
}

/// 传给 `on_candidates` 的候选快照。
#[derive(Debug, Clone)]
pub struct OrpCandidateSnapshot {
    pub id: i64,
    pub text: String,
    /// `"user" | "neural" | "lexicon" | "rule"`。
    pub source: String,
    pub consumed_syllables: usize,
    pub score: f64,
    pub tags: Vec<String>,
    pub flags: OrpCandidateFlags,
    pub comment: String,
    pub pin_rank: Option<usize>,
}

/// 传给 `on_commit` 的上屏事件快照。
#[derive(Debug, Clone)]
pub struct OrpCommitInput {
    pub text: String,
    pub source: String,
    pub raw_input: String,
}

/// 单个已加载脚本的健康与熔断状态（供控制面板与诊断接口查询）。
#[derive(Debug, Clone)]
pub struct OrpScriptHealth {
    pub pack_id: String,
    pub script_id: String,
    pub enabled: bool,
    pub tripped: bool,
    pub trip_reason: Option<String>,
}

struct CompiledScript {
    meta: OrpScriptEntry,
    enabled: bool,
    ast: AST,
    frozen_state: Dynamic,
    breaker: Mutex<ScriptCircuitBreaker>,
}

struct LoadedOrpPack {
    manifest: OrpManifest,
    priority: i32,
    resolved_config: Map,
    hot_engine: Engine,
    handles: SandboxRuntimeHandles,
    /// 串行化单包热路径执行，防止并发调用同一 `&OrpRuleStack` 时互相覆盖 `handles` 截止时间与词库句柄。
    exec_lock: Mutex<()>,
    scripts: Vec<CompiledScript>,
}

fn json_to_rhai_dynamic(v: &serde_json::Value) -> Dynamic {
    match v {
        serde_json::Value::Null => Dynamic::UNIT,
        serde_json::Value::Bool(b) => Dynamic::from(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Dynamic::from(i)
            } else if let Some(f) = n.as_f64() {
                Dynamic::from(f)
            } else {
                Dynamic::UNIT
            }
        }
        serde_json::Value::String(s) => Dynamic::from(s.clone()),
        serde_json::Value::Array(arr) => {
            let v: Array = arr.iter().map(json_to_rhai_dynamic).collect();
            Dynamic::from_array(v)
        }
        serde_json::Value::Object(obj) => {
            let mut m = Map::new();
            for (k, val) in obj {
                m.insert(k.as_str().into(), json_to_rhai_dynamic(val));
            }
            Dynamic::from_map(m)
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn take_tail_chars(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_owned()
    } else {
        chars[chars.len() - max_chars..].iter().collect()
    }
}

impl LoadedOrpPack {
    fn load(
        orp_root: &Path,
        priority_override: Option<i32>,
        setting_overrides: &HashMap<String, serde_json::Value>,
        script_toggles: &HashMap<String, bool>,
    ) -> Result<Self> {
        let manifest = read_and_verify_orp_dir(orp_root)?;
        let handles = SandboxRuntimeHandles::new();
        let (resolver, mut asts) = compile_intra_pack_modules(orp_root, &manifest, &handles)?;

        let init_engine = build_sandbox_engine(
            orp_root.to_path_buf(),
            &manifest,
            true,
            resolver.clone(),
            &handles,
        );
        let hot_engine = build_sandbox_engine(
            orp_root.to_path_buf(),
            &manifest,
            false,
            resolver,
            &handles,
        );

        let resolved = manifest.resolve_settings(setting_overrides);
        let mut cfg_map = Map::new();
        for (k, v) in &resolved {
            cfg_map.insert(k.as_str().into(), json_to_rhai_dynamic(v));
        }

        // 按脚本声明优先级降序排列（同值按原数组顺序稳定保持）
        let mut indexed: Vec<(usize, OrpScriptEntry)> =
            manifest.scripts.iter().cloned().enumerate().collect();
        indexed.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then_with(|| a.0.cmp(&b.0)));

        let mut scripts = Vec::with_capacity(indexed.len());
        for (_, meta) in indexed {
            let enabled = script_toggles
                .get(&meta.id)
                .copied()
                .unwrap_or(meta.enabled_by_default);
            let ast = asts
                .remove(&meta.id)
                .ok_or_else(|| anyhow::anyhow!("缺少预编译 AST：{}", meta.id))?;
            let frozen_state = if meta.hooks.contains(&OrpHook::OnInit) {
                let _arm = handles.arm_guard(INIT_HARD_TIMEOUT_US, None);
                let mut scope = Scope::new();
                let res = init_engine.call_fn::<Dynamic>(
                    &mut scope,
                    &ast,
                    "on_init",
                    (cfg_map.clone(),),
                );
                drop(_arm);
                res.map_err(|e| {
                    anyhow::anyhow!("ORP 脚本 {}.{} 执行 on_init 失败：{e}", manifest.rule_id, meta.id)
                })?
            } else {
                Dynamic::UNIT
            };
            scripts.push(CompiledScript {
                meta,
                enabled,
                ast,
                frozen_state,
                breaker: Mutex::new(ScriptCircuitBreaker::new()),
            });
        }

        let priority = priority_override.unwrap_or(manifest.default_priority);
        Ok(Self {
            manifest,
            priority,
            resolved_config: cfg_map,
            hot_engine,
            handles,
            exec_lock: Mutex::new(()),
            scripts,
        })
    }

    fn build_ctx_map(
        &self,
        script: &CompiledScript,
        env: &OrpRuntimeEnv,
        raw: &str,
        syllables: &[String],
        partial_tail: &str,
        request_tags: &[String],
    ) -> Map {
        let mut input = Map::new();
        input.insert("raw".into(), Dynamic::from(raw.to_owned()));
        input.insert(
            "syllables".into(),
            Dynamic::from_array(syllables.iter().cloned().map(Dynamic::from).collect()),
        );
        input.insert("partial_tail".into(), Dynamic::from(partial_tail.to_owned()));
        input.insert(
            "mode".into(),
            Dynamic::from(if env.mode.is_empty() {
                "zh".to_owned()
            } else {
                env.mode.clone()
            }),
        );
        input.insert(
            "scheme".into(),
            Dynamic::from(if env.scheme.is_empty() {
                "quanpin".to_owned()
            } else {
                env.scheme.clone()
            }),
        );
        input.insert(
            "request_tags".into(),
            Dynamic::from_array(request_tags.iter().cloned().map(Dynamic::from).collect()),
        );

        // 按最小权限声明裁剪 env 字段（未声明权限时强制置空/零值）
        let mut env_map = Map::new();
        if self.manifest.has_permission(OrpPermission::ReadAppContext) {
            env_map.insert(
                "focused_app".into(),
                Dynamic::from(env.focused_app.to_ascii_lowercase()),
            );
            env_map.insert(
                "app_category".into(),
                Dynamic::from(if env.app_category.is_empty() {
                    "unknown".to_owned()
                } else {
                    env.app_category.clone()
                }),
            );
        } else {
            env_map.insert("focused_app".into(), Dynamic::from(String::new()));
            env_map.insert("app_category".into(), Dynamic::from("unknown".to_owned()));
        }

        if self.manifest.has_permission(OrpPermission::ReadSurroundingText)
            && env.allow_surrounding_globally
        {
            env_map.insert(
                "surrounding_before".into(),
                Dynamic::from(take_tail_chars(&env.surrounding_before, 32)),
            );
        } else {
            env_map.insert("surrounding_before".into(), Dynamic::from(String::new()));
        }

        if self.manifest.has_permission(OrpPermission::ReadClock) {
            env_map.insert("timestamp_ms".into(), Dynamic::from(env.timestamp_ms));
            env_map.insert("local_date".into(), Dynamic::from(env.local_date.clone()));
            env_map.insert("local_time".into(), Dynamic::from(env.local_time.clone()));
        } else {
            env_map.insert("timestamp_ms".into(), Dynamic::from(0i64));
            env_map.insert("local_date".into(), Dynamic::from(String::new()));
            env_map.insert("local_time".into(), Dynamic::from(String::new()));
        }

        let mut ctx = Map::new();
        ctx.insert("api_version".into(), Dynamic::from(1i64));
        ctx.insert("pack_id".into(), Dynamic::from(self.manifest.rule_id.clone()));
        ctx.insert("script_id".into(), Dynamic::from(script.meta.id.clone()));
        ctx.insert("config".into(), Dynamic::from_map(self.resolved_config.clone()));
        ctx.insert("state".into(), script.frozen_state.clone());
        ctx.insert("input".into(), Dynamic::from_map(input));
        ctx.insert("env".into(), Dynamic::from_map(env_map));
        ctx
    }

    fn should_run_script(&self, script: &CompiledScript, hook: OrpHook, env: &OrpRuntimeEnv) -> bool {
        if !script.enabled || !script.meta.hooks.contains(&hook) {
            return false;
        }
        if let Ok(b) = script.breaker.lock()
            && b.is_tripped()
        {
            return false;
        }
        if !script.meta.app_categories.is_empty() {
            let cat = if self.manifest.has_permission(OrpPermission::ReadAppContext)
                && !env.app_category.is_empty()
            {
                env.app_category.as_str()
            } else {
                "unknown"
            };
            if !script.meta.app_categories.iter().any(|c| c == cat) {
                return false;
            }
        }
        true
    }

    fn invoke_hot_hook(
        &self,
        script: &CompiledScript,
        fn_name: &str,
        ctx: Map,
        arg2: Dynamic,
        lexicon: Option<Arc<LexiconStack>>,
    ) -> Option<Dynamic> {
        let _exec_guard = self.exec_lock.lock().unwrap_or_else(|e| e.into_inner());
        let _arm = self.handles.arm_guard(HOT_HARD_TIMEOUT_US, lexicon);
        let mut scope = Scope::new();
        let res = self
            .hot_engine
            .call_fn::<Dynamic>(&mut scope, &script.ast, fn_name, (ctx, arg2));
        drop(_arm);
        match res {
            Ok(val) => {
                if let Ok(mut b) = script.breaker.lock() {
                    b.record_success();
                }
                Some(val)
            }
            Err(err) => {
                let err_str = err.to_string();
                let is_timeout = err_str.contains("ORP_TIMEOUT")
                    || matches!(*err, rhai::EvalAltResult::ErrorTooManyOperations(_));
                if let Ok(mut b) = script.breaker.lock() {
                    b.record_failure(is_timeout, err_str);
                }
                None
            }
        }
    }
}

/// 跨包有序的 ORP v1.0 规则栈管理器。
pub struct OrpRuleStack {
    packs: Vec<LoadedOrpPack>,
    protect_user_sovereignty: bool,
}

impl Default for OrpRuleStack {
    fn default() -> Self {
        Self::empty()
    }
}

impl OrpRuleStack {
    pub fn empty() -> Self {
        Self {
            packs: Vec::new(),
            protect_user_sovereignty: true,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    pub fn mount_orp_dir(
        &mut self,
        dir: &Path,
        priority_override: Option<i32>,
        setting_overrides: &HashMap<String, serde_json::Value>,
        script_toggles: &HashMap<String, bool>,
    ) -> Result<()> {
        let pack = LoadedOrpPack::load(dir, priority_override, setting_overrides, script_toggles)?;
        self.packs.push(pack);
        self.packs.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.manifest.rule_id.cmp(&b.manifest.rule_id))
        });
        Ok(())
    }

    pub fn health_snapshot(&self) -> Vec<OrpScriptHealth> {
        let mut out = Vec::new();
        for p in &self.packs {
            for s in &p.scripts {
                let (tripped, reason) = s
                    .breaker
                    .lock()
                    .map(|b| (b.is_tripped(), b.trip_reason().map(ToOwned::to_owned)))
                    .unwrap_or((false, None));
                out.push(OrpScriptHealth {
                    pack_id: p.manifest.rule_id.clone(),
                    script_id: s.meta.id.clone(),
                    enabled: s.enabled,
                    tripped,
                    trip_reason: reason,
                });
            }
        }
        out
    }

    /// Hook 2：`on_segment` 链式顺序执行，收集请求标签与直出候选。
    pub fn run_on_segment(
        &self,
        env: &OrpRuntimeEnv,
        seg: &OrpSegmentInput,
        lexicon: Option<Arc<LexiconStack>>,
    ) -> OrpSegmentOutput {
        let mut out = OrpSegmentOutput::default();
        if self.packs.is_empty() {
            return out;
        }
        let mut seen_tags = HashSet::<String>::new();
        let mut seen_direct = HashSet::<String>::new();

        for pack in &self.packs {
            for script in &pack.scripts {
                if !pack.should_run_script(script, OrpHook::OnSegment, env) {
                    continue;
                }
                let ctx = pack.build_ctx_map(
                    script,
                    env,
                    &seg.raw,
                    &seg.syllables,
                    &seg.partial_tail,
                    &out.request_tags,
                );
                let mut seg_map = Map::new();
                seg_map.insert("raw".into(), Dynamic::from(seg.raw.clone()));
                seg_map.insert(
                    "syllables".into(),
                    Dynamic::from_array(seg.syllables.iter().cloned().map(Dynamic::from).collect()),
                );
                seg_map.insert("partial_tail".into(), Dynamic::from(seg.partial_tail.clone()));
                seg_map.insert("is_shuangpin".into(), Dynamic::from(seg.is_shuangpin));

                let Some(ret) = pack.invoke_hot_hook(
                    script,
                    "on_segment",
                    ctx,
                    Dynamic::from_map(seg_map),
                    lexicon.clone(),
                ) else {
                    continue;
                };
                let Some(map) = ret.try_cast::<Map>() else {
                    continue;
                };
                if let Some(tags_val) = map.get("request_tags")
                    && let Ok(arr) = tags_val.clone().into_array()
                {
                    for t in arr.into_iter().take(16) {
                        if let Ok(s) = t.into_string()
                            && !s.is_empty()
                            && seen_tags.insert(s.clone())
                        {
                            out.request_tags.push(s);
                        }
                    }
                }
                let mut added_here = false;
                if let Some(dc_val) = map.get("direct_candidates")
                    && let Ok(arr) = dc_val.clone().into_array()
                {
                    for item in arr.into_iter().take(16) {
                        if let Some(dc) = parse_direct_candidate(item)
                            && seen_direct.insert(dc.text.clone())
                        {
                            out.direct_candidates.push(dc);
                            added_here = true;
                        }
                    }
                }
                if added_here
                    && map
                        .get("skip_neural")
                        .and_then(|v| v.as_bool().ok())
                        .unwrap_or(false)
                {
                    out.skip_neural = true;
                }
            }
        }
        out
    }

    /// Hook 3：`on_decode_bias` 在整句神经解码前一次性聚合偏置计划（裁剪至 `[-8.0, +8.0]`）。
    #[allow(clippy::too_many_arguments)]
    pub fn run_on_decode_bias(
        &self,
        env: &OrpRuntimeEnv,
        raw: &str,
        syllables: &[String],
        partial_tail: &str,
        request_tags: &[String],
        beam_width: usize,
        lexicon: Option<Arc<LexiconStack>>,
    ) -> OrpDecodeBiasPlan {
        let mut plan = OrpDecodeBiasPlan::default();
        if self.packs.is_empty() || syllables.is_empty() {
            return plan;
        }
        let t_len = syllables.len() as i64;
        let mut acc_biases: HashMap<(usize, String), f64> = HashMap::new();

        for pack in &self.packs {
            for script in &pack.scripts {
                if !pack.should_run_script(script, OrpHook::OnDecodeBias, env) {
                    continue;
                }
                let ctx = pack.build_ctx_map(
                    script,
                    env,
                    raw,
                    syllables,
                    partial_tail,
                    request_tags,
                );
                let mut req_map = Map::new();
                req_map.insert(
                    "syllables".into(),
                    Dynamic::from_array(syllables.iter().cloned().map(Dynamic::from).collect()),
                );
                req_map.insert("beam_width".into(), Dynamic::from(beam_width as i64));

                let Some(ret) = pack.invoke_hot_hook(
                    script,
                    "on_decode_bias",
                    ctx,
                    Dynamic::from_map(req_map),
                    lexicon.clone(),
                ) else {
                    continue;
                };
                let Some(map) = ret.try_cast::<Map>() else {
                    continue;
                };

                if let Some(tb) = map.get("token_biases")
                    && let Ok(arr) = tb.clone().into_array()
                {
                    for item in arr.into_iter().take(64) {
                        let Some(im) = item.try_cast::<Map>() else {
                            continue;
                        };
                        let Some(raw_pos) = im.get("pos").and_then(|v| v.as_int().ok()) else {
                            continue;
                        };
                        let pos = if raw_pos < 0 { t_len + raw_pos } else { raw_pos };
                        if pos < 0 || pos >= t_len {
                            continue;
                        }
                        let Some(ch) = im.get("char").and_then(|v| v.clone().into_string().ok()) else {
                            continue;
                        };
                        if ch.chars().count() != 1 {
                            continue;
                        }
                        let delta = im
                            .get("delta")
                            .and_then(dynamic_as_f64)
                            .filter(|d| d.is_finite())
                            .unwrap_or(f64::NAN);
                        if !delta.is_finite() {
                            continue;
                        }
                        *acc_biases.entry((pos as usize, ch)).or_insert(0.0) += delta;
                    }
                }

                if let Some(el) = map.get("extra_legal")
                    && let Ok(arr) = el.clone().into_array()
                {
                    for item in arr.into_iter().take(32) {
                        let Some(im) = item.try_cast::<Map>() else {
                            continue;
                        };
                        let Some(raw_pos) = im.get("pos").and_then(|v| v.as_int().ok()) else {
                            continue;
                        };
                        let pos = if raw_pos < 0 { t_len + raw_pos } else { raw_pos };
                        if pos < 0 || pos >= t_len {
                            continue;
                        }
                        if let Some(ch) = im.get("char").and_then(|v| v.clone().into_string().ok())
                            && ch.chars().count() == 1
                        {
                            plan.extra_legal.push((pos as usize, ch));
                        }
                    }
                }

                if let Some(bc) = map.get("ban_chars")
                    && let Ok(arr) = bc.clone().into_array()
                {
                    for item in arr.into_iter().take(32) {
                        let Some(im) = item.try_cast::<Map>() else {
                            continue;
                        };
                        let Some(ch) = im.get("char").and_then(|v| v.clone().into_string().ok()) else {
                            continue;
                        };
                        if ch.chars().count() != 1 {
                            continue;
                        }
                        let pos_opt = match im.get("pos").and_then(|v| v.as_int().ok()) {
                            None | Some(-999) => None,
                            Some(raw_pos) => {
                                let p = if raw_pos < 0 { t_len + raw_pos } else { raw_pos };
                                if p < 0 || p >= t_len {
                                    continue;
                                }
                                Some(p as usize)
                            }
                        };
                        plan.ban_chars.push((pos_opt, ch));
                    }
                }
            }
        }

        for (key, sum_delta) in acc_biases {
            let clamped = sum_delta.clamp(-8.0, 8.0) as f32;
            if clamped != 0.0 {
                plan.token_biases.insert(key, clamped);
            }
        }
        plan.recompute_fingerprint();
        plan
    }

    /// Hook 4：`on_candidates` 管道式精修候选列表（严格保护 `source == "user"` 主权红线）。
    #[allow(clippy::too_many_arguments)]
    pub fn run_on_candidates(
        &self,
        env: &OrpRuntimeEnv,
        raw: &str,
        syllables: &[String],
        partial_tail: &str,
        request_tags: &[String],
        mut candidates: Vec<OrpCandidateSnapshot>,
        lexicon: Option<Arc<LexiconStack>>,
    ) -> Vec<OrpCandidateSnapshot> {
        if self.packs.is_empty() || candidates.is_empty() {
            return candidates;
        }
        let mut next_id: i64 = candidates
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(-1)
            .saturating_add(1);

        for pack in &self.packs {
            for script in &pack.scripts {
                if !pack.should_run_script(script, OrpHook::OnCandidates, env) {
                    continue;
                }
                let ctx = pack.build_ctx_map(
                    script,
                    env,
                    raw,
                    syllables,
                    partial_tail,
                    request_tags,
                );
                let arr: Array = candidates
                    .iter()
                    .take(32)
                    .map(candidate_to_rhai_map)
                    .collect();

                let Some(ret) = pack.invoke_hot_hook(
                    script,
                    "on_candidates",
                    ctx,
                    Dynamic::from_array(arr),
                    lexicon.clone(),
                ) else {
                    continue;
                };
                let Some(map) = ret.try_cast::<Map>() else {
                    continue;
                };

                let mut dropped_ids = HashSet::<i64>::new();
                let mut seen_adj_ids = HashSet::<i64>::new();
                if let Some(adjs) = map.get("adjustments")
                    && let Ok(adj_arr) = adjs.clone().into_array()
                {
                    for item in adj_arr.into_iter().take(64) {
                        let Some(am) = item.try_cast::<Map>() else {
                            continue;
                        };
                        let Some(cid) = am.get("id").and_then(|v| v.as_int().ok()) else {
                            continue;
                        };
                        if !seen_adj_ids.insert(cid) {
                            continue;
                        }
                        let Some(cand) = candidates.iter_mut().find(|c| c.id == cid) else {
                            continue;
                        };
                        let is_user = cand.source == "user" && self.protect_user_sovereignty;

                        if am.get("drop").and_then(|v| v.as_bool().ok()).unwrap_or(false)
                            && !is_user
                        {
                            dropped_ids.insert(cid);
                            continue;
                        }
                        if let Some(delta) = am.get("score_delta").and_then(dynamic_as_f64)
                            && delta.is_finite()
                        {
                            // 用户自定义短语受主权红线保护，禁止脚本通过负 score_delta 压低排序。
                            let lo = if is_user { 0.0 } else { -10.0 };
                            cand.score += delta.clamp(lo, 10.0);
                        }
                        if !is_user
                            && let Some(rep) = am
                                .get("replace_text")
                                .and_then(|v| v.clone().into_string().ok())
                            && !rep.is_empty()
                        {
                            cand.text = truncate_chars(&rep, 128);
                        }
                        if let Some(cmt) = am.get("comment").and_then(|v| v.clone().into_string().ok()) {
                            cand.comment = truncate_chars(&cmt, 24);
                        }
                        if let Some(pr) = am.get("pin_rank").and_then(|v| v.as_int().ok())
                            && (1..=9).contains(&pr)
                        {
                            cand.pin_rank = Some(pr as usize);
                        }
                    }
                }
                if !dropped_ids.is_empty() {
                    candidates.retain(|c| !dropped_ids.contains(&c.id));
                }

                if let Some(ins) = map.get("insert")
                    && let Ok(ins_arr) = ins.clone().into_array()
                {
                    for item in ins_arr.into_iter().take(8) {
                        let Some(dc) = parse_direct_candidate(item) else {
                            continue;
                        };
                        candidates.push(OrpCandidateSnapshot {
                            id: next_id,
                            text: dc.text,
                            source: "rule".to_owned(),
                            consumed_syllables: syllables.len(),
                            score: dc.score_boost,
                            tags: Vec::new(),
                            flags: OrpCandidateFlags {
                                no_s2t: dc.no_s2t,
                                ..OrpCandidateFlags::default()
                            },
                            comment: dc.comment,
                            pin_rank: dc.pin_rank,
                        });
                        next_id = next_id.saturating_add(1);
                    }
                }
            }
        }

        // 确定性重排：用户自定义短语永不落后于非用户候选；其余按 pin_rank 与 score 降序排列
        let protect_user = self.protect_user_sovereignty;
        candidates.sort_by(|a, b| {
            let ua = protect_user && a.source == "user";
            let ub = protect_user && b.source == "user";
            ub.cmp(&ua)
                .then_with(|| match (a.pin_rank, b.pin_rank) {
                    (Some(pa), Some(pb)) => pa.cmp(&pb),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                })
                .then_with(|| b.score.total_cmp(&a.score))
                .then_with(|| a.id.cmp(&b.id))
        });
        candidates
    }

    /// Hook 5：`on_commit` 链式上屏前文本后处理（仅拥有 `rewrite_commit` 权限且新文本 <= 1024 B 时生效）。
    pub fn run_on_commit(
        &self,
        env: &OrpRuntimeEnv,
        commit: &OrpCommitInput,
        lexicon: Option<Arc<LexiconStack>>,
    ) -> String {
        let mut current = commit.text.clone();
        if self.packs.is_empty() {
            return current;
        }
        let empty_syls: Vec<String> = Vec::new();
        let empty_tags: Vec<String> = Vec::new();

        for pack in &self.packs {
            let can_rewrite = pack.manifest.has_permission(OrpPermission::RewriteCommit);
            for script in &pack.scripts {
                if !pack.should_run_script(script, OrpHook::OnCommit, env) {
                    continue;
                }
                let ctx = pack.build_ctx_map(
                    script,
                    env,
                    &commit.raw_input,
                    &empty_syls,
                    "",
                    &empty_tags,
                );
                let mut cm = Map::new();
                cm.insert("text".into(), Dynamic::from(current.clone()));
                cm.insert("source".into(), Dynamic::from(commit.source.clone()));
                cm.insert("raw_input".into(), Dynamic::from(commit.raw_input.clone()));

                let Some(ret) = pack.invoke_hot_hook(
                    script,
                    "on_commit",
                    ctx,
                    Dynamic::from_map(cm),
                    lexicon.clone(),
                ) else {
                    continue;
                };
                if !can_rewrite || ret.is_unit() {
                    continue;
                }
                let proposed = if let Ok(s) = ret.clone().into_string() {
                    Some(s)
                } else if let Some(m) = ret.try_cast::<Map>() {
                    m.get("text").and_then(|v| v.clone().into_string().ok())
                } else {
                    None
                };
                if let Some(new_text) = proposed
                    && new_text.len() <= 1024
                {
                    current = new_text;
                }
            }
        }
        current
    }
}

fn dynamic_as_f64(v: &Dynamic) -> Option<f64> {
    if let Ok(f) = v.as_float() {
        Some(f)
    } else if let Ok(i) = v.as_int() {
        Some(i as f64)
    } else {
        None
    }
}

fn parse_direct_candidate(item: Dynamic) -> Option<OrpDirectCandidate> {
    let m = item.try_cast::<Map>()?;
    let text = m.get("text")?.clone().into_string().ok()?;
    if text.is_empty() {
        return None;
    }
    let comment = m
        .get("comment")
        .and_then(|v| v.clone().into_string().ok())
        .map(|s| truncate_chars(&s, 24))
        .unwrap_or_default();
    let score_boost = m
        .get("score_boost")
        .and_then(dynamic_as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-10.0, 10.0))
        .unwrap_or(0.0);
    let pin_rank = m
        .get("pin_rank")
        .and_then(|v| v.as_int().ok())
        .filter(|&r| (1..=9).contains(&r))
        .map(|r| r as usize);
    let no_s2t = m
        .get("no_s2t")
        .and_then(|v| v.as_bool().ok())
        .unwrap_or(false);
    Some(OrpDirectCandidate {
        text: truncate_chars(&text, 128),
        comment,
        score_boost,
        pin_rank,
        no_s2t,
    })
}

fn candidate_to_rhai_map(c: &OrpCandidateSnapshot) -> Dynamic {
    let mut flags = Map::new();
    flags.insert("proper_noun".into(), Dynamic::from(c.flags.proper_noun));
    flags.insert(
        "case_sensitive_latin".into(),
        Dynamic::from(c.flags.case_sensitive_latin),
    );
    flags.insert("no_s2t".into(), Dynamic::from(c.flags.no_s2t));
    flags.insert(
        "symbol_or_kaomoji".into(),
        Dynamic::from(c.flags.symbol_or_kaomoji),
    );

    let mut m = Map::new();
    m.insert("id".into(), Dynamic::from(c.id));
    m.insert("text".into(), Dynamic::from(c.text.clone()));
    m.insert("source".into(), Dynamic::from(c.source.clone()));
    m.insert(
        "consumed_syllables".into(),
        Dynamic::from(c.consumed_syllables as i64),
    );
    m.insert("score".into(), Dynamic::from(c.score));
    m.insert(
        "tags".into(),
        Dynamic::from_array(c.tags.iter().cloned().map(Dynamic::from).collect()),
    );
    m.insert("flags".into(), Dynamic::from_map(flags));
    m.insert("comment".into(), Dynamic::from(c.comment.clone()));
    Dynamic::from_map(m)
}
