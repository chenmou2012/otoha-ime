//! 全拼 + 7 套标准双拼 + 用户自定义双拼编解码、多路径切分与 11 组模糊音引擎。
//!
//! 许可证：GPL-3.0-or-later
//! 双拼方案在加载或热切换时编译为 27×27 查找表，同时为 Studio 键位速查图提供单一事实来源。

use crate::{config::FuzzyPinyinConfig, lexicon::Lexicon};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

/// 零声母编码规则分类。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ZeroInitialMode {
    /// 小鹤 / 自然码风格：单字母双写（aa/ee/oo），双字母原样兼首字母+韵母键，三字母首字母+韵母键
    FlypyZrm,
    /// 微软 / 搜狗 / 拼音加加风格：`o + 韵母键`（同时允许 a/e 开头音节双写或首字母+韵母键）
    OOrSelfPrefix,
    /// 智能 ABC / 紫光风格：统一固定以 `o + 韵母键` 引导
    FixedO,
}

/// 声明式双拼键位定义（内置方案与用户自定义方案共用同一结构）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoublePinyinDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub zero_initial_mode: ZeroInitialMode,
    /// 特殊三声母映射键（小写 ASCII，如 sh->u, ch->i, zh->v）
    pub sh_key: char,
    pub ch_key: char,
    pub zh_key: char,
    /// 韵母 -> 按键列表（支持单个韵母对应主/副键，例如微软双拼 ve 同时支持 t 和 v）
    pub finals: BTreeMap<String, Vec<char>>,
}

/// 导出给 Otoha Studio 键位速查图的单键展示信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyCapMeta {
    pub key: String,
    pub initial: String,
    pub finals: Vec<String>,
}

/// 导出给 Studio 与托盘的方案元信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchemeMeta {
    pub id: String,
    pub name: String,
    pub kind: String, // "full_pinyin" | "double_pinyin"
    pub description: String,
    pub uses_semicolon: bool,
    pub zero_initial_hint: String,
    pub keymap: Vec<KeyCapMeta>,
}

/// 切分出的单个音节片段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSyllable {
    pub pinyin: String,
    pub lex_id: u16,
    pub start: usize,
    pub end: usize,
}

/// 切分结果（含完整多路径、未完音节尾段与全拼简码还音信息）。
#[derive(Debug, Clone, Default)]
pub struct ParseResult {
    pub paths: Vec<Vec<ParsedSyllable>>,
    pub partial: bool,
    /// 若 `partial == true`，表示完整音节前缀在原始输入中的结束字节位置。
    pub partial_end: usize,
    /// 是否通过全拼简码/混拼词图还音产出完整音节路径。
    pub restored: bool,
    /// 若 `restored == true`，保留主 Token 切分片段供短词直查与前缀展示。
    pub raw_tokens: Vec<String>,
    /// 若 `restored == true`，记录每条还音路径相对主路径（下标 0）的词图对数先验差（<= 0.0），
    /// 供阶段二神经多路径合并执行贝叶斯联合打分，避免低熵罕见音节路径仅凭条件概率反超常见词。
    pub path_prior_deltas: Vec<f32>,
}

/// 简码/混拼字符级切分出的单个原始片段。
#[derive(Debug, Clone)]
struct AbbrToken {
    text: String,
    start: usize,
    end: usize,
    is_full: bool,
}

#[inline]
fn key_to_slot(b: u8) -> Option<usize> {
    match b {
        b'a'..=b'z' => Some((b - b'a') as usize),
        b';' => Some(26),
        _ => None,
    }
}

/// 默认自定义双拼键位文件路径（`~/.config/otoha/custom_double_pinyin.json`）。
pub fn default_custom_keymap_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CUSTOM_KEYMAP_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    crate::config::default_config_path()
        .parent()
        .map(|p| p.join("custom_double_pinyin.json"))
        .unwrap_or_else(|| PathBuf::from("custom_double_pinyin.json"))
}

fn make_finals(pairs: &[(&str, &[char])]) -> BTreeMap<String, Vec<char>> {
    let mut m = BTreeMap::new();
    for &(fin, keys) in pairs {
        m.insert(fin.to_owned(), keys.to_vec());
    }
    m
}

