//! ORP v1.0 Rhai 沙箱引擎构造、包内隔离模块解析器与 §6.2 宿主标准内置函数库。
//!
//! 严格遵循 `docs/RULE_STANDARD_V1.md` §4–§6：
//! - 禁用 `eval` 与一切文件系统/网络/环境变量/进程能力；
//! - `on_init` 与热路径使用独立配额引擎（热路径：`20_000` 步、`32` 栈深、`16 KiB` 串、`5 ms` 硬超时）；
//! - 包内 `import` 严格限定在 `<orp_root>/scripts/` 且须登记在 `manifest.files`，加载期静态编译并检测循环导入（最大深度 `<= 8`），严禁跨 ORP 共享。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    engine::lexicon::LexiconStack,
    package::orp::{
        OrpManifest, resolve_intra_pack_module_rel_path, resolve_pack_data_file,
    },
};
use anyhow::{Context, Result, bail, ensure};
use regex::RegexBuilder;
use rhai::{
    AST, Array, Dynamic, Engine, EvalAltResult, Module, ModuleResolver, Position, Scope, Shared,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Instant,
};

/// 热路径与初始化期配额常量（对齐 ORP v1.0 §5.2）。
pub const HOT_MAX_OPS: u64 = 20_000;
pub const INIT_MAX_OPS: u64 = 200_000;
pub const MAX_CALL_LEVELS: usize = 32;
pub const MAX_EXPR_DEPTH: usize = 32;
pub const HOT_MAX_STRING_BYTES: usize = 16 * 1024;
pub const INIT_MAX_STRING_BYTES: usize = 1024 * 1024;
pub const HOT_MAX_ARRAY_LEN: usize = 1024;
pub const INIT_MAX_ARRAY_LEN: usize = 8192;
pub const HOT_MAX_MAP_LEN: usize = 256;
pub const INIT_MAX_MAP_LEN: usize = 4096;
/// 热路径单次 Hook 硬超时（发布版严格遵循 ORP v1.0 §5.2 为 5 ms；调试构建未优化且并行单测争抢 CPU，放宽至 50 ms 避免误超时）。
#[cfg(not(debug_assertions))]
pub const HOT_HARD_TIMEOUT_US: u64 = 5_000;
#[cfg(debug_assertions)]
pub const HOT_HARD_TIMEOUT_US: u64 = 50_000;
pub const INIT_HARD_TIMEOUT_US: u64 = 50_000;
pub const MAX_IMPORT_DEPTH: usize = 8;
pub const MAX_LEX_CALLS_PER_HOOK: usize = 64;
pub const MAX_JSON_NESTING_DEPTH: usize = 16;
pub const MAX_REGEX_PATTERN_BYTES: usize = 256;

static MONO_EPOCH: OnceLock<Instant> = OnceLock::new();

#[inline]
pub fn now_mono_us() -> u64 {
    let origin = MONO_EPOCH.get_or_init(Instant::now);
    origin.elapsed().as_micros() as u64
}

/// 每次 Hook 执行前重置的轻量运行时上下文句柄（无跨包共享）。
pub struct SandboxRuntimeHandles {
    pub deadline_us: Arc<AtomicU64>,
    pub lex_calls: Arc<AtomicUsize>,
    pub active_lexicon: Arc<RwLock<Option<Arc<LexiconStack>>>>,
}

impl SandboxRuntimeHandles {
    pub fn new() -> Self {
        Self {
            deadline_us: Arc::new(AtomicU64::new(u64::MAX)),
            lex_calls: Arc::new(AtomicUsize::new(0)),
            active_lexicon: Arc::new(RwLock::new(None)),
        }
    }

    pub fn arm_hook(&self, timeout_us: u64, lexicon: Option<Arc<LexiconStack>>) {
        self.lex_calls.store(0, Ordering::Relaxed);
        if let Ok(mut g) = self.active_lexicon.write() {
            *g = lexicon;
        }
        self.deadline_us
            .store(now_mono_us().saturating_add(timeout_us), Ordering::Release);
    }

    pub fn disarm_hook(&self) {
        self.deadline_us.store(u64::MAX, Ordering::Release);
        if let Ok(mut g) = self.active_lexicon.write() {
            *g = None;
        }
    }

