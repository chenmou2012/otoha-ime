---
title: "OLP v1.0 独立词库包规范"
description: "Otoha 独立词库包规范（OLP v1.0）：领域专词、方言与专业词表的分层挂载、校验与热更新格式。"
---

<!-- 自动同步自仓库 docs/LEXICON_STANDARD_V1.md，请修改源文件后运行 pnpm sync -->
# Otoha Lexicon Package Standard v1.0（OLP v1.0）与 OLEX v2 词库规范

> 本文与仓库 [`docs/LEXICON_STANDARD_V1.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/LEXICON_STANDARD_V1.md) 单源同步。配套 JSON Schema 见 [`schema/otoha-lexicon-manifest-v1.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-lexicon-manifest-v1.schema.json)。


- **文档编号**：`OLP-SPEC-1.0`
- **文档状态**：正式规范（Final）
- **规范标识**：`olp/1.0`（配套二进制格式 `OLEX v2`）
- **适用对象**：第三方/官方词库编译器（生产者，Producer）与 Otoha 推理运行时及兼容引擎（消费者，Consumer）
- **设计目标**：将经典词库从模型包（OMP v2.0）中物理拆离，提供**面向按页随机读取（Paged Random-Access）的紧凑二进制格式 `OLEX v2`**，支持**小词库零抖动常驻 + 大词库 `pread` 分页低内存加载**、**5–32 字长词与专有名词**、**多层词库栈叠加与跨包权重归一化**、**结构化词条标签（供 ORP 规则脚本读取）**以及**独立的开源/专有许可证边界**。任何未阅读 `otoha-runtime` 源码的外部实现者，均应仅凭本规范构建或解析 100% 合规的 OLP v1.0 词库包。

---

## 1. 术语与职责边界

### 1.1 RFC 2119 / RFC 8174 关键词
本文档中的 **必须（MUST）**、**严禁（MUST NOT）**、**必需（REQUIRED）**、**应当（SHOULD）**、**不应当（SHOULD NOT）**、**推荐（RECOMMENDED）**、**可以（MAY）** 与 **可选（OPTIONAL）** 均按 RFC 2119 与 RFC 8174 解释。

### 1.2 与 OMP v2.0、ORP v1.0 的职责划分
- **OMP v2.0** 负责神经网络权重与受限字表；
- **OLP v1.0（本规范）** 负责静态与分级词库数据（单字、短语、长词、简码倒排、简繁映射、Emoji 映射、增补合法读音、跨包屏蔽墓碑）及词条静态元属性（标志位与领域标签）；
- **ORP v1.0（独立规范）** 负责动态可编程规则与脚本逻辑（如上下文条件加权、句尾词性偏好等）。OLP v1.0 **严禁** 内嵌任何可执行代码或图灵完备脚本。

---

## 2. 分发归档格式（`.olp`）与本地存储布局

### 2.1 分发归档（`.olp`）与解包安装约定
- 扩展名 **必须** 为 `.olp`，其二进制容器 **必须** 为标准 **POSIX `ustar` / PAX `tar` 归档外层叠加 Zstandard（`zstd`）单帧压缩**（文件头魔数为 `28 B5 2F FD`），与 OMP v2.0 保持同一归档工具链。
- **安装期解包原则**：`.olp` 仅用于网络分发与离线备份；消费者安装 `.olp` 时 **必须** 将其解压展开至本地只读目录（使 `lexicon.olex` 以未压缩扁平文件落盘），以便运行时直接常驻读入或按页随机读取（`pread` / `read_at`）。消费者 **严禁** 在每次按键查询时对压缩归档执行流式解压。

### 2.2 包内文件清单

归档顶层（或单一顶层目录，解压后逻辑根目录）**必须** 满足以下结构：

| 相对路径 | 必需性 | 说明 |
| :--- | :---: | :--- |
| `COMPLETE` | **必需** | 安装完整性提交标记文件（纯 UTF-8 文本，仅在全部校验通过后最后落盘） |
| `manifest.json` | **必需** | UTF-8 编码的词库元数据、角色声明、权重归一化契约与文件校验清单 |
| `lexicon.olex` | **必需** | `OLEX v2`（或兼容 `OLEX v1`）未压缩扁平二进制词库文件（路径由 `manifest.storage.file` 声明，默认 `lexicon.olex`） |
| `LICENSE` / `NOTICE` | **推荐** | 词库数据许可证原文与上游数据源致谢 |
| `README.md` | **可选** | 词库收录范围、适用人群与版本变更说明 |

### 2.3 安全与体积上限约束
消费者解包 `.olp` 时 **必须** 强制执行以下安全检查，任一失败即中止安装并清理临时目录：
1. **路径穿越防护**：拒绝绝对路径、含 `..` 段、含 NUL 字节或 Windows 盘符前缀的条目；
2. **文件类型限制**：仅允许普通文件与目录，**严禁** 符号链接、硬链接、FIFO 或设备文件；
3. **重名覆盖防护**：同一规范化相对路径在归档内 **严禁** 重复出现；
4. **体积上限（支持专业大词库）**：
   - 单个解压后文件 **严禁** 超过 `2048 MiB`（`2,147,483,648` 字节）；
   - 归档解压总大小 **严禁** 超过 `2560 MiB`（`2,684,354,560` 字节）；
   - `manifest.json` **严禁** 超过 `4 MiB`；
