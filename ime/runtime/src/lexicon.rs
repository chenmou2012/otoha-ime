//! 扁平二进制常驻内存词库引擎（OLEX v1）。
//!
//! 许可证：GPL-3.0-or-later
//! 一次顺序 `fs::read` 载入常驻 `Vec<u8>`，查询直接对切片执行索引或二分查找。

use crate::config::FuzzyPinyinConfig;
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

/// 单字或词条的零拷贝查询视图。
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

/// `OLEX v1` 零解析常驻内存词库句柄。
pub struct Lexicon {
    path: PathBuf,
    data: Vec<u8>,
    sha256_hex: String,
    syllable_count: usize,
    sec_single_idx: SectionSlice,
    sec_single_chars: SectionSlice,
    sec_phrases: SectionSlice,
    sec_s2t: SectionSlice,
    sec_emoji: SectionSlice,
    sec_pool: SectionSlice,
    sec_abbr_idx: SectionSlice,
    /// 读取不含段 8 的旧版词库时在启动期构建的等价内存倒排表；文件自带段 8 时为空。
    fallback_abbr_idx: Vec<(u32, u32)>,
    /// 单字与词组权重总和的对数（供词图还音器计算归一化负对数概率）。
    log_z_single: f64,
    log_z_phrase: f64,
    syl_to_id: HashMap<String, u16>,
    id_to_syl: Vec<String>,
}