/// 返回全部 7 套内置标准双拼键位定义（与业界规范及 Rime 双拼定义严格对齐）。
pub fn builtin_double_pinyin_defs() -> Vec<DoublePinyinDef> {
    vec![
        // 1. 小鹤双拼
        DoublePinyinDef {
            id: "flypy".into(),
            name: "小鹤双拼".into(),
            description: "现代流行布局，零声母双写或首字母+韵母键，按键分布均衡".into(),
            zero_initial_mode: ZeroInitialMode::FlypyZrm,
            sh_key: 'u',
            ch_key: 'i',
            zh_key: 'v',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v']),
                ("iu", &['q']),
                ("ei", &['w']),
                ("uan", &['r']),
                ("ue", &['t']),
                ("ve", &['t']),
                ("un", &['y']),
                ("uo", &['o']),
                ("ie", &['p']),
                ("ong", &['s']),
                ("iong", &['s']),
                ("ai", &['d']),
                ("en", &['f']),
                ("eng", &['g']),
                ("ang", &['h']),
                ("an", &['j']),
                ("ing", &['k']),
                ("uai", &['k']),
                ("iang", &['l']),
                ("uang", &['l']),
                ("ou", &['z']),
                ("ia", &['x']),
                ("ua", &['x']),
                ("ao", &['c']),
                ("ui", &['v']),
                ("in", &['b']),
                ("iao", &['n']),
                ("ian", &['m']),
            ]),
        },
        // 2. 自然码双拼
        DoublePinyinDef {
            id: "zrm".into(),
            name: "自然码双拼".into(),
            description: "经典国民双拼布局，零声母规则与小鹤一致，极易上手".into(),
            zero_initial_mode: ZeroInitialMode::FlypyZrm,
            sh_key: 'u',
            ch_key: 'i',
            zh_key: 'v',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v']),
                ("iu", &['q']),
                ("ia", &['w']),
                ("ua", &['w']),
                ("uan", &['r']),
                ("ue", &['t']),
                ("ve", &['t']),
                ("ing", &['y']),
                ("uai", &['y']),
                ("uo", &['o']),
                ("un", &['p']),
                ("ong", &['s']),
                ("iong", &['s']),
                ("iang", &['d']),
                ("uang", &['d']),
                ("en", &['f']),
                ("eng", &['g']),
                ("ang", &['h']),
                ("an", &['j']),
                ("ao", &['k']),
                ("ai", &['l']),
                ("ei", &['z']),
                ("ie", &['x']),
                ("iao", &['c']),
                ("ui", &['v']),
                ("ou", &['b']),
                ("in", &['n']),
                ("ian", &['m']),
            ]),
        },
        // 3. 微软双拼
        DoublePinyinDef {
            id: "mspy".into(),
            name: "微软双拼".into(),
            description: "Windows 原生双拼布局，使用分号 `;` 输入 ing，零声母 o 引导".into(),
            zero_initial_mode: ZeroInitialMode::OOrSelfPrefix,
            sh_key: 'u',
            ch_key: 'i',
            zh_key: 'v',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v', 'y']),
                ("iu", &['q']),
                ("ia", &['w']),
                ("ua", &['w']),
                ("er", &['r']),
                ("uan", &['r']),
                ("ue", &['t', 'v']),
                ("ve", &['t', 'v']),
                ("uai", &['y']),
                ("uo", &['o']),
                ("un", &['p']),
                ("ong", &['s']),
                ("iong", &['s']),
                ("iang", &['d']),
                ("uang", &['d']),
                ("en", &['f']),
                ("eng", &['g']),
                ("ang", &['h']),
                ("an", &['j']),
                ("ao", &['k']),
                ("ai", &['l']),
                ("ing", &[';']),
                ("ei", &['z']),
                ("ie", &['x']),
                ("iao", &['c']),
                ("ui", &['v']),
                ("ou", &['b']),
                ("in", &['n']),
                ("ian", &['m']),
            ]),
        },
        // 4. 搜狗双拼
        DoublePinyinDef {
            id: "sogou".into(),
            name: "搜狗双拼".into(),
            description: "兼容微软双拼键位（分号 `;` 为 ing），主流商业输入法默认双拼".into(),
            zero_initial_mode: ZeroInitialMode::OOrSelfPrefix,
            sh_key: 'u',
            ch_key: 'i',
            zh_key: 'v',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v', 'y']),
                ("iu", &['q']),
                ("ia", &['w']),
                ("ua", &['w']),
                ("er", &['r']),
                ("uan", &['r']),
                ("ue", &['t', 'v']),
                ("ve", &['t', 'v']),
                ("uai", &['y']),
                ("uo", &['o']),
                ("un", &['p']),
                ("ong", &['s']),
                ("iong", &['s']),
                ("iang", &['d']),
                ("uang", &['d']),
                ("en", &['f']),
                ("eng", &['g']),
                ("ang", &['h']),
                ("an", &['j']),
                ("ao", &['k']),
                ("ai", &['l']),
                ("ing", &[';']),
                ("ei", &['z']),
                ("ie", &['x']),
                ("iao", &['c']),
                ("ui", &['v']),
                ("ou", &['b']),
                ("in", &['n']),
                ("ian", &['m']),
            ]),
        },
        // 5. 智能 ABC 双拼
        DoublePinyinDef {
            id: "abc".into(),
            name: "智能 ABC 双拼".into(),
            description: "经典智能 ABC 方案，zh/ch/sh 位于 a/e/v，零声母固定 o 引导".into(),
            zero_initial_mode: ZeroInitialMode::FixedO,
            zh_key: 'a',
            ch_key: 'e',
            sh_key: 'v',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v']),
                ("ei", &['q']),
                ("ian", &['w']),
                ("er", &['r']),
                ("iu", &['r']),
                ("iang", &['t']),
                ("uang", &['t']),
                ("ing", &['y']),
                ("uo", &['o']),
                ("uan", &['p']),
                ("ong", &['s']),
                ("iong", &['s']),
                ("ia", &['d']),
                ("ua", &['d']),
                ("en", &['f']),
                ("eng", &['g']),
                ("ang", &['h']),
                ("an", &['j']),
                ("ao", &['k']),
                ("ai", &['l']),
                ("iao", &['z']),
                ("ie", &['x']),
                ("in", &['c']),
                ("uai", &['c']),
                ("ou", &['b']),
                ("un", &['n']),
                ("ue", &['m']),
                ("ve", &['m']),
                ("ui", &['m']),
            ]),
        },
        // 6. 紫光双拼
        DoublePinyinDef {
            id: "ziguang".into(),
            name: "紫光双拼".into(),
            description: "紫光华宇经典布局，zh/sh/ch 位于 u/i/a，分号 `;` 为 ing".into(),
            zero_initial_mode: ZeroInitialMode::FixedO,
            zh_key: 'u',
            sh_key: 'i',
            ch_key: 'a',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v']),
                ("ao", &['q']),
                ("en", &['w']),
                ("an", &['r']),
                ("eng", &['t']),
                ("in", &['y']),
                ("uai", &['y']),
                ("uo", &['o']),
                ("ai", &['p']),
                ("ang", &['s']),
                ("ie", &['d']),
                ("ian", &['f']),
                ("iang", &['g']),
                ("uang", &['g']),
                ("ong", &['h']),
                ("iong", &['h']),
                ("er", &['j']),
                ("iu", &['j']),
                ("ei", &['k']),
                ("uan", &['l']),
                ("ing", &[';']),
                ("ou", &['z']),
                ("ia", &['x']),
                ("ua", &['x']),
                ("iao", &['b']),
                ("ue", &['n']),
                ("ve", &['n']),
                ("ui", &['n']),
                ("un", &['m']),
            ]),
        },
        // 7. 拼音加加双拼
        DoublePinyinDef {
            id: "jiajia".into(),
            name: "拼音加加双拼".into(),
            description: "拼音加加布局，sh/ch/zh 位于 i/u/v，高频韵母集中在食指区".into(),
            zero_initial_mode: ZeroInitialMode::OOrSelfPrefix,
            sh_key: 'i',
            ch_key: 'u',
            zh_key: 'v',
            finals: make_finals(&[
                ("a", &['a']),
                ("o", &['o']),
                ("e", &['e']),
                ("i", &['i']),
                ("u", &['u']),
                ("v", &['v']),
                ("er", &['q']),
                ("ing", &['q']),
                ("ei", &['w']),
                ("en", &['r']),
                ("eng", &['t']),
                ("ong", &['y']),
                ("iong", &['y']),
                ("uo", &['o']),
                ("ou", &['p']),
                ("ai", &['s']),
                ("ao", &['d']),
                ("an", &['f']),
                ("ang", &['g']),
                ("iang", &['h']),
                ("uang", &['h']),
                ("ian", &['j']),
                ("iao", &['k']),
                ("in", &['l']),
                ("un", &['z']),
                ("ue", &['x']),
                ("ve", &['x']),
                ("uai", &['x']),
                ("uan", &['c']),
                ("ui", &['v']),
                ("ia", &['b']),
                ("ua", &['b']),
                ("iu", &['n']),
                ("ie", &['m']),
            ]),
        },
    ]
}

/// 加载用户自定义双拼配置（若文件不存在则以小鹤双拼为初始模板）。
pub fn load_custom_double_pinyin(path: &Path) -> DoublePinyinDef {
    if let Ok(bytes) = fs::read(path)
        && let Ok(mut def) = serde_json::from_slice::<DoublePinyinDef>(&bytes)
    {
        def.id = "custom".into();
        if def.name.trim().is_empty() {
            def.name = "自定义双拼".into();
        }
        return def;
    }
    let mut base = builtin_double_pinyin_defs().remove(0);
    base.id = "custom".into();
    base.name = "自定义双拼".into();
    base.description = "用户自定义声母与韵母键位映射方案".into();
    base
}