5. **标识符格式**：`manifest.lexicon_id` **必须** 匹配 `^[a-z0-9][a-z0-9._-]{1,63}$`；
6. **原子替换**：解压与全量校验 **必须** 在同分区临时目录完成，全部通过后通过原子目录切换或新版本号目录挂载生效（见 §5.2 不可变落盘约定）。

---

## 3. `COMPLETE` 与 `manifest.json` 规范

### 3.1 `COMPLETE` 文件格式
与 OMP v2.0 保持一致，为按行分隔的 UTF-8 `key=value` 文本（LF 换行）：

```text
spec=olp/1.0
manifest_sha256=<64位小写十六进制SHA-256>
```

消费者在运行时加载已安装目录时，**必须** 验证 `COMPLETE` 中 `spec=olp/1.0` 且 `manifest_sha256` 与目录内 `manifest.json` 实际字节的 SHA-256 一致。

### 3.2 `manifest.json` 顶层结构

```json
{
  "spec_version": "olp/1.0",
  "lexicon_id": "otoha-acg-zh-202612",
  "version": "1.2.0",
  "role": "domain",
  "required_capabilities": [
    "olex_v2",
    "long_phrases",
    "entry_tags",
    "phrase_block_index"
  ],
  "compatibility": {
    "min_runtime_version": "0.5.0",
    "syllable_normalization": "otoha_pinyin_v1"
  },
  "storage": {
    "file": "lexicon.olex",
    "olex_version": 2,
    "size_bytes": 48234496,
    "sha256": "<64位小写hex>",
    "page_align": 4096,
    "recommended_load_mode": "paged",
    "present_sections": [1, 4, 7, 8, 9, 10, 11, 12]
  },
  "weight_scale": {
    "norm_mode": "log_prob",
    "default_priority": 200,
    "log_bias": 0.35,
    "max_boost": 2.0,
    "domain_tags": ["acg", "zh-cn"]
  },
  "policy": null,
  "metadata": {
    "name": "Otoha ACG 扩展词库",
    "description": "涵盖常见动画、轻小说、游戏专有名词与网络用语",
    "author": "Community Maintainers",
    "homepage": "https://example.org/otoha-acg",
    "license": "CC-BY-SA-4.0",
    "created_at": "2026-12-12T00:00:00Z",
    "sources": [
      { "name": "萌娘百科词条索引", "license": "CC-BY-NC-SA-3.0" }
    ]
  }
}
```

### 3.3 词库角色（`role`）定义

| `role` 取值 | 定位与典型场景 | 必需包含的 OLEX 段 |
| :--- | :--- | :--- |
| `"base"` | 基础通用词库（替代原模型包内嵌词库），提供完整音节表、单字频次与基础 2–4 字词 | `1`（音节）、`2`（单字索引）、`3`（单字）、`4`（2–4 字词）、`7`（字符串池）；推荐含 `5`、`6`、`8`、`9` |
| `"domain"` | 垂直领域扩展词库（医学、编程、二次元、地名、金融等），可不含单字表 | `1`（音节）、`7`（字符串池），以及 `4`（2–4 字词）与 `10+11`（5–32 字长词）至少其一 |
| `"patch"` | 轻量热词增量与纠错屏蔽补丁包 | `7`（字符串池），以及 `4`、`10+11`、`13`（墓碑）、`14`（合法字增补）至少其一 |
| `"mapping"` | 纯映射资源包（仅提供简繁转换或 Emoji/颜文字触发映射） | `7`（字符串池），以及 `5`（简繁）或 `6`（Emoji）至少其一 |

### 3.4 能力声明（`required_capabilities`）
消费者 **必须** 对 `required_capabilities` 执行严格拒收：遇到任何不认识的能力字符串时 **必须** 拒绝加载并报错。OLP v1.0 标准能力集合如下：

| 能力名 | 含义 |
| :--- | :--- |
| `olex_v1` | 使用向后兼容的 `OLEX v1` 文件格式 |
| `olex_v2` | 使用支持分页随机读取与扩展段的 `OLEX v2` 文件格式 |
| `abbr_index` | 含段 `8`（2–4 字声母简码倒排索引） |
| `phrase_block_index` | 含段 `9`（2–4 字词组 256 条稀疏页目录） |
| `long_phrases` | 含段 `10` 与 `11`（5–32 字长词与专有名词表） |
| `entry_tags` | 含段 `12`（32 位领域/属性标签词表，可向 ORP 暴露） |
| `tombstones` | 含段 `13`（跨低优先级词库的词条屏蔽墓碑） |
| `extra_legal` | 含段 `14`（向神经解码合法字掩码增补音节-汉字映射） |
| `s2t_map` | 含段 `5`（简繁转换映射表） |
| `emoji_map` | 含段 `6`（中文词条到 Emoji/颜文字触发映射表） |

