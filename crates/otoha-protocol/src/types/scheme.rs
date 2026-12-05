//! 双拼键位定义与输入方案展示元数据。
//!
//! 许可证：GPL-3.0-or-later

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 零声母编码规则分类。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(rename_all = "snake_case"))]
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
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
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
    #[cfg_attr(feature = "ts-export", ts(type = "Record<string, string[]>"))]
    pub finals: BTreeMap<String, Vec<char>>,
}

/// 导出给 Otoha Studio 键位速查图的单键展示信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct KeyCapMeta {
    pub key: String,
    pub initial: String,
    pub finals: Vec<String>,
}

/// 导出给 Studio 与托盘的方案元信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct SchemeMeta {
    pub id: String,
    pub name: String,
    #[cfg_attr(feature = "ts-export", ts(type = "\"full_pinyin\" | \"double_pinyin\""))]
    pub kind: String,
    pub description: String,
    pub uses_semicolon: bool,
    pub zero_initial_hint: String,
    pub keymap: Vec<KeyCapMeta>,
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
            ZeroInitialMode::FlypyZrm => {
                "零声母：单字母双写（aa/oo/ee），双字母原样，三字母首字母+韵母键"
            }
            ZeroInitialMode::OOrSelfPrefix => {
                "零声母：o 引导 + 韵母键（a/e 开头亦兼容首字母引导）"
            }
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
