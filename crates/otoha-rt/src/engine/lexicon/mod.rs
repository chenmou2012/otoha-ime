//! 扁平二进制常驻内存词库引擎（OLEX v1）。
//!
//! 许可证：GPL-3.0-or-later
//! 一次顺序 `fs::read` 载入常驻 `Vec<u8>`，查询直接对切片执行索引或二分查找。

mod abbr;
mod convert;
pub mod olex_v2;
mod query;
pub mod query_engine;
pub mod stack;
#[cfg(test)]
mod tests;

pub use query_engine::LexiconQueryEngine;
pub use stack::{LexiconStack, StackedAbbrPhraseMatch, StackedLexiconEntry};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 4] = b"OLEX";
const VERSION: u32 = 1;
const HEADER_SIZE: usize = 64;
const DIR_ENTRY_SIZE: usize = 24;
const PHRASE_REC_SIZE: usize = 20;
const SINGLE_REC_SIZE: usize = 12;
const KV_REC_SIZE: usize = 12;
const ABBR_REC_SIZE: usize = 8;

const SEC_SYLLABLE_STRINGS: u32 = 1;
const SEC_SINGLE_CHAR_INDEX: u32 = 2;
const SEC_SINGLE_CHARS: u32 = 3;
const SEC_PHRASES_2_4: u32 = 4;
const SEC_S2T_MAP: u32 = 5;
const SEC_EMOJI_MAP: u32 = 6;
const SEC_STRING_POOL: u32 = 7;
const SEC_PHRASE_ABBR_INDEX: u32 = 8;

/// 单次声母倒排桶内扫描上限（桶内已按权重降序预排）。
const ABBR_BUCKET_SCAN_LIMIT: usize = 512;

#[derive(Debug, Clone, Copy, Default)]
struct SectionSlice {
    offset: usize,
    byte_len: usize,
    item_count: usize,
}

/// 直接借用内存缓冲切片的单字或词条查询视图。
#[derive(Debug, Clone, Copy)]
pub struct LexiconEntry<'a> {
    pub text: &'a str,
    pub weight: u32,
}

/// 未完音节的经典词库续写结果（不调用神经推理）。
#[derive(Debug, Clone, Default)]
pub struct TailCharMatch {
    pub ch: String,
    pub syllable_id: u16,
    pub syllable: String,
    pub score: f64,
}

/// 词库元信息摘要（用于 Studio 词库状态与环境体检展示）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LexiconInfo {
    pub loaded: bool,
    pub path: String,
    pub size_bytes: u64,
    pub sha256_prefix: String,
    pub syllables: usize,
    pub single_chars: usize,
    pub phrases_2_4: usize,
    pub s2t_entries: usize,
    pub emoji_entries: usize,
}

/// 简拼/混拼词条命中结果（用于直接候选展示）。
#[derive(Debug, Clone)]
pub struct AbbrPhraseMatch<'a> {
    pub text: &'a str,
    pub weight: u32,
    pub syl_ids: [u16; 4],
    pub syl_len: usize,
}

/// 简拼/混拼按完整音节序列去重后的聚合命中（用于词图还音边构造）。
#[derive(Debug, Clone)]
pub struct AbbrSyllableGroup {
    pub syl_ids: [u16; 4],
    pub syl_len: usize,
    pub max_weight: u32,
    /// 完整音节段被扩展为更长音节的次数（如末尾 `fa` 扩展为 `fan`）。
    pub full_expanded_count: usize,
}

/// `OLEX v1` 常驻内存词库句柄（随 OMP 模型包一同加载）。
pub struct Lexicon {
    path: PathBuf,
    data: Vec<u8>,
    olex_version: u32,
    present_sections: Vec<u32>,
    sha256_hex: String,
    syllable_count: usize,
    sec_single_idx: SectionSlice,
    sec_single_chars: SectionSlice,
    sec_phrases: SectionSlice,
    sec_s2t: SectionSlice,
    sec_emoji: SectionSlice,
    sec_pool: SectionSlice,
    sec_abbr_idx: SectionSlice,
    /// 读取不含段 8 的词库时在启动期构建的等价内存倒排表；文件自带段 8 时为空。
    fallback_abbr_idx: Vec<(u32, u32)>,
    /// 单字与词组权重总和的对数（供词图还音器计算归一化负对数概率）。
    log_z_single: f64,
    log_z_phrase: f64,
    syl_to_id: HashMap<String, u16>,
    id_to_syl: Vec<String>,
    /// 懒加载缓存的单字繁转简表（仅在繁体续写或上下文归一时初始化一次）。
    t2s_cache: std::sync::OnceLock<HashMap<char, char>>,
}

