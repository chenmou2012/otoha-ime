//! `OLEX v2` 紧凑分页随机读取词库引擎与构建器（支持 `resident` 常驻与 `paged` 分页块缓存）。
//!
//! 严格遵循 `docs/LEXICON_STANDARD_V1.md` §4–§5：
//! - 全小端序，256 字节定长头 + 32 字节段目录 + 14 类功能段；
//! - 100% 安全 Rust（零 `unsafe`、零 `mmap`），大词库经 `read_at`/`seek_read` + 定容 4 KiB 页缓存按需读取；
//! - 内置标准 CRC32C（Castagnoli `0x1EDC6F41`）与 FNV-1a 64-bit 确定性跨包哈希。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ABBR_BUCKET_SCAN_LIMIT, AbbrSyllableGroup, Lexicon,
    abbr::{normalize_abbr_token, token_matches_syllable},
    pack_abbr_key, pack_phrase_key, unpack_phrase_syllables,
};
use crate::package::olp::OlpLoadMode;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const OLEX_V2_MAGIC: &[u8; 4] = b"OLEX";
pub const OLEX_V2_VERSION: u32 = 2;
pub const OLEX_V2_HEADER_SIZE: usize = 256;
pub const OLEX_V2_DIR_ENTRY_SIZE: usize = 32;

pub const SEC_SYLLABLE_STRINGS: u32 = 1;
pub const SEC_SINGLE_CHAR_INDEX: u32 = 2;
pub const SEC_SINGLE_CHARS: u32 = 3;
pub const SEC_PHRASES_2_4: u32 = 4;
pub const SEC_S2T_MAP: u32 = 5;
pub const SEC_EMOJI_MAP: u32 = 6;
pub const SEC_STRING_POOL: u32 = 7;
pub const SEC_PHRASE_ABBR_INDEX: u32 = 8;
pub const SEC_PHRASE_BLOCK_INDEX: u32 = 9;
pub const SEC_LONG_PHRASES: u32 = 10;
pub const SEC_LONG_SYL_POOL: u32 = 11;
pub const SEC_TAG_VOCAB: u32 = 12;
pub const SEC_TOMBSTONES: u32 = 13;
pub const SEC_EXTRA_LEGAL: u32 = 14;

/// 词条静态标志位常量（`entry_flags: u16`）。
pub const FLAG_PROPER_NOUN: u16 = 1 << 0;
pub const FLAG_CASE_SENSITIVE_LATIN: u16 = 1 << 1;
pub const FLAG_NO_S2T: u16 = 1 << 2;
pub const FLAG_SYMBOL_OR_KAOMOJI: u16 = 1 << 3;
pub const FLAG_PIN_TOP_HINT: u16 = 1 << 4;

/// 2–4 字词组稀疏页目录步长（256 条记录 = 6,144 字节）。
pub const PHRASE_BLOCK_STRIDE: usize = 256;
/// 分页块缓存页大小（4 KiB）与单大包默认缓存页数上限（1024 页 = 4 MiB）。
const PAGE_SIZE: usize = 4096;
const DEFAULT_MAX_CACHED_PAGES: usize = 1024;
/// 推荐自动切分页读取的默认体积阈值（32 MiB）。
pub const PAGED_THRESHOLD_BYTES: u64 = 32 * 1024 * 1024;

/// 计算标准 CRC32C（Castagnoli，反射多项式 `0x82F63B78`，对应正向 `0x1EDC6F41`）。
pub fn crc32c_slices(slices: &[&[u8]]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &slice in slices {
        for &b in slice {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0x82F6_3B78 & mask);
            }
        }
    }
    !crc
}