### 3.5 `compatibility`、`storage`、`weight_scale` 与 `policy` 字段约束
- `compatibility.syllable_normalization` **必须** 为 `"otoha_pinyin_v1"`（规则同 OMP v2.0 §3.5.2：小写 ASCII、`ü`/`u:` 写为 `v`、`nue`/`lue` 归一为 `nve`/`lve`、`j`/`q`/`x`/`y` 后 `ü` 写为 `u`）。
- `storage.recommended_load_mode`：提示消费者优先使用 `"resident"`（全量读入常驻内存，默认推荐用于 `< 32 MiB` 的基础词库与补丁包）或 `"paged"`（按需 `pread`/`read_at` 分页读取 + 进程内定容块缓存，默认推荐用于 `>= 32 MiB` 的大型领域词库）。消费者 **可以** 根据平台能力、内存预算或用户配置覆盖该提示，但必须遵守 §5 的安全语义。
- `weight_scale`：
  - `norm_mode` **必须** 为 `"log_prob"` 或 `"relative_boost"`（计算语义见 §6.3）；
  - `default_priority` 为整数（推荐范围 `0..=1000`；推荐基线：`base = 100`、`domain = 200`、`patch = 300`、`mapping = 150`）；
  - `log_bias` 为有限浮点数，表示该词库在融合时的默认对数先验偏移；
  - `max_boost` 为非负有限浮点数，限制 `"relative_boost"` 模式下的最大正向增益（消费者 **必须** 对非信任第三方包施加硬上限裁剪，推荐上限 `4.0`，防止恶意词库劫持全盘候选排序）。
- `policy`：仅当 `role == "base"` 时有效，沿用 OMP v1.0 的 4 项布尔/整数策略（`single_syllable_classic_first`、`enable_abbr_lattice`、`enable_partial_tail`、`max_classic_prefix_words`）；非 `base` 包应设为 `null`。

---

## 4. `OLEX v2` 二进制格式规范（面向按页随机读取）

`OLEX v2` 中所有多字节整数 **必须** 采用 **小端序（Little-Endian）**，无隐式结构体填充，所有固定记录尺寸均为 4 或 8 字节倍数，兼顾全量常驻内存切片读取、按 4 KiB 页定位的 `pread` 随机读取以及可选的 `mmap` 映射。

### 4.1 固定文件头（256 字节，偏移 `0..256`）

| 偏移 | 类型 | 字段名 | 语义与约束 |
| :--- | :--- | :--- | :--- |
| `0..4` | `[u8; 4]` | `magic` | **必须** 为 ASCII `b"OLEX"`（`4F 4C 45 58`） |
| `4..8` | `u32` | `version` | **必须** 为 `2`（兼容读取 v1 时为 `1`） |
| `8..12` | `u32` | `flags` | 位掩码：`bit 0` 含简繁段、`bit 1` 含 Emoji 段、`bit 2` 含声母倒排段、`bit 3` 含稀疏页目录、`bit 4` 含长词段、`bit 5` 含标签表、`bit 6` 含墓碑段、`bit 7` 含合法字增补段；其余位保留置 `0` |
| `12..16` | `u32` | `syllable_count` | 本包 1-based 音节总数 `S`（`0` 为哨兵，上限 `32700`；纯 `mapping` 或仅含通配墓碑的包可为 `0`） |
| `16..20` | `u32` | `section_count` | 段目录条目数（上限 `64`） |
| `20..24` | `u32` | `header_size` | 固定为 `256`（便于未来向后扩展头部） |
| `24..28` | `u32` | `page_align` | 大段推荐页对齐字节数（**必须** 为 2 的幂且 `>= 8`，默认 `4096`） |
| `28..32` | `u32` | `meta_crc32c` | 覆盖 `0..28` + `32..256` + 完整段目录区的标准 CRC32C（Castagnoli，多项式 `0x1EDC6F41`），供分页冷启动快速自检 |
| `32..64` | `[u8; 32]` | `body_sha256` | 对偏移 `256..EOF` 全部字节计算的 SHA-256 摘要（安装期与诊断命令强制全量校验；大词库分页冷启动可跳过全文件扫描） |
| `64..72` | `u64` | `sum_single_weight` | 预计算的单字表总权重（无单字表时为 `0`），避免冷启动全表扫描 |
| `72..80` | `u64` | `sum_phrase_weight` | 预计算的 2–4 字词组表总权重 |
| `80..88` | `u64` | `sum_long_phrase_weight` | 预计算的 5–32 字长词表总权重 |
| `88..90` | `u16` | `max_phrase_len` | 本包内最长词条音节数（无词组为 `0`，上限 `32`） |
| `90..92` | `u16` | `max_s2t_chars` | `SEC_S2T_MAP` 最长匹配源词字符数（无简繁段为 `0`，默认 `4`） |
| `92..96` | `u32` | `tag_count` | `SEC_TAG_VOCAB` 实际标签数（`<= 32`） |
| `96..256` | `[u8; 160]` | `reserved` | 保留区，生产者 **必须** 全部填 `0` |

