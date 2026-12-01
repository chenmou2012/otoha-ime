//! 用户自定义短语管理模块（JSON 原子持久化 + Rime/搜狗 txt 导入导出）。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::RwLock,
};

/// 单条用户自定义短语配置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserPhrase {
    pub id: String,
    /// 触发编码（小写 ASCII 字母/数字，最长 32 字符）。
    pub code: String,
    /// 上屏候选文本。
    pub text: String,
    /// 置顶排序权重（数值越大越靠前，默认 100）。
    #[serde(default = "default_weight")]
    pub weight: i32,
    /// 生效方案过滤：空字符串或 `"all"` 表示所有方案生效，否则仅匹配指定方案 ID。
    #[serde(default)]
    pub scheme_filter: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_weight() -> i32 {
    100
}
fn default_true() -> bool {
    true
}

/// 线程安全的用户短语存储，内存按 `code` 建立精确索引。
pub struct UserPhraseStore {
    path: PathBuf,
    inner: RwLock<StoreInner>,
}

struct StoreInner {
    phrases: Vec<UserPhrase>,
    by_code: HashMap<String, Vec<usize>>,
}

/// 默认用户短语文件路径（`~/.config/otoha/user_phrases.json`）。
pub fn default_user_phrases_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_USER_PHRASES_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    crate::config::default_config_path()
        .parent()
        .map(|p| p.join("user_phrases.json"))
        .unwrap_or_else(|| PathBuf::from("user_phrases.json"))
}

fn sanitize_phrases(mut list: Vec<UserPhrase>) -> Vec<UserPhrase> {
    let mut out = Vec::with_capacity(list.len());
    for (idx, mut p) in list.drain(..).enumerate() {
        p.code = p.code.trim().to_ascii_lowercase();
        p.text = p.text.trim().to_owned();
        p.scheme_filter = p.scheme_filter.trim().to_ascii_lowercase();
        if p.scheme_filter == "all" {
            p.scheme_filter.clear();
        }
        if p.code.is_empty() || p.code.len() > 32 || p.text.is_empty() || p.text.len() > 256 {
            continue;
        }
        if !p
            .code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b';')
        {
            continue;
        }
        if p.id.trim().is_empty() {
            p.id = format!("up-{}", idx + 1);
        }
        out.push(p);
    }
    out.sort_by(|a, b| {
        a.code
            .cmp(&b.code)
            .then_with(|| b.weight.cmp(&a.weight))
            .then_with(|| a.text.cmp(&b.text))
    });
    out
}

fn build_index(phrases: &[UserPhrase]) -> HashMap<String, Vec<usize>> {
    let mut map: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in phrases.iter().enumerate() {
        if p.enabled {
            map.entry(p.code.clone()).or_default().push(i);
        }
    }
    for indices in map.values_mut() {
        indices.sort_by(|&a, &b| phrases[b].weight.cmp(&phrases[a].weight));
    }
    map
}

fn write_atomic(path: &Path, list: &[UserPhrase]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.new");
    let mut data = serde_json::to_vec_pretty(list)?;
    data.push(b'\n');
    fs::write(&tmp, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

impl UserPhraseStore {
    /// 加载用户自定义短语表（文件不存在时初始化为空表）。
    pub fn load(path: PathBuf) -> Self {
        let raw = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<UserPhrase>>(&b).ok())
            .unwrap_or_default();
        let phrases = sanitize_phrases(raw);
        let by_code = build_index(&phrases);
        Self {
            path,
            inner: RwLock::new(StoreInner { phrases, by_code }),
        }
    }

    /// 获取全部短语配置副本（供 Studio 表格编辑）。
    pub fn list(&self) -> Vec<UserPhrase> {
        self.inner.read().unwrap().phrases.clone()
    }

    /// 原子替换并持久化整份短语表，同时重建内存索引。
    pub fn replace_all(&self, phrases: Vec<UserPhrase>) -> Result<Vec<UserPhrase>> {
        let clean = sanitize_phrases(phrases);
        write_atomic(&self.path, &clean)?;
        let by_code = build_index(&clean);
        let mut g = self.inner.write().unwrap();
        g.phrases = clean.clone();
        g.by_code = by_code;
        Ok(clean)
    }

    /// 按编码与当前活跃方案精确查找启用的自定义短语（已按权重降序）。
    pub fn lookup(&self, code: &str, active_scheme: &str) -> Vec<UserPhrase> {
        let g = self.inner.read().unwrap();
        let Some(indices) = g.by_code.get(code) else {
            return Vec::new();
        };
        indices
            .iter()
            .filter_map(|&i| {
                let p = &g.phrases[i];
                if p.scheme_filter.is_empty() || p.scheme_filter == active_scheme {
                    Some(p.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    /// 解析 Rime `custom_phrase.txt`（`文本\t编码\t权重`）或搜狗格式（`编码,位次=文本`）导入。
    pub fn parse_import_text(raw: &str) -> Vec<UserPhrase> {
        let mut out = Vec::new();
        for (line_no, line) in raw.lines().enumerate() {
            let s = line.trim();
            if s.is_empty() || s.starts_with('#') || s.starts_with(';') {
                continue;
            }
            if s.contains('\t') {
                // Rime custom_phrase.txt 格式：文本\t编码[\t权重]
                let parts: Vec<&str> = s.split('\t').collect();
                if parts.len() >= 2 {
                    let text = parts[0].trim();
                    let code = parts[1].trim().to_ascii_lowercase();
                    let weight = parts
                        .get(2)
                        .and_then(|w| w.trim().parse::<i32>().ok())
                        .unwrap_or(100);
                    out.push(UserPhrase {
                        id: format!("imp-{}", line_no + 1),
                        code,
                        text: text.to_owned(),
                        weight,
                        scheme_filter: String::new(),
                        enabled: true,
                    });
                }
            } else if let Some((lhs, rhs)) = s.split_once('=') {
                // 搜狗自定义短语格式：code,rank=text
                let (code_part, rank_part) = lhs.split_once(',').unwrap_or((lhs, "1"));
                let rank = rank_part.trim().parse::<i32>().unwrap_or(1).clamp(1, 99);
                let weight = (100 - rank).max(1);
                out.push(UserPhrase {
                    id: format!("imp-{}", line_no + 1),
                    code: code_part.trim().to_ascii_lowercase(),
                    text: rhs.trim().to_owned(),
                    weight,
                    scheme_filter: String::new(),
                    enabled: true,
                });
            }
        }
        sanitize_phrases(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_and_import_work() {
        let dir = std::env::temp_dir().join(format!("otoha-up-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("user_phrases.json");
        let store = UserPhraseStore::load(path.clone());
        let saved = store
            .replace_all(vec![
                UserPhrase {
                    id: "1".into(),
                    code: "myemail".into(),
                    text: "dev@otoha.local".into(),
                    weight: 200,
                    scheme_filter: "".into(),
                    enabled: true,
                },
                UserPhrase {
                    id: "2".into(),
                    code: "myemail".into(),
                    text: "flypy@otoha.local".into(),
                    weight: 300,
                    scheme_filter: "flypy".into(),
                    enabled: true,
                },
            ])
            .unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(store.lookup("myemail", "full_pinyin").len(), 1);
        assert_eq!(
            store.lookup("myemail", "flypy")[0].text,
            "flypy@otoha.local"
        );

        let imported =
            UserPhraseStore::parse_import_text("音羽输入法\totoha\t500\nmyaddr,1=北京市海淀区\n");
        assert_eq!(imported.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