/// 标准 FNV-1a 64-bit 哈希（`offset_basis = 0xcbf29ce484222325`, `prime = 0x100000001b3`）。
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 跨包一致的拼音序列规范化哈希（空格拼接，结果为 `0` 时改写为 `1` 以保留 `0` 给墓碑通配符）。
pub fn pinyin_hash64(syllables: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (idx, s) in syllables.iter().enumerate() {
        if idx > 0 {
            h ^= u64::from(b' ');
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        for &b in s.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    if h == 0 { 1 } else { h }
}

/// 文本精确哈希（直接对 UTF-8 字节计算 FNV-1a 64-bit）。
#[inline]
pub fn text_hash64(text: &str) -> u64 {
    fnv1a_64(text.as_bytes())
}

#[inline]
fn r_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
#[inline]
fn r_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
#[inline]
fn r_u64(b: &[u8], off: usize) -> u64 {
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

#[derive(Debug, Clone, Copy, Default)]
pub struct OlexV2Section {
    pub kind: u32,
    pub sec_flags: u32,
    pub offset: u64,
    pub byte_len: u64,
    pub item_count: u64,
}

#[derive(Debug, Clone)]
pub struct OlexV2Header {
    pub flags: u32,
    pub syllable_count: u32,
    pub section_count: u32,
    pub page_align: u32,
    pub meta_crc32c: u32,
    pub body_sha256: [u8; 32],
    pub sum_single_weight: u64,
    pub sum_phrase_weight: u64,
    pub sum_long_phrase_weight: u64,
    pub max_phrase_len: u16,
    pub max_s2t_chars: u16,
    pub tag_count: u32,
}

/// `OLEX v2` 声母简拼查询返回记录：`text`, `weight`, `local_syl_ids`, `syl_len`。
pub type OlexV2AbbrHit = (String, u32, [u16; 4], usize);

/// 查询返回的单条词库记录（拥有独立文本，适配 `resident` 与 `paged` 两种后端）。
#[derive(Debug, Clone)]
pub struct OlexV2Hit {
    pub text: String,
    pub weight: u32,
    pub entry_flags: u16,
    pub tag_mask: u32,
}

/// 跨平台安全定偏移文件读取（Unix `pread`，Windows `seek_read`，自动重试 `EINTR`）。
fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut done = 0usize;
    while done < buf.len() {
        #[cfg(unix)]
        let res = {
            use std::os::unix::fs::FileExt;
            file.read_at(&mut buf[done..], offset + done as u64)
        };
        #[cfg(windows)]
        let res = {
            use std::os::windows::fs::FileExt;
            file.seek_read(&mut buf[done..], offset + done as u64)
        };
        let n = match res {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            break;
        }
        done += n;
    }
    Ok(done)
}

/// 进程内定容 4 KiB 页缓存（FIFO/LRU 淘汰，严格封顶内存占用）。
struct PagedFileStore {
    file: File,
    file_len: u64,
    cache: Mutex<PageCache>,
}

struct PageCache {
    max_pages: usize,
    pages: HashMap<u64, Vec<u8>>,
    order: VecDeque<u64>,
}

impl PagedFileStore {
    fn new(file: File, file_len: u64, max_pages: usize) -> Self {
        Self {
            file,
            file_len,
            cache: Mutex::new(PageCache {
                max_pages: max_pages.max(16),
                pages: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }

    fn read_bytes(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let end = offset
            .checked_add(len as u64)
            .context("OLEX v2 分页读取偏移溢出")?;
        ensure!(end <= self.file_len, "OLEX v2 分页读取越界");

        let mut out = Vec::with_capacity(len);
        let mut cur = offset;
        let mut rem = len;
        while rem > 0 {
            let page_idx = cur / (PAGE_SIZE as u64);
            let in_page = (cur % (PAGE_SIZE as u64)) as usize;
            let take = rem.min(PAGE_SIZE - in_page);

            let page_data = {
                let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(p) = guard.pages.get(&page_idx) {
                    p.clone()
                } else {
                    drop(guard);
                    let page_start = page_idx * (PAGE_SIZE as u64);
                    let to_read = (self.file_len - page_start).min(PAGE_SIZE as u64) as usize;
                    let mut buf = vec![0u8; to_read];
                    let got = read_exact_at(&self.file, page_start, &mut buf)
                        .context("OLEX v2 分页 I/O 读取失败")?;
                    ensure!(got == to_read, "OLEX v2 文件被截断，无法读取完整页");
                    let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                    if !guard.pages.contains_key(&page_idx) {
                        while guard.pages.len() >= guard.max_pages {
                            if let Some(evict) = guard.order.pop_front() {
                                guard.pages.remove(&evict);
                            } else {
                                break;
                            }
                        }
                        guard.pages.insert(page_idx, buf.clone());
                        guard.order.push_back(page_idx);
                    }
                    buf
                }
            };
            ensure!(in_page + take <= page_data.len(), "OLEX v2 页内切片越界");
            out.extend_from_slice(&page_data[in_page..in_page + take]);
            cur += take as u64;
            rem -= take;
        }
        Ok(out)
    }
}

enum BackingStore {
    Resident(Vec<u8>),
    Paged(PagedFileStore),
}

impl BackingStore {
    fn read_range(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        match self {
            Self::Resident(buf) => {
                let s = usize::try_from(offset).context("偏移超出平台寻址上限")?;
                let e = s.checked_add(len).context("读取范围溢出")?;
                ensure!(e <= buf.len(), "OLEX v2 常驻切片越界");
                Ok(buf[s..e].to_vec())
            }
            Self::Paged(pf) => pf.read_bytes(offset, len),
        }
    }
}

/// `OLEX v2` 词库句柄（同时支持 `resident` 常驻与 `paged` 分页读取）。
pub struct OlexV2 {
    path: PathBuf,
    load_mode: OlpLoadMode,
    header: OlexV2Header,
    sections: HashMap<u32, OlexV2Section>,
    store: BackingStore,
    /// 常驻轻热区：本包音节表、稀疏页目录、标签词表、可选单字索引。
    id_to_syl: Vec<String>,
    syl_to_id: HashMap<String, u16>,
    phrase_blocks: Vec<u64>,
    tags: Vec<String>,
    single_index: Vec<(u32, u32)>,
}

impl OlexV2 {
    /// 打开并校验 `OLEX v2` 词库文件；`verify_full_sha256 == true` 用于安装期全量校验，`false` 用于冷启动快速就绪。
    pub fn open(
        path: &Path,
        mode: OlpLoadMode,
        expected_file_sha256: Option<&str>,
        verify_full_body_sha256: bool,
    ) -> Result<Self> {
        let mut file = File::open(path)
            .with_context(|| format!("无法打开 OLEX v2 文件：{}", path.display()))?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "OLEX v2 路径不是普通文件：{}", path.display());
        let file_len = meta.len();
        ensure!(
            file_len >= OLEX_V2_HEADER_SIZE as u64,
            "OLEX v2 文件过短（不足 256 字节头）"
        );

        let (store, head_buf) = match mode {
            OlpLoadMode::Resident => {
                // 常驻模式限制单包体积上限，并直接从已打开句柄读取以消除重复打开竞态
                const MAX_RESIDENT_OLEX_BYTES: u64 = 512 * 1024 * 1024;
                ensure!(
                    file_len <= MAX_RESIDENT_OLEX_BYTES,
                    "OLEX v2 常驻词库体积超限（{} 字节）",
                    file_len
                );
                let mut data = Vec::with_capacity(file_len as usize);
                {
                    use std::io::Read;
                    file.read_to_end(&mut data)?;
                }
                ensure!(
                    data.len() as u64 == file_len,
                    "OLEX v2 读取长度与文件元信息不一致"
                );
                if let Some(exp) = expected_file_sha256 {
                    let act = format!("{:x}", Sha256::digest(&data));
                    ensure!(act == exp, "OLEX v2 整文件 SHA-256 校验失败");
                }
                let head = data[..OLEX_V2_HEADER_SIZE].to_vec();
                (BackingStore::Resident(data), head)
            }
            OlpLoadMode::Paged => {
                if expected_file_sha256.is_some() || verify_full_body_sha256 {
                    // 安装期/显式强校验：基于同一已打开文件句柄按偏移流式校验 SHA-256，防止文件替换竞态
                    let mut hasher_all = Sha256::new();
                    let mut hasher_body = Sha256::new();
                    let mut buf = vec![0u8; 256 * 1024];
                    let mut pos = 0u64;
                    while pos < file_len {
                        let to_read = (file_len - pos).min(buf.len() as u64) as usize;
                        let n = read_exact_at(&file, pos, &mut buf[..to_read])?;
                        ensure!(n == to_read, "OLEX v2 校验读取提前到达文件末尾");
                        hasher_all.update(&buf[..n]);
                        let seg_end = pos + n as u64;
                        if seg_end > OLEX_V2_HEADER_SIZE as u64 {
                            let skip = (OLEX_V2_HEADER_SIZE as u64).saturating_sub(pos) as usize;
                            hasher_body.update(&buf[skip..n]);
                        }
                        pos = seg_end;
                    }
                    if let Some(exp) = expected_file_sha256 {
                        let act = format!("{:x}", hasher_all.finalize());
                        ensure!(act == exp, "OLEX v2 整文件 SHA-256 校验失败");
                    }
                    if verify_full_body_sha256 {
                        let mut hdr = [0u8; OLEX_V2_HEADER_SIZE];
                        let got = read_exact_at(&file, 0, &mut hdr)?;
                        ensure!(got == OLEX_V2_HEADER_SIZE, "无法读取 OLEX v2 文件头");
                        let body_act = hasher_body.finalize();
                        ensure!(
                            body_act.as_slice() == &hdr[32..64],
                            "OLEX v2 内置 body_sha256 校验失败"
                        );
                    }
                }
                let pf = PagedFileStore::new(file, file_len, DEFAULT_MAX_CACHED_PAGES);
                let head = pf.read_bytes(0, OLEX_V2_HEADER_SIZE)?;
                (BackingStore::Paged(pf), head)
            }
        };

        ensure!(&head_buf[0..4] == OLEX_V2_MAGIC, "OLEX 魔数错误");
        let version = r_u32(&head_buf, 4);
        ensure!(version == OLEX_V2_VERSION, "不支持的 OLEX 版本：{version}");
        let flags = r_u32(&head_buf, 8);
        let syllable_count = r_u32(&head_buf, 12);
        let section_count = r_u32(&head_buf, 16);
        let header_size = r_u32(&head_buf, 20);
        let page_align = r_u32(&head_buf, 24);
        let meta_crc32c = r_u32(&head_buf, 28);
        let mut body_sha256 = [0u8; 32];
        body_sha256.copy_from_slice(&head_buf[32..64]);
        let sum_single_weight = r_u64(&head_buf, 64);
        let sum_phrase_weight = r_u64(&head_buf, 72);
        let sum_long_phrase_weight = r_u64(&head_buf, 80);
        let max_phrase_len = r_u16(&head_buf, 88);
        let max_s2t_chars = r_u16(&head_buf, 90);
        let tag_count = r_u32(&head_buf, 92);

        ensure!(header_size as usize == OLEX_V2_HEADER_SIZE, "OLEX v2 header_size 必须为 256");
        ensure!(syllable_count <= 32_700, "OLEX v2 syllable_count 超限");
        ensure!(section_count <= 64, "OLEX v2 section_count 超过 64");
        ensure!(page_align >= 8 && page_align.is_power_of_two(), "OLEX v2 page_align 非法");
        ensure!(max_phrase_len <= 32, "OLEX v2 max_phrase_len 超过 32");
        ensure!(tag_count <= 32, "OLEX v2 tag_count 超过 32");

        if matches!(mode, OlpLoadMode::Resident)
            && verify_full_body_sha256
            && let BackingStore::Resident(ref data) = store
        {
            let actual = Sha256::digest(&data[OLEX_V2_HEADER_SIZE..]);
            ensure!(
                actual.as_slice() == body_sha256,
                "OLEX v2 内置 body_sha256 校验失败"
            );
        }

        let dir_bytes_len = (section_count as usize)
            .checked_mul(OLEX_V2_DIR_ENTRY_SIZE)
            .context("段目录长度溢出")?;
        let dir_end = (OLEX_V2_HEADER_SIZE as u64)
            .checked_add(dir_bytes_len as u64)
            .context("段目录末尾偏移溢出")?;
        ensure!(dir_end <= file_len, "OLEX v2 段目录越界");
        let dir_buf = store.read_range(OLEX_V2_HEADER_SIZE as u64, dir_bytes_len)?;

        // 校验 meta_crc32c（覆盖 0..28 + 32..256 + 完整段目录）
        let calc_crc = crc32c_slices(&[&head_buf[0..28], &head_buf[32..256], &dir_buf]);
        ensure!(
            calc_crc == meta_crc32c,
            "OLEX v2 meta_crc32c 校验失败（预期 {meta_crc32c:#010x}，实际 {calc_crc:#010x}）"
        );

        let mut sections = HashMap::with_capacity(section_count as usize);
        let mut ranges: Vec<(u64, u64)> = Vec::with_capacity(section_count as usize);
        for i in 0..section_count as usize {
            let b = &dir_buf[i * OLEX_V2_DIR_ENTRY_SIZE..(i + 1) * OLEX_V2_DIR_ENTRY_SIZE];
            let sec = OlexV2Section {
                kind: r_u32(b, 0),
                sec_flags: r_u32(b, 4),
                offset: r_u64(b, 8),
                byte_len: r_u64(b, 16),
                item_count: r_u64(b, 24),
            };
            ensure!(!sections.contains_key(&sec.kind), "OLEX v2 重复段编号：{}", sec.kind);
            ensure!(sec.offset >= dir_end && sec.offset.is_multiple_of(8), "OLEX v2 段 {} 偏移非法或未 8 字节对齐", sec.kind);
            let sec_end = sec.offset.checked_add(sec.byte_len).context("段结束偏移溢出")?;
            ensure!(sec_end <= file_len, "OLEX v2 段 {} 超出文件末尾", sec.kind);
            if sec.byte_len > 0 {
                ranges.push((sec.offset, sec_end));
            }
            sections.insert(sec.kind, sec);
        }
        ranges.sort_unstable_by_key(|&(s, _)| s);
        for w in ranges.windows(2) {
            ensure!(w[0].1 <= w[1].0, "OLEX v2 段区间存在重叠");
        }

        let header = OlexV2Header {
            flags,
            syllable_count,
            section_count,
            page_align,
            meta_crc32c,
            body_sha256,
            sum_single_weight,
            sum_phrase_weight,
            sum_long_phrase_weight,
            max_phrase_len,
            max_s2t_chars,
            tag_count,
        };

        let mut inst = Self {
            path: path.to_path_buf(),
            load_mode: mode,
            header,
            sections,
            store,
            id_to_syl: Vec::new(),
            syl_to_id: HashMap::new(),
            phrase_blocks: Vec::new(),
            tags: Vec::new(),
            single_index: Vec::new(),
        };
        inst.load_hot_metadata()?;
        Ok(inst)
    }

    fn read_pool_string(&self, str_off: u32, str_len: usize) -> Result<String> {
        let pool = self
            .sections
            .get(&SEC_STRING_POOL)
            .context("OLEX v2 缺少段 7（字符串池）")?;
        let off = u64::from(str_off);
        let end = off.checked_add(str_len as u64).context("字符串偏移溢出")?;
        ensure!(end <= pool.byte_len, "字符串池切片越界");
        let bytes = self.store.read_range(pool.offset + off, str_len)?;
        String::from_utf8(bytes).context("字符串池包含非法 UTF-8")
    }

    /// 加载轻量常驻热区（音节表、稀疏页目录、标签词表与可选单字索引），并在打开期校验所有定长段的记录边界。
    fn load_hot_metadata(&mut self) -> Result<()> {
        // 0. 校验所有定长记录段的 item_count * rec_size <= byte_len，防止畸形文件延后到查询期才报错或下溢。
        const FIXED_REC_SIZES: &[(u32, u64)] = &[
            (SEC_SYLLABLE_STRINGS, 8),
            (SEC_SINGLE_CHAR_INDEX, 8),
            (SEC_SINGLE_CHARS, 16),
            (SEC_PHRASES_2_4, 24),
            (SEC_S2T_MAP, 12),
            (SEC_EMOJI_MAP, 12),
            (SEC_PHRASE_ABBR_INDEX, 8),
            (SEC_LONG_PHRASES, 32),
            (SEC_LONG_SYL_POOL, 2),
            (SEC_TOMBSTONES, 24),
            (SEC_EXTRA_LEGAL, 12),
        ];
        for &(kind, rec_size) in FIXED_REC_SIZES {
            if let Some(sec) = self.sections.get(&kind) {
                let need = sec
                    .item_count
                    .checked_mul(rec_size)
                    .with_context(|| format!("OLEX v2 段 {kind} 记录字节数溢出"))?;
                ensure!(
                    need <= sec.byte_len,
                    "OLEX v2 段 {kind} item_count（{}）超出段长度（{} 字节）",
                    sec.item_count,
                    sec.byte_len
                );
            }
        }

        // 1. 段 1：音节表（强制严格 UTF-8 递增）
        if let Some(&sec) = self.sections.get(&SEC_SYLLABLE_STRINGS) {
            let expected_items = self.header.syllable_count as usize + 1;
            ensure!(
                sec.item_count == expected_items as u64,
                "SEC_SYLLABLE_STRINGS item_count 与 header.syllable_count + 1 不一致"
            );
            ensure!(
                sec.byte_len >= (expected_items * 8) as u64,
                "SEC_SYLLABLE_STRINGS 字节长度不足"
            );
            let raw = self.store.read_range(sec.offset, expected_items * 8)?;
            let mut id_to_syl = vec![String::new(); expected_items];
            let mut syl_to_id = HashMap::with_capacity(expected_items);
            let mut prev: Option<String> = None;
            for (id, slot) in id_to_syl.iter_mut().enumerate().take(expected_items).skip(1) {
                let off = r_u32(&raw, id * 8);
                let len = r_u32(&raw, id * 8 + 4) as usize;
                let s = self.read_pool_string(off, len)?;
                if let Some(ref p) = prev {
                    ensure!(s.as_str() > p.as_str(), "SEC_SYLLABLE_STRINGS 未按 UTF-8 严格递增：{p} >= {s}");
                }
                prev = Some(s.clone());
                syl_to_id.insert(s.clone(), id as u16);
                *slot = s;
            }
            self.id_to_syl = id_to_syl;
            self.syl_to_id = syl_to_id;
        }

        // 2. 段 9：2–4 字词组稀疏页目录（256 条步长）
        if let Some(&sec) = self.sections.get(&SEC_PHRASE_BLOCK_INDEX) {
            let count = usize::try_from(sec.item_count).context("SEC_PHRASE_BLOCK_INDEX 条目数溢出")?;
            let need = (count as u64)
                .checked_mul(8)
                .context("SEC_PHRASE_BLOCK_INDEX 长度溢出")?;
            ensure!(sec.byte_len >= need, "SEC_PHRASE_BLOCK_INDEX 长度不足");
            let phrase_cnt = self
                .sections
                .get(&SEC_PHRASES_2_4)
                .map(|s| s.item_count as usize)
                .unwrap_or(0);
            let expected_blocks = phrase_cnt.div_ceil(PHRASE_BLOCK_STRIDE);
            ensure!(
                count == expected_blocks,
                "SEC_PHRASE_BLOCK_INDEX 块数（{count}）与段 4 词组数（{phrase_cnt}）不匹配"
            );
            let raw = self.store.read_range(sec.offset, count * 8)?;
            let mut blocks = Vec::with_capacity(count);
            let mut prev = 0u64;
            for i in 0..count {
                let key = r_u64(&raw, i * 8);
                if i > 0 {
                    ensure!(key >= prev, "SEC_PHRASE_BLOCK_INDEX 键未单调非递减");
                }
                prev = key;
                blocks.push(key);
            }
            self.phrase_blocks = blocks;
        }

        // 3. 段 12：标签词表（<= 32）
        if let Some(&sec) = self.sections.get(&SEC_TAG_VOCAB) {
            ensure!(sec.item_count <= 32, "SEC_TAG_VOCAB 超过 32 项上限");
            let count = sec.item_count as usize;
            ensure!(sec.byte_len >= (count * 8) as u64, "SEC_TAG_VOCAB 长度不足");
            let raw = self.store.read_range(sec.offset, count * 8)?;
            let mut tags = Vec::with_capacity(count);
            for i in 0..count {
                let off = r_u32(&raw, i * 8);
                let len = r_u32(&raw, i * 8 + 4) as usize;
                tags.push(self.read_pool_string(off, len)?);
            }
            self.tags = tags;
        }

        // 4. 段 2：单字索引（体积极小，常驻以 O(1) 定位）
        if let Some(&sec) = self.sections.get(&SEC_SINGLE_CHAR_INDEX) {
            let expected_items = self.header.syllable_count as usize + 1;
            ensure!(
                sec.item_count == expected_items as u64,
                "SEC_SINGLE_CHAR_INDEX item_count 与 header.syllable_count + 1 不一致"
            );
            let total_singles = self
                .sections
                .get(&SEC_SINGLE_CHARS)
                .map(|s| s.item_count as usize)
                .unwrap_or(0);
            ensure!(sec.byte_len >= (expected_items * 8) as u64, "SEC_SINGLE_CHAR_INDEX 长度不足");
            let raw = self.store.read_range(sec.offset, expected_items * 8)?;
            let mut idx = Vec::with_capacity(expected_items);
            for i in 0..expected_items {
                let start = r_u32(&raw, i * 8);
                let cnt = r_u32(&raw, i * 8 + 4);
                ensure!(
                    u64::from(start) + u64::from(cnt) <= total_singles as u64,
                    "SEC_SINGLE_CHAR_INDEX 索引越界"
                );
                idx.push((start, cnt));
            }
            self.single_index = idx;
        }

        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn load_mode(&self) -> OlpLoadMode {
        self.load_mode
    }
    pub fn header(&self) -> &OlexV2Header {
        &self.header
    }
    pub fn tags(&self) -> &[String] {
        &self.tags
    }
    pub fn syllable_id(&self, syl: &str) -> Option<u16> {
        self.syl_to_id.get(syl).copied()
    }
    pub fn syllable_str(&self, id: u16) -> Option<&str> {
        self.id_to_syl.get(id as usize).map(String::as_str).filter(|s| !s.is_empty())
    }
    pub fn present_sections(&self) -> Vec<u32> {
        let mut ks: Vec<u32> = self.sections.keys().copied().collect();
        ks.sort_unstable();
        ks
    }

    /// 是否包含墓碑屏蔽段（供词库栈无墓碑短路）。
    #[inline]
    pub fn has_tombstones(&self) -> bool {
        self.sections
            .get(&SEC_TOMBSTONES)
            .is_some_and(|s| s.item_count > 0)
    }

    /// 是否包含 2–4 字声母简码倒排索引段（段 8）。
    #[inline]
    pub fn has_abbr_index(&self) -> bool {
        self.sections
            .get(&SEC_PHRASE_ABBR_INDEX)
            .is_some_and(|s| s.item_count > 0)
            && self.sections.contains_key(&SEC_PHRASES_2_4)
    }

    /// 是否包含 5–32 字长词段。
    #[inline]
    pub fn has_long_phrases(&self) -> bool {
        self.sections
            .get(&SEC_LONG_PHRASES)
            .is_some_and(|s| s.item_count > 0)
    }

    /// 返回当前包支持的最大词组音节长度（无长词段时固定为 4）。
    #[inline]
    pub fn max_phrase_len(&self) -> usize {
        if self.has_long_phrases() {
            usize::from(self.header.max_phrase_len).clamp(4, 32)
        } else {
            4
        }
    }

    /// 零字符串分配快速查询单字最高权重（按权重降序预排，直接读取首条记录）。
    pub fn top_single_weight(&self, syl_id: u16) -> Option<u32> {
        let sec = self.sections.get(&SEC_SINGLE_CHARS)?;
        let &(start, count) = self.single_index.get(syl_id as usize)?;
        if count == 0 {
            return None;
        }
        let raw = self
            .store
            .read_range(sec.offset + (start as u64) * 16, 16)
            .ok()?;
        Some(r_u32(&raw, 8))
    }

    /// 零字符串分配快速查询 2–4 字词最高权重（复用稀疏页目录二分，不读取字符串池）。
    pub fn top_phrase_2_4_weight(&self, local_syls: &[u16]) -> Option<u32> {
        let target = pack_phrase_key(local_syls)?;
        let sec = self.sections.get(&SEC_PHRASES_2_4)?;
        let n = sec.item_count as usize;
        if n == 0 {
            return None;
        }
        let lower = if !self.phrase_blocks.is_empty() {
            let blk = match self.phrase_blocks.partition_point(|&fk| fk < target) {
                0 => 0,
                p => p - 1,
            };
            let b_start = blk.saturating_mul(PHRASE_BLOCK_STRIDE);
            if b_start >= n {
                return None;
            }
            let b_end = b_start.saturating_add(PHRASE_BLOCK_STRIDE).min(n);
            let cnt = b_end - b_start;
            let raw = self
                .store
                .read_range(sec.offset + (b_start as u64) * 24, cnt * 24)
                .ok()?;
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let k = r_u64(&raw, mid * 24);
                if k < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let mut best: Option<u32> = None;
            let mut cur = lo;
            while cur < cnt && r_u64(&raw, cur * 24) == target {
                let w = r_u32(&raw, cur * 24 + 16);
                best = Some(best.map_or(w, |b| b.max(w)));
                cur += 1;
            }
            if cur < cnt {
                return best;
            }
            let mut idx = b_end;
            while idx < n {
                let batch = (n - idx).min(32);
                let tail = self
                    .store
                    .read_range(sec.offset + (idx as u64) * 24, batch * 24)
                    .ok()?;
                let mut matched_all = true;
                for i in 0..batch {
                    let r = &tail[i * 24..(i + 1) * 24];
                    if r_u64(r, 0) != target {
                        matched_all = false;
                        break;
                    }
                    let w = r_u32(r, 16);
                    best = Some(best.map_or(w, |b| b.max(w)));
                }
                if !matched_all {
                    break;
                }
                idx += batch;
            }
            return best;
        } else {
            let mut lo = 0usize;
            let mut hi = n;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let rec = self
                    .store
                    .read_range(sec.offset + (mid as u64) * 24, 8)
                    .ok()?;
                let k = r_u64(&rec, 0);
                if k < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };

        let mut best: Option<u32> = None;
        let mut idx = lower;
        while idx < n {
            let batch = (n - idx).min(32);
            let raw = self
                .store
                .read_range(sec.offset + (idx as u64) * 24, batch * 24)
                .ok()?;
            let mut matched_all = true;
            for i in 0..batch {
                let r = &raw[i * 24..(i + 1) * 24];
                if r_u64(r, 0) != target {
                    matched_all = false;
                    break;
                }
                let w = r_u32(r, 16);
                best = Some(best.map_or(w, |b| b.max(w)));
            }
            if !matched_all {
                break;
            }
            idx += batch;
        }
        best
    }

    /// 精确查询单字 Top-K 列表（按权重降序）。
    pub fn query_single_chars(&self, syl_id: u16, limit: usize) -> Result<Vec<OlexV2Hit>> {
        let Some(&sec) = self.sections.get(&SEC_SINGLE_CHARS) else {
            return Ok(Vec::new());
        };
        let Some(&(start, count)) = self.single_index.get(syl_id as usize) else {
            return Ok(Vec::new());
        };
        let take = (count as usize).min(limit);
        if take == 0 {
            return Ok(Vec::new());
        }
        let raw = self
            .store
            .read_range(sec.offset + (start as u64) * 16, take * 16)?;
        let mut out = Vec::with_capacity(take);
        for i in 0..take {
            let r = &raw[i * 16..(i + 1) * 16];
            let text = self.read_pool_string(r_u32(r, 0), r_u16(r, 4) as usize)?;
            out.push(OlexV2Hit {
                text,
                entry_flags: r_u16(r, 6),
                weight: r_u32(r, 8),
                tag_mask: r_u32(r, 12),
            });
        }
        Ok(out)
    }

    /// 规范 2–4 字词组查询：优先经段 9 稀疏页目录定位单一 256 条块（1–2 次页读），无段 9 时退回全段二分。
    pub fn query_phrases_2_4(&self, local_syls: &[u16], limit: usize) -> Result<Vec<OlexV2Hit>> {
        let Some(target) = pack_phrase_key(local_syls) else {
            return Ok(Vec::new());
        };
        let Some(&sec) = self.sections.get(&SEC_PHRASES_2_4) else {
            return Ok(Vec::new());
        };
        let n = sec.item_count as usize;
        if n == 0 || limit == 0 {
            return Ok(Vec::new());
        }

        let lower = if !self.phrase_blocks.is_empty() {
            // 规范 §4.4 段 9 lower_bound：找满足 first_key[b] < target 的最大块号 b（若均 >= target 取 0）
            let blk = match self.phrase_blocks.partition_point(|&fk| fk < target) {
                0 => 0,
                p => p - 1,
            };
            let b_start = blk.saturating_mul(PHRASE_BLOCK_STRIDE);
            if b_start >= n {
                return Ok(Vec::new());
            }
            let b_end = b_start.saturating_add(PHRASE_BLOCK_STRIDE).min(n);
            let cnt = b_end - b_start;
            let raw = self
                .store
                .read_range(sec.offset + (b_start as u64) * 24, cnt * 24)?;
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let k = r_u64(&raw, mid * 24);
                if k < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            b_start + lo
        } else {
            let mut lo = 0usize;
            let mut hi = n;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let rec = self.store.read_range(sec.offset + (mid as u64) * 24, 8)?;
                let k = r_u64(&rec, 0);
                if k < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };

        let mut out = Vec::new();
        let mut idx = lower;
        while idx < n && out.len() < limit {
            // 每次顺序读取最多 32 条记录以减少跨块分页调用
            let batch = (n - idx).min(32);
            let raw = self
                .store
                .read_range(sec.offset + (idx as u64) * 24, batch * 24)?;
            let mut matched_any = true;
            for i in 0..batch {
                let r = &raw[i * 24..(i + 1) * 24];
                if r_u64(r, 0) != target {
                    matched_any = false;
                    break;
                }
                let text = self.read_pool_string(r_u32(r, 8), r_u16(r, 12) as usize)?;
                out.push(OlexV2Hit {
                    text,
                    entry_flags: r_u16(r, 14),
                    weight: r_u32(r, 16),
                    tag_mask: r_u32(r, 20),
                });
                if out.len() >= limit {
                    break;
                }
            }
            if !matched_any {
                break;
            }
            idx += batch;
        }
        Ok(out)
    }

    fn abbr_lower_bound(&self, sec: OlexV2Section, target: u32) -> Result<usize> {
        let mut lo = 0usize;
        let mut hi = sec.item_count as usize;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let raw = self.store.read_range(sec.offset + (mid as u64) * 8, 4)?;
            if r_u32(&raw, 0) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Ok(lo)
    }

    /// 分页安全的 2–4 字声母简拼/混拼词条直查（按桶内权重降序截断扫描，单次仅触及少量 4 KiB 页）。
    pub fn query_abbr_phrases(
        &self,
        tokens: &[&str],
        limit: usize,
    ) -> Result<Vec<OlexV2AbbrHit>> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 {
            return Ok(Vec::new());
        }
        let (Some(&sec_abbr), Some(&sec_p)) = (
            self.sections.get(&SEC_PHRASE_ABBR_INDEX),
            self.sections.get(&SEC_PHRASES_2_4),
        ) else {
            return Ok(Vec::new());
        };
        if sec_abbr.item_count == 0 || sec_p.item_count == 0 {
            return Ok(Vec::new());
        }
        let Some(akey) = Lexicon::abbr_bucket_key(tokens) else {
            return Ok(Vec::new());
        };

        let mut full_flags = [false; 4];
        for (i, &tok) in tokens.iter().enumerate() {
            let norm = normalize_abbr_token(tok);
            full_flags[i] = norm.len() >= 2 && self.syllable_id(norm).is_some();
        }

        let total_abbr = sec_abbr.item_count as usize;
        let total_p = sec_p.item_count as usize;
        let mut idx = self.abbr_lower_bound(sec_abbr, akey)?;
        let mut scanned = 0usize;
        let scan_cap = match self.load_mode {
            OlpLoadMode::Paged => ABBR_BUCKET_SCAN_LIMIT.min(256),
            OlpLoadMode::Resident => ABBR_BUCKET_SCAN_LIMIT,
        };
        let mut hits: Vec<(usize, u32, String, [u16; 4], usize)> =
            Vec::with_capacity(limit.min(16));
        let mut exact_cnt = 0usize;

        while idx < total_abbr && scanned < scan_cap {
            let batch = (total_abbr - idx).min(scan_cap - scanned).min(64);
            let ab_raw = self
                .store
                .read_range(sec_abbr.offset + (idx as u64) * 8, batch * 8)?;
            let mut bucket_done = false;
            for b in 0..batch {
                let k = r_u32(&ab_raw, b * 8);
                if k != akey {
                    bucket_done = true;
                    break;
                }
                scanned += 1;
                let phrase_idx = r_u32(&ab_raw, b * 8 + 4) as usize;
                if phrase_idx >= total_p {
                    continue;
                }
                let p_raw = self
                    .store
                    .read_range(sec_p.offset + (phrase_idx as u64) * 24, 24)?;
                let pkey = r_u64(&p_raw, 0);
                let (sids, slen) = unpack_phrase_syllables(pkey);
                if slen != n {
                    continue;
                }
                let mut ok = true;
                let mut expanded_cnt = 0usize;
                for pos in 0..n {
                    let Some(syl) = self.syllable_str(sids[pos]) else {
                        ok = false;
                        break;
                    };
                    match token_matches_syllable(
                        tokens[pos],
                        full_flags[pos],
                        pos + 1 == n,
                        true,
                        syl,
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
                    let weight = r_u32(&p_raw, 16);
                    let text = self.read_pool_string(r_u32(&p_raw, 8), r_u16(&p_raw, 12) as usize)?;
                    if !text.is_empty() {
                        if expanded_cnt == 0 {
                            exact_cnt += 1;
                        }
                        hits.push((expanded_cnt, weight, text, sids, slen));
                        if exact_cnt >= limit * 2 {
                            bucket_done = true;
                            break;
                        }
                    }
                }
            }
            if bucket_done {
                break;
            }
            idx += batch;
        }

        hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        let mut out: Vec<(String, u32, [u16; 4], usize)> = Vec::with_capacity(limit.min(hits.len()));
        for (_, w, text, sids, slen) in hits {
            if !out.iter().any(|x| x.0 == text) {
                out.push((text, w, sids, slen));
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// 分页安全的 2–4 字声母简拼/混拼音节组聚合查询（不读取字符串池）。
    pub fn query_abbr_syllable_groups(
        &self,
        tokens: &[(&str, bool)],
        allow_last_full_expand: bool,
        limit: usize,
    ) -> Result<Vec<AbbrSyllableGroup>> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 {
            return Ok(Vec::new());
        }
        let (Some(&sec_abbr), Some(&sec_p)) = (
            self.sections.get(&SEC_PHRASE_ABBR_INDEX),
            self.sections.get(&SEC_PHRASES_2_4),
        ) else {
            return Ok(Vec::new());
        };
        if sec_abbr.item_count == 0 || sec_p.item_count == 0 {
            return Ok(Vec::new());
        }
        let mut raw_strs = [""; 4];
        for (i, &(tok, _)) in tokens.iter().enumerate() {
            raw_strs[i] = tok;
        }
        let Some(akey) = Lexicon::abbr_bucket_key(&raw_strs[..n]) else {
            return Ok(Vec::new());
        };

        let total_abbr = sec_abbr.item_count as usize;
        let total_p = sec_p.item_count as usize;
        let mut idx = self.abbr_lower_bound(sec_abbr, akey)?;
        let mut scanned = 0usize;
        let scan_cap = match self.load_mode {
            OlpLoadMode::Paged => ABBR_BUCKET_SCAN_LIMIT.min(256),
            OlpLoadMode::Resident => ABBR_BUCKET_SCAN_LIMIT,
        };
        let mut by_key: HashMap<u64, AbbrSyllableGroup> = HashMap::new();

        while idx < total_abbr && scanned < scan_cap {
            let batch = (total_abbr - idx).min(scan_cap - scanned).min(64);
            let ab_raw = self
                .store
                .read_range(sec_abbr.offset + (idx as u64) * 8, batch * 8)?;
            let mut bucket_done = false;
            for b in 0..batch {
                let k = r_u32(&ab_raw, b * 8);
                if k != akey {
                    bucket_done = true;
                    break;
                }
                scanned += 1;
                let phrase_idx = r_u32(&ab_raw, b * 8 + 4) as usize;
                if phrase_idx >= total_p {
                    continue;
                }
                let p_raw = self
                    .store
                    .read_range(sec_p.offset + (phrase_idx as u64) * 24, 24)?;
                let pkey = r_u64(&p_raw, 0);
                let (sids, slen) = unpack_phrase_syllables(pkey);
                if slen != n {
                    continue;
                }
                let mut ok = true;
                let mut expanded_cnt = 0usize;
                for pos in 0..n {
                    let Some(syl) = self.syllable_str(sids[pos]) else {
                        ok = false;
                        break;
                    };
                    let (tok, is_full) = tokens[pos];
                    match token_matches_syllable(
                        tok,
                        is_full,
                        pos + 1 == n,
                        allow_last_full_expand,
                        syl,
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
                let weight = r_u32(&p_raw, 16);
                by_key
                    .entry(pkey)
                    .and_modify(|g| {
                        if weight > g.max_weight {
                            g.max_weight = weight;
                        }
                        if expanded_cnt < g.full_expanded_count {
                            g.full_expanded_count = expanded_cnt;
                        }
                    })
                    .or_insert(AbbrSyllableGroup {
                        syl_ids: sids,
                        syl_len: slen,
                        max_weight: weight,
                        full_expanded_count: expanded_cnt,
                    });
            }
            if bucket_done {
                break;
            }
            idx += batch;
        }

        let mut groups: Vec<AbbrSyllableGroup> = by_key.into_values().collect();
        groups.sort_unstable_by(|a, b| {
            a.full_expanded_count
                .cmp(&b.full_expanded_count)
                .then_with(|| b.max_weight.cmp(&a.max_weight))
        });
        groups.truncate(limit);
        Ok(groups)
    }

    /// 精确查询 5–32 字长词（通过 `pinyin_hash64` 二分 + 段 11 逐音节 ID 精确校验防哈希碰撞）。
    pub fn query_long_phrases(&self, syl_strs: &[&str], limit: usize) -> Result<Vec<OlexV2Hit>> {
        let len = syl_strs.len();
        if !(5..=32).contains(&len) || limit == 0 {
            return Ok(Vec::new());
        }
        let (Some(&sec_lp), Some(&sec_pool)) = (
            self.sections.get(&SEC_LONG_PHRASES),
            self.sections.get(&SEC_LONG_SYL_POOL),
        ) else {
            return Ok(Vec::new());
        };
        let n = sec_lp.item_count as usize;
        if n == 0 {
            return Ok(Vec::new());
        }
        // 将查询音节全部映射为本包局部 ID；若任意音节不存在于本包则必无精确匹配
        let mut local_ids = Vec::with_capacity(len);
        for &s in syl_strs {
            let Some(id) = self.syllable_id(s) else {
                return Ok(Vec::new());
            };
            local_ids.push(id);
        }

        let target_hash = pinyin_hash64(syl_strs);
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let rec = self
                .store
                .read_range(sec_lp.offset + (mid as u64) * 32, 8)?;
            if r_u64(&rec, 0) < target_hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }

        let mut out = Vec::new();
        let mut idx = lo;
        while idx < n && out.len() < limit {
            let r = self
                .store
                .read_range(sec_lp.offset + (idx as u64) * 32, 32)?;
            if r_u64(&r, 0) != target_hash {
                break;
            }
            let syl_off = r_u32(&r, 8) as usize;
            let syl_len = r[28] as usize;
            if syl_len == len && syl_off.saturating_add(syl_len) <= sec_pool.item_count as usize {
                let id_bytes = self
                    .store
                    .read_range(sec_pool.offset + (syl_off as u64) * 2, syl_len * 2)?;
                let mut eq = true;
                for (k, &want) in local_ids.iter().enumerate() {
                    if r_u16(&id_bytes, k * 2) != want {
                        eq = false;
                        break;
                    }
                }
                if eq {
                    let text = self.read_pool_string(r_u32(&r, 12), r_u16(&r, 16) as usize)?;
                    out.push(OlexV2Hit {
                        text,
                        entry_flags: r_u16(&r, 18),
                        weight: r_u32(&r, 20),
                        tag_mask: r_u32(&r, 24),
                    });
                }
            }
            idx += 1;
        }
        Ok(out)
    }

    /// 检查给定 `(text, optional syllables)` 是否命中本包段 13 墓碑（精确比对文本防碰撞）。
    pub fn is_tombstoned(&self, text: &str, syl_strs: Option<&[&str]>) -> Result<bool> {
        let Some(&sec) = self.sections.get(&SEC_TOMBSTONES) else {
            return Ok(false);
        };
        let n = sec.item_count as usize;
        if n == 0 {
            return Ok(false);
        }
        let t_hash = text_hash64(text);
        let q_syl_hash = syl_strs.map(pinyin_hash64);

        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let rec = self.store.read_range(sec.offset + (mid as u64) * 24, 8)?;
            if r_u64(&rec, 0) < t_hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }

        let mut idx = lo;
        while idx < n {
            let r = self.store.read_range(sec.offset + (idx as u64) * 24, 24)?;
            if r_u64(&r, 0) != t_hash {
                break;
            }
            let s_hash = r_u64(&r, 8);
            let mode = r[22];
            let syl_ok = match mode {
                0 => s_hash == 0,
                1 => q_syl_hash.is_some_and(|qh| qh == s_hash),
                _ => false,
            };
            if syl_ok {
                let stored_text = self.read_pool_string(r_u32(&r, 16), r_u16(&r, 20) as usize)?;
                if stored_text == text {
                    return Ok(true);
                }
            }
            idx += 1;
        }
        Ok(false)
    }

    /// 查询有序键值段（段 5 简繁或段 6 Emoji）。
    fn query_kv_section(&self, kind: u32, key: &str) -> Result<Option<String>> {
        let Some(&sec) = self.sections.get(&kind) else {
            return Ok(None);
        };
        let n = sec.item_count as usize;
        if n == 0 {
            return Ok(None);
        }
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let r = self.store.read_range(sec.offset + (mid as u64) * 12, 12)?;
            let k_str = self.read_pool_string(r_u32(&r, 0), r_u16(&r, 8) as usize)?;
            match k_str.as_str().cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    let v_str = self.read_pool_string(r_u32(&r, 4), r_u16(&r, 10) as usize)?;
                    return Ok(Some(v_str));
                }
            }
        }
        Ok(None)
    }

    pub fn lookup_s2t(&self, key: &str) -> Result<Option<String>> {
        self.query_kv_section(SEC_S2T_MAP, key)
    }

    pub fn lookup_emoji(&self, key: &str) -> Result<Option<String>> {
        self.query_kv_section(SEC_EMOJI_MAP, key)
    }

    /// 读取段 14 全部合法读音增补映射 `(otoha_pinyin_v1 音节字符串, 汉字)`。
    pub fn read_extra_legal(&self) -> Result<Vec<(String, String)>> {
        let Some(&sec) = self.sections.get(&SEC_EXTRA_LEGAL) else {
            return Ok(Vec::new());
        };
        let n = sec.item_count as usize;
        if n == 0 {
            return Ok(Vec::new());
        }
        let raw = self.store.read_range(sec.offset, n * 12)?;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let r = &raw[i * 12..(i + 1) * 12];
            let syl_id = r_u16(r, 0);
            let Some(syl) = self.syllable_str(syl_id) else {
                continue;
            };
            let ch = self.read_pool_string(r_u32(r, 4), r_u32(r, 8) as usize)?;
            out.push((syl.to_owned(), ch));
        }
        Ok(out)
    }
}

// ============================================================================
// OLEX v2 确定性构建器（供导出工具与一致性测试构造 100% 合规的 OLEX v2 文件）
// ============================================================================

#[derive(Debug, Clone)]
pub struct BuilderSingleEntry {
    pub syllable: String,
    pub text: String,
    pub weight: u32,
    pub entry_flags: u16,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BuilderPhraseEntry {
    pub syllables: Vec<String>,
    pub text: String,
    pub weight: u32,
    pub entry_flags: u16,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BuilderTombstoneEntry {
    pub text: String,
    /// `None` 表示按文本全局通配屏蔽（`match_mode = 0, syl_hash = 0`）；`Some` 表示精确读音屏蔽。
    pub syllables: Option<Vec<String>>,
}

/// 纯 Rust `OLEX v2` 二进制编译器。
#[derive(Default)]
pub struct OlexV2Builder {
    pub page_align: u32,
    pub singles: Vec<BuilderSingleEntry>,
    pub phrases_2_4: Vec<BuilderPhraseEntry>,
    pub long_phrases: Vec<BuilderPhraseEntry>,
    pub s2t_map: Vec<(String, String)>,
    pub emoji_map: Vec<(String, String)>,
    pub tombstones: Vec<BuilderTombstoneEntry>,
    pub extra_legal: Vec<(String, String)>,
    pub build_abbr_index: bool,
    pub build_block_index: bool,
}

impl OlexV2Builder {
    pub fn new() -> Self {
        Self {
            page_align: 4096,
            build_abbr_index: true,
            build_block_index: true,
            ..Self::default()
        }
    }

    pub fn build_bytes(&self) -> Result<Vec<u8>> {
        let page_align = if self.page_align == 0 { 4096 } else { self.page_align };
        ensure!(page_align >= 8 && page_align.is_power_of_two(), "page_align 必须为 >= 8 的 2 的幂");

        // 1. 收集并严格按 UTF-8 升序排序去重音节表与标签表
        let mut syl_set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut tag_set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for e in &self.singles {
            ensure!(!e.syllable.is_empty(), "单字音节不能为空");
            ensure!(e.text.len() <= u16::MAX as usize, "单字文本字节长度超过 u16 上限");
            syl_set.insert(e.syllable.clone());
            for t in &e.tags {
                tag_set.insert(t.clone());
            }
        }
        for e in &self.phrases_2_4 {
            ensure!((2..=4).contains(&e.syllables.len()), "2-4 字词音节数越界");
            ensure!(e.text.len() <= u16::MAX as usize, "词组文本字节长度超过 u16 上限");
            for s in &e.syllables {
                ensure!(!s.is_empty(), "词组音节不能为空");
                syl_set.insert(s.clone());
            }
            for t in &e.tags {
                tag_set.insert(t.clone());
            }
        }
        for e in &self.long_phrases {
            ensure!((5..=32).contains(&e.syllables.len()), "长词音节数必须位于 5..=32");
            ensure!(e.text.len() <= u16::MAX as usize, "长词文本字节长度超过 u16 上限");
            for s in &e.syllables {
                ensure!(!s.is_empty(), "长词音节不能为空");
                syl_set.insert(s.clone());
            }
            for t in &e.tags {
                tag_set.insert(t.clone());
            }
        }
        for (k, v) in &self.s2t_map {
            ensure!(
                k.len() <= u16::MAX as usize && v.len() <= u16::MAX as usize,
                "简繁映射键值字节长度超过 u16 上限"
            );
        }
        for (k, v) in &self.emoji_map {
            ensure!(
                k.len() <= u16::MAX as usize && v.len() <= u16::MAX as usize,
                "Emoji 映射键值字节长度超过 u16 上限"
            );
        }
        for t in &self.tombstones {
            ensure!(t.text.len() <= u16::MAX as usize, "墓碑文本字节长度超过 u16 上限");
        }
        for (s, _) in &self.extra_legal {
            ensure!(!s.is_empty(), "extra_legal 音节不能为空");
            syl_set.insert(s.clone());
        }
        ensure!(syl_set.len() <= 32_700, "音节数超过 32700 上限");
        ensure!(tag_set.len() <= 32, "标签数超过 32 上限");

        let syl_list: Vec<String> = syl_set.into_iter().collect();
        let syl_to_id: HashMap<&str, u16> = syl_list
            .iter()
            .enumerate()
            .map(|(i, s)| (s.as_str(), (i + 1) as u16))
            .collect();
        let tag_list: Vec<String> = tag_set.into_iter().collect();
        let tag_to_bit: HashMap<&str, u32> = tag_list
            .iter()
            .enumerate()
            .map(|(i, t)| (t.as_str(), 1u32 << i))
            .collect();

        let tags_to_mask = |tags: &[String]| -> u32 {
            let mut m = 0u32;
            for t in tags {
                if let Some(&b) = tag_to_bit.get(t.as_str()) {
                    m |= b;
                }
            }
            m
        };

        // 2. 局部性聚合字符串池
        let mut pool = Vec::<u8>::new();
        let mut pool_dedup = HashMap::<String, (u32, u32)>::new();
        let mut intern = |s: &str| -> (u32, u32) {
            if let Some(&pos) = pool_dedup.get(s) {
                return pos;
            }
            let off = pool.len() as u32;
            let len = s.len() as u32;
            pool.extend_from_slice(s.as_bytes());
            pool_dedup.insert(s.to_owned(), (off, len));
            (off, len)
        };

        let mut flags = 0u32;
        let mut max_phrase_len = 0u16;
        let mut sec_payloads: Vec<(u32, bool, u64, Vec<u8>)> = Vec::new();

        // 段 1：音节字符串表
        if !syl_list.is_empty() {
            let mut buf = Vec::with_capacity((syl_list.len() + 1) * 8);
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&0u32.to_le_bytes());
            for s in &syl_list {
                let (off, len) = intern(s);
                buf.extend_from_slice(&off.to_le_bytes());
                buf.extend_from_slice(&len.to_le_bytes());
            }
            sec_payloads.push((SEC_SYLLABLE_STRINGS, false, (syl_list.len() + 1) as u64, buf));
        }

        // 段 2 + 3：单字索引与单字表
        let mut sum_single_weight = 0u64;
        if !self.singles.is_empty() {
            type SingleRec = (u32, u16, u16, u32, u32);
            let mut buckets: Vec<Vec<SingleRec>> = vec![Vec::new(); syl_list.len() + 1];
            for e in &self.singles {
                let sid = syl_to_id[e.syllable.as_str()] as usize;
                let (off, len) = intern(&e.text);
                buckets[sid].push((off, len as u16, e.entry_flags, e.weight, tags_to_mask(&e.tags)));
                sum_single_weight = sum_single_weight.saturating_add(u64::from(e.weight));
            }
            let mut idx_buf = Vec::with_capacity((syl_list.len() + 1) * 8);
            let mut chars_buf = Vec::with_capacity(self.singles.len() * 16);
            let mut total_items = 0u32;
            for b in &mut buckets {
                b.sort_by(|a, c| c.3.cmp(&a.3).then_with(|| a.0.cmp(&c.0)));
                idx_buf.extend_from_slice(&total_items.to_le_bytes());
                idx_buf.extend_from_slice(&(b.len() as u32).to_le_bytes());
                for &(off, len, ef, w, tm) in b.iter() {
                    chars_buf.extend_from_slice(&off.to_le_bytes());
                    chars_buf.extend_from_slice(&len.to_le_bytes());
                    chars_buf.extend_from_slice(&ef.to_le_bytes());
                    chars_buf.extend_from_slice(&w.to_le_bytes());
                    chars_buf.extend_from_slice(&tm.to_le_bytes());
                }
                total_items += b.len() as u32;
            }
            sec_payloads.push((SEC_SINGLE_CHAR_INDEX, false, (syl_list.len() + 1) as u64, idx_buf));
            sec_payloads.push((SEC_SINGLE_CHARS, false, total_items as u64, chars_buf));
        }

        // 段 4：2–4 字词组（含可选段 8 声母倒排与段 9 稀疏页目录）
        let mut sum_phrase_weight = 0u64;
        if !self.phrases_2_4.is_empty() {
            // 先按拼音键排序再首次入池，保证同音候选在字符串池内物理紧邻
            let mut keyed: Vec<(u64, u32, usize, Vec<u8>)> = Vec::with_capacity(self.phrases_2_4.len());
            for (i, e) in self.phrases_2_4.iter().enumerate() {
                let ids: Vec<u16> = e.syllables.iter().map(|s| syl_to_id[s.as_str()]).collect();
                let key = pack_phrase_key(&ids).context("非法 2-4 字词键")?;
                let firsts: Vec<u8> = e.syllables.iter().map(|s| s.as_bytes()[0]).collect();
                max_phrase_len = max_phrase_len.max(ids.len() as u16);
                sum_phrase_weight = sum_phrase_weight.saturating_add(u64::from(e.weight));
                keyed.push((key, e.weight, i, firsts));
            }
            keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));

            type PhraseRec = (u64, u32, u16, u16, u32, u32, Vec<u8>);
            let mut recs: Vec<PhraseRec> = Vec::with_capacity(keyed.len());
            for (key, _, orig_i, firsts) in keyed {
                let e = &self.phrases_2_4[orig_i];
                let (off, len) = intern(&e.text);
                recs.push((key, off, len as u16, e.entry_flags, e.weight, tags_to_mask(&e.tags), firsts));
            }
            recs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.4.cmp(&a.4)).then_with(|| a.1.cmp(&b.1)));

            let mut p_buf = Vec::with_capacity(recs.len() * 24);
            for &(key, off, len, ef, w, tm, _) in &recs {
                p_buf.extend_from_slice(&key.to_le_bytes());
                p_buf.extend_from_slice(&off.to_le_bytes());
                p_buf.extend_from_slice(&len.to_le_bytes());
                p_buf.extend_from_slice(&ef.to_le_bytes());
                p_buf.extend_from_slice(&w.to_le_bytes());
                p_buf.extend_from_slice(&tm.to_le_bytes());
            }
            sec_payloads.push((SEC_PHRASES_2_4, true, recs.len() as u64, p_buf));

            if self.build_abbr_index {
                flags |= 1 << 2;
                let mut abbrs: Vec<(u32, u32, u32)> = Vec::with_capacity(recs.len());
                for (p_idx, r) in recs.iter().enumerate() {
                    if let Some(ak) = pack_abbr_key(&r.6) {
                        abbrs.push((ak, r.4, p_idx as u32));
                    }
                }
                abbrs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
                let mut ab_buf = Vec::with_capacity(abbrs.len() * 8);
                for &(ak, _, pidx) in &abbrs {
                    ab_buf.extend_from_slice(&ak.to_le_bytes());
                    ab_buf.extend_from_slice(&pidx.to_le_bytes());
                }
                sec_payloads.push((SEC_PHRASE_ABBR_INDEX, true, abbrs.len() as u64, ab_buf));
            }

            if self.build_block_index {
                flags |= 1 << 3;
                let blk_cnt = recs.len().div_ceil(PHRASE_BLOCK_STRIDE);
                let mut blk_buf = Vec::with_capacity(blk_cnt * 8);
                for b in 0..blk_cnt {
                    blk_buf.extend_from_slice(&recs[b * PHRASE_BLOCK_STRIDE].0.to_le_bytes());
                }
                sec_payloads.push((SEC_PHRASE_BLOCK_INDEX, true, blk_cnt as u64, blk_buf));
            }
        }

        // 段 5：简繁映射
        let mut max_s2t_chars = 0u16;
        if !self.s2t_map.is_empty() {
            flags |= 1 << 0;
            let mut items = self.s2t_map.clone();
            items.sort_by(|a, b| a.0.cmp(&b.0));
            items.dedup_by(|a, b| a.0 == b.0);
            let mut buf = Vec::with_capacity(items.len() * 12);
            for (k, v) in &items {
                max_s2t_chars = max_s2t_chars.max(k.chars().count() as u16);
                let (k_off, k_len) = intern(k);
                let (v_off, v_len) = intern(v);
                buf.extend_from_slice(&k_off.to_le_bytes());
                buf.extend_from_slice(&v_off.to_le_bytes());
                buf.extend_from_slice(&(k_len as u16).to_le_bytes());
                buf.extend_from_slice(&(v_len as u16).to_le_bytes());
            }
            sec_payloads.push((SEC_S2T_MAP, false, items.len() as u64, buf));
        }

        // 段 6：Emoji 映射
        if !self.emoji_map.is_empty() {
            flags |= 1 << 1;
            let mut items = self.emoji_map.clone();
            items.sort_by(|a, b| a.0.cmp(&b.0));
            items.dedup_by(|a, b| a.0 == b.0);
            let mut buf = Vec::with_capacity(items.len() * 12);
            for (k, v) in &items {
                let (k_off, k_len) = intern(k);
                let (v_off, v_len) = intern(v);
                buf.extend_from_slice(&k_off.to_le_bytes());
                buf.extend_from_slice(&v_off.to_le_bytes());
                buf.extend_from_slice(&(k_len as u16).to_le_bytes());
                buf.extend_from_slice(&(v_len as u16).to_le_bytes());
            }
            sec_payloads.push((SEC_EMOJI_MAP, false, items.len() as u64, buf));
        }

        // 段 10 + 11：5–32 字长词与音节池
        let mut sum_long_phrase_weight = 0u64;
        if !self.long_phrases.is_empty() {
            flags |= 1 << 4;
            let mut syl_pool: Vec<u16> = Vec::new();
            type LongRec = (u64, u32, u32, u16, u16, u32, u32, u8);
            let mut recs: Vec<LongRec> = Vec::with_capacity(self.long_phrases.len());
            for e in &self.long_phrases {
                let refs: Vec<&str> = e.syllables.iter().map(String::as_str).collect();
                let s_hash = pinyin_hash64(&refs);
                let s_off = syl_pool.len() as u32;
                for s in &e.syllables {
                    syl_pool.push(syl_to_id[s.as_str()]);
                }
                let (off, len) = intern(&e.text);
                max_phrase_len = max_phrase_len.max(e.syllables.len() as u16);
                sum_long_phrase_weight = sum_long_phrase_weight.saturating_add(u64::from(e.weight));
                recs.push((
                    s_hash,
                    s_off,
                    off,
                    len as u16,
                    e.entry_flags,
                    e.weight,
                    tags_to_mask(&e.tags),
                    e.syllables.len() as u8,
                ));
            }
            recs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.5.cmp(&a.5)).then_with(|| a.2.cmp(&b.2)));
            let mut lp_buf = Vec::with_capacity(recs.len() * 32);
            for &(sh, soff, toff, tlen, ef, w, tm, slen) in &recs {
                lp_buf.extend_from_slice(&sh.to_le_bytes());
                lp_buf.extend_from_slice(&soff.to_le_bytes());
                lp_buf.extend_from_slice(&toff.to_le_bytes());
                lp_buf.extend_from_slice(&tlen.to_le_bytes());
                lp_buf.extend_from_slice(&ef.to_le_bytes());
                lp_buf.extend_from_slice(&w.to_le_bytes());
                lp_buf.extend_from_slice(&tm.to_le_bytes());
                lp_buf.push(slen);
                lp_buf.extend_from_slice(&[0u8; 3]);
            }
            let mut sp_buf = Vec::with_capacity(syl_pool.len() * 2);
            for id in &syl_pool {
                sp_buf.extend_from_slice(&id.to_le_bytes());
            }
            sec_payloads.push((SEC_LONG_PHRASES, true, recs.len() as u64, lp_buf));
            sec_payloads.push((SEC_LONG_SYL_POOL, false, syl_pool.len() as u64, sp_buf));
        }

        // 段 12：标签词表
        if !tag_list.is_empty() {
            flags |= 1 << 5;
            let mut buf = Vec::with_capacity(tag_list.len() * 8);
            for t in &tag_list {
                let (off, len) = intern(t);
                buf.extend_from_slice(&off.to_le_bytes());
                buf.extend_from_slice(&len.to_le_bytes());
            }
            sec_payloads.push((SEC_TAG_VOCAB, false, tag_list.len() as u64, buf));
        }

        // 段 13：跨包屏蔽墓碑
        if !self.tombstones.is_empty() {
            flags |= 1 << 6;
            let mut recs: Vec<(u64, u64, u32, u16, u8)> = Vec::with_capacity(self.tombstones.len());
            for t in &self.tombstones {
                let th = text_hash64(&t.text);
                let (sh, mode) = match &t.syllables {
                    None => (0u64, 0u8),
                    Some(syls) => {
                        let refs: Vec<&str> = syls.iter().map(String::as_str).collect();
                        (pinyin_hash64(&refs), 1u8)
                    }
                };
                let (off, len) = intern(&t.text);
                recs.push((th, sh, off, len as u16, mode));
            }
            recs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
            let mut buf = Vec::with_capacity(recs.len() * 24);
            for &(th, sh, off, len, mode) in &recs {
                buf.extend_from_slice(&th.to_le_bytes());
                buf.extend_from_slice(&sh.to_le_bytes());
                buf.extend_from_slice(&off.to_le_bytes());
                buf.extend_from_slice(&len.to_le_bytes());
                buf.push(mode);
                buf.push(0);
            }
            sec_payloads.push((SEC_TOMBSTONES, false, recs.len() as u64, buf));
        }

        // 段 14：合法读音增补
        if !self.extra_legal.is_empty() {
            flags |= 1 << 7;
            let mut buf = Vec::with_capacity(self.extra_legal.len() * 12);
            for (syl, ch) in &self.extra_legal {
                let sid = syl_to_id[syl.as_str()];
                let (off, len) = intern(ch);
                buf.extend_from_slice(&sid.to_le_bytes());
                buf.extend_from_slice(&0u16.to_le_bytes());
                buf.extend_from_slice(&off.to_le_bytes());
                buf.extend_from_slice(&len.to_le_bytes());
            }
            sec_payloads.push((SEC_EXTRA_LEGAL, false, self.extra_legal.len() as u64, buf));
        }

        // 段 7：字符串池（最后加入，包含全部已去重字符串）
        ensure!(pool.len() <= u32::MAX as usize, "OLEX v2 字符串池超过 4 GiB 寻址上限");
        sec_payloads.push((SEC_STRING_POOL, true, pool.len() as u64, pool));
        sec_payloads.sort_by_key(|&(k, _, _, _)| k);

        // 3. 拼装 256 B 头 + 段目录 + 对齐段体
        let sec_count = sec_payloads.len();
        let dir_end = OLEX_V2_HEADER_SIZE + sec_count * OLEX_V2_DIR_ENTRY_SIZE;
        let mut dir_buf = Vec::with_capacity(sec_count * OLEX_V2_DIR_ENTRY_SIZE);
        let mut body_after_dir = Vec::new();
        let mut cur_off = dir_end;

        for (kind, want_page_align, item_count, data) in sec_payloads {
            let align = if want_page_align { page_align as usize } else { 8 };
            let pad = (align - (cur_off % align)) % align;
            if pad > 0 {
                body_after_dir.resize(body_after_dir.len() + pad, 0);
                cur_off += pad;
            }
            let sec_flags = if want_page_align { 1u32 } else { 0u32 };
            dir_buf.extend_from_slice(&kind.to_le_bytes());
            dir_buf.extend_from_slice(&sec_flags.to_le_bytes());
            dir_buf.extend_from_slice(&(cur_off as u64).to_le_bytes());
            dir_buf.extend_from_slice(&(data.len() as u64).to_le_bytes());
            dir_buf.extend_from_slice(&item_count.to_le_bytes());
            body_after_dir.extend_from_slice(&data);
            cur_off += data.len();
        }

        let mut body_hasher = Sha256::new();
        body_hasher.update(&dir_buf);
        body_hasher.update(&body_after_dir);
        let body_sha = body_hasher.finalize();

        let mut head = vec![0u8; OLEX_V2_HEADER_SIZE];
        head[0..4].copy_from_slice(OLEX_V2_MAGIC);
        head[4..8].copy_from_slice(&OLEX_V2_VERSION.to_le_bytes());
        head[8..12].copy_from_slice(&flags.to_le_bytes());
        head[12..16].copy_from_slice(&(syl_list.len() as u32).to_le_bytes());
        head[16..20].copy_from_slice(&(sec_count as u32).to_le_bytes());
        head[20..24].copy_from_slice(&(OLEX_V2_HEADER_SIZE as u32).to_le_bytes());
        head[24..28].copy_from_slice(&page_align.to_le_bytes());
        head[32..64].copy_from_slice(body_sha.as_slice());
        head[64..72].copy_from_slice(&sum_single_weight.to_le_bytes());
        head[72..80].copy_from_slice(&sum_phrase_weight.to_le_bytes());
        head[80..88].copy_from_slice(&sum_long_phrase_weight.to_le_bytes());
        head[88..90].copy_from_slice(&max_phrase_len.to_le_bytes());
        head[90..92].copy_from_slice(&max_s2t_chars.to_le_bytes());
        head[92..96].copy_from_slice(&(tag_list.len() as u32).to_le_bytes());

        let crc = crc32c_slices(&[&head[0..28], &head[32..256], &dir_buf]);
        head[28..32].copy_from_slice(&crc.to_le_bytes());

        let mut full = Vec::with_capacity(OLEX_V2_HEADER_SIZE + dir_buf.len() + body_after_dir.len());
        full.extend_from_slice(&head);
        full.extend_from_slice(&dir_buf);
        full.extend_from_slice(&body_after_dir);
        Ok(full)
    }
}