    /// 构造 RAII 守卫，确保无论正常返回、错误提前返回还是异常展开均自动解除限时与词库绑定。
    pub fn arm_guard(
        &self,
        timeout_us: u64,
        lexicon: Option<Arc<LexiconStack>>,
    ) -> HookArmGuard<'_> {
        self.arm_hook(timeout_us, lexicon);
        HookArmGuard { handles: self }
    }
}

/// 沙箱 Hook 执行期 RAII 守卫，离开作用域时自动恢复截止时间并释放活跃词库引用。
pub struct HookArmGuard<'a> {
    handles: &'a SandboxRuntimeHandles,
}

impl Drop for HookArmGuard<'_> {
    fn drop(&mut self) {
        self.handles.disarm_hook();
    }
}

impl Default for SandboxRuntimeHandles {
    fn default() -> Self {
        Self::new()
    }
}

/// 单 ORP 包私有静态模块解析器：仅允许导入加载期预编译并校验过的同包 `scripts/*.rhai` 模块。
#[derive(Clone)]
pub struct IntraPackModuleResolver {
    modules: Arc<HashMap<String, Shared<Module>>>,
}

impl IntraPackModuleResolver {
    pub fn new(modules: HashMap<String, Shared<Module>>) -> Self {
        Self {
            modules: Arc::new(modules),
        }
    }
}

impl ModuleResolver for IntraPackModuleResolver {
    fn resolve(
        &self,
        _engine: &Engine,
        _source: Option<&str>,
        path: &str,
        pos: Position,
    ) -> Result<Shared<Module>, Box<EvalAltResult>> {
        let rel = resolve_intra_pack_module_rel_path(path).map_err(|e| {
            Box::new(EvalAltResult::ErrorModuleNotFound(
                format!("{path}（{e}）"),
                pos,
            ))
        })?;
        self.modules.get(&rel).cloned().ok_or_else(|| {
            Box::new(EvalAltResult::ErrorModuleNotFound(
                format!("同包未登记模块：{rel}"),
                pos,
            ))
        })
    }
}