/// 校验并原子保存用户自定义双拼配置。
pub fn save_custom_double_pinyin(path: &Path, mut def: DoublePinyinDef) -> Result<DoublePinyinDef> {
    def.id = "custom".into();
    if def.name.trim().is_empty() {
        def.name = "自定义双拼".into();
    }
    def.sh_key = def.sh_key.to_ascii_lowercase();
    def.ch_key = def.ch_key.to_ascii_lowercase();
    def.zh_key = def.zh_key.to_ascii_lowercase();
    for k in [def.sh_key, def.ch_key, def.zh_key] {
        ensure!(k.is_ascii_lowercase(), "声母映射键必须为 a-z 小写字母");
    }
    ensure!(
        def.sh_key != def.ch_key && def.sh_key != def.zh_key && def.ch_key != def.zh_key,
        "sh / ch / zh 不能映射到相同按键"
    );
    for keys in def.finals.values_mut() {
        for c in keys.iter_mut() {
            *c = c.to_ascii_lowercase();
            ensure!(
                c.is_ascii_lowercase() || *c == ';',
                "韵母映射键必须为 a-z 或分号 `;`"
            );
        }
        keys.sort_unstable();
        keys.dedup();
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.new");
    let mut data = serde_json::to_vec_pretty(&def)?;
    data.push(b'\n');
    fs::write(&tmp, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
    Ok(def)
}

impl DoublePinyinDef {
    /// 判断该双拼方案是否将分号 `;` 用作韵母编码键。
    pub fn uses_semicolon(&self) -> bool {
        self.finals.values().any(|ks| ks.contains(&';'))
    }

    /// 导出给前端键位图使用的 26/27 键展示数组。
    pub fn to_scheme_meta(&self) -> SchemeMeta {
        let mut keys: Vec<char> = ('a'..='z').collect();
        if self.uses_semicolon() {
            keys.push(';');
        }
        let mut keymap = Vec::with_capacity(keys.len());
        for k in keys {
            let initial = if k == self.zh_key {
                "zh".to_owned()
            } else if k == self.ch_key {
                "ch".to_owned()
            } else if k == self.sh_key {
                "sh".to_owned()
            } else if !matches!(k, 'a' | 'e' | 'i' | 'o' | 'u' | 'v' | ';') {
                k.to_string()
            } else {
                String::new()
            };
            let mut finals = Vec::new();
            for (fin, mapped) in &self.finals {
                if mapped.contains(&k) && fin != "ue" {
                    // 界面展示用 üe 替代 ve，更直观
                    let disp = match fin.as_str() {
                        "v" => "ü",
                        "ve" => "üe",
                        other => other,
                    };
                    if !finals.iter().any(|x| x == disp) {
                        finals.push(disp.to_owned());
                    }
                }
            }
            finals.sort();
            keymap.push(KeyCapMeta {
                key: k.to_string(),
                initial,
                finals,
            });
        }
        let zero_hint = match self.zero_initial_mode {
            ZeroInitialMode::FlypyZrm => "零声母：单字母双写（aa/oo/ee），双字母原样，三字母首字母+韵母键",
            ZeroInitialMode::OOrSelfPrefix => "零声母：o 引导 + 韵母键（a/e 开头亦兼容首字母引导）",
            ZeroInitialMode::FixedO => "零声母：统一固定 o 引导 + 韵母键",
        };
        SchemeMeta {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: "double_pinyin".into(),
            description: self.description.clone(),
            uses_semicolon: self.uses_semicolon(),
            zero_initial_hint: zero_hint.into(),
            keymap,
        }
    }
}

/// 将标准拼音音节拆分为 (声母, 韵母)。
fn split_initial_final(syl: &str) -> (&str, &str) {
    if let Some(rest) = syl.strip_prefix("zh") {
        return ("zh", rest);
    }
    if let Some(rest) = syl.strip_prefix("ch") {
        return ("ch", rest);
    }
    if let Some(rest) = syl.strip_prefix("sh") {
        return ("sh", rest);
    }
    let first = syl.as_bytes()[0];
    if matches!(first, b'a' | b'e' | b'o') {
        ("", syl)
    } else {
        (&syl[0..1], &syl[1..])
    }
}

/// 已编译的 27×27 双拼 O(1) 查找表。
struct CompiledDoublePinyin {
    uses_semicolon: bool,
    /// `pair_table[k0 * 27 + k1]` 存储映射到该双键的全部合法词库音节 ID（按单字权重降序）。
    pair_table: Vec<Vec<u16>>,
    /// `by_first_key[k0]` 存储所有以 `k0` 开头的候选音节 ID（用于未完音节续写）。
    by_first_key: [Vec<u16>; 27],
}

impl CompiledDoublePinyin {
    fn compile(def: &DoublePinyinDef, lex: &Lexicon) -> Self {
        let mut pair_table: Vec<Vec<u16>> = vec![Vec::new(); 27 * 27];
        let mut by_first: [Vec<u16>; 27] = std::array::from_fn(|_| Vec::new());

        let mut add_code = |c0: char, c1: char, sid: u16| {
            let Some(s0) = key_to_slot(c0 as u8) else {
                return;
            };
            let Some(s1) = key_to_slot(c1 as u8) else {
                return;
            };
            let cell = &mut pair_table[s0 * 27 + s1];
            if !cell.contains(&sid) {
                cell.push(sid);
            }
            if !by_first[s0].contains(&sid) {
                by_first[s0].push(sid);
            }
        };

        for (idx, syl) in lex.all_syllables().iter().enumerate() {
            let sid = (idx + 1) as u16;
            if syl.is_empty() {
                continue;
            }
            let (init, fin) = split_initial_final(syl);
            if init.is_empty() {
                // 零声母音节（a, o, e, ai, ei, ao, ou, an, en, er, ang, eng）
                let fin_keys = def.finals.get(fin).cloned().unwrap_or_default();
                let first_ch = syl.chars().next().unwrap();
                match def.zero_initial_mode {
                    ZeroInitialMode::FlypyZrm => {
                        if syl.len() == 1 {
                            add_code(first_ch, first_ch, sid);
                        } else if syl.len() == 2 {
                            let second_ch = syl.chars().nth(1).unwrap();
                            add_code(first_ch, second_ch, sid);
                            for fk in &fin_keys {
                                add_code(first_ch, *fk, sid);
                            }
                        } else {
                            for fk in &fin_keys {
                                add_code(first_ch, *fk, sid);
                            }
                        }
                    }
                    ZeroInitialMode::OOrSelfPrefix => {
                        for fk in &fin_keys {
                            add_code('o', *fk, sid);
                            if matches!(first_ch, 'a' | 'e') {
                                add_code(first_ch, *fk, sid);
                            }
                        }
                        if syl.len() == 2 && matches!(first_ch, 'a' | 'e') {
                            let second_ch = syl.chars().nth(1).unwrap();
                            // 兼容 er 等零声母音节直打原形
                            if syl == "er" {
                                add_code('e', second_ch, sid);
                            }
                        }
                    }
                    ZeroInitialMode::FixedO => {
                        for fk in &fin_keys {
                            add_code('o', *fk, sid);
                        }
                    }
                }
            } else {
                let init_key = match init {
                    "zh" => def.zh_key,
                    "ch" => def.ch_key,
                    "sh" => def.sh_key,
                    other => other.chars().next().unwrap(),
                };
                // j/q/x/y 后的 u/ue/uan/un 兼容 v 映射
                let mut fin_keys = def.finals.get(fin).cloned().unwrap_or_default();
                if matches!(init, "j" | "q" | "x" | "y") && fin == "u" {
                    if let Some(vk) = def.finals.get("v") {
                        for &k in vk {
                            if !fin_keys.contains(&k) {
                                fin_keys.push(k);
                            }
                        }
                    }
                }
                for fk in fin_keys {
                    add_code(init_key, fk, sid);
                }
            }
        }

        // 重码槽按单字最高词频降序排列，保证默认首选符合现代常用度。
        for cell in &mut pair_table {
            cell.sort_by(|&a, &b| {
                lex.top_single_weight(b)
                    .cmp(&lex.top_single_weight(a))
                    .then_with(|| a.cmp(&b))
            });
        }
        for list in &mut by_first {
            list.sort_by(|&a, &b| lex.top_single_weight(b).cmp(&lex.top_single_weight(a)));
        }

        Self {
            uses_semicolon: def.uses_semicolon(),
            pair_table,
            by_first_key: by_first,
        }
    }

    #[inline]
    fn lookup_pair(&self, b0: u8, b1: u8) -> &[u16] {
        let (Some(s0), Some(s1)) = (key_to_slot(b0), key_to_slot(b1)) else {
            return &[];
        };
        &self.pair_table[s0 * 27 + s1]
    }
}

/// 统一拼音/双拼切分器与模糊音扩展器。
pub struct PinyinEngine {
    /// 全拼精准音节映射与前缀补全表
    full_syl_to_id: HashMap<String, u16>,
    full_prefix_completions: HashMap<String, Vec<u16>>,
    /// 已编译的 7 套内置 + 1 套自定义双拼查找表
    double_tables: HashMap<String, CompiledDoublePinyin>,
    /// 所有方案元信息（供 Studio 展示）
    scheme_metas: Vec<SchemeMeta>,
    custom_def: DoublePinyinDef,
}

impl PinyinEngine {
    /// 基于已加载的 `Lexicon` 与自定义双拼定义构建切分引擎。
    pub fn build(lex: &Lexicon, custom_def: DoublePinyinDef) -> Self {
        let mut full_syl_to_id = HashMap::with_capacity(lex.all_syllables().len() + 8);
        let mut full_prefix: HashMap<String, Vec<u16>> = HashMap::new();
        for (idx, syl) in lex.all_syllables().iter().enumerate() {
            let sid = (idx + 1) as u16;
            // 全拼单字母完整音节仅保留真正的零声母单韵母 a/e/o，避免 m/n 截断声母前缀与误切
            if syl.len() == 1 && !matches!(syl.as_str(), "a" | "e" | "o") {
                continue;
            }
            full_syl_to_id.insert(syl.clone(), sid);
            // 兼容常见 ü 简写：nue -> nve, lue -> lve
            if syl == "nve" {
                full_syl_to_id.insert("nue".into(), sid);
            } else if syl == "lve" {
                full_syl_to_id.insert("lue".into(), sid);
            }
            for plen in 1..=syl.len() {
                let pref = &syl[..plen];
                full_prefix.entry(pref.to_owned()).or_default().push(sid);
            }
        }
        for list in full_prefix.values_mut() {
            list.sort_by(|&a, &b| lex.top_single_weight(b).cmp(&lex.top_single_weight(a)));
            list.dedup();
        }

        let mut scheme_metas = Vec::new();
        scheme_metas.push(SchemeMeta {
            id: "full_pinyin".into(),
            name: "全拼".into(),
            kind: "full_pinyin".into(),
            description: "标准汉语全拼，支持智能多路径切分与 `'` 隔音符".into(),
            uses_semicolon: false,
            zero_initial_hint: "标准全拼，无需特殊零声母规则".into(),
            keymap: Vec::new(),
        });

        let mut double_tables = HashMap::new();
        for def in builtin_double_pinyin_defs() {
            scheme_metas.push(def.to_scheme_meta());
            double_tables.insert(def.id.clone(), CompiledDoublePinyin::compile(&def, lex));
        }
        scheme_metas.push(custom_def.to_scheme_meta());
        double_tables.insert(
            "custom".into(),
            CompiledDoublePinyin::compile(&custom_def, lex),
        );

        Self {
            full_syl_to_id,
            full_prefix_completions: full_prefix,
            double_tables,
            scheme_metas,
            custom_def,
        }
    }

    /// 热更新用户自定义双拼表，无需重启进程。
    pub fn reload_custom(&mut self, lex: &Lexicon, custom_def: DoublePinyinDef) {
        self.double_tables.insert(
            "custom".into(),
            CompiledDoublePinyin::compile(&custom_def, lex),
        );
        let new_meta = custom_def.to_scheme_meta();
        if let Some(slot) = self.scheme_metas.iter_mut().find(|m| m.id == "custom") {
            *slot = new_meta;
        } else {
            self.scheme_metas.push(new_meta);
        }
        self.custom_def = custom_def;
    }

    pub fn custom_def(&self) -> &DoublePinyinDef {
        &self.custom_def
    }

    pub fn list_schemes(&self) -> &[SchemeMeta] {
        &self.scheme_metas
    }

    pub fn scheme_uses_semicolon(&self, scheme: &str) -> bool {
        self.double_tables
            .get(scheme)
            .map(|t| t.uses_semicolon)
            .unwrap_or(false)
    }

    pub fn is_double_pinyin(&self, scheme: &str) -> bool {
        scheme != "full_pinyin" && self.double_tables.contains_key(scheme)
    }

    /// 获取未完尾段（如全拼的 `t`/`zh` 或双拼单键 `t`）可能补全的全部合法音节 ID。
    pub fn collect_tail_syllable_ids(&self, scheme: &str, tail: &str) -> Vec<u16> {
        if tail.is_empty() || tail.len() > 6 {
            return Vec::new();
        }
        if let Some(dp) = self.double_tables.get(scheme) {
            if tail.len() == 1
                && let Some(slot) = key_to_slot(tail.as_bytes()[0])
            {
                return dp.by_first_key[slot].clone();
            }
            return Vec::new();
        }
        self.full_prefix_completions
            .get(tail)
            .cloned()
            .unwrap_or_default()
    }

    /// 对原始编码串执行完整多路径切分（支持全拼与全部 7+1 双拼方案）。
    pub fn parse_paths(
        &self,
        scheme: &str,
        raw: &str,
        base: usize,
        max_paths: usize,
        lex: &Lexicon,
    ) -> Vec<Vec<ParsedSyllable>> {
        let max_paths = max_paths.clamp(1, 4);
        if raw.is_empty() {
            return Vec::new();
        }
        if let Some(dp) = self.double_tables.get(scheme) {
            return self.parse_double_pinyin_paths(dp, raw, base, max_paths, lex);
        }
        self.parse_full_pinyin_paths(raw, base, max_paths, lex)
    }

    /// 双拼切分：每两键严格对应一个音节（允许 `'` 显式分隔），重码音节自动展开为备选路径。
    fn parse_double_pinyin_paths(
        &self,
        dp: &CompiledDoublePinyin,
        raw: &str,
        base: usize,
        max_paths: usize,
        lex: &Lexicon,
    ) -> Vec<Vec<ParsedSyllable>> {
        let bytes = raw.as_bytes();
        let mut slots: Vec<(usize, usize, &[u16])> = Vec::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            if bytes[pos] == b'\'' {
                pos += 1;
                continue;
            }
            if pos + 1 >= bytes.len() {
                return Vec::new();
            }
            let cands = dp.lookup_pair(bytes[pos], bytes[pos + 1]);
            if cands.is_empty() {
                return Vec::new();
            }
            slots.push((pos, pos + 2, cands));
            pos += 2;
        }
        if slots.is_empty() || slots.len() > 64 {
            return Vec::new();
        }

        // 主路径：每个槽取词频最高的音节
        let primary: Vec<ParsedSyllable> = slots
            .iter()
            .map(|&(st, ed, cands)| ParsedSyllable {
                pinyin: lex.syllable_str(cands[0]).to_owned(),
                lex_id: cands[0],
                start: st + base,
                end: ed + base,
            })
            .collect();
        let mut out = vec![primary.clone()];

        // 若存在双拼重码槽（如小鹤 `lo` -> `luo` / `lo`），生成至多 max_paths-1 条单槽替换路径
        if max_paths > 1 {
            for (i, &(st, ed, cands)) in slots.iter().enumerate() {
                if cands.len() < 2 {
                    continue;
                }
                for &alt_id in &cands[1..] {
                    if out.len() >= max_paths {
                        break;
                    }
                    let mut alt = primary.clone();
                    alt[i] = ParsedSyllable {
                        pinyin: lex.syllable_str(alt_id).to_owned(),
                        lex_id: alt_id,
                        start: st + base,
                        end: ed + base,
                    };
                    out.push(alt);
                }
                if out.len() >= max_paths {
                    break;
                }
            }
        }
        out
    }

    /// 全拼逆向动态规划多路径切分（支持 `'` 隔音符与二字词防误拆守卫）。
    fn parse_full_pinyin_paths(
        &self,
        raw: &str,
        base: usize,
        max_paths: usize,
        lex: &Lexicon,
    ) -> Vec<Vec<ParsedSyllable>> {
        let bytes = raw.as_bytes();
        let n = bytes.len();
        if n == 0 || !bytes.iter().all(|&b| b.is_ascii_lowercase() || b == b'\'') {
            return Vec::new();
        }
        let mut dp: Vec<Vec<Vec<ParsedSyllable>>> = vec![Vec::new(); n + 1];
        dp[n] = vec![Vec::new()];

        let dp_cap = (max_paths * 3).max(6);
        for pos in (0..n).rev() {
            if bytes[pos] == b'\'' {
                dp[pos] = dp[pos + 1].clone();
                continue;
            }
            struct Cand {
                len: usize,
                edge_order: usize,
                suf_order: usize,
                path: Vec<ParsedSyllable>,
            }
            let mut cands: Vec<Cand> = Vec::new();
            let max_end = (pos + 6).min(n);
            let mut edge_order = 0usize;
            // 最长音节优先（与原 Speller 逆序遍历一致）
            for end in (pos + 1..=max_end).rev() {
                let seg = &raw[pos..end];
                if seg.contains('\'') {
                    continue;
                }
                let Some(&lex_id) = self.full_syl_to_id.get(seg) else {
                    continue;
                };
                if dp[end].is_empty() {
                    continue;
                }
                let head = ParsedSyllable {
                    pinyin: lex.syllable_str(lex_id).to_owned(),
                    lex_id,
                    start: pos + base,
                    end: end + base,
                };
                for (si, suf) in dp[end].iter().enumerate() {
                    if suf.len() + 1 > 64 {
                        continue;
                    }
                    let mut path = Vec::with_capacity(suf.len() + 1);
                    path.push(head.clone());
                    path.extend_from_slice(suf);
                    cands.push(Cand {
                        len: path.len(),
                        edge_order,
                        suf_order: si,
                        path,
                    });
                }
                edge_order += 1;
            }
            if cands.is_empty() {
                continue;
            }
            cands.sort_by(|a, b| {
                (a.len, a.edge_order, a.suf_order).cmp(&(b.len, b.edge_order, b.suf_order))
            });
            let min_len = cands[0].len;
            let mut kept = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            for c in cands {
                if c.len > min_len + 1 {
                    break;
                }
                let sig = path_signature(&c.path);
                if seen.insert(sig) {
                    kept.push(c.path);
                    if kept.len() >= dp_cap {
                        break;
                    }
                }
            }
            dp[pos] = kept;
        }

        if dp[0].is_empty() {
            return Vec::new();
        }
        let raw_paths = &dp[0];
        let base_path = &raw_paths[0];
        let base_len = base_path.len();
        let mut result = vec![base_path.clone()];

        for cand in raw_paths.iter().skip(1) {
            if result.len() >= max_paths {
                break;
            }
            if cand.len() == base_len {
                result.push(cand.clone());
                continue;
            }
            if base_len > 14 || cand.len() != base_len + 1 {
                continue;
            }
            // 保护合法二字词（如 `jintian` -> 「今天」）不被误拆成 3 音节（`jin ti an`）
            if base_len == 2 && lex.has_any_phrase_2(base_path[0].lex_id, base_path[1].lex_id) {
                continue;
            }
            let Some(split_idx) = find_single_split_index(base_path, cand) else {
                continue;
            };
            let s2 = cand[split_idx + 1].pinyin.as_str();
            if s2 == "o" || s2 == "a" {
                continue;
            }
            if !lex.has_any_phrase_2(cand[split_idx].lex_id, cand[split_idx + 1].lex_id) {
                continue;
            }
            result.push(cand.clone());
        }
        result
    }

    /// 将纯声母简拼串拆分为 2..=4 个有效拼音前缀段（优先匹配 `zh`/`ch`/`sh`）。
    pub fn split_initial_tokens(&self, raw: &str) -> Option<Vec<(usize, usize)>> {
        let bytes = raw.as_bytes();
        if bytes.len() < 2 || bytes.len() > 12 {
            return None;
        }
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            if bytes[pos] == b'\'' {
                pos += 1;
                continue;
            }
            if out.len() >= 4 {
                return None;
            }
            let two_ok = pos + 2 <= bytes.len()
                && matches!(&raw[pos..pos + 2], "zh" | "ch" | "sh")
                && self.full_prefix_completions.contains_key(&raw[pos..pos + 2]);
            if two_ok {
                out.push((pos, pos + 2));
                pos += 2;
                continue;
            }
            let one = &raw[pos..pos + 1];
            if self.full_prefix_completions.contains_key(one) {
                out.push((pos, pos + 1));
                pos += 1;
                continue;
            }
            return None;
        }
        if out.len() >= 2 { Some(out) } else { None }
    }

    /// 查找全拼输入串最长的有效单音节前缀字节长度（用于多声母兜底单字展示）。
    pub fn longest_full_prefix_len(&self, raw: &str) -> usize {
        let max_len = raw.len().min(5);
        for len in (1..=max_len).rev() {
            if self.full_prefix_completions.contains_key(&raw[..len]) {
                return len;
            }
        }
        0
    }

    /// 阶段 1A：全拼简码/混拼字符级带权 DAG 切分，返回代价最优的 Top-K Token 序列。
    ///
    /// 边权设计（越低越优先）：
    /// - 完整音节（长度 >= 2）：10；单字母零声母 `a/e/o`：15
    /// - 非完整合法前缀（长度 2..=5，如 `tia`/`zhon`）：16
    /// - 翘舌双字母声母 `zh/ch/sh`：18
    /// - 其余单字母声母：22
    fn tokenize_abbr_dag(
        &self,
        raw: &str,
        base: usize,
        k_best: usize,
    ) -> Vec<(i32, Vec<AbbrToken>)> {
        let bytes = raw.as_bytes();
        let n = bytes.len();
        if n == 0 || n > 128 || !bytes.iter().all(|&b| b.is_ascii_lowercase() || b == b'\'') {
            return Vec::new();
        }
        let mut dp: Vec<Vec<(i32, Vec<AbbrToken>)>> = vec![Vec::new(); n + 1];
        dp[n] = vec![(0, Vec::new())];
        let dp_cap = (k_best * 2).max(8);

        for pos in (0..n).rev() {
            if bytes[pos] == b'\'' {
                dp[pos] = dp[pos + 1].clone();
                continue;
            }
            let max_end = (pos + 6).min(n);
            let mut cands: Vec<(i32, Vec<AbbrToken>)> = Vec::new();

            for end in (pos + 1..=max_end).rev() {
                let seg = &raw[pos..end];
                if seg.contains('\'') || dp[end].is_empty() {
                    continue;
                }
                let seg_len = end - pos;
                let (cost, is_full) = if self.full_syl_to_id.contains_key(seg) {
                    (if seg_len >= 2 { 10 } else { 15 }, true)
                } else if matches!(seg, "zh" | "ch" | "sh")
                    && self.full_prefix_completions.contains_key(seg)
                {
                    (18, false)
                } else if (2..=5).contains(&seg_len)
                    && self.full_prefix_completions.contains_key(seg)
                {
                    (16, false)
                } else if seg_len == 1 && self.full_prefix_completions.contains_key(seg) {
                    (22, false)
                } else {
                    continue;
                };

                let tok = AbbrToken {
                    text: seg.to_owned(),
                    start: pos + base,
                    end: end + base,
                    is_full,
                };
                for (suf_cost, suf_toks) in &dp[end] {
                    if suf_toks.len() + 1 > 64 {
                        continue;
                    }
                    let mut seq = Vec::with_capacity(suf_toks.len() + 1);
                    seq.push(tok.clone());
                    seq.extend_from_slice(suf_toks);
                    cands.push((cost + *suf_cost, seq));
                }
            }

            if cands.is_empty() {
                continue;
            }
            cands.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.len().cmp(&b.1.len())));
            let min_cost = cands[0].0;
            let mut kept = Vec::with_capacity(dp_cap);
            let mut seen: HashSet<String> = HashSet::new();
            for (c, seq) in cands {
                if c > min_cost + 30 {
                    break;
                }
                let sig = abbr_tokens_signature(&seq);
                if seen.insert(sig) {
                    kept.push((c, seq));
                    if kept.len() >= dp_cap {
                        break;
                    }
                }
            }
            dp[pos] = kept;
        }

        if dp[0].is_empty() {
            return Vec::new();
        }
        let min_cost = dp[0][0].0;
        dp[0]
            .iter()
            .filter(|(c, _)| *c <= min_cost + 30)
            .take(k_best)
            .cloned()
            .collect()
    }

    /// 阶段 1B：基于 OLEX 声母倒排索引与归一化负对数概率 Viterbi 将简码/混拼还原为 Top-K 完整音节路径。
    fn restore_full_pinyin_paths(
        &self,
        raw: &str,
        base: usize,
        max_paths: usize,
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: &Lexicon,
    ) -> Option<(Vec<Vec<ParsedSyllable>>, Vec<String>, Vec<f32>)> {
        let token_seqs = self.tokenize_abbr_dag(raw, base, 4);
        if token_seqs.is_empty() {
            return None;
        }

        const NODE_BEAM: usize = 8;
        let log_z_single = lex.log_z_single();
        let log_z_phrase = lex.log_z_phrase();

        struct RestoredCand {
            score: f64,
            path: Vec<ParsedSyllable>,
            raw_tokens: Vec<String>,
        }
        let mut all_cands: Vec<RestoredCand> = Vec::new();

        for (tok_cost, tokens) in token_seqs {
            let l = tokens.len();
            if !(2..=64).contains(&l) {
                continue;
            }
            // 每个状态记录 (累计负对数概率分, 是否至少命中 1 条词组或完整音节锚点, 已还原音节路径)
            let mut dp: Vec<Vec<(f64, bool, Vec<ParsedSyllable>)>> = vec![Vec::new(); l + 1];
            dp[0].push((0.0, false, Vec::new()));

            for i in 0..l {
                if dp[i].is_empty() {
                    continue;
                }
                prune_viterbi_states(&mut dp[i], NODE_BEAM);
                let states = dp[i].clone();

                // 1. 2–4 Token 词组还音边
                let max_span = 4.min(l - i);
                for span in 2..=max_span {
                    let mut sub: [(&str, bool); 4] = [("", false); 4];
                    for k in 0..span {
                        sub[k] = (tokens[i + k].text.as_str(), tokens[i + k].is_full);
                    }
                    let allow_last_expand = i + span == l;
                    let groups = lex.query_abbr_syllable_groups(
                        &sub[..span],
                        allow_last_expand,
                        fuzzy,
                        8,
                    );
                    for g in groups {
                        let edge_score = (g.max_weight.max(1) as f64).ln()
                            - log_z_phrase
                            - 2.5 * (g.full_expanded_count as f64);
                        let mut seg_syls = Vec::with_capacity(span);
                        for k in 0..span {
                            let lex_id = g.syl_ids[k];
                            seg_syls.push(ParsedSyllable {
                                pinyin: lex.syllable_str(lex_id).to_owned(),
                                lex_id,
                                start: tokens[i + k].start,
                                end: tokens[i + k].end,
                            });
                        }
                        for (st_score, _, st_path) in &states {
                            let mut next_path = Vec::with_capacity(st_path.len() + span);
                            next_path.extend_from_slice(st_path);
                            next_path.extend_from_slice(&seg_syls);
                            dp[i + span].push((st_score + edge_score, true, next_path));
                        }
                    }
                }

                // 2. 单 Token 完整音节锚点边（长度 >= 2）或单 Token 孤立声母/前缀兜底边
                let tok = &tokens[i];
                if tok.is_full && tok.text.len() >= 2 {
                    if let Some(&lex_id) = self.full_syl_to_id.get(&tok.text) {
                        let w = lex.top_single_weight(lex_id).max(1) as f64;
                        let edge_score = w.ln() - log_z_single - 2.0;
                        let syl = ParsedSyllable {
                            pinyin: lex.syllable_str(lex_id).to_owned(),
                            lex_id,
                            start: tok.start,
                            end: tok.end,
                        };
                        for (st_score, _, st_path) in &states {
                            let mut next_path = Vec::with_capacity(st_path.len() + 1);
                            next_path.extend_from_slice(st_path);
                            next_path.push(syl.clone());
                            dp[i + 1].push((st_score + edge_score, true, next_path));
                        }
                    }
                } else if let Some(cands) = self.full_prefix_completions.get(&tok.text) {
                    for &lex_id in cands.iter().take(3) {
                        let w = lex.top_single_weight(lex_id).max(1) as f64;
                        let edge_score = w.ln() - log_z_single - 5.5;
                        let syl = ParsedSyllable {
                            pinyin: lex.syllable_str(lex_id).to_owned(),
                            lex_id,
                            start: tok.start,
                            end: tok.end,
                        };
                        for (st_score, grounded, st_path) in &states {
                            let mut next_path = Vec::with_capacity(st_path.len() + 1);
                            next_path.extend_from_slice(st_path);
                            next_path.push(syl.clone());
                            dp[i + 1].push((st_score + edge_score, *grounded, next_path));
                        }
                    }
                }
            }

            if dp[l].is_empty() {
                continue;
            }
            prune_viterbi_states(&mut dp[l], NODE_BEAM);
            let raw_tok_strs: Vec<String> = tokens.into_iter().map(|t| t.text).collect();
            for (st_score, grounded, path) in dp[l].drain(..) {
                if !grounded || path.len() < 2 {
                    continue;
                }
                all_cands.push(RestoredCand {
                    score: st_score - 0.08 * (tok_cost as f64),
                    path,
                    raw_tokens: raw_tok_strs.clone(),
                });
            }
        }

        if all_cands.is_empty() {
            return None;
        }
        all_cands.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));

        let mut paths = Vec::with_capacity(max_paths);
        let mut prior_deltas = Vec::with_capacity(max_paths);
        let mut seen: HashSet<String> = HashSet::new();
        let mut primary_tokens: Vec<String> = Vec::new();
        let mut top_prior = 0.0f64;
        for c in all_cands {
            let sig = path_signature(&c.path);
            if seen.insert(sig) {
                if paths.is_empty() {
                    primary_tokens = c.raw_tokens;
                    top_prior = c.score;
                    prior_deltas.push(0.0);
                } else {
                    prior_deltas.push((c.score - top_prior).min(0.0) as f32);
                }
                paths.push(c.path);
                if paths.len() >= max_paths {
                    break;
                }
            }
        }
        if paths.is_empty() {
            None
        } else {
            Some((paths, primary_tokens, prior_deltas))
        }
    }

    /// 四级优先级切分（含未完尾段检测、全拼简码/混拼词图还音与最长前缀恢复）：
    /// 1. 优先标准完整切分（纯全拼 / 双拼，零改动）；
    /// 2. 其次分离末尾单个合法未完声母/半音节（日常全拼输入中途走零推理快路径）；
    /// 3. 仅在全拼且启用 `abbr_enabled` 时尝试词图还音（整串及末尾误敲回退）；
    /// 4. 最后回退保留最长有效前缀，避免候选栏闪烁消失。
    #[allow(clippy::too_many_arguments)]
    pub fn parse_with_tail(
        &self,
        scheme: &str,
        raw: &str,
        base: usize,
        max_paths: usize,
        min_partial_syllables: usize,
        abbr_enabled: bool,
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: &Lexicon,
    ) -> ParseResult {
        // 优先级 1：标准完整切分
        let full = self.parse_paths(scheme, raw, base, max_paths, lex);
        if !full.empty_or_none() {
            return ParseResult {
                paths: full,
                partial: false,
                partial_end: base + raw.len(),
                restored: false,
                raw_tokens: Vec::new(),
                path_prior_deltas: Vec::new(),
            };
        }

        // 优先级 2：完整前缀 + 单个合法未完尾段
        let max_tail = if self.is_double_pinyin(scheme) {
            1
        } else {
            raw.len().min(5)
        };
        for tail_len in 1..=max_tail {
            let split = raw.len().saturating_sub(tail_len);
            if split == 0 {
                break;
            }
            let tail = &raw[split..];
            if self.collect_tail_syllable_ids(scheme, tail).is_empty() {
                continue;
            }
            let prefix_paths = self.parse_paths(scheme, &raw[..split], base, max_paths, lex);
            if let Some(first) = prefix_paths.first()
                && first.len() >= min_partial_syllables
            {
                return ParseResult {
                    paths: prefix_paths,
                    partial: true,
                    partial_end: base + split,
                    restored: false,
                    raw_tokens: Vec::new(),
                    path_prior_deltas: Vec::new(),
                };
            }
        }

        // 优先级 3：全拼简码与简全混拼两级词图还音（严格不影响双拼方案）
        if abbr_enabled && !self.is_double_pinyin(scheme) {
            if let Some((paths, raw_tokens, path_prior_deltas)) =
                self.restore_full_pinyin_paths(raw, base, max_paths, fuzzy, lex)
            {
                return ParseResult {
                    paths,
                    partial: false,
                    partial_end: base + raw.len(),
                    restored: true,
                    raw_tokens,
                    path_prior_deltas,
                };
            }
            // 末尾误敲非法字符（如 `nhaov`）时向前回退至多 4 字节尝试最长可还音前缀，避免候选栏闪烁
            let min_split = raw.len().saturating_sub(4).max(2);
            for split in (min_split..raw.len()).rev() {
                if let Some((paths, raw_tokens, path_prior_deltas)) =
                    self.restore_full_pinyin_paths(&raw[..split], base, max_paths, fuzzy, lex)
                {
                    return ParseResult {
                        paths,
                        partial: true,
                        partial_end: base + split,
                        restored: true,
                        raw_tokens,
                        path_prior_deltas,
                    };
                }
            }
        }

        // 优先级 4：温和前缀恢复（末尾多声母续打或双拼误敲非法双键时保留最长有效前缀）
        for split in (1..raw.len()).rev() {
            if self.is_double_pinyin(scheme) && split % 2 != 0 && !raw[..split].contains('\'') {
                continue;
            }
            let prefix_paths = self.parse_paths(scheme, &raw[..split], base, max_paths, lex);
            if let Some(first) = prefix_paths.first()
                && first.len() >= min_partial_syllables
            {
                return ParseResult {
                    paths: prefix_paths,
                    partial: true,
                    partial_end: base + split,
                    restored: false,
                    raw_tokens: Vec::new(),
                    path_prior_deltas: Vec::new(),
                };
            }
        }
        ParseResult::default()
    }
}