#[cfg(test)]
mod olex_v2_adversarial_tests {
    use super::*;

    fn build_sample_olex_bytes() -> Vec<u8> {
        let mut b = OlexV2Builder::new();
        b.singles.push(BuilderSingleEntry {
            syllable: "ni".into(),
            text: "你".into(),
            weight: 1000,
            entry_flags: 0,
            tags: vec!["common".into()],
        });
        b.singles.push(BuilderSingleEntry {
            syllable: "hao".into(),
            text: "好".into(),
            weight: 900,
            entry_flags: 0,
            tags: vec![],
        });
        b.phrases_2_4.push(BuilderPhraseEntry {
            syllables: vec!["ni".into(), "hao".into()],
            text: "你好".into(),
            weight: 5000,
            entry_flags: 0,
            tags: vec!["common".into()],
        });
        b.long_phrases.push(BuilderPhraseEntry {
            syllables: vec!["ni".into(), "hao".into(), "ni".into(), "hao".into(), "ni".into()],
            text: "你好你好你".into(),
            weight: 100,
            entry_flags: 0,
            tags: vec![],
        });
        b.s2t_map.push(("你好".into(), "你好".into()));
        b.emoji_map.push(("你好".into(), "👋".into()));
        b.tombstones.push(BuilderTombstoneEntry {
            text: "坏词".into(),
            syllables: Some(vec!["huai".into(), "ci".into()]),
        });
        b.extra_legal.push(("ni".into(), "你".into()));
        b.build_bytes().unwrap()
    }