/// 将 2–4 个 1-based 音节 ID 压缩进单个 u64 排序键，不同长度区间互不重叠。
#[inline]
pub fn pack_phrase_key(syl_ids: &[u16]) -> Option<u64> {
    let n = syl_ids.len();
    if !(2..=4).contains(&n) || syl_ids.iter().any(|&id| id == 0 || id > 0x7FFF) {
        return None;
    }
    let s0 = syl_ids[0] as u64;
    let s1 = syl_ids[1] as u64;
    let s2 = if n >= 3 { syl_ids[2] as u64 } else { 0 };
    let s3 = if n >= 4 { syl_ids[3] as u64 } else { 0 };
    Some(((n as u64) << 60) | (s0 << 45) | (s1 << 30) | (s2 << 15) | s3)
}

/// 将压缩词条键解包为定长音节 ID 数组及有效字长。
#[inline]
pub fn unpack_phrase_syllables(key: u64) -> ([u16; 4], usize) {
    let n = ((key >> 60) & 0xF).min(4) as usize;
    let s0 = ((key >> 45) & 0x7FFF) as u16;
    let s1 = ((key >> 30) & 0x7FFF) as u16;
    let s2 = ((key >> 15) & 0x7FFF) as u16;
    let s3 = (key & 0x7FFF) as u16;
    ([s0, s1, s2, s3], n)
}

/// 将 2–4 个音节首字母（小写 ASCII `a..=z` 映射为 `1..=26`）与词长压缩进单个 u32 倒排键。
#[inline]
pub fn pack_abbr_key(first_letters: &[u8]) -> Option<u32> {
    let n = first_letters.len();
    if !(2..=4).contains(&n) {
        return None;
    }
    let mut codes = [0u32; 4];
    for (i, &b) in first_letters.iter().enumerate() {
        if !b.is_ascii_lowercase() {
            return None;
        }
        codes[i] = (b - b'a' + 1) as u32;
    }
    Some(((n as u32) << 20) | (codes[0] << 15) | (codes[1] << 10) | (codes[2] << 5) | codes[3])
}

#[inline]
fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn read_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

impl Lexicon {
    /// 顺序读入 `lexicon.olex` 至常驻内存并单遍校验头魔数、边界与内置 SHA-256。
    pub fn open(path: &Path) -> Result<Self> {
        let data =
            fs::read(path).with_context(|| format!("无法读取词库文件 {}", path.display()))?;
        Self::open_from_bytes(path.to_path_buf(), data)
    }

    /// 按 OMP 清单声明校验整文件体积与 SHA-256 后加载 `lexicon.olex`（仅读取一次磁盘）。
    pub fn open_verified(
        path: &Path,
        expected_size: u64,
        expected_file_sha256: &str,
    ) -> Result<Self> {
        let meta = fs::symlink_metadata(path)
            .with_context(|| format!("无法读取内嵌词库元信息 {}", path.display()))?;
        ensure!(
            meta.file_type().is_file(),
            "内嵌词库必须是普通文件，拒绝符号链接或非常规文件"
        );
        ensure!(
            meta.len() == expected_size,
            "内嵌词库体积与清单不一致（预期 {} 字节，实际 {} 字节）",
            expected_size,
            meta.len()
        );
        let data =
            fs::read(path).with_context(|| format!("无法读取内嵌词库文件 {}", path.display()))?;
        ensure!(
            data.len() as u64 == expected_size,
            "内嵌词库体积与清单不一致（预期 {} 字节，实际 {} 字节）",
            expected_size,
            data.len()
        );
        let actual_file_sha = format!("{:x}", Sha256::digest(&data));
        ensure!(
            actual_file_sha == expected_file_sha256,
            "内嵌词库文件 SHA-256 校验失败"
        );
        Self::open_from_bytes(path.to_path_buf(), data)
    }