### 4.2 段目录（Section Directory，紧接文件头，偏移 `256..`）

共 `section_count` 项，每项固定 **32 字节**：

| 相对偏移 | 类型 | 字段名 | 语义 |
| :--- | :--- | :--- | :--- |
| `0..4` | `u32` | `kind` | 段类型编号（见 §4.4，同一编号在目录内 **严禁** 重复） |
| `4..8` | `u32` | `sec_flags` | `bit 0 = 按 page_align 对齐`；其余位保留置 `0` |
| `8..16` | `u64` | `offset` | 段起始字节偏移（相对文件头 `0`；**必须** 满足 `offset >= 256 + section_count * 32` 且 8 字节对齐） |
| `16..24` | `u64` | `byte_len` | 段字节长度（`offset + byte_len <= file_len`，不同段区间 **严禁** 重叠） |
| `24..32` | `u64` | `item_count` | 段内逻辑记录数（对于 `SEC_STRING_POOL` 填字节数或有效字符串数，消费者以 `byte_len` 判界） |

**页对齐建议**：生产者 **应当** 将 `SEC_PHRASES_2_4`、`SEC_PHRASE_ABBR_INDEX`、`SEC_PHRASE_BLOCK_INDEX`、`SEC_LONG_PHRASES`、`SEC_STRING_POOL` 的 `offset` 按 `page_align`（`4096` 字节）对齐，间隔以 `0x00` 填充，确保高频索引段与冷数据段不共享同一物理页。

### 4.3 通用哈希、打包键与标志位定义

#### 4.3.1 标准 64 位确定性哈希（FNV-1a 64-bit）
为确保任意语言无需引入外部哈希库即可零差异复现，本规范的长词键与墓碑键统一使用标准 **FNV-1a 64-bit**：
- 初始值：`offset_basis = 0xcbf29ce484222325`
- 质数：`prime = 0x00000100000001b3`
- 迭代：对输入字节序列中每字节 `b`，执行 `h = (h ^ (b as u64)).wrapping_mul(prime)`。
- **拼音序列规范化哈希 `pinyin_hash64(syllables)`**：将规范化后的 `otoha_pinyin_v1` 音节列表用单个 ASCII 空格 `0x20` 拼接（例如 `b"guan yu wo zhuan sheng"`）并计算 FNV-1a 64-bit；若结果恰好为 `0`，**必须** 改写为 `1`（确保 `0` 严格保留给墓碑通配符 `"*"`）。由于基于字符串而非局部 `syl_id` 计算，该哈希天然具备**跨包一致性**。
- **文本哈希 `text_hash64(text)`**：直接对 UTF-8 字节串计算 FNV-1a 64-bit。

#### 4.3.2 2–4 字定长词组键与声母倒排键（完全沿用 OLEX v1）
- **2–4 字词组键 `pack_phrase_key(s[0..n])`（`u64`，`2 <= n <= 4`）**：
  `((n as u64) << 60) | ((s[0] as u64) << 45) | ((s[1] as u64) << 30) | ((s[2] as u64) << 15) | (s[3] as u64)`（不足位补 `0`；每个 1-based 音节 ID 占 15 bit，上限 `32700`）。
- **2–4 字声母倒排键 `pack_abbr_key(first_letters[0..n])`（`u32`，`2 <= n <= 4`）**：
  将每个音节首小写 ASCII 字母映射为 `c = (b - b'a' + 1) ∈ 1..=26`（5 bit），打包为 `((n as u32) << 20) | (c[0] << 15) | (c[1] << 10) | (c[2] << 5) | c[3]`。

#### 4.3.3 词条静态标志位 `entry_flags: u16`

| 位号 | 常量名 | 语义 |
| :--- | :--- | :--- |
| `bit 0` | `PROPER_NOUN` | 专有名词（人名、地名、作品名、品牌名） |
| `bit 1` | `CASE_SENSITIVE_LATIN` | 含大小写敏感拉丁字符或符号（如 `iPhone`、`VSCode`、`C++`） |
| `bit 2` | `NO_S2T` | 繁体输出模式下禁止对该词执行自动简繁转换（如特定专名、假名、颜文字） |
| `bit 3` | `SYMBOL_OR_KAOMOJI` | 特殊符号、颜文字或 Emoji 词条 |
| `bit 4` | `PIN_TOP_HINT` | 补丁/领域包建议优先展示（是否置顶受融合规则与 ORP 约束） |
| `bit 5..15` | `RESERVED` | 保留，生产者 **必须** 置 `0` |

### 4.4 各数据段二进制布局（段编号 `1..14`）

#### 段 `1`：`SEC_SYLLABLE_STRINGS`（音节字符串表）
- 共 `syllable_count + 1` 项，每项 **8 字节**：`str_off: u32`, `str_len: u32`（指向段 `7` 字符串池）。
- 索引 `0` 为哨兵占位（`str_off = 0, str_len = 0`）。
- **强制排序约束（v2 新增）**：索引 `1..=syllable_count` 对应的 `otoha_pinyin_v1` 字符串 **必须** 按 UTF-8 / ASCII 字节序严格递增排列且互不重复。消费者既可在零内存占用下直接二分该段，也可在启动时缓存为轻量的 `global_syl_id -> pack_syl_id` 查表数组。