    fn resign_meta_crc(buf: &mut [u8]) {
        if buf.len() < OLEX_V2_HEADER_SIZE {
            return;
        }
        let sec_cnt = r_u32(buf, 16) as usize;
        let dir_end = OLEX_V2_HEADER_SIZE.saturating_add(sec_cnt.saturating_mul(OLEX_V2_DIR_ENTRY_SIZE));
        if dir_end > buf.len() {
            return;
        }
        let crc = crc32c_slices(&[
            &buf[0..28],
            &buf[32..OLEX_V2_HEADER_SIZE],
            &buf[OLEX_V2_HEADER_SIZE..dir_end],
        ]);
        buf[28..32].copy_from_slice(&crc.to_le_bytes());
    }

    #[test]
    fn olex_v2_adversarial_truncation_bitflips_and_forged_crc_never_panic() {
        let valid = build_sample_olex_bytes();
        let dir = std::env::temp_dir().join(format!("otoha-olex-fuzz-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fuzz.olex");

        // 1. 合法文件在 Resident 与 Paged 两种模式下均应通过全量校验
        std::fs::write(&path, &valid).unwrap();
        let sha = format!("{:x}", Sha256::digest(&valid));
        let r_res = OlexV2::open(&path, OlpLoadMode::Resident, Some(&sha), true).unwrap();
        let r_pg = OlexV2::open(&path, OlpLoadMode::Paged, Some(&sha), true).unwrap();
        assert_eq!(r_res.present_sections(), r_pg.present_sections());
        assert_eq!(r_res.lookup_emoji("你好").unwrap().as_deref(), Some("👋"));
        assert_eq!(r_pg.lookup_emoji("你好").unwrap().as_deref(), Some("👋"));

        // 2. 前缀截断必须全部干净返回 Err
        for cut in [0usize, 1, 4, 16, 64, 255, 256, 257, 300, valid.len() / 2, valid.len() - 1] {
            std::fs::write(&path, &valid[..cut]).unwrap();
            assert!(OlexV2::open(&path, OlpLoadMode::Resident, None, false).is_err(), "cut={cut}");
            assert!(OlexV2::open(&path, OlpLoadMode::Paged, None, true).is_err(), "cut={cut}");
        }

        // 3. 头部与段目录任意单字节位翻转均被 CRC32C 或字段门禁拒收；正文翻转被 body_sha256 拒收
        let sec_cnt = r_u32(&valid, 16) as usize;
        let dir_end = OLEX_V2_HEADER_SIZE + sec_cnt * OLEX_V2_DIR_ENTRY_SIZE;
        let mut rng: u64 = 0x9E37_79B9_7F4A_7C15;
        let next_u64 = |s: &mut u64| -> u64 {
            *s ^= *s << 13;
            *s ^= *s >> 7;
            *s ^= *s << 17;
            *s
        };
        for step in 0..120usize {
            let mut mutated = valid.clone();
            let pos = if step < 60 {
                (next_u64(&mut rng) as usize) % dir_end
            } else {
                dir_end + ((next_u64(&mut rng) as usize) % (valid.len() - dir_end))
            };
            mutated[pos] ^= 1u8 << (step % 8);
            std::fs::write(&path, &mutated).unwrap();
            if pos < dir_end {
                assert!(
                    OlexV2::open(&path, OlpLoadMode::Resident, None, false).is_err(),
                    "header/dir bitflip at {pos} should fail CRC/validation"
                );
            } else {
                assert!(
                    OlexV2::open(&path, OlpLoadMode::Paged, None, true).is_err(),
                    "body bitflip at {pos} should fail body_sha256"
                );
                // 即使跳过 body_sha256，打开与查询也不得 panic
                if let Ok(lex) = OlexV2::open(&path, OlpLoadMode::Resident, None, false) {
                    let _ = lex.query_single_chars(1, 10);
                    let _ = lex.lookup_emoji("你好");
                    let _ = lex.read_extra_legal();
                }
            }
        }

        // 4. 伪造合法 meta_crc32c 的畸形目录攻击（段溢出 item_count、未对齐偏移、区间重叠、重复段号）
        let mut forged_overflow = valid.clone();
        // 将首个段目录条目的 item_count 改为 u64::MAX 并重签 CRC32C
        forged_overflow[OLEX_V2_HEADER_SIZE + 24..OLEX_V2_HEADER_SIZE + 32]
            .copy_from_slice(&u64::MAX.to_le_bytes());
        resign_meta_crc(&mut forged_overflow);
        std::fs::write(&path, &forged_overflow).unwrap();
        assert!(OlexV2::open(&path, OlpLoadMode::Resident, None, false).is_err());

        let mut forged_unaligned = valid.clone();
        let orig_off = r_u64(&forged_unaligned, OLEX_V2_HEADER_SIZE + 8);
        forged_unaligned[OLEX_V2_HEADER_SIZE + 8..OLEX_V2_HEADER_SIZE + 16]
            .copy_from_slice(&(orig_off + 1).to_le_bytes());
        resign_meta_crc(&mut forged_unaligned);
        std::fs::write(&path, &forged_unaligned).unwrap();
        assert!(OlexV2::open(&path, OlpLoadMode::Resident, None, false).is_err());

        let mut forged_dup_kind = valid.clone();
        let kind0 = r_u32(&forged_dup_kind, OLEX_V2_HEADER_SIZE);
        forged_dup_kind[OLEX_V2_HEADER_SIZE + 32..OLEX_V2_HEADER_SIZE + 36]
            .copy_from_slice(&kind0.to_le_bytes());
        resign_meta_crc(&mut forged_dup_kind);
        std::fs::write(&path, &forged_dup_kind).unwrap();
        assert!(OlexV2::open(&path, OlpLoadMode::Resident, None, false).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