/// 将 2–4 个 1-based 音节 ID 压缩进单个 u64 排序键，不同长度区间互不重叠。
#[inline]
pub fn pack_phrase_key(syl_ids: &[u16]) -> Option<u64> {
    let n = syl_ids.len();
    if !(2..=4).contains(&n) {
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

/// 按四级回退规则解析 `otoha-lexicon.bin` 路径（便于单元测试注入自定义目录）。
///
/// 优先级：
/// 1. 显式环境变量 `OTOHA_LEXICON_PATH`；
/// 2. 用户数据目录（`~/.local/share/otoha/otoha-lexicon.bin` 或 `%LOCALAPPDATA%\Otoha\otoha-lexicon.bin`）；
/// 3. 可执行文件同级与上级 `share/` 目录（适配 Windows `bin\..\share\` 与 FHS 布局）；
/// 4. 系统共享目录（Unix `/usr/share/otoha/otoha-lexicon.bin`）。
pub fn resolve_lexicon_path(
    env_override: Option<PathBuf>,
    user_data_dir: &Path,
    exe_dir: Option<&Path>,
    system_dirs: &[PathBuf],
) -> PathBuf {
    if let Some(p) = env_override
        && !p.as_os_str().is_empty()
    {
        return p;
    }
    let user_candidate = user_data_dir.join("otoha-lexicon.bin");
    if user_candidate.is_file() {
        return user_candidate;
    }
    if let Some(dir) = exe_dir {
        for rel in [
            dir.join("otoha-lexicon.bin"),
            dir.join("../share/otoha/otoha-lexicon.bin"),
            dir.join("../share/otoha-lexicon.bin"),
        ] {
            if rel.is_file() {
                return rel;
            }
        }
    }
    for sys_dir in system_dirs {
        let cand = sys_dir.join("otoha-lexicon.bin");
        if cand.is_file() {
            return cand;
        }
    }
    user_candidate
}

/// 获取默认的 `otoha-lexicon.bin` 路径（支持环境变量、用户目录、程序同级/share 与系统共享目录四级回退）。
pub fn default_lexicon_path() -> PathBuf {
    let env_override = std::env::var_os("OTOHA_LEXICON_PATH")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let user_data_dir = crate::config::default_data_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    #[cfg(unix)]
    let system_dirs = vec![
        PathBuf::from("/usr/share/otoha"),
        PathBuf::from("/usr/local/share/otoha"),
    ];
    #[cfg(not(unix))]
    let system_dirs: Vec<PathBuf> = Vec::new();
    resolve_lexicon_path(env_override, &user_data_dir, exe_dir.as_deref(), &system_dirs)
}

impl Lexicon {
    /// 顺序读入 `otoha-lexicon.bin` 至常驻内存并单遍校验头魔数、边界与 SHA-256。
    pub fn open(path: &Path) -> Result<Self> {
        let data =
            fs::read(path).with_context(|| format!("无法读取词库文件 {}", path.display()))?;
        let bytes = &data[..];
        ensure!(bytes.len() >= HEADER_SIZE, "词库文件长度不足");
        ensure!(&bytes[0..4] == MAGIC, "词库魔数不匹配（预期 OLEX）");
        let version = read_u32(bytes, 4);
        ensure!(version == VERSION, "不支持的 OLEX 词库版本：{version}");
        let syllable_count = read_u32(bytes, 12) as usize;
        let section_count = read_u32(bytes, 16) as usize;
        let expected_digest = &bytes[32..64];
        let actual_digest = Sha256::digest(&bytes[HEADER_SIZE..]);
        ensure!(
            actual_digest.as_slice() == expected_digest,
            "词库文件 SHA-256 校验失败"
        );
        let dir_end = HEADER_SIZE + section_count * DIR_ENTRY_SIZE;
        ensure!(bytes.len() >= dir_end, "词库段目录越界");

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
            let offset = read_u64(bytes, base + 4) as usize;
            let byte_len = read_u64(bytes, base + 12) as usize;
            let item_count = read_u32(bytes, base + 20) as usize;
            ensure!(
                offset
                    .checked_add(byte_len)
                    .is_some_and(|end| end <= bytes.len()),
                "词库段 {kind} 偏移越界"
            );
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

        ensure!(
            sec_syl_strings.item_count == syllable_count + 1
                && sec_syl_strings.byte_len >= sec_syl_strings.item_count * 8
                && sec_single_idx.item_count == syllable_count + 1
                && sec_single_idx.byte_len >= sec_single_idx.item_count * 8
                && sec_single_chars.byte_len >= sec_single_chars.item_count * SINGLE_REC_SIZE
                && sec_phrases.byte_len >= sec_phrases.item_count * PHRASE_REC_SIZE
                && sec_s2t.byte_len >= sec_s2t.item_count * KV_REC_SIZE
                && sec_emoji.byte_len >= sec_emoji.item_count * KV_REC_SIZE
                && sec_abbr_idx.byte_len >= sec_abbr_idx.item_count * ABBR_REC_SIZE,
            "词库段尺寸与条目数不一致"
        );

        let sha256_hex = format!("{:x}", actual_digest);
        let pool = &bytes[sec_pool.offset..sec_pool.offset + sec_pool.byte_len];
        let mut syl_to_id = HashMap::with_capacity(syllable_count + 1);
        let mut id_to_syl = Vec::with_capacity(syllable_count + 1);
        id_to_syl.push(String::new());
        for sid in 1..=syllable_count {
            let rec = sec_syl_strings.offset + sid * 8;
            let off = read_u32(bytes, rec) as usize;
            let len = read_u32(bytes, rec + 4) as usize;
            ensure!(off + len <= pool.len(), "音节字符串池偏移越界");
            let s = std::str::from_utf8(&pool[off..off + len])?.to_owned();
            syl_to_id.insert(s.clone(), sid as u16);
            id_to_syl.push(s);
        }

        // 启动期单遍汇总单字与词组权重总和；若文件为不含段 8 的旧版词库，则同步构建等价内存倒排表。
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
            path: path.to_path_buf(),
            data,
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
        })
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
        if off + len > pool.len() {
            return "";
        }
        std::str::from_utf8(&pool[off..off + len]).unwrap_or("")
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

    /// `O(1)` 查询某音节下按权重降序排列的单字候选（最多返回 `limit` 条）。
    pub fn single_chars(&self, syl_id: u16, limit: usize) -> Vec<LexiconEntry<'_>> {
        let sid = syl_id as usize;
        if sid == 0 || sid > self.syllable_count || limit == 0 {
            return Vec::new();
        }
        let bytes = &self.data[..];
        let idx_off = self.sec_single_idx.offset + sid * 8;
        let start = read_u32(bytes, idx_off) as usize;
        let count = read_u32(bytes, idx_off + 4) as usize;
        let take = count.min(limit);
        let mut out = Vec::with_capacity(take);
        for i in 0..take {
            let rec = self.sec_single_chars.offset + (start + i) * SINGLE_REC_SIZE;
            let s_off = read_u32(bytes, rec) as usize;
            let s_len = read_u16(bytes, rec + 4) as usize;
            let weight = read_u32(bytes, rec + 8);
            let text = self.pool_str(s_off, s_len);
            if !text.is_empty() {
                out.push(LexiconEntry { text, weight });
            }
        }
        out
    }

    /// 查询某音节最高频单字权重（用于双拼重码消歧）。
    #[inline]
    pub fn top_single_weight(&self, syl_id: u16) -> u32 {
        let sid = syl_id as usize;
        if sid == 0 || sid > self.syllable_count {
            return 0;
        }
        let bytes = &self.data[..];
        let idx_off = self.sec_single_idx.offset + sid * 8;
        let start = read_u32(bytes, idx_off) as usize;
        let count = read_u32(bytes, idx_off + 4) as usize;
        if count == 0 {
            return 0;
        }
        read_u32(
            bytes,
            self.sec_single_chars.offset + start * SINGLE_REC_SIZE + 8,
        )
    }

    #[inline]
    fn phrase_key_at(&self, idx: usize) -> u64 {
        read_u64(
            &self.data[..],
            self.sec_phrases.offset + idx * PHRASE_REC_SIZE,
        )
    }

    #[inline]
    fn phrase_entry_at(&self, idx: usize) -> (u64, LexiconEntry<'_>) {
        let bytes = &self.data[..];
        let rec = self.sec_phrases.offset + idx * PHRASE_REC_SIZE;
        let key = read_u64(bytes, rec);
        let s_off = read_u32(bytes, rec + 8) as usize;
        let s_len = read_u16(bytes, rec + 12) as usize;
        let weight = read_u32(bytes, rec + 16);
        (
            key,
            LexiconEntry {
                text: self.pool_str(s_off, s_len),
                weight,
            },
        )
    }

    /// 二分定位首个 `key >= target` 的词条下标。
    fn phrase_lower_bound(&self, target: u64) -> usize {
        let mut lo = 0usize;
        let mut hi = self.sec_phrases.item_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.phrase_key_at(mid) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// `O(log N)` 查询精确匹配 `syl_ids`（2–4 音节）的高频词条列表。
    pub fn query_phrases(&self, syl_ids: &[u16], limit: usize) -> Vec<LexiconEntry<'_>> {
        let Some(target) = pack_phrase_key(syl_ids) else {
            return Vec::new();
        };
        if limit == 0 {
            return Vec::new();
        }
        let mut idx = self.phrase_lower_bound(target);
        let mut out = Vec::with_capacity(limit.min(16));
        while idx < self.sec_phrases.item_count && out.len() < limit {
            let (k, entry) = self.phrase_entry_at(idx);
            if k != target {
                break;
            }
            if !entry.text.is_empty() {
                out.push(entry);
            }
            idx += 1;
        }
        out
    }

    /// 判断 `syl_ids` 对应的词库条目中是否存在完全等于 `text` 的合法词组。
    pub fn has_phrase(&self, syl_ids: &[u16], text: &str) -> bool {
        let Some(target) = pack_phrase_key(syl_ids) else {
            return false;
        };
        let mut idx = self.phrase_lower_bound(target);
        while idx < self.sec_phrases.item_count {
            let (k, entry) = self.phrase_entry_at(idx);
            if k != target {
                break;
            }
            if entry.text == text {
                return true;
            }
            idx += 1;
        }
        false
    }

    /// 判断两个音节是否构成任意合法二字词（用于多路径切分守卫）。
    #[inline]
    pub fn has_any_phrase_2(&self, s0: u16, s1: u16) -> bool {
        let Some(target) = pack_phrase_key(&[s0, s1]) else {
            return false;
        };
        let idx = self.phrase_lower_bound(target);
        idx < self.sec_phrases.item_count && self.phrase_key_at(idx) == target
    }

    /// 未完音节经典词库续写：查找与 `base_text` 尾部衔接的最高权重 4/3/2 字词。
    pub fn complete_tail_char(
        &self,
        prev_syl_ids: &[u16],
        base_text: &str,
        tail_syl_ids: &[u16],
    ) -> Option<TailCharMatch> {
        let n = prev_syl_ids.len();
        if n == 0 || tail_syl_ids.is_empty() {
            return None;
        }
        let chars: Vec<char> = base_text.chars().collect();
        if chars.len() != n {
            return None;
        }
        let mut best: Option<TailCharMatch> = None;

        // 4 字词前缀区间扫描：(p3, p2, p1, cand)
        if n >= 3 {
            let req: String = chars[n - 3..n].iter().collect();
            let lo_key = pack_phrase_key(&[
                prev_syl_ids[n - 3],
                prev_syl_ids[n - 2],
                prev_syl_ids[n - 1],
                1,
            ])
            .unwrap();
            let hi_key = pack_phrase_key(&[
                prev_syl_ids[n - 3],
                prev_syl_ids[n - 2],
                prev_syl_ids[n - 1],
                0x7FFF,
            ])
            .unwrap();
            let mut idx = self.phrase_lower_bound(lo_key);
            let mut scanned = 0usize;
            while idx < self.sec_phrases.item_count && scanned < 128 {
                let (k, entry) = self.phrase_entry_at(idx);
                if k > hi_key {
                    break;
                }
                let s3 = (k & 0x7FFF) as u16;
                if tail_syl_ids.contains(&s3)
                    && let Some(tail_ch) = entry.text.strip_prefix(&req)
                    && tail_ch.chars().count() == 1
                {
                    let sc = (entry.weight as f64).ln_1p() + 8.0;
                    if best.as_ref().is_none_or(|b| sc > b.score) {
                        best = Some(TailCharMatch {
                            ch: tail_ch.to_owned(),
                            syllable_id: s3,
                            syllable: self.syllable_str(s3).to_owned(),
                            score: sc,
                        });
                    }
                }
                idx += 1;
                scanned += 1;
            }
        }

        // 3 字词与 2 字词按候选中尾音节精确查表
        let req2: Option<String> = if n >= 2 {
            Some(chars[n - 2..n].iter().collect())
        } else {
            None
        };
        let req1: String = chars[n - 1..n].iter().collect();

        for &cid in tail_syl_ids {
            if let Some(ref r2) = req2 {
                let k3 = pack_phrase_key(&[prev_syl_ids[n - 2], prev_syl_ids[n - 1], cid]).unwrap();
                let mut idx = self.phrase_lower_bound(k3);
                let mut scanned = 0usize;
                while idx < self.sec_phrases.item_count && scanned < 24 {
                    let (k, entry) = self.phrase_entry_at(idx);
                    if k != k3 {
                        break;
                    }
                    if let Some(tail_ch) = entry.text.strip_prefix(r2.as_str())
                        && tail_ch.chars().count() == 1
                    {
                        let sc = (entry.weight as f64).ln_1p() + 6.0;
                        if best.as_ref().is_none_or(|b| sc > b.score) {
                            best = Some(TailCharMatch {
                                ch: tail_ch.to_owned(),
                                syllable_id: cid,
                                syllable: self.syllable_str(cid).to_owned(),
                                score: sc,
                            });
                        }
                    }
                    idx += 1;
                    scanned += 1;
                }
            }
            let k2 = pack_phrase_key(&[prev_syl_ids[n - 1], cid]).unwrap();
            let mut idx = self.phrase_lower_bound(k2);
            let mut scanned = 0usize;
            while idx < self.sec_phrases.item_count && scanned < 24 {
                let (k, entry) = self.phrase_entry_at(idx);
                if k != k2 {
                    break;
                }
                if let Some(tail_ch) = entry.text.strip_prefix(req1.as_str())
                    && tail_ch.chars().count() == 1
                {
                    let sc = (entry.weight as f64).ln_1p() + 4.0;
                    if best.as_ref().is_none_or(|b| sc > b.score) {
                        best = Some(TailCharMatch {
                            ch: tail_ch.to_owned(),
                            syllable_id: cid,
                            syllable: self.syllable_str(cid).to_owned(),
                            score: sc,
                        });
                    }
                }
                idx += 1;
                scanned += 1;
            }
        }
        best
    }

    /// 在排序的 KV 段（`S2T_MAP` / `EMOJI_MAP`）上二分查找 UTF-8 键。
    fn kv_lookup(&self, sec: SectionSlice, key: &str) -> Option<&str> {
        if sec.item_count == 0 {
            return None;
        }
        let target = key.as_bytes();
        let bytes = &self.data[..];
        let mut lo = 0usize;
        let mut hi = sec.item_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let rec = sec.offset + mid * KV_REC_SIZE;
            let ko = read_u32(bytes, rec) as usize;
            let kl = read_u16(bytes, rec + 8) as usize;
            let k_str = self.pool_str(ko, kl);
            match k_str.as_bytes().cmp(target) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    let vo = read_u32(bytes, rec + 4) as usize;
                    let vl = read_u16(bytes, rec + 10) as usize;
                    return Some(self.pool_str(vo, vl));
                }
            }
        }
        None
    }

    /// 使用内嵌 OpenCC `s2t` 映射表执行最长优先（最长 4 字）简体转繁体。
    pub fn convert_s2t(&self, input: &str) -> String {
        if self.sec_s2t.item_count == 0 || input.is_empty() {
            return input.to_owned();
        }
        let char_indices: Vec<usize> = input
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(input.len()))
            .collect();
        let n = char_indices.len() - 1;
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;
        while i < n {
            let max_len = (n - i).min(4);
            let mut matched = false;
            for len in (1..=max_len).rev() {
                let slice = &input[char_indices[i]..char_indices[i + len]];
                if let Some(trad) = self.kv_lookup(self.sec_s2t, slice) {
                    out.push_str(trad);
                    i += len;
                    matched = true;
                    break;
                }
            }
            if !matched {
                out.push_str(&input[char_indices[i]..char_indices[i + 1]]);
                i += 1;
            }
        }
        out
    }

    /// 查询中文触发词对应的 Emoji 列表（最多 3 个）。
    pub fn lookup_emoji(&self, word: &str) -> Vec<&str> {
        let Some(raw) = self.kv_lookup(self.sec_emoji, word) else {
            return Vec::new();
        };
        raw.split_whitespace().collect()
    }

    /// 返回单字权重总和的自然对数（供词图还音器计算归一化负对数概率）。
    #[inline]
    pub fn log_z_single(&self) -> f64 {
        self.log_z_single
    }

    /// 返回 2–4 字词权重总和的自然对数（供词图还音器计算归一化负对数概率）。
    #[inline]
    pub fn log_z_phrase(&self) -> f64 {
        self.log_z_phrase
    }

    /// 当前词库文件是否直接携带段 8 声母倒排索引。
    #[inline]
    pub fn has_abbr_index_section(&self) -> bool {
        self.sec_abbr_idx.item_count > 0
    }

    #[inline]
    fn abbr_index_len(&self) -> usize {
        if self.sec_abbr_idx.item_count > 0 {
            self.sec_abbr_idx.item_count
        } else {
            self.fallback_abbr_idx.len()
        }
    }

    #[inline]
    fn abbr_record_at(&self, idx: usize) -> (u32, u32) {
        if self.sec_abbr_idx.item_count > 0 {
            let bytes = &self.data[..];
            let rec = self.sec_abbr_idx.offset + idx * ABBR_REC_SIZE;
            (read_u32(bytes, rec), read_u32(bytes, rec + 4))
        } else {
            self.fallback_abbr_idx[idx]
        }
    }

    fn abbr_lower_bound(&self, target: u32) -> usize {
        let mut lo = 0usize;
        let mut hi = self.abbr_index_len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.abbr_record_at(mid).0 < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// 枚举在当前模糊音配置下需要查询的全部声母倒排桶键（常规关闭模糊音时仅 1 个桶）。
    fn collect_abbr_bucket_keys(
        tokens: &[&str],
        fuzzy: Option<&FuzzyPinyinConfig>,
    ) -> Vec<u32> {
        let n = tokens.len();
        if !(2..=4).contains(&n) {
            return Vec::new();
        }
        let mut choices: [([u8; 3], usize); 4] = [([0u8; 3], 0); 4];
        for (i, tok) in tokens.iter().enumerate() {
            let Some(&b0) = tok.as_bytes().first() else {
                return Vec::new();
            };
            if !b0.is_ascii_lowercase() {
                return Vec::new();
            }
            let (arr, len) = fuzzy_first_letter_choices(b0, fuzzy);
            choices[i] = (arr, len);
        }

        let mut keys = Vec::with_capacity(4);
        let mut cur = [0u8; 4];
        fn dfs(
            pos: usize,
            n: usize,
            choices: &[([u8; 3], usize); 4],
            cur: &mut [u8; 4],
            out: &mut Vec<u32>,
        ) {
            if out.len() >= 16 {
                return;
            }
            if pos == n {
                if let Some(k) = pack_abbr_key(&cur[..n])
                    && !out.contains(&k)
                {
                    out.push(k);
                }
                return;
            }
            let (arr, len) = choices[pos];
            for &b in &arr[..len] {
                cur[pos] = b;
                dfs(pos + 1, n, choices, cur, out);
            }
        }
        dfs(0, n, &choices, &mut cur, &mut keys);
        keys
    }

    /// 简拼/混拼词条直查：返回按匹配精确度与词频排序的 2–4 字词候选（供直接展示与 Partial 补全）。
    pub fn query_abbr_phrases(
        &self,
        tokens: &[&str],
        fuzzy: Option<&FuzzyPinyinConfig>,
        limit: usize,
    ) -> Vec<AbbrPhraseMatch<'_>> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 || self.abbr_index_len() == 0 {
            return Vec::new();
        }
        let mut full_flags = [false; 4];
        for (i, &tok) in tokens.iter().enumerate() {
            let norm = normalize_abbr_token(tok);
            full_flags[i] = norm.len() >= 2 && self.syllable_id(norm).is_some();
        }

        let bucket_keys = Self::collect_abbr_bucket_keys(tokens, fuzzy);
        let total_abbr = self.abbr_index_len();
        let mut hits: Vec<(usize, u32, AbbrPhraseMatch<'_>)> = Vec::with_capacity(limit.min(16));

        for akey in bucket_keys {
            let mut idx = self.abbr_lower_bound(akey);
            let mut scanned = 0usize;
            while idx < total_abbr && scanned < ABBR_BUCKET_SCAN_LIMIT {
                let (k, phrase_idx) = self.abbr_record_at(idx);
                if k != akey {
                    break;
                }
                scanned += 1;
                idx += 1;

                let (pkey, entry) = self.phrase_entry_at(phrase_idx as usize);
                if entry.text.is_empty() {
                    continue;
                }
                let (sids, slen) = unpack_phrase_syllables(pkey);
                if slen != n {
                    continue;
                }
                let mut ok = true;
                let mut expanded_cnt = 0usize;
                for pos in 0..n {
                    let syl = self.syllable_str(sids[pos]);
                    match token_matches_syllable(
                        tokens[pos],
                        full_flags[pos],
                        pos + 1 == n,
                        true,
                        syl,
                        fuzzy,
                    ) {
                        Some(was_exp) => {
                            if was_exp {
                                expanded_cnt += 1;
                            }
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    hits.push((
                        expanded_cnt,
                        entry.weight,
                        AbbrPhraseMatch {
                            text: entry.text,
                            weight: entry.weight,
                            syl_ids: sids,
                            syl_len: slen,
                        },
                    ));
                    // 单桶已按权重降序预排；若无模糊音跨桶且已收集足够无扩展命中可提前收敛
                    if fuzzy.is_none_or(|f| !f.is_active())
                        && hits.iter().filter(|h| h.0 == 0).count() >= limit * 2
                    {
                        break;
                    }
                }
            }
        }

        hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        let mut out = Vec::with_capacity(limit.min(hits.len()));
        for (_, _, m) in hits {
            if !out.iter().any(|x: &AbbrPhraseMatch<'_>| x.text == m.text) {
                out.push(m);
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// 简拼/混拼音节组聚合查询：按完整音节序列去重并返回最高权重（用于词图还音边构造）。
    pub fn query_abbr_syllable_groups(
        &self,
        tokens: &[(&str, bool)],
        allow_last_full_expand: bool,
        fuzzy: Option<&FuzzyPinyinConfig>,
        limit: usize,
    ) -> Vec<AbbrSyllableGroup> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 || self.abbr_index_len() == 0 {
            return Vec::new();
        }
        let mut raw_strs = [""; 4];
        for (i, &(tok, _)) in tokens.iter().enumerate() {
            raw_strs[i] = tok;
        }
        let bucket_keys = Self::collect_abbr_bucket_keys(&raw_strs[..n], fuzzy);
        let total_abbr = self.abbr_index_len();
        let mut by_key: HashMap<u64, AbbrSyllableGroup> = HashMap::new();

        for akey in bucket_keys {
            let mut idx = self.abbr_lower_bound(akey);
            let mut scanned = 0usize;
            while idx < total_abbr && scanned < ABBR_BUCKET_SCAN_LIMIT {
                let (k, phrase_idx) = self.abbr_record_at(idx);
                if k != akey {
                    break;
                }
                scanned += 1;
                idx += 1;

                let (pkey, entry) = self.phrase_entry_at(phrase_idx as usize);
                let (sids, slen) = unpack_phrase_syllables(pkey);
                if slen != n {
                    continue;
                }
                let mut ok = true;
                let mut expanded_cnt = 0usize;
                for pos in 0..n {
                    let syl = self.syllable_str(sids[pos]);
                    let (tok, is_full) = tokens[pos];
                    match token_matches_syllable(
                        tok,
                        is_full,
                        pos + 1 == n,
                        allow_last_full_expand,
                        syl,
                        fuzzy,
                    ) {
                        Some(was_exp) => {
                            if was_exp {
                                expanded_cnt += 1;
                            }
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                by_key
                    .entry(pkey)
                    .and_modify(|g| {
                        if entry.weight > g.max_weight {
                            g.max_weight = entry.weight;
                        }
                        if expanded_cnt < g.full_expanded_count {
                            g.full_expanded_count = expanded_cnt;
                        }
                    })
                    .or_insert(AbbrSyllableGroup {
                        syl_ids: sids,
                        syl_len: slen,
                        max_weight: entry.weight,
                        full_expanded_count: expanded_cnt,
                    });
            }
        }

        let mut groups: Vec<AbbrSyllableGroup> = by_key.into_values().collect();
        groups.sort_unstable_by(|a, b| {
            a.full_expanded_count
                .cmp(&b.full_expanded_count)
                .then_with(|| b.max_weight.cmp(&a.max_weight))
        });
        groups.truncate(limit);
        groups
    }
}

#[inline]
fn normalize_abbr_token(tok: &str) -> &str {
    match tok {
        "nue" => "nve",
        "lue" => "lve",
        _ => tok,
    }
}

#[inline]
fn split_init_fin(syl: &str) -> (&str, &str) {
    if let Some(rest) = syl.strip_prefix("zh") {
        ("zh", rest)
    } else if let Some(rest) = syl.strip_prefix("ch") {
        ("ch", rest)
    } else if let Some(rest) = syl.strip_prefix("sh") {
        ("sh", rest)
    } else if let Some(first) = syl.as_bytes().first().copied() {
        if matches!(
            first,
            b'b' | b'p'
                | b'm'
                | b'f'
                | b'd'
                | b't'
                | b'n'
                | b'l'
                | b'g'
                | b'k'
                | b'h'
                | b'j'
                | b'q'
                | b'x'
                | b'r'
                | b'z'
                | b'c'
                | b's'
                | b'y'
                | b'w'
        ) {
            (&syl[..1], &syl[1..])
        } else {
            ("", syl)
        }
    } else {
        ("", "")
    }
}

#[inline]
fn fuzzy_first_letter_choices(b0: u8, fuzzy: Option<&FuzzyPinyinConfig>) -> ([u8; 3], usize) {
    let mut out = [b0, 0, 0];
    let mut len = 1usize;
    let Some(f) = fuzzy.filter(|f| f.is_active()) else {
        return (out, len);
    };
    let mut push = |b: u8| {
        if !out[..len].contains(&b) && len < 3 {
            out[len] = b;
            len += 1;
        }
    };
    if f.n_l {
        if b0 == b'n' {
            push(b'l');
        } else if b0 == b'l' {
            push(b'n');
        }
    }
    if f.r_l {
        if b0 == b'r' {
            push(b'l');
        } else if b0 == b'l' {
            push(b'r');
        }
    }
    if f.f_h {
        if b0 == b'f' {
            push(b'h');
        } else if b0 == b'h' {
            push(b'f');
        }
    }
    (out, len)
}

#[inline]
fn fuzzy_initial_equiv(a: &str, b: &str, f: &FuzzyPinyinConfig) -> bool {
    if a == b {
        return true;
    }
    (f.z_zh && ((a == "z" && b == "zh") || (a == "zh" && b == "z")))
        || (f.c_ch && ((a == "c" && b == "ch") || (a == "ch" && b == "c")))
        || (f.s_sh && ((a == "s" && b == "sh") || (a == "sh" && b == "s")))
        || (f.n_l && ((a == "n" && b == "l") || (a == "l" && b == "n")))
        || (f.r_l && ((a == "r" && b == "l") || (a == "l" && b == "r")))
        || (f.f_h && ((a == "f" && b == "h") || (a == "h" && b == "f")))
}

#[inline]
fn fuzzy_final_equiv(a: &str, b: &str, f: &FuzzyPinyinConfig) -> bool {
    if a == b {
        return true;
    }
    (f.an_ang && ((a == "an" && b == "ang") || (a == "ang" && b == "an")))
        || (f.en_eng && ((a == "en" && b == "eng") || (a == "eng" && b == "en")))
        || (f.in_ing && ((a == "in" && b == "ing") || (a == "ing" && b == "in")))
        || (f.ian_iang && ((a == "ian" && b == "iang") || (a == "iang" && b == "ian")))
        || (f.uan_uang && ((a == "uan" && b == "uang") || (a == "uang" && b == "uan")))
}

/// 判断单个简码/混拼 Token 是否匹配词库音节；命中时返回 `Some(是否对完整音节执行了前缀扩展)`。
fn token_matches_syllable(
    tok: &str,
    is_full: bool,
    is_last: bool,
    allow_last_full_expand: bool,
    syl: &str,
    fuzzy: Option<&FuzzyPinyinConfig>,
) -> Option<bool> {
    let norm = normalize_abbr_token(tok);
    if norm.is_empty() || syl.is_empty() {
        return None;
    }
    // 1. 精确音节匹配
    if syl == norm {
        return Some(false);
    }
    let active_fuzzy = fuzzy.filter(|f| f.is_active());
    // 2. 完整音节的模糊音等价精确匹配
    if is_full
        && let Some(f) = active_fuzzy
    {
        let (ia, fa) = split_init_fin(norm);
        let (ib, fb) = split_init_fin(syl);
        if fuzzy_initial_equiv(ia, ib, f) && fuzzy_final_equiv(fa, fb, f) {
            return Some(false);
        }
    }
    // 3. 前缀匹配：仅对声母/残缺前缀段、单字母 `a/e/o` 或允许扩展的末尾段放行；
    //    非末尾完整全拼段严禁前缀越界扩展（例如杜绝 `jin -> jing`、`qu -> quan`）。
    let allow_prefix = !is_full || norm.len() == 1 || (is_last && allow_last_full_expand);
    if !allow_prefix {
        return None;
    }
    let was_expanded = is_full && norm.len() >= 2;
    if syl.starts_with(norm) {
        return Some(was_expanded);
    }
    // 4. 开启模糊音时允许对应声母前缀互认（zh/z、ch/c、sh/s、n/l、r/l、f/h）
    if let Some(f) = active_fuzzy {
        if f.z_zh {
            if let Some(rest) = norm.strip_prefix("zh")
                && syl.starts_with('z')
                && !syl.starts_with("zh")
                && syl[1..].starts_with(rest)
            {
                return Some(was_expanded);
            }
            if norm.starts_with('z')
                && !norm.starts_with("zh")
                && let Some(srest) = syl.strip_prefix("zh")
                && srest.starts_with(&norm[1..])
            {
                return Some(was_expanded);
            }
        }
        if f.c_ch {
            if let Some(rest) = norm.strip_prefix("ch")
                && syl.starts_with('c')
                && !syl.starts_with("ch")
                && syl[1..].starts_with(rest)
            {
                return Some(was_expanded);
            }
            if norm.starts_with('c')
                && !norm.starts_with("ch")
                && let Some(srest) = syl.strip_prefix("ch")
                && srest.starts_with(&norm[1..])
            {
                return Some(was_expanded);
            }
        }
        if f.s_sh {
            if let Some(rest) = norm.strip_prefix("sh")
                && syl.starts_with('s')
                && !syl.starts_with("sh")
                && syl[1..].starts_with(rest)
            {
                return Some(was_expanded);
            }
            if norm.starts_with('s')
                && !norm.starts_with("sh")
                && let Some(srest) = syl.strip_prefix("sh")
                && srest.starts_with(&norm[1..])
            {
                return Some(was_expanded);
            }
        }
        let b0 = norm.as_bytes()[0];
        let sb0 = syl.as_bytes()[0];
        if b0 != sb0 {
            let (choices, len) = fuzzy_first_letter_choices(b0, Some(f));
            if choices[..len].contains(&sb0) && syl[1..].starts_with(&norm[1..]) {
                return Some(was_expanded);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_phrase_key_separates_lengths() {
        let k2 = pack_phrase_key(&[10, 20]).unwrap();
        let k3 = pack_phrase_key(&[10, 20, 30]).unwrap();
        let k4 = pack_phrase_key(&[10, 20, 30, 40]).unwrap();
        assert!(k2 < k3 && k3 < k4);
        assert!(pack_phrase_key(&[10]).is_none());
        let (ids, len) = unpack_phrase_syllables(k3);
        assert_eq!(len, 3);
        assert_eq!(&ids[..3], &[10, 20, 30]);
    }

    #[test]
    fn pack_abbr_key_separates_lengths_and_rejects_invalid() {
        let k2 = pack_abbr_key(b"wm").unwrap();
        let k3 = pack_abbr_key(b"wsm").unwrap();
        let k4 = pack_abbr_key(b"bhys").unwrap();
        assert!(k2 < k3 && k3 < k4);
        assert!(pack_abbr_key(b"w").is_none());
        assert!(pack_abbr_key(b"abcde").is_none());
        assert!(pack_abbr_key(b"W1").is_none());
    }

    #[test]
    fn lexicon_queries_and_conversion_work() {
        let path = default_lexicon_path();
        if !path.is_file() {
            return;
        }
        let lex = Lexicon::open(&path).expect("应能成功读取并解析本地词库");
        let info = lex.info();
        assert!(info.syllables >= 400);
        assert!(info.single_chars >= 8000);
        assert!(info.phrases_2_4 >= 50_000);

        let jin = lex.syllable_id("jin").unwrap();
        let tian = lex.syllable_id("tian").unwrap();
        assert!(lex.has_phrase(&[jin, tian], "今天"));
        assert!(lex.has_any_phrase_2(jin, tian));

        // 简繁转换测试：区分「后天 -> 後天」与「皇后 -> 皇后」
        assert_eq!(lex.convert_s2t("后天"), "後天");
        assert_eq!(lex.convert_s2t("皇后"), "皇后");
        assert_eq!(lex.convert_s2t("头发"), "頭髮");

        // 连续查询稳定性校验
        let mut hits = 0usize;
        for _ in 0..1000 {
            if lex.has_phrase(&[jin, tian], "今天") {
                hits += 1;
            }
        }
        assert_eq!(hits, 1000);
    }

    #[test]
    fn abbr_queries_respect_exact_segment_and_fuzzy_rules() {
        let path = default_lexicon_path();
        if !path.is_file() {
            return;
        }
        let lex = Lexicon::open(&path).expect("应能成功读取本地词库");
        assert!(lex.log_z_single() > 0.0 && lex.log_z_phrase() > 0.0);

        // 纯声母与混拼短词直查
        let wm = lex.query_abbr_phrases(&["w", "m"], None, 8);
        assert!(wm.iter().any(|m| m.text == "我们"));
        let wsm = lex.query_abbr_phrases(&["w", "s", "m"], None, 8);
        assert_eq!(wsm.first().map(|m| m.text), Some("为什么"));
        let bhys = lex.query_abbr_phrases(&["b", "h", "y", "s"], None, 8);
        assert_eq!(bhys.first().map(|m| m.text), Some("不好意思"));
        let buhaoyis = lex.query_abbr_phrases(&["bu", "hao", "yi", "s"], None, 8);
        assert_eq!(buhaoyis.first().map(|m| m.text), Some("不好意思"));
        let shj = lex.query_abbr_phrases(&["sh", "j"], None, 10);
        let shj_texts: Vec<&str> = shj.iter().map(|m| m.text).collect();
        assert!(shj_texts.contains(&"时间") && shj_texts.contains(&"世界"));

        // 非末尾完整全拼段禁止越界扩展：jin 不应扩成 jing
        let jt_groups =
            lex.query_abbr_syllable_groups(&[("jin", true), ("tian", true)], false, None, 8);
        assert!(
            jt_groups
                .iter()
                .all(|g| lex.syllable_str(g.syl_ids[0]) == "jin"
                    && lex.syllable_str(g.syl_ids[1]) == "tian")
        );

        // 模糊音前缀互认：开启 z/zh 时 `zh` 应能匹配 `z` 声母词条（如 `zai`）
        let fuzzy = FuzzyPinyinConfig {
            enabled: true,
            z_zh: true,
            ..Default::default()
        };
        let zh_groups = lex.query_abbr_syllable_groups(
            &[("xian", true), ("zh", false)],
            false,
            Some(&fuzzy),
            8,
        );
        assert!(
            zh_groups
                .iter()
                .any(|g| lex.syllable_str(g.syl_ids[1]) == "zai"),
            "开启 z/zh 模糊音时 xian+zh 应能匹配 xian+zai"
        );

        // 零拷贝段 8 路径与无段 8 内存回退路径结果严格一致
        let mut fallback_lex = Lexicon::open(&path).expect("二次加载词库失败");
        if fallback_lex.sec_abbr_idx.item_count > 0 {
            let mut tmp = Vec::with_capacity(fallback_lex.sec_phrases.item_count);
            for pidx in 0..fallback_lex.sec_phrases.item_count {
                let (pkey, entry) = fallback_lex.phrase_entry_at(pidx);
                let (sids, slen) = unpack_phrase_syllables(pkey);
                let mut firsts = [0u8; 4];
                for k in 0..slen {
                    firsts[k] = fallback_lex.syllable_str(sids[k]).as_bytes()[0];
                }
                if let Some(akey) = pack_abbr_key(&firsts[..slen]) {
                    tmp.push((akey, entry.weight, pidx as u32));
                }
            }
            tmp.sort_unstable_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            fallback_lex.sec_abbr_idx = SectionSlice::default();
            fallback_lex.fallback_abbr_idx = tmp.into_iter().map(|(k, _, idx)| (k, idx)).collect();
            for query in [
                &["w", "m"][..],
                &["w", "s", "m"][..],
                &["b", "h", "y", "s"][..],
                &["sh", "j"][..],
                &["bu", "hao", "yi", "s"][..],
            ] {
                let a: Vec<&str> = lex
                    .query_abbr_phrases(query, None, 8)
                    .into_iter()
                    .map(|m| m.text)
                    .collect();
                let b: Vec<&str> = fallback_lex
                    .query_abbr_phrases(query, None, 8)
                    .into_iter()
                    .map(|m| m.text)
                    .collect();
                assert_eq!(a, b, "段 8 零拷贝与回退索引在 {query:?} 上应完全一致");
            }
        }
    }
}
