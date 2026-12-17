//! 模型包随附的经典词库叠加规则（`lexicon_rules.json`：提权词条、屏蔽词条与异读字扩展）。
//!
//! 许可证：GPL-3.0-or-later

use crate::package::manifest::{
    LexiconBundleSpec, MAX_RULES_BYTES, is_valid_sha256_hex, validate_safe_rel_path,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoostPhraseRule {
    pub pinyin: String,
    pub text: String,
    #[serde(default = "default_boost_weight")]
    pub weight: u32,
}

fn default_boost_weight() -> u32 {
    500_000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockedPhraseRule {
    pub pinyin: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LexiconRulesFile {
    pub rules_version: u32,
    #[serde(default)]
    pub boost_phrases: Vec<BoostPhraseRule>,
    #[serde(default)]
    pub blocked_phrases: Vec<BlockedPhraseRule>,
    #[serde(default)]
    pub extra_legal: HashMap<String, Vec<String>>,
}

/// 归一化空格分隔的拼音键，确保匹配规则不受多余空白或大小写影响。
pub fn normalize_rule_pinyin(raw: &str) -> String {
    raw.split_whitespace()
        .map(|s| {
            let lower = s.trim().to_ascii_lowercase().replace('ü', "v").replace("u:", "v");
            match lower.as_str() {
                "nue" => "nve".to_owned(),
                "lue" => "lve".to_owned(),
                _ => lower,
            }
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 模型包随附的已编译经典词库叠加规则（运行期只读内存索引）。
#[derive(Debug, Clone, Default)]
pub struct LexiconRulesOverlay {
    boost_by_pinyin: HashMap<String, Vec<(String, u32)>>,
    blocked_global: HashSet<String>,
    blocked_by_pinyin: HashMap<String, HashSet<String>>,
    pub extra_legal: HashMap<String, Vec<String>>,
}

impl LexiconRulesOverlay {
    pub fn load_and_verify(dir: &Path, spec: &LexiconBundleSpec) -> Result<Self> {
        let Some(ref rel) = spec.rules_path else {
            return Ok(Self::default());
        };
        let safe_rel = validate_safe_rel_path(rel)?;
        let expected_sha = spec
            .rules_sha256
            .as_deref()
            .context("声明了 lexicon.rules_path 时必须提供 lexicon.rules_sha256")?;
        ensure!(
            is_valid_sha256_hex(expected_sha),
            "lexicon.rules_sha256 格式非法"
        );
        let full = dir.join(safe_rel);
        let md = fs::symlink_metadata(&full)
            .with_context(|| format!("缺少经典词库规则文件：{rel}"))?;
        ensure!(
            md.file_type().is_file(),
            "经典词库规则文件必须是普通文件（禁止符号链接或目录）：{rel}"
        );
        ensure!(
            md.len() <= MAX_RULES_BYTES as u64,
            "lexicon_rules.json 超过大小上限（{} 字节）",
            MAX_RULES_BYTES
        );
        let bytes = fs::read(&full)?;
        ensure!(
            bytes.len() <= MAX_RULES_BYTES,
            "lexicon_rules.json 超过大小上限（{} 字节）",
            MAX_RULES_BYTES
        );
        let actual_sha = format!("{:x}", Sha256::digest(&bytes));
        ensure!(actual_sha == expected_sha, "经典词库规则文件 SHA-256 校验失败");

        let parsed: LexiconRulesFile =
            serde_json::from_slice(&bytes).context("解析 lexicon_rules.json 失败")?;
        ensure!(
            parsed.rules_version == 1,
            "不支持的 lexicon_rules.json 版本：{}",
            parsed.rules_version
        );

        let mut overlay = Self::default();
        for item in parsed.boost_phrases {
            let py = normalize_rule_pinyin(&item.pinyin);
            let txt = item.text.trim().to_owned();
            if py.is_empty() || txt.is_empty() {
                continue;
            }
            overlay
                .boost_by_pinyin
                .entry(py)
                .or_default()
                .push((txt, item.weight));
        }
        for list in overlay.boost_by_pinyin.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        }
        for item in parsed.blocked_phrases {
            let txt = item.text.trim().to_owned();
            if txt.is_empty() {
                continue;
            }
            let raw_py = item.pinyin.trim();
            if raw_py == "*" || raw_py.is_empty() {
                overlay.blocked_global.insert(txt);
            } else {
                let py = normalize_rule_pinyin(raw_py);
                if !py.is_empty() {
                    overlay.blocked_by_pinyin.entry(py).or_default().insert(txt);
                }
            }
        }
        for (syl, chars) in parsed.extra_legal {
            let norm = normalize_rule_pinyin(&syl);
            if norm.is_empty() || norm.contains(' ') {
                continue;
            }
            let clean: Vec<String> = chars
                .into_iter()
                .map(|c| c.trim().to_owned())
                .filter(|c| c.chars().count() == 1)
                .collect();
            if !clean.is_empty() {
                let entry = overlay.extra_legal.entry(norm).or_default();
                for ch in clean {
                    if !entry.contains(&ch) {
                        entry.push(ch);
                    }
                }
            }
        }
        Ok(overlay)
    }

    pub fn is_empty(&self) -> bool {
        self.boost_by_pinyin.is_empty()
            && self.blocked_global.is_empty()
            && self.blocked_by_pinyin.is_empty()
            && self.extra_legal.is_empty()
    }

    /// 查询与完整拼音音节序列精确匹配的提权词条（按权重降序）。
    pub fn lookup_boost(&self, syls: &[String]) -> &[(String, u32)] {
        if self.boost_by_pinyin.is_empty() || syls.is_empty() {
            return &[];
        }
        let key = syls.join(" ");
        self.boost_by_pinyin
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 判断经典词库候选是否被模型规则屏蔽（绝不用于拦截用户自定义短语）。
    pub fn is_blocked(&self, syls: &[String], text: &str) -> bool {
        if self.blocked_global.contains(text) {
            return true;
        }
        if self.blocked_by_pinyin.is_empty() || syls.is_empty() {
            return false;
        }
        let key = syls.join(" ");
        self.blocked_by_pinyin
            .get(&key)
            .is_some_and(|set| set.contains(text))
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::manifest::LexiconPolicy;

    #[test]
    fn lexicon_rules_overlay_boost_and_block_work() {
        let dir = std::env::temp_dir().join(format!("otoha-rules-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let rules_json = serde_json::json!({
            "rules_version": 1,
            "boost_phrases": [
                {"pinyin": "yin  yu", "text": "音羽", "weight": 888888}
            ],
            "blocked_phrases": [
                {"pinyin": "*", "text": "全局屏蔽词"},
                {"pinyin": "ce shi", "text": "局部屏蔽"}
            ],
            "extra_legal": {
                "gei": ["给"],
                "lue": ["略"],
                "lve": ["掠", "略"]
            }
        });
        let raw = serde_json::to_vec_pretty(&rules_json).unwrap();
        let sha = format!("{:x}", Sha256::digest(&raw));
        fs::write(dir.join("lexicon_rules.json"), &raw).unwrap();

        let spec = LexiconBundleSpec {
            path: "lexicon.olex".into(),
            sha256: "0".repeat(64),
            size_bytes: 64,
            olex_version: 1,
            required_sections: vec![1],
            syllable_normalization: "otoha_pinyin_v1".into(),
            license: "GPL-3.0-or-later".into(),
            source: String::new(),
            rules_path: Some("lexicon_rules.json".into()),
            rules_sha256: Some(sha),
            policy: LexiconPolicy::default(),
        };
        let ov = LexiconRulesOverlay::load_and_verify(&dir, &spec).unwrap();
        let yinyu = vec!["yin".to_owned(), "yu".to_owned()];
        assert_eq!(ov.lookup_boost(&yinyu), &[("音羽".to_owned(), 888888)]);
        assert!(ov.is_blocked(&yinyu, "全局屏蔽词"));
        assert!(ov.is_blocked(&["ce".to_owned(), "shi".to_owned()], "局部屏蔽"));
        assert!(!ov.is_blocked(&yinyu, "局部屏蔽"));
        assert_eq!(ov.extra_legal.get("gei").unwrap(), &vec!["给".to_owned()]);
        let lve = ov.extra_legal.get("lve").unwrap();
        assert_eq!(lve.len(), 2);
        assert!(lve.contains(&"略".to_owned()) && lve.contains(&"掠".to_owned()));
        let _ = fs::remove_dir_all(&dir);
    }
}