fn check_json_depth(v: &serde_json::Value, depth: usize) -> Result<()> {
    ensure!(depth <= MAX_JSON_NESTING_DEPTH, "JSON 嵌套深度超过 {MAX_JSON_NESTING_DEPTH}");
    match v {
        serde_json::Value::Array(arr) => {
            for item in arr {
                check_json_depth(item, depth + 1)?;
            }
        }
        serde_json::Value::Object(map) => {
            for val in map.values() {
                check_json_depth(val, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// 构造遵循 `rhai_otoha_v1` 规范的沙箱引擎（`is_init` 区分初始化期与热路径配额及 `pack_read_*` 可用性）。
pub fn build_sandbox_engine(
    orp_root: PathBuf,
    manifest: &OrpManifest,
    is_init: bool,
    resolver: IntraPackModuleResolver,
    handles: &SandboxRuntimeHandles,
) -> Engine {
    let mut engine = Engine::new();

    // 禁用危险特性与 eval
    engine.disable_symbol("eval");
    engine.set_max_call_levels(MAX_CALL_LEVELS);
    engine.set_max_expr_depths(MAX_EXPR_DEPTH, MAX_EXPR_DEPTH);
    if is_init {
        engine.set_max_operations(INIT_MAX_OPS);
        engine.set_max_string_size(INIT_MAX_STRING_BYTES);
        engine.set_max_array_size(INIT_MAX_ARRAY_LEN);
        engine.set_max_map_size(INIT_MAX_MAP_LEN);
    } else {
        engine.set_max_operations(HOT_MAX_OPS);
        engine.set_max_string_size(HOT_MAX_STRING_BYTES);
        engine.set_max_array_size(HOT_MAX_ARRAY_LEN);
        engine.set_max_map_size(HOT_MAX_MAP_LEN);
    }

    let deadline_ref = Arc::clone(&handles.deadline_us);
    engine.on_progress(move |ops| {
        // 每 64 步检查一次墙钟截止时间，平衡精度与零开销
        if ops.is_multiple_of(64) && now_mono_us() > deadline_ref.load(Ordering::Acquire) {
            return Some(Dynamic::from("ORP_TIMEOUT"));
        }
        None
    });

    engine.set_module_resolver(resolver);

    // A. 包内只读静态数据加载（仅 on_init 且声明 pack_data 能力时放行）
    let allow_pack_data = is_init && manifest.has_capability("pack_data");
    let root_text = orp_root.clone();
    let files_text = manifest.files.clone();
    engine.register_fn("pack_read_text", move |rel_path: &str| -> Result<String, Box<EvalAltResult>> {
        if !allow_pack_data {
            return Err("pack_read_text 仅允许在声明 pack_data 能力的 on_init 阶段调用".into());
        }
        let full = resolve_pack_data_file(&root_text, &files_text, rel_path)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(e.to_string().into(), Position::NONE)))?;
        let meta = fs::symlink_metadata(&full)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(format!("读取静态数据元信息失败：{e}").into(), Position::NONE)))?;
        if !meta.file_type().is_file() || meta.len() > INIT_MAX_STRING_BYTES as u64 {
            return Err("pack_read_text 读取目标非法或超过 1 MiB 上限".into());
        }
        let text = fs::read_to_string(&full)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(format!("读取静态数据失败：{e}").into(), Position::NONE)))?;
        if text.len() > INIT_MAX_STRING_BYTES {
            return Err("pack_read_text 读取内容超过 1 MiB 上限".into());
        }
        Ok(text)
    });

    let root_json = orp_root;
    let files_json = manifest.files.clone();
    engine.register_fn("pack_read_json", move |rel_path: &str| -> Result<Dynamic, Box<EvalAltResult>> {
        if !allow_pack_data {
            return Err("pack_read_json 仅允许在声明 pack_data 能力的 on_init 阶段调用".into());
        }
        let full = resolve_pack_data_file(&root_json, &files_json, rel_path)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(e.to_string().into(), Position::NONE)))?;
        let meta = fs::symlink_metadata(&full)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(format!("读取 JSON 元信息失败：{e}").into(), Position::NONE)))?;
        if !meta.file_type().is_file() || meta.len() > INIT_MAX_STRING_BYTES as u64 {
            return Err("pack_read_json 读取目标非法或超过 1 MiB 上限".into());
        }
        let bytes = fs::read(&full)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(format!("读取 JSON 失败：{e}").into(), Position::NONE)))?;
        if bytes.len() > INIT_MAX_STRING_BYTES {
            return Err("pack_read_json 读取内容超过 1 MiB 上限".into());
        }
        let val: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(format!("解析 JSON 失败：{e}").into(), Position::NONE)))?;
        check_json_depth(&val, 0)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(e.to_string().into(), Position::NONE)))?;
        rhai::serde::to_dynamic(&val)
            .map_err(|e| Box::new(EvalAltResult::ErrorRuntime(format!("转换 Dynamic 失败：{e}").into(), Position::NONE)))
    });

    // B. UTF-8 字符级安全字符串辅助
    engine.register_fn("char_len", |s: &str| -> i64 { s.chars().count() as i64 });
    engine.register_fn("char_at", |s: &str, idx: i64| -> String {
        let chars: Vec<char> = s.chars().collect();
        let n = chars.len() as i64;
        let resolved = if idx < 0 { n + idx } else { idx };
        if resolved < 0 || resolved >= n {
            String::new()
        } else {
            chars[resolved as usize].to_string()
        }
    });
    engine.register_fn("char_slice", |s: &str, start: i64, end: i64| -> String {
        let chars: Vec<char> = s.chars().collect();
        let n = chars.len() as i64;
        let st = (if start < 0 { n + start } else { start }).clamp(0, n) as usize;
        let ed = (if end < 0 { n + end } else { end }).clamp(0, n) as usize;
        if st >= ed {
            String::new()
        } else {
            chars[st..ed].iter().collect()
        }
    });
    engine.register_fn("starts_with", |s: &str, prefix: &str| -> bool {
        s.starts_with(prefix)
    });
    engine.register_fn("ends_with", |s: &str, suffix: &str| -> bool {
        s.ends_with(suffix)
    });

    // C. 只读 OLP 词库栈查询（需 lexicon_query 能力；单次 Hook 总计 <= 64 次）
    let allow_lex = manifest.has_capability("lexicon_query");
    let lex_cnt_1 = Arc::clone(&handles.lex_calls);
    let lex_ref_1 = Arc::clone(&handles.active_lexicon);
    engine.register_fn(
        "lex_has_word",
        move |syls: Array, text: &str| -> Result<bool, Box<EvalAltResult>> {
            if !allow_lex {
                return Err("脚本未声明 lexicon_query 能力".into());
            }
            if lex_cnt_1.fetch_add(1, Ordering::Relaxed) >= MAX_LEX_CALLS_PER_HOOK {
                return Err("单次 Hook 词库查询超过 64 次上限".into());
            }
            let s_vec: Vec<String> = syls
                .into_iter()
                .filter_map(|v| v.into_string().ok())
                .collect();
            let refs: Vec<&str> = s_vec.iter().map(String::as_str).collect();
            let guard = lex_ref_1.read().ok();
            Ok(guard
                .as_ref()
                .and_then(|g| g.as_ref())
                .is_some_and(|st| st.lex_has_word(&refs, text)))
        },
    );

    let lex_cnt_2 = Arc::clone(&handles.lex_calls);
    let lex_ref_2 = Arc::clone(&handles.active_lexicon);
    engine.register_fn(
        "lex_tags",
        move |syls: Array, text: &str| -> Result<Array, Box<EvalAltResult>> {
            if !allow_lex {
                return Err("脚本未声明 lexicon_query 能力".into());
            }
            if lex_cnt_2.fetch_add(1, Ordering::Relaxed) >= MAX_LEX_CALLS_PER_HOOK {
                return Err("单次 Hook 词库查询超过 64 次上限".into());
            }
            let s_vec: Vec<String> = syls
                .into_iter()
                .filter_map(|v| v.into_string().ok())
                .collect();
            let refs: Vec<&str> = s_vec.iter().map(String::as_str).collect();
            let guard = lex_ref_2.read().ok();
            let tags = guard
                .as_ref()
                .and_then(|g| g.as_ref())
                .map(|st| st.lex_tags(&refs, text))
                .unwrap_or_default();
            Ok(tags.into_iter().map(Dynamic::from).collect())
        },
    );

    let lex_cnt_3 = Arc::clone(&handles.lex_calls);
    let lex_ref_3 = Arc::clone(&handles.active_lexicon);
    engine.register_fn("lex_s2t", move |text: &str| -> Result<String, Box<EvalAltResult>> {
        if !allow_lex {
            return Err("脚本未声明 lexicon_query 能力".into());
        }
        if lex_cnt_3.fetch_add(1, Ordering::Relaxed) >= MAX_LEX_CALLS_PER_HOOK {
            return Err("单次 Hook 词库查询超过 64 次上限".into());
        }
        let guard = lex_ref_3.read().ok();
        Ok(guard
            .as_ref()
            .and_then(|g| g.as_ref())
            .map(|st| st.convert_s2t(text, 0))
            .unwrap_or_else(|| text.to_owned()))
    });

    let lex_cnt_4 = Arc::clone(&handles.lex_calls);
    let lex_ref_4 = Arc::clone(&handles.active_lexicon);
    engine.register_fn("lex_emoji", move |word: &str| -> Result<Array, Box<EvalAltResult>> {
        if !allow_lex {
            return Err("脚本未声明 lexicon_query 能力".into());
        }
        if lex_cnt_4.fetch_add(1, Ordering::Relaxed) >= MAX_LEX_CALLS_PER_HOOK {
            return Err("单次 Hook 词库查询超过 64 次上限".into());
        }
        let guard = lex_ref_4.read().ok();
        let ems = guard
            .as_ref()
            .and_then(|g| g.as_ref())
            .map(|st| st.lookup_emoji(word))
            .unwrap_or_default();
        Ok(ems.into_iter().map(Dynamic::from).collect())
    });

    // D. 线性时间正则与工具函数（收紧 NFA/DFA 体积上限至 64 KiB，防编译期爆炸并贴合热路径预算）
    engine.register_fn("re_is_match", |pattern: &str, text: &str| -> bool {
        if pattern.len() > MAX_REGEX_PATTERN_BYTES || text.len() > HOT_MAX_STRING_BYTES {
            return false;
        }
        RegexBuilder::new(pattern)
            .size_limit(64 * 1024)
            .dfa_size_limit(64 * 1024)
            .build()
            .is_ok_and(|re| re.is_match(text))
    });
    engine.register_fn("clamp_f", |val: f64, lo: f64, hi: f64| -> f64 {
        if val.is_nan() {
            lo
        } else if lo <= hi {
            val.clamp(lo, hi)
        } else {
            lo
        }
    });
    engine.register_fn("log_debug", |msg: &str| {
        if std::env::var_os("OTOHA_ORP_DEBUG").is_some() {
            let truncated: String = msg.chars().take(256).collect();
            eprintln!("[otoha-orp-debug] {truncated}");
        }
    });

    engine
}