#### 段 `2`：`SEC_SINGLE_CHAR_INDEX`（单字索引表）
- 共 `syllable_count + 1` 项，每项 **8 字节**：`start_idx: u32`, `count: u32`（指向段 `3` 的连续区间 `[start_idx, start_idx + count)`，索引 `0` 置零）。
- 所有 `[start_idx, start_idx + count)` **必须** 落在段 `3` 有效条目范围内。

#### 段 `3`：`SEC_SINGLE_CHARS`（单字频次表）
- 每项 **16 字节**（8 字节对齐）：
  - `0..4`: `str_off: u32`
  - `4..6`: `str_len: u16`
  - `6..8`: `entry_flags: u16`
  - `8..12`: `weight: u32`
  - `12..16`: `tag_mask: u32`
- 每个音节切片内 **必须** 按 `(weight DESC, str_off ASC)` 预排序，实现 `O(1)` 取 Top-K 单字。

#### 段 `4`：`SEC_PHRASES_2_4`（2–4 字定长词组表）
- 每项 **24 字节**（8 字节对齐）：
  - `0..8`: `key: u64`（`pack_phrase_key`）
  - `8..12`: `str_off: u32`
  - `12..14`: `str_len: u16`
  - `14..16`: `entry_flags: u16`
  - `16..20`: `weight: u32`
  - `20..24`: `tag_mask: u32`
- 全段 **必须** 严格按 `(key ASC, weight DESC, str_off ASC)` 排序。

#### 段 `5`：`SEC_S2T_MAP` 与 段 `6`：`SEC_EMOJI_MAP`（有序键值映射表）
- 每项 **12 字节**（沿用 OLEX v1）：
  - `0..4`: `key_off: u32`
  - `4..8`: `val_off: u32`
  - `8..10`: `key_len: u16`
  - `10..12`: `val_len: u16`
- 全段 **必须** 按 `key` 的 UTF-8 字节字典序严格递增排列且键唯一。
- `SEC_EMOJI_MAP` 的多个 Emoji 候选以单个 ASCII 空格分隔。

#### 段 `7`：`SEC_STRING_POOL`（局部性聚合的去重 UTF-8 字符串池）
- 连续存储的合法 UTF-8 字节流（无 NUL 终止符，单包总字节数 **必须** `< 2^32`）。
- **页局部性排布推荐**：生产者对相同字符串去重时，**应当** 按段 `3`（单字）→ 段 `4`（已按拼音聚合排序的 2–4 字词组）→ 段 `10`（长词）的顺序依次首次追加字符串，使同一音节键下的多个同音候选词文本物理紧邻在同一 `4 KiB` 页内，避免分页查询时一次取出多个候选触发多次离散页读取。

#### 段 `8`：`SEC_PHRASE_ABBR_INDEX`（2–4 字声母简码倒排索引）
- 每项 **8 字节**（沿用 OLEX v1）：`abbr_key: u32`（`pack_abbr_key`）、`phrase_idx: u32`（段 `4` 下标，**必须** `< sec_4.item_count`）。
- 全段 **必须** 按 `(abbr_key ASC, phrase[phrase_idx].weight DESC, phrase_idx ASC)` 排序，使查询时只需扫描桶内前若干高频词条（如 `<= 512` 条）即可截断。

#### 段 `9`：`SEC_PHRASE_BLOCK_INDEX`（2–4 字词组稀疏页目录，大词库强烈推荐）
- 面向大词库按页随机读取设计，固定步长 `BLOCK_STRIDE = 256` 条记录（对应段 `4` 中 `6,144` 字节 = `1.5` 个 4 KiB 页）。
- 仅当段 `4` 非空时存在，条目数 `M = ceil(sec_4.item_count / 256)`，每项 **8 字节**：`first_key: u64 = phrase[b * 256].key`。
- **规范 `lower_bound(target)` 算法**（处理跨块重复键精确无误）：
  1. 在常驻内存的极小段 `9`（百万词条仅约 `31 KiB`）中二分找到满足 `first_key[b] < target` 的最大块号 `b`（若均 `>= target` 则取 `b = 0`）；
  2. 仅读取段 `4` 的单一块区间 `[b * 256, min((b + 1) * 256, N))` 并在块内执行二分查找，返回首个 `key >= target` 的下标；
  3. 从该下标起顺序扫描匹配 `target` 的连续词条。
  - 该算法将百万级分页大词库的单次词组定位压低至 `1–2` 次 `4 KiB` 页读取。