    fn open_from_bytes(path: PathBuf, data: Vec<u8>) -> Result<Self> {
        let bytes = &data[..];
        ensure!(bytes.len() >= HEADER_SIZE, "词库文件长度不足");
        ensure!(&bytes[0..4] == MAGIC, "词库魔数不匹配（预期 OLEX）");
        let version = read_u32(bytes, 4);
        ensure!(version == VERSION, "不支持的 OLEX 词库版本：{version}");
        let syllable_count = read_u32(bytes, 12) as usize;
        let section_count = read_u32(bytes, 16) as usize;
        ensure!(syllable_count <= 32700, "词库音节数量超出上限");
        let expected_digest = &bytes[32..64];
        let actual_digest = Sha256::digest(&bytes[HEADER_SIZE..]);
        ensure!(
            actual_digest.as_slice() == expected_digest,
            "词库文件体内置 SHA-256 校验失败"
        );
        let dir_end = section_count
            .checked_mul(DIR_ENTRY_SIZE)
            .and_then(|v| HEADER_SIZE.checked_add(v))
            .ok_or_else(|| anyhow::anyhow!("词库段目录长度溢出"))?;
        ensure!(bytes.len() >= dir_end, "词库段目录越界");

        let mut present_sections = Vec::with_capacity(section_count);
        let mut sec_syl_strings = SectionSlice::default();
        let mut sec_single_idx = SectionSlice::default();
        let mut sec_single_chars = SectionSlice::default();
        let mut sec_phrases = SectionSlice::default();
        let mut sec_s2t = SectionSlice::default();
        let mut sec_emoji = SectionSlice::default();
        let mut sec_pool = SectionSlice::default();
        let mut sec_abbr_idx = SectionSlice::default();

        for i in 0..section_count {
            let base = HEADER_SIZE + i * DIR_ENTRY_SIZE;
            let kind = read_u32(bytes, base);
            let offset_u64 = read_u64(bytes, base + 4);
            let byte_len_u64 = read_u64(bytes, base + 12);
            let offset = usize::try_from(offset_u64)
                .map_err(|_| anyhow::anyhow!("词库段 {kind} 偏移超出地址空间"))?;
            let byte_len = usize::try_from(byte_len_u64)
                .map_err(|_| anyhow::anyhow!("词库段 {kind} 长度超出地址空间"))?;
            let item_count = read_u32(bytes, base + 20) as usize;
            ensure!(
                offset
                    .checked_add(byte_len)
                    .is_some_and(|end| end <= bytes.len()),
                "词库段 {kind} 偏移越界"
            );
            present_sections.push(kind);
            let slice = SectionSlice {
                offset,
                byte_len,
                item_count,
            };
            match kind {
                SEC_SYLLABLE_STRINGS => sec_syl_strings = slice,
                SEC_SINGLE_CHAR_INDEX => sec_single_idx = slice,
                SEC_SINGLE_CHARS => sec_single_chars = slice,
                SEC_PHRASES_2_4 => sec_phrases = slice,
                SEC_S2T_MAP => sec_s2t = slice,
                SEC_EMOJI_MAP => sec_emoji = slice,
                SEC_STRING_POOL => sec_pool = slice,
                SEC_PHRASE_ABBR_INDEX => sec_abbr_idx = slice,
                _ => {}
            }
        }

        let sec_fits = |sec: SectionSlice, rec_size: usize| -> bool {
            sec.item_count
                .checked_mul(rec_size)
                .is_some_and(|need| sec.byte_len >= need)
        };
        ensure!(
            sec_syl_strings.item_count == syllable_count + 1
                && sec_fits(sec_syl_strings, 8)
                && sec_single_idx.item_count == syllable_count + 1
                && sec_fits(sec_single_idx, 8)
                && sec_fits(sec_single_chars, SINGLE_REC_SIZE)
                && sec_fits(sec_phrases, PHRASE_REC_SIZE)
                && sec_fits(sec_s2t, KV_REC_SIZE)
                && sec_fits(sec_emoji, KV_REC_SIZE)
                && sec_fits(sec_abbr_idx, ABBR_REC_SIZE),
            "词库段尺寸与条目数不一致"
        );

        // 启动时一次性校验所有间接索引边界，保证运行时查询无需重复判界也不会越界崩溃。
        for sid in 1..=syllable_count {
            let idx_off = sec_single_idx.offset + sid * 8;
            let start = read_u32(bytes, idx_off) as usize;
            let count = read_u32(bytes, idx_off + 4) as usize;
            ensure!(
                start
                    .checked_add(count)
                    .is_some_and(|end| end <= sec_single_chars.item_count),
                "词库单字索引（音节 {sid}）越界"
            );
        }
        for i in 0..sec_abbr_idx.item_count {
            let rec = sec_abbr_idx.offset + i * ABBR_REC_SIZE;
            let phrase_idx = read_u32(bytes, rec + 4) as usize;
            ensure!(
                phrase_idx < sec_phrases.item_count,
                "词库声母倒排索引第 {i} 项引用词条越界"
            );
        }

        let sha256_hex = format!("{:x}", Sha256::digest(bytes));
        let pool = &bytes[sec_pool.offset..sec_pool.offset + sec_pool.byte_len];
        let mut syl_to_id = HashMap::with_capacity(syllable_count + 1);
        let mut id_to_syl = Vec::with_capacity(syllable_count + 1);
        id_to_syl.push(String::new());
        for sid in 1..=syllable_count {
            let rec = sec_syl_strings.offset + sid * 8;
            let off = read_u32(bytes, rec) as usize;
            let len = read_u32(bytes, rec + 4) as usize;
            let end = off
                .checked_add(len)
                .filter(|&e| e <= pool.len())
                .ok_or_else(|| anyhow::anyhow!("音节字符串池偏移越界"))?;
            let s = std::str::from_utf8(&pool[off..end])?.to_owned();
            syl_to_id.insert(s.clone(), sid as u16);
            id_to_syl.push(s);
        }

        // 启动期单遍汇总单字与词组权重总和；若文件不含段 8，则同步构建等价内存倒排表。
        let mut sum_single: u64 = 0;
        for i in 0..sec_single_chars.item_count {
            let rec = sec_single_chars.offset + i * SINGLE_REC_SIZE;
            sum_single = sum_single.saturating_add(read_u32(bytes, rec + 8) as u64);
        }
        let log_z_single = (sum_single.max(1) as f64).ln();

        let need_fallback = sec_abbr_idx.item_count == 0 && sec_phrases.item_count > 0;
        let mut sum_phrase: u64 = 0;
        let mut fallback_tmp: Vec<(u32, u32, u32)> = if need_fallback {
            Vec::with_capacity(sec_phrases.item_count)
        } else {
            Vec::new()
        };
        for phrase_idx in 0..sec_phrases.item_count {
            let rec = sec_phrases.offset + phrase_idx * PHRASE_REC_SIZE;
            let weight = read_u32(bytes, rec + 16);
            sum_phrase = sum_phrase.saturating_add(weight as u64);
            if need_fallback {
                let key = read_u64(bytes, rec);
                let (sids, slen) = unpack_phrase_syllables(key);
                let mut firsts = [0u8; 4];
                let mut valid = (2..=4).contains(&slen);
                for k in 0..slen {
                    let b = id_to_syl
                        .get(sids[k] as usize)
                        .and_then(|s| s.as_bytes().first().copied());
                    if let Some(ch) = b {
                        firsts[k] = ch;
                    } else {
                        valid = false;
                        break;
                    }
                }
                if valid && let Some(akey) = pack_abbr_key(&firsts[..slen]) {
                    fallback_tmp.push((akey, weight, phrase_idx as u32));
                }
            }
        }
        let log_z_phrase = (sum_phrase.max(1) as f64).ln();
        let fallback_abbr_idx = if need_fallback {
            fallback_tmp.sort_unstable_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            fallback_tmp.into_iter().map(|(k, _, idx)| (k, idx)).collect()
        } else {
            Vec::new()
        };

        Ok(Self {
            path,
            data,
            olex_version: version,
            present_sections,
            sha256_hex,
            syllable_count,
            sec_single_idx,
            sec_single_chars,
            sec_phrases,
            sec_s2t,
            sec_emoji,
            sec_pool,
            sec_abbr_idx,
            fallback_abbr_idx,
            log_z_single,
            log_z_phrase,
            syl_to_id,
            id_to_syl,
            t2s_cache: std::sync::OnceLock::new(),
        })
    }