/// 从脚本文本词法级静态提取 `import "..."` 声明（自动跳过注释与字符串字面量，支持分号同行 `import`，拒绝非字面量动态导入）。
pub(super) fn extract_static_imports(source: &str) -> Result<Vec<String>> {
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();

    let is_ident_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let skip_ws_and_comments = |pos: &mut usize| {
        while *pos < n {
            if bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            } else if *pos + 1 < n && bytes[*pos] == b'/' && bytes[*pos + 1] == b'/' {
                *pos += 2;
                while *pos < n && bytes[*pos] != b'\n' {
                    *pos += 1;
                }
            } else if *pos + 1 < n && bytes[*pos] == b'/' && bytes[*pos + 1] == b'*' {
                *pos += 2;
                let mut depth = 1usize;
                while *pos < n && depth > 0 {
                    if *pos + 1 < n && bytes[*pos] == b'/' && bytes[*pos + 1] == b'*' {
                        depth += 1;
                        *pos += 2;
                    } else if *pos + 1 < n && bytes[*pos] == b'*' && bytes[*pos + 1] == b'/' {
                        depth -= 1;
                        *pos += 2;
                    } else {
                        *pos += 1;
                    }
                }
            } else {
                break;
            }
        }
    };

    while i < n {
        skip_ws_and_comments(&mut i);
        if i >= n {
            break;
        }
        let b = bytes[i];
        // 跳过双引号/反引号/单引号字面量，防止字符串内部的 "import" 产生误报。
        if b == b'"' || b == b'`' || b == b'\'' {
            let quote = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // 识别独立关键字 `import`（两侧均非标识符字符，且前一个非空白字符不是 `.` 成员访问）。
        if bytes[i..].starts_with(b"import") {
            let left_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let right_ok = i + 6 == n || !is_ident_byte(bytes[i + 6]);
            let mut prev_non_ws = i;
            while prev_non_ws > 0 && bytes[prev_non_ws - 1].is_ascii_whitespace() {
                prev_non_ws -= 1;
            }
            let is_member = prev_non_ws > 0 && bytes[prev_non_ws - 1] == b'.';
            if left_ok && right_ok && !is_member {
                i += 6;
                skip_ws_and_comments(&mut i);
                // Map 字面量键 `#{ import: ... }` 并非模块导入语句，直接跳过。
                if i < n && bytes[i] == b':' && (i + 1 >= n || bytes[i + 1] != b':') {
                    continue;
                }
                ensure!(
                    i < n && bytes[i] == b'"',
                    "ORP 仅允许静态双引号字符串字面量 import，拒绝动态导入"
                );
                i += 1;
                let lit_start = i;
                while i < n {
                    if bytes[i] == b'\\' {
                        bail!("ORP import 模块路径字面量不允许转义序列");
                    }
                    if bytes[i] == b'"' {
                        break;
                    }
                    i += 1;
                }
                ensure!(i < n && bytes[i] == b'"', "import 语句缺少闭合引号");
                out.push(source[lit_start..i].to_owned());
                i += 1;
                continue;
            }
        }
        i += 1;
    }
    Ok(out)
}