fn abbr_tokens_signature(seq: &[AbbrToken]) -> String {
    let mut sig = String::new();
    for (i, t) in seq.iter().enumerate() {
        if i > 0 {
            sig.push('|');
        }
        sig.push_str(&t.text);
    }
    sig
}

fn prune_viterbi_states(states: &mut Vec<(f64, bool, Vec<ParsedSyllable>)>, cap: usize) {
    states.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen: HashSet<String> = HashSet::new();
    let mut kept = Vec::with_capacity(cap.min(states.len()));
    for st in states.drain(..) {
        let sig = path_signature(&st.2);
        if seen.insert(sig) {
            kept.push(st);
            if kept.len() >= cap {
                break;
            }
        }
    }
    *states = kept;
}

trait EmptyHelper {
    fn empty_or_none(&self) -> bool;
}
impl EmptyHelper for Vec<Vec<ParsedSyllable>> {
    fn empty_or_none(&self) -> bool {
        self.is_empty() || self[0].is_empty()
    }
}

/// 计算路径的唯一拼音签名。
pub fn path_signature(path: &[ParsedSyllable]) -> String {
    let mut sig = String::new();
    for (i, p) in path.iter().enumerate() {
        if i > 0 {
            sig.push('\'');
        }
        sig.push_str(&p.pinyin);
    }
    sig
}