    /// 返回 OLEX 二进制头声明的版本号。
    pub fn olex_version(&self) -> u32 {
        self.olex_version
    }

    /// 返回当前词库文件实际存在的数据段类型列表。
    pub fn present_sections(&self) -> &[u32] {
        &self.present_sections
    }

    /// 校验已加载词库是否满足 OMP 清单 `lexicon` 段声明的规范契约。
    pub fn validate_spec(&self, spec: &crate::package::manifest::LexiconBundleSpec) -> Result<()> {
        ensure!(
            self.olex_version == spec.olex_version,
            "内嵌词库 OLEX 版本不匹配（清单声明 {}，实际 {}）",
            spec.olex_version,
            self.olex_version
        );
        ensure!(
            spec.syllable_normalization == "otoha_pinyin_v1",
            "不支持的词库音节归一化规范：{}",
            spec.syllable_normalization
        );
        for &sec in &spec.required_sections {
            ensure!(
                self.present_sections.contains(&sec),
                "内嵌词库缺少清单声明的必需数据段 {sec}"
            );
        }
        Ok(())
    }

    /// 更新词库对外展示的文件路径（用于 `.omp` 暂存校验后原子落盘改名）。
    pub fn set_path(&mut self, path: PathBuf) {
        self.path = path;
    }