#### 段 `10`：`SEC_LONG_PHRASES`（5–32 字长词与专有名词表）与 段 `11`：`SEC_LONG_SYL_POOL`（长词音节池）
- **段 `11`（`SEC_LONG_SYL_POOL`）**：紧凑排列的 `u16` 小端数组，顺序存放全部长词的本包 1-based 音节 ID 序列（长度验证：`byte_len >= item_count * 2`）。
- **段 `10`（`SEC_LONG_PHRASES`）**：每项 **32 字节**（8 字节对齐）：
  - `0..8`: `syl_hash: u64`（`pinyin_hash64`，见 §4.3.1）
  - `8..12`: `syl_off: u32`（段 `11` 中的 `u16` 起始元素下标，**必须** 满足 `syl_off + syl_len <= sec_11.item_count`）
  - `12..16`: `str_off: u32`（段 `7` 字节偏移）
  - `16..18`: `str_len: u16`
  - `18..20`: `entry_flags: u16`
  - `20..24`: `weight: u32`
  - `24..28`: `tag_mask: u32`
  - `28..29`: `syl_len: u8`（**必须** 满足 `5 <= syl_len <= 32`）
  - `29..32`: `reserved: [u8; 3]`（补 `0`）
- 全段 **必须** 按 `(syl_hash ASC, weight DESC, str_off ASC)` 排序。
- **防哈希碰撞精确查询要求**：消费者按 `syl_hash` 二分定位全部同哈希记录后，**必须** 比对 `syl_len` 及段 `11` 区间 `[syl_off .. syl_off + syl_len]` 中的逐音节 ID（转换为本包 ID 或字符串），确认逐项相等后方可视为命中。

#### 段 `12`：`SEC_TAG_VOCAB`（词条标签词表，最多 32 项）
- 每项 **8 字节**：`str_off: u32`, `str_len: u32`（指向段 `7` 的小写 ASCII 标签名，匹配 `^[a-z0-9][a-z0-9_-]{0,31}$`，如 `"acg"`、`"medical"`、`"kaomoji"`）。
- 第 `k` 项（`0 <= k < 32`）对应词条 `tag_mask` 中的 `1u32 << k`。消费者加载词库栈时将各包局部 `tag_mask` 映射为统一的运行时标签视图，供 ORP v1.0 脚本在候选打分阶段无歧义读取。

#### 段 `13`：`SEC_TOMBSTONES`（跨包屏蔽墓碑段）
- 每项 **24 字节**（8 字节对齐）：
  - `0..8`: `text_hash: u64`（`text_hash64(text)`，主排序键）
  - `8..16`: `syl_hash: u64`（`0` 表示匹配任意读音 `"*"`；非 `0` 表示 `pinyin_hash64(syllables)`）
  - `16..20`: `str_off: u32`（段 `7` 中被屏蔽词条精确文本偏移）
  - `20..22`: `str_len: u16`
  - `22..23`: `match_mode: u8`（`0 = 仅按文本全局屏蔽`（此时 `syl_hash` 必须为 `0`），`1 = 按精确读音+文本屏蔽`（此时 `syl_hash` 必须非 `0`））
  - `23..24`: `reserved: u8`（补 `0`）
- 全段 **必须** 按 `(text_hash ASC, syl_hash ASC, str_off ASC)` 排序。消费者检查命中时，除匹配 `text_hash` 与 `syl_hash` 外，**必须** 验证段 `7` 中 UTF-8 文本完全相等以防哈希碰撞误杀。

#### 段 `14`：`SEC_EXTRA_LEGAL`（合法读音增补段）
- 每项 **12 字节**：
  - `0..2`: `syl_id: u16`（本包 1-based 音节 ID）
  - `2..4`: `reserved: u16`（补 `0`）
  - `4..8`: `str_off: u32`（指向段 `7` 的单个合法汉字 UTF-8 切片）
  - `8..12`: `str_len: u32`
- 消费者加载模型时按该音节的 `otoha_pinyin_v1` 字符串定位模型音节 ID，若对应汉字已在模型 `manifest.tokens` 中，则并入解码器 `legal` 掩码（忽略不在模型词表中的字）。

---

## 5. 文件加载模式、内存安全与冷启动契约

`OLEX v2` 格式本身与具体加载机制解耦。消费者 **应当** 根据词库体积采用分级安全加载策略，在零崩溃风险与低内存占用之间取得平衡：

### 5.1 推荐加载模式（`resident` + `paged`）与可选 `mmap` 约束
1. **常驻内存模式（`resident`，推荐用于小/中型词库）**：
   - 适用于基础词库与轻量补丁包（推荐默认阈值 `< 32 MiB`）：一次性完整读入进程堆内存（如 `fs::read`）。
   - 特点：零 `unsafe`、零运行时磁盘缺页尾延迟抖动，且底层文件即便被外部意外修改也不会影响运行稳定性。
2. **分页随机读取模式（`paged`，推荐用于大型领域词库）**：
   - 适用于大型词库（推荐默认阈值 `>= 32 MiB`）：启动时仅将轻量热区（文件头、段目录、段 `1` 音节表、段 `9` 稀疏页目录、段 `12` 标签表、可选单字索引）读入内存；主体词组段、长词段与字符串池通过标准定偏移读接口（Unix `pread` / Rust `FileExt::read_at`、Windows `seek_read`）按 `4 KiB` 页按需读取，并配合进程内定容块级 LRU 缓存（例如每大包上限 `4–8 MiB`）。
   - 特点：100% 安全 I/O、内存上限严格可控、同样复用操作系统 Page Cache；遇到文件被截断、权限变更或外置磁盘断连时仅返回普通 I/O 错误，消费者 **必须** 优雅降级跳过该包而非崩溃。
