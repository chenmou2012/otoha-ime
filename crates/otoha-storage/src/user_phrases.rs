//! 用户自定义短语存储（JSON 原子持久化 + Rime/搜狗 txt 导入导出）。
//!
//! 许可证：GPL-3.0-or-later

pub use otoha_protocol::types::UserPhrase;

use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::RwLock,
};

/// 线程安全的用户短语存储，内存按 `code` 建立精确索引。
pub struct UserPhraseStore {
    path: PathBuf,
    inner: RwLock<StoreInner>,
}

impl otoha_rt::composer::UserPhraseLookup for UserPhraseStore {
    fn lookup(&self, code: &str, scheme: &str) -> Vec<UserPhrase> {
        UserPhraseStore::lookup(self, code, scheme)
    }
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
    crate::paths::default_config_path()
        .parent()
        .map(|p| p.join("user_phrases.json"))
        .unwrap_or_else(|| PathBuf::from("user_phrases.json"))
}

fn sanitize_phrases(mut list: Vec<UserPhrase>) -> Vec<UserPhrase> {
    let mut valid = Vec::with_capacity(list.len());
    let mut reserved: HashSet<String> = HashSet::with_capacity(list.len());

    // 第一遍：归一化各字段、剔除非法记录，并收集所有已声明的非空 ID，避免自动生成的新 ID 与既有条目撞车
    for mut p in list.drain(..) {
        p.id = p.id.trim().to_owned();
        p.code = p.code.trim().to_ascii_lowercase();
        p.text = p.text.replace("\r\n", "\n").trim().to_owned();
        p.scheme_filter = p.scheme_filter.trim().to_ascii_lowercase();
        if p.scheme_filter == "all" {
            p.scheme_filter.clear();
        }
        if p.code.is_empty() || p.code.len() > 32 || p.text.is_empty() || p.text.len() > 1024 {
            continue;
        }
        if !p
            .code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b';')
        {
            continue;
        }
        if !p.id.is_empty() {
            reserved.insert(p.id.clone());
        }
        valid.push(p);
    }

    // 第二遍：为空 ID 或重复 ID（例如多次 merge 导入产生的 imp-1）分配全局唯一的 up-N 标识
    let mut out = Vec::with_capacity(valid.len());
    let mut used: HashSet<String> = HashSet::with_capacity(valid.len());
    let mut next_seq: usize = 1;
    for mut p in valid {
        if p.id.is_empty() || !used.insert(p.id.clone()) {
            let mut cand = format!("up-{next_seq}");
            while reserved.contains(&cand) || used.contains(&cand) {
                next_seq += 1;
                cand = format!("up-{next_seq}");
            }
            next_seq += 1;
            used.insert(cand.clone());
            p.id = cand;
        }
        out.push(p);
    }

    out.sort_by(|a, b| {
        a.code
            .cmp(&b.code)
            .then_with(|| b.weight.cmp(&a.weight))
            .then_with(|| a.text.cmp(&b.text))
            .then_with(|| a.id.cmp(&b.id))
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

    /// 原子替换并持久化整份短语表，同时重建内存索引（持写锁串行化磁盘写入与内存切换）。
    pub fn replace_all(&self, phrases: Vec<UserPhrase>) -> Result<Vec<UserPhrase>> {
        let clean = sanitize_phrases(phrases);
        let by_code = build_index(&clean);
        let mut g = self.inner.write().unwrap();
        crate::paths::write_atomic_json_private(&self.path, &clean)?;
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
                        text: unescape_multiline_text(text),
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
                    text: unescape_multiline_text(rhs.trim()),
                    weight,
                    scheme_filter: String::new(),
                    enabled: true,
                });
            }
        }
        sanitize_phrases(out)
    }
}

/// 将单行导入文本中的 `\n` / `\t` 转义序列还原为真实多行与制表符（`\\` 保留为单个反斜杠）。
fn unescape_multiline_text(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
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

        let imported = UserPhraseStore::parse_import_text(
            "# comment\n; semicolon\n\n音羽输入法\totoha\t500\n两列默认权重\ttwocol\nmyaddr,1=北京市海淀区\\n$date\n非法编码\tbad code!\t10\n",
        );
        assert_eq!(imported.len(), 3);
        assert!(imported.iter().all(|p| p.enabled));
        assert_eq!(imported[0].code, "myaddr");
        assert_eq!(imported[0].text, "北京市海淀区\n$date");
        assert_eq!(imported[2].code, "twocol");
        assert_eq!(imported[2].weight, 100);

        // 编码边界：恰好 32 字节且允许 ';' 保留；33 字节、空编码或空文本过滤
        let ok_32 = format!("{};", "a".repeat(31));
        let bad_33 = "a".repeat(33);
        let cleaned = sanitize_phrases(vec![
            UserPhrase { id: "".into(), code: ok_32.clone(), text: "ok".into(), weight: 1, scheme_filter: "all".into(), enabled: true },
            UserPhrase { id: "".into(), code: bad_33, text: "too-long".into(), weight: 1, scheme_filter: "".into(), enabled: true },
            UserPhrase { id: "".into(), code: "".into(), text: "empty-code".into(), weight: 1, scheme_filter: "".into(), enabled: true },
            UserPhrase { id: "".into(), code: "ok".into(), text: "   ".into(), weight: 1, scheme_filter: "".into(), enabled: true },
        ]);
        assert_eq!(cleaned.len(), 1);
        assert_eq!(cleaned[0].code, ok_32);
        assert_eq!(cleaned[0].scheme_filter, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_phrases_guarantees_unique_ids_on_collision_and_merge() {
        let mut combined = UserPhraseStore::parse_import_text("第一批\tfirst\t100\n");
        combined.extend(UserPhraseStore::parse_import_text("第二批\tsecond\t100\n"));
        combined.push(UserPhrase {
            id: "".into(),
            code: "alpha".into(),
            text: "空标识一".into(),
            weight: 100,
            scheme_filter: "".into(),
            enabled: true,
        });
        combined.push(UserPhrase {
            id: "up-1".into(),
            code: "beta".into(),
            text: "既有标识冲突".into(),
            weight: 100,
            scheme_filter: "".into(),
            enabled: true,
        });
        combined.push(UserPhrase {
            id: "".into(),
            code: "gamma".into(),
            text: "空标识二".into(),
            weight: 100,
            scheme_filter: "".into(),
            enabled: true,
        });

        let clean = sanitize_phrases(combined);
        assert_eq!(clean.len(), 5);
        let unique_ids: HashSet<&str> = clean.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(unique_ids.len(), 5, "所有短语 ID 必须全局唯一：{clean:?}");
        assert!(clean.iter().all(|p| !p.id.is_empty()));
    }
}