/// 若 `alt` 恰好是将 `base` 第 `k` 个音节拆分成两个音节所得，返回 `Some(k)`。
pub fn find_single_split_index(
    base: &[ParsedSyllable],
    alt: &[ParsedSyllable],
) -> Option<usize> {
    if alt.len() != base.len() + 1 {
        return None;
    }
    let mut k = 0usize;
    while k < base.len() && base[k].start == alt[k].start && base[k].end == alt[k].end {
        k += 1;
    }
    if k >= base.len() {
        return None;
    }
    if alt[k].start != base[k].start || alt[k + 1].end != base[k].end {
        return None;
    }
    for j in (k + 1)..base.len() {
        if base[j].start != alt[j + 1].start || base[j].end != alt[j + 1].end {
            return None;
        }
    }
    Some(k)
}

/// 根据开启的 11 组模糊音规则，将单个合法音节扩展为所有等价合法音节列表（首项恒为原音节）。
pub fn expand_fuzzy_syllables(
    syl: &str,
    fuzzy: &FuzzyPinyinConfig,
    lex: &Lexicon,
) -> Vec<String> {
    let mut out = vec![syl.to_owned()];
    if !fuzzy.is_active() {
        return out;
    }
    let (init, fin) = split_initial_final(syl);

    let mut init_alts = vec![init];
    if fuzzy.z_zh {
        if init == "z" {
            init_alts.push("zh");
        } else if init == "zh" {
            init_alts.push("z");
        }
    }
    if fuzzy.c_ch {
        if init == "c" {
            init_alts.push("ch");
        } else if init == "ch" {
            init_alts.push("c");
        }
    }
    if fuzzy.s_sh {
        if init == "s" {
            init_alts.push("sh");
        } else if init == "sh" {
            init_alts.push("s");
        }
    }
    if fuzzy.n_l {
        if init == "n" {
            init_alts.push("l");
        } else if init == "l" {
            init_alts.push("n");
        }
    }
    if fuzzy.r_l {
        if init == "r" {
            init_alts.push("l");
        } else if init == "l" {
            init_alts.push("r");
        }
    }
    if fuzzy.f_h {
        if init == "f" {
            init_alts.push("h");
        } else if init == "h" {
            init_alts.push("f");
        }
    }

    let mut fin_alts = vec![fin];
    if fuzzy.an_ang {
        if fin == "an" {
            fin_alts.push("ang");
        } else if fin == "ang" {
            fin_alts.push("an");
        }
    }
    if fuzzy.en_eng {
        if fin == "en" {
            fin_alts.push("eng");
        } else if fin == "eng" {
            fin_alts.push("en");
        }
    }
    if fuzzy.in_ing {
        if fin == "in" {
            fin_alts.push("ing");
        } else if fin == "ing" {
            fin_alts.push("in");
        }
    }
    if fuzzy.ian_iang {
        if fin == "ian" {
            fin_alts.push("iang");
        } else if fin == "iang" {
            fin_alts.push("ian");
        }
    }
    if fuzzy.uan_uang {
        if fin == "uan" {
            fin_alts.push("uang");
        } else if fin == "uang" {
            fin_alts.push("uan");
        }
    }

    for &ia in &init_alts {
        for &fa in &fin_alts {
            let cand = format!("{ia}{fa}");
            if cand != syl && lex.syllable_id(&cand).is_some() && !out.contains(&cand) {
                out.push(cand);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::default_lexicon_path;

    #[test]
    fn all_8_schemes_and_fuzzy_work() {
        let path = default_lexicon_path();
        if !path.is_file() {
            return;
        }
        let lex = Lexicon::open(&path).unwrap();
        let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
        let engine = PinyinEngine::build(&lex, custom);

        // 全拼多路径：woquxianwan -> wo qu xian wan + wo qu xi an wan
        let fp = engine.parse_paths("full_pinyin", "woquxianwan", 0, 3, &lex);
        assert!(!fp.is_empty());
        assert_eq!(path_signature(&fp[0]), "wo'qu'xian'wan");
        assert!(fp.iter().any(|p| path_signature(p) == "wo'qu'xi'an'wan"));

        // 小鹤双拼：jbtm -> jin'tian；vsgorf -> zhong'guo'ren
        let fly = engine.parse_paths("flypy", "jbtm", 0, 3, &lex);
        assert_eq!(path_signature(&fly[0]), "jin'tian");
        let fly_zgr = engine.parse_paths("flypy", "vsgorf", 0, 3, &lex);
        assert_eq!(path_signature(&fly_zgr[0]), "zhong'guo'ren");

        // 微软双拼（含分号 `;` -> ing）：m;t -> ming't... -> `m;tm` = ming tian? 在微软双拼中 tian = tm, ming = m;
        assert!(engine.scheme_uses_semicolon("mspy"));
        assert!(engine.scheme_uses_semicolon("sogou"));
        assert!(engine.scheme_uses_semicolon("ziguang"));
        assert!(!engine.scheme_uses_semicolon("flypy"));
        let mspy = engine.parse_paths("mspy", "m;tm", 0, 3, &lex);
        assert_eq!(path_signature(&mspy[0]), "ming'tian");

        // 自然码：jntm -> jin'tian
        let zrm = engine.parse_paths("zrm", "jntm", 0, 3, &lex);
        assert_eq!(path_signature(&zrm[0]), "jin'tian");

        // 智能 ABC：vs -> sh..., zh=a, ong=s -> asgo = zhong'guo
        let abc = engine.parse_paths("abc", "asgo", 0, 3, &lex);
        assert_eq!(path_signature(&abc[0]), "zhong'guo");

        // 紫光：zh=u, ong=h -> uhgo = zhong'guo; ming = m;
        let zg = engine.parse_paths("ziguang", "uhgo", 0, 3, &lex);
        assert_eq!(path_signature(&zg[0]), "zhong'guo");

        // 拼音加加：zh=v, ong=y -> vygo = zhong'guo
        let jj = engine.parse_paths("jiajia", "vygo", 0, 3, &lex);
        assert_eq!(path_signature(&jj[0]), "zhong'guo");

        // 模糊音扩展：zong -> [zong, zhong]
        let fuzzy = FuzzyPinyinConfig {
            enabled: true,
            z_zh: true,
            an_ang: true,
            ..Default::default()
        };
        let exp = expand_fuzzy_syllables("zong", &fuzzy, &lex);
        assert!(exp.contains(&"zhong".to_owned()));
        let exp2 = expand_fuzzy_syllables("zan", &fuzzy, &lex);
        assert!(exp2.contains(&"zhan".to_owned()) && exp2.contains(&"zhang".to_owned()));

        // 全拼单声母 `m`/`n` 不应被当作完整音节截断前缀；单音节 + 未完声母须正常产出 partial
        assert!(engine.parse_paths("full_pinyin", "n", 0, 3, &lex).is_empty());
        assert!(engine.parse_paths("full_pinyin", "m", 0, 3, &lex).is_empty());
        assert!(!engine.collect_tail_syllable_ids("full_pinyin", "n").is_empty());
        assert!(!engine.collect_tail_syllable_ids("full_pinyin", "m").is_empty());

        let nih = engine.parse_with_tail("full_pinyin", "nih", 0, 3, 1, true, None, &lex);
        assert!(
            nih.partial && !nih.restored && nih.paths.len() == 1 && path_signature(&nih.paths[0]) == "ni"
        );
        let wom = engine.parse_with_tail("full_pinyin", "wom", 0, 3, 1, true, None, &lex);
        assert!(wom.partial && !wom.restored && path_signature(&wom.paths[0]) == "wo");

        // 小鹤双拼第 3 键（1 完整音节 + 1 声母）及尾双键误敲恢复
        let jbt = engine.parse_with_tail("flypy", "jbt", 0, 3, 1, true, None, &lex);
        assert!(jbt.partial && !jbt.restored && path_signature(&jbt.paths[0]) == "jin");
        let typo = engine.parse_with_tail("flypy", "jbtmtmqivn", 0, 3, 1, true, None, &lex);
        assert!(typo.partial && !typo.restored && path_signature(&typo.paths[0]) == "jin'tian'tian'qi");

        // 全拼声母简拼拆分
        assert_eq!(engine.split_initial_tokens("nh"), Some(vec![(0, 1), (1, 2)]));
        assert_eq!(engine.split_initial_tokens("zhg"), Some(vec![(0, 2), (2, 3)]));
    }

    #[test]
    fn full_pinyin_abbr_and_mixed_restoration() {
        let path = default_lexicon_path();
        if !path.is_file() {
            return;
        }
        let lex = Lexicon::open(&path).unwrap();
        let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
        let engine = PinyinEngine::build(&lex, custom);

        // 1. 正常全拼零回退：全部走标准完整切分，不触发还音
        for normal in ["woquxianwan", "jintian", "fangan", "zhongguo"] {
            let r = engine.parse_with_tail("full_pinyin", normal, 0, 3, 1, true, None, &lex);
            assert!(!r.partial && !r.restored && !r.paths.is_empty(), "正常全拼 {normal} 不应触发还音");
        }

        // 2. 日常全拼打字中途单个未完尾段：走零推理 partial 路径，不误触发还音
        for mid in ["nih", "wom", "xianz", "jintiant", "zhongguor", "buhaoyis"] {
            let r = engine.parse_with_tail("full_pinyin", mid, 0, 3, 1, true, None, &lex);
            assert!(
                r.partial && !r.restored && !r.paths.is_empty(),
                "单未完尾段 {mid} 应保持 partial=true, restored=false，实际：{r:?}"
            );
        }

        // 3. 纯简拼、词内简全混拼与长句混拼词图还音校验（目标路径应落入 Top-3）
        let cases: &[(&str, &[&str])] = &[
            // `nh` 在 OLEX 词频桶中最高频前几项为 女孩(nv'hai)/你会(ni'hui)/男孩(nan'hai)/您好(nin'hao)/你好(ni'hao)
            ("nh", &["nv'hai", "ni'hui", "nan'hai", "nin'hao", "ni'hao"]),
            ("wm", &["wo'men"]),
            ("wsm", &["wei'shen'me"]),
            ("zhg", &["zhong'guo"]),
            ("zgr", &["zhong'guo'ren"]),
            ("zgrm", &["zhong'guo'ren'min"]),
            ("bhys", &["bu'hao'yi'si"]),
            ("nhao", &["ni'hao", "nin'hao"]),
            ("wshi", &["wo'shi"]),
            ("jtian", &["jin'tian"]),
            ("zhguo", &["zhong'guo"]),
            ("zguo", &["zhong'guo"]),
            ("wshizgr", &["wo'shi'zhong'guo'ren"]),
            ("woshizgr", &["wo'shi'zhong'guo'ren"]),
            ("jintianzhg", &["jin'tian'zhong'guo"]),
            ("xianzzenmban", &["xian'zai'zen'me'ban"]),
            ("wmjtianxiangquchfan", &["wo'men'jin'tian'xiang'qu'chi'fan"]),
            ("wjintianqu", &["wo'jin'tian'qu"]),
            ("jintianwsm", &["jin'tian'wei'shen'me"]),
        ];
        for &(raw, accepted) in cases {
            let r = engine.parse_with_tail("full_pinyin", raw, 0, 3, 1, true, None, &lex);
            let sigs: Vec<String> = r.paths.iter().map(|p| path_signature(p)).collect();
            assert!(
                r.restored && !r.partial,
                "用例 {raw} 应命中词图还音（restored=true, partial=false），实际：{sigs:?}"
            );
            assert!(
                sigs.iter().any(|s| accepted.contains(&s.as_str())),
                "用例 {raw} 期望命中 {accepted:?} 之一，实际还原路径：{sigs:?}"
            );
        }

        // 4. 字节偏移对齐校验：wshizgr 局部选词「我是」后的切分结束位置应精确为字节 4
        let ws = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, true, None, &lex);
        assert_eq!(ws.paths[0][0].start, 0);
        assert_eq!(ws.paths[0][0].end, 1);
        assert_eq!(ws.paths[0][1].start, 1);
        assert_eq!(ws.paths[0][1].end, 4);
        assert_eq!(ws.paths[0][2].start, 4);
        assert_eq!(ws.paths[0][4].end, 7);

        // 5. 末尾误敲非法字符回退防闪烁：nhaov -> partial=true, restored=true (prefix nhao)
        let typo = engine.parse_with_tail("full_pinyin", "nhaov", 0, 3, 1, true, None, &lex);
        assert!(typo.partial && typo.restored && typo.partial_end == 4);

        // 6. 关闭 abbr_pinyin_enabled 时彻底关闭还音
        let off = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, false, None, &lex);
        assert!(!off.restored);
    }
}