3. **内存映射模式（`mmap`，可选，不推荐）**：
   - 消费者 **可以（MAY）** 提供只读 `mmap` 作为可选实现，但本规范 **不推荐（NOT RECOMMENDED）** 将其作为桌面输入法常驻守护进程的默认加载方式。
   - 若消费者选择实现 `mmap`，**必须** 自行承担防 `SIGBUS` / `STATUS_IN_PAGE_ERROR` 与并发外部修改防护责任（包括仅映射本地受控不可变文件、热更新绝不原地覆写、对主体段设置 `MADV_RANDOM` 并禁止直接用未校验偏移构造 `unsafe` 引用）。

### 5.2 只读不可变落盘与原子更新约定
无论消费者采用何种加载模式，本地已安装的词库目录均 **必须** 遵循不可变落盘原则：
1. 已解压落盘的 `lexicon.olex` **应当** 设为只读权限（Unix 推荐 `0444`，Windows 分页打开时仅允许共享读）；
2. 更新、替换或卸载词库包时，消费者 **必须** 将新版本写入带唯一版本号或内容哈希的新路径，原子切换活跃句柄后再清理旧目录，**严禁** 原地覆写或截断正在被打开的 `lexicon.olex`。

### 5.3 安装期强校验与冷启动按需分层
- **安装期校验（强一致）**：从 `.olp` 解压安装时，消费者 **必须** 计算 `lexicon.olex` 完整 SHA-256（匹配 `manifest.storage.sha256`）与内嵌 `body_sha256`，并校验全部段偏移、段边界与 `SEC_SINGLE_CHAR_INDEX` / `SEC_PHRASE_ABBR_INDEX` / `SEC_LONG_PHRASES` 索引合法性。
- **冷启动期加载（快速就绪）**：加载本地已安装目录时，消费者 **必须** 验证 `COMPLETE` 与 `manifest.json` 哈希一致、`lexicon.olex` 文件长度等于 `manifest.storage.size_bytes`、文件头与段目录的 `meta_crc32c` 校验通过且所有段边界落在 `file_len` 内；对于 `paged` 模式加载的大型词库，消费者 **不应当（SHOULD NOT）** 在日常冷启动路径上顺序扫描主体词组段或重算全文件 SHA-256。
- **运行时边界安全**：消费者每次解析间接索引或读取字符串池切片时，**必须** 执行防溢出边界检查与 UTF-8 合法性验证，对异常偏移返回错误并安全跳过受损条目。

---

## 6. 多词库栈（Lexicon Stack）叠加与融合语义

消费者 **必须** 支持同时挂载多层 OLP 词库（典型配置为 `1` 个 `base` 包 + `0..N` 个 `domain` / `patch` / `mapping` 包），并遵循以下确定性融合规则：

### 6.1 挂载优先级与确定性排序
- 用户配置可显式指定已启用词库包的顺序与启用状态；未显式排序时，按 `manifest.weight_scale.default_priority` **降序** 排列，同优先级按 `lexicon_id` ASCII 字典序升序打破平局。
- 列表中靠前的包优先级高于靠后的包。任意时刻最多允许 1 个活跃 `base` 包；若用户未挂载任何外部 `base` 包且当前 OMP 模型包自带回退 `lexicon.olex`，则自动将内嵌词库作为最低优先级 `base` 层挂载。

### 6.2 跨包音节桥接（严禁跨包复用整数 ID）
不同 OLP 包的 `syl_id` 编号空间相互独立。消费者加载每个词库包时，**必须** 通过 `otoha_pinyin_v1` 字符串将运行时的全局音节 ID（`0..S_global`）映射为各包局部 `syl_id: u16`（不存在该音节时映射为 `0` 哨兵），单包仅需约 `1 KiB` 固定数组即可实现 `O(1)` 无分配跨包查询。

### 6.3 跨包权重归一化公式
由于不同数据源的原始频次量纲差异可达数个数量级，融合来自不同 OLP 包的词条时 **必须** 先归一化为统一对数先验分值 `score`：

1. **`norm_mode == "log_prob"`（适用于基础词库与带真实语料频次的领域词库）**：
   - 取对应类别总权重 $Z$（单字取 `sum_single_weight`，2–4 字词取 `sum_phrase_weight`，5–32 字长词取 `sum_long_phrase_weight`；若某包仅用相对权重导致 $Z = 0$ 则回退为 `1`）：
     $$\text{score} = \ln(\text{weight} + 1) - \ln(\max(Z, 1)) + \text{log\_bias}_{\text{eff}}$$
   - 其中 $\text{log\_bias}_{\text{eff}}$ 为清单 `log_bias` 与用户对该包自定义偏置之和。