    /// 返回词库健康与体量摘要。
    pub fn info(&self) -> LexiconInfo {
        LexiconInfo {
            loaded: true,
            path: self.path.display().to_string(),
            size_bytes: self.data.len() as u64,
            sha256_prefix: self.sha256_hex.chars().take(12).collect(),
            syllables: self.syllable_count,
            single_chars: self.sec_single_chars.item_count,
            phrases_2_4: self.sec_phrases.item_count,
            s2t_entries: self.sec_s2t.item_count,
            emoji_entries: self.sec_emoji.item_count,
        }
    }

    #[inline]
    fn pool_str(&self, off: usize, len: usize) -> &str {
        let pool = &self.data[self.sec_pool.offset..self.sec_pool.offset + self.sec_pool.byte_len];
        let Some(end) = off.checked_add(len).filter(|&e| e <= pool.len()) else {
            return "";
        };
        std::str::from_utf8(&pool[off..end]).unwrap_or("")
    }

    /// 按音节文本查询 1-based 词库音节 ID。
    #[inline]
    pub fn syllable_id(&self, syl: &str) -> Option<u16> {
        self.syl_to_id.get(syl).copied()
    }

    /// 按 1-based ID 返回音节文本。
    #[inline]
    pub fn syllable_str(&self, id: u16) -> &str {
        self.id_to_syl
            .get(id as usize)
            .map(String::as_str)
            .unwrap_or("")
    }

    /// 返回词库全部合法音节列表（不含 0 号空槽）。
    pub fn all_syllables(&self) -> &[String] {
        &self.id_to_syl[1..]
    }


    #[inline]
    pub fn log_z_single(&self) -> f64 {
        self.log_z_single
    }

    /// 返回 2–4 字词权重总和的自然对数（供词图还音器计算归一化负对数概率）。
    #[inline]
    pub fn log_z_phrase(&self) -> f64 {
        self.log_z_phrase
    }

    /// 返回单字表总权重近似值（供 `LexiconStack` 与 OLEX v2 统一归一化）。
    #[inline]
    pub fn sum_single_weight_approx(&self) -> u64 {
        self.log_z_single.exp().round().max(1.0) as u64
    }

    /// 返回 2–4 字词表总权重近似值（供 `LexiconStack` 与 OLEX v2 统一归一化）。
    #[inline]
    pub fn sum_phrase_weight_approx(&self) -> u64 {
        self.log_z_phrase.exp().round().max(1.0) as u64
    }

    /// 返回词库文件 SHA-256 摘要，用于跨包音节 ID 桥接表的安全缓存校验。
    #[inline]
    pub fn sha256_hex(&self) -> &str {
        &self.sha256_hex
    }
}

#[cfg(test)]
mod pack_and_open_tests {
    use super::*;

    #[test]
    fn pack_phrase_key_rejects_overflow_syllable_ids_and_roundtrips_valid() {
        assert_eq!(pack_phrase_key(&[1]), None);
        assert_eq!(pack_phrase_key(&[1, 0]), None);
        assert_eq!(pack_phrase_key(&[1, 0x8000]), None);
        assert_eq!(pack_phrase_key(&[0xFFFF, 2]), None);
        let key = pack_phrase_key(&[12, 0x7FFF, 34]).expect("合法 15 位音节 ID 应成功打包");
        let (ids, len) = unpack_phrase_syllables(key);
        assert_eq!(len, 3);
        assert_eq!(&ids[..3], &[12, 0x7FFF, 34]);
    }

    #[cfg(unix)]
    #[test]
    fn lexicon_open_verified_rejects_symlink() {
        use std::os::unix::fs::symlink;
        use std::time::{SystemTime, UNIX_EPOCH};

        let dir = std::env::temp_dir().join(format!(
            "otoha_lex_sym_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("real.olex");
        std::fs::write(&target, b"OLEX").unwrap();
        let link = dir.join("link.olex");
        symlink(&target, &link).unwrap();
        assert!(Lexicon::open_verified(&link, 4, &"0".repeat(64)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
