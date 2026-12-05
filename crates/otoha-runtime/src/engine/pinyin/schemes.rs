//! 7 套内置标准双拼与自定义双拼键位定义、校验及持久化。
//!
//! 许可证：GPL-3.0-or-later

pub use otoha_protocol::types::{DoublePinyinDef, KeyCapMeta, SchemeMeta, ZeroInitialMode};

use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[inline]
pub(super) fn key_to_slot(b: u8) -> Option<usize> {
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
    crate::storage::default_config_path()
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

/// 归一化并校验用户自定义双拼定义（声母映射键与韵母键均统一为小写并防重复）。
fn sanitize_custom_double_pinyin(mut def: DoublePinyinDef) -> Result<DoublePinyinDef> {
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
    Ok(def)
}

/// 加载用户自定义双拼配置（若文件不存在或校验失败，则回退为小鹤双拼模板）。
pub fn load_custom_double_pinyin(path: &Path) -> DoublePinyinDef {
    if let Ok(bytes) = fs::read(path)
        && let Ok(def) = serde_json::from_slice::<DoublePinyinDef>(&bytes)
        && let Ok(clean) = sanitize_custom_double_pinyin(def)
    {
        return clean;
    }
    let mut base = builtin_double_pinyin_defs().remove(0);
    base.id = "custom".into();
    base.name = "自定义双拼".into();
    base.description = "用户自定义声母与韵母键位映射方案".into();
    base
}

/// 校验并原子保存用户自定义双拼配置。
pub fn save_custom_double_pinyin(path: &Path, def: DoublePinyinDef) -> Result<DoublePinyinDef> {
    let clean = sanitize_custom_double_pinyin(def)?;
    crate::storage::write_atomic_json_private(path, &clean)?;
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn custom_double_pinyin_sanitizes_on_load_and_falls_back_on_invalid_file() {
        let dir = std::env::temp_dir().join(format!(
            "otoha_custom_dp_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("custom.json");

        // 1. 合法但含大写字母与重复键的磁盘文件应在加载期被自动归一化
        let mut upper = builtin_double_pinyin_defs().remove(0);
        upper.sh_key = 'U';
        upper.ch_key = 'I';
        upper.zh_key = 'V';
        upper.finals.insert("ing".into(), vec![';', 'Y', 'y']);
        fs::write(&path, serde_json::to_vec(&upper).unwrap()).unwrap();
        let loaded = load_custom_double_pinyin(&path);
        assert_eq!(loaded.sh_key, 'u');
        assert_eq!(loaded.ch_key, 'i');
        assert_eq!(loaded.zh_key, 'v');
        assert_eq!(loaded.finals.get("ing").unwrap(), &vec![';', 'y']);

        // 2. 冲突声母映射（sh_key == ch_key）在保存时拒收、在加载时安全回退默认小鹤模板
        let mut invalid = builtin_double_pinyin_defs().remove(0);
        invalid.sh_key = 'u';
        invalid.ch_key = 'u';
        assert!(save_custom_double_pinyin(&path, invalid.clone()).is_err());
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        let fallback = load_custom_double_pinyin(&path);
        assert_ne!(fallback.sh_key, fallback.ch_key);
        assert_eq!(fallback.id, "custom");

        let _ = fs::remove_dir_all(&dir);
    }
}