2. **`norm_mode == "relative_boost"`（适用于人工整理的精选词表或热词补丁包）**：
   - 将包内条目权重归一化至 `[0, 1]`（例如 $\text{weight} / \max(\text{max\_weight\_in\_pack}, 1)$ 或 $\ln(\text{weight}+1)/\ln(Z+1)$），映射为受 `max_boost`（经系统上限裁剪）约束的相对得分，避免第三方补丁包以极端大整数压死所有常规候选。

### 6.4 跨包合并、去重与墓碑屏蔽语义
对同一组查询音节（含全拼、简码倒排或长词精确匹配），按优先级从高到低依次查询各活跃包：
1. **墓碑生效范围**：高优先级包（索引 `i`）的 `SEC_TOMBSTONES` **必须** 屏蔽全部低优先级包（索引 `j > i`）中匹配的词条，但 **严禁** 屏蔽：
   - 用户个人自定义短语（`user_phrases`）；
   - 比该墓碑包优先级更高的包（索引 `k < i`）显式提供的词条。
2. **重复词条去重**：当多个未被屏蔽的包返回相同 `(pinyin, text)` 时，保留最高归一化 `score`（若任一高优包带 `PIN_TOP_HINT` 则按策略优先），并将各包的 `entry_flags` 按位或合并、将各包的 `tag_mask` 合并为统一运行时标签集，一并传递至 ORP 规则层。
3. **长词注入语义**：当输入音节数 `L >= 5` 时，消费者 **应当** 在经典前缀/整句候选阶段查询活跃包的 `SEC_LONG_PHRASES`（支持整串 `L` 音节精确匹配及最长前缀匹配），与神经网络整句结果按融合排序呈现。
4. **简繁与 Emoji 映射叠加**：多个包提供 `SEC_S2T_MAP` 或 `SEC_EMOJI_MAP` 时，按词库栈优先级从高到低查询，首个命中即返回（若词条带 `NO_S2T` 标志，繁体输出模式下跳过简繁转换）。
5. **基准候选层级（进入 ORP 规则层之前）**：
   `用户自定义短语` > `高优 patch/domain 置顶提示` > `神经网络整句与前缀词` > `多层 OLP 词库栈融合结果`。

---

## 7. 向后兼容、许可证与一致性验收清单

### 7.1 `OLEX v1` 向后兼容要求
- 消费者 **应当** 继续完整支持读取 `OLEX v1`（`version == 1`，64 字节头、24 字节段目录、12 字节单字记录、20 字节 2–4 字词组记录），既可直接加载旧 OMP 模型包内嵌的 `lexicon.olex`，也可加载清单声明 `olex_version: 1` 的过渡期 OLP 包。
- `OLEX v1` 缺少预存 `sum_*` 统计头与 `SEC_PHRASE_BLOCK_INDEX`，消费者加载 `v1` 时按原有常驻内存与单遍汇总路径运行即可。

### 7.2 许可证隔离要求
- OLP v1.0 词库包独立声明 `metadata.license`（合法 SPDX 表达式）与 `metadata.sources`，与神经网络模型包（OMP v2.0）在分发、存储与加载层面完全解耦；
- 消费者在 UI / 命令行词库管理界面 **应当** 向用户展示每个已安装 OLP 包的许可证与来源致谢信息。

### 7.3 生产者发布前一致性验收清单（Conformance Checklist）
任意官方或第三方工具发布 `.olp` 包前，**必须** 验证通过以下 8 项检查：

1. **归档安全检验**：验证 `.olp` 为合法 `tar + zstd`，无路径穿越、符号链接、重复路径或体积超限；
2. **双层哈希检验**：`COMPLETE` → `manifest.json` → `lexicon.olex` 整文件 SHA-256 及 `OLEX v2` 头 `meta_crc32c`、`body_sha256` 全部精确匹配；
3. **段布局与对齐检验**：所有段不越界、不重叠、8 字节对齐，大段满足 `page_align` 声明；
4. **有序性与无越界检验**：段 `1` 音节按 UTF-8 严格递增且符合 `otoha_pinyin_v1`；段 `4`、段 `5`、段 `6`、段 `8`、段 `10`、段 `13` 严格满足各自排序不变量；全部间接下标与字符串池偏移均在界内且为合法 UTF-8；
5. **统计头一致性检验**：`sum_single_weight`、`sum_phrase_weight`、`sum_long_phrase_weight` 与实际段内权重累加值精确一致；
6. **稀疏目录等价检验**：通过段 `9` 稀疏页目录查询全部边界词条（含跨 256 条块边界的重复键），结果与全表线性/二分查找 100% 一致；
7. **长词与墓碑防碰撞检验**：5–32 字长词精确查表与跨包墓碑屏蔽（精确读音及 `"*"` 通配）在跨不同音节表的双包叠加载测试中行为完全一致；
8. **非法包拒收检验**：篡改 `manifest.json`、注入未知 `required_capabilities`、破坏 `meta_crc32c` 或截断 `lexicon.olex` 时，消费者 **必须** 明确报错拒绝加载。