/// 按拓扑顺序静态编译单 ORP 包内所有被依赖的辅助模块，强制检测循环导入与深度上限 `<= 8`。
pub fn compile_intra_pack_modules(
    orp_root: &Path,
    manifest: &OrpManifest,
    handles: &SandboxRuntimeHandles,
) -> Result<(IntraPackModuleResolver, HashMap<String, AST>)> {
    let empty_resolver = IntraPackModuleResolver::new(HashMap::new());
    let base_engine = build_sandbox_engine(
        orp_root.to_path_buf(),
        manifest,
        true,
        empty_resolver,
        handles,
    );

    let mut compiled_mods: HashMap<String, Shared<Module>> = HashMap::new();
    let mut visiting: HashSet<String> = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn compile_module_rec(
        rel: &str,
        depth: usize,
        orp_root: &Path,
        manifest: &OrpManifest,
        handles: &SandboxRuntimeHandles,
        compiled_mods: &mut HashMap<String, Shared<Module>>,
        visiting: &mut HashSet<String>,
    ) -> Result<()> {
        if compiled_mods.contains_key(rel) {
            return Ok(());
        }
        ensure!(
            depth <= MAX_IMPORT_DEPTH,
            "ORP 模块导入深度超过 {MAX_IMPORT_DEPTH} 上限：{rel}"
        );
        ensure!(
            manifest.files.contains_key(rel),
            "ORP import 引用的模块未登记在 manifest.files：{rel}"
        );
        ensure!(visiting.insert(rel.to_owned()), "ORP 检测到循环 import：{rel}");

        let src = fs::read_to_string(orp_root.join(rel))
            .with_context(|| format!("读取 ORP 模块失败：{rel}"))?;
        let imports = extract_static_imports(&src)?;
        for imp in &imports {
            let child_rel = resolve_intra_pack_module_rel_path(imp)?;
            compile_module_rec(
                &child_rel,
                depth + 1,
                orp_root,
                manifest,
                handles,
                compiled_mods,
                visiting,
            )?;
        }

        let res_snap = IntraPackModuleResolver::new(compiled_mods.clone());
        let eng = build_sandbox_engine(orp_root.to_path_buf(), manifest, true, res_snap, handles);
        let _arm = handles.arm_guard(INIT_HARD_TIMEOUT_US, None);
        let ast = eng
            .compile(&src)
            .map_err(|e| anyhow::anyhow!("编译 ORP 模块 {rel} 失败：{e}"))?;
        let mut scope = Scope::new();
        let module = Module::eval_ast_as_new(scope.clone(), &ast, &eng)
            .map_err(|e| anyhow::anyhow!("求值 ORP 模块 {rel} 失败：{e}"))?;
        scope.clear();
        drop(_arm);

        visiting.remove(rel);
        compiled_mods.insert(rel.to_owned(), Shared::new(module));
        Ok(())
    }

    // 扫描所有入口脚本的静态依赖并编译
    let mut entry_sources = Vec::with_capacity(manifest.scripts.len());
    for sc in &manifest.scripts {
        let src = fs::read_to_string(orp_root.join(&sc.path))
            .with_context(|| format!("读取 ORP 入口脚本失败：{}", sc.path))?;
        let imports = extract_static_imports(&src)?;
        for imp in &imports {
            let mod_rel = resolve_intra_pack_module_rel_path(imp)?;
            compile_module_rec(
                &mod_rel,
                1,
                orp_root,
                manifest,
                handles,
                &mut compiled_mods,
                &mut visiting,
            )?;
        }
        entry_sources.push((sc.id.clone(), sc.path.clone(), src));
    }

    let resolver = IntraPackModuleResolver::new(compiled_mods);
    let mut entry_asts = HashMap::with_capacity(entry_sources.len());
    for (id, path, src) in entry_sources {
        let ast = base_engine
            .compile(&src)
            .map_err(|e| anyhow::anyhow!("编译 ORP 入口脚本 {path} 失败：{e}"))?;
        entry_asts.insert(id, ast);
    }

    // 核验每个入口脚本实际导出了 manifest.scripts[].hooks 中声明的全部函数
    for sc in &manifest.scripts {
        let ast = &entry_asts[&sc.id];
        for &h in &sc.hooks {
            let (fn_name, arity) = match h {
                crate::package::orp::OrpHook::OnInit => ("on_init", 1),
                crate::package::orp::OrpHook::OnSegment => ("on_segment", 2),
                crate::package::orp::OrpHook::OnDecodeBias => ("on_decode_bias", 2),
                crate::package::orp::OrpHook::OnCandidates => ("on_candidates", 2),
                crate::package::orp::OrpHook::OnCommit => ("on_commit", 2),
            };
            let found = ast
                .iter_functions()
                .any(|f| f.name == fn_name && f.params.len() == arity);
            if !found {
                bail!(
                    "ORP 脚本 {}（{}）声明了 {:?}，但未定义 fn {fn_name}({arity} 参数)",
                    sc.id,
                    sc.path,
                    h
                );
            }
        }
    }

    Ok((resolver, entry_asts))
}
