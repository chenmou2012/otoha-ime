# Otoha 模型包标准规范（OMP v1.0）

**规范名称**：Otoha Model Package Standard（简称 `OMP`）  
**规范版本**：`1.0`  
**适用运行时**：`otoha-runtime >= 0.4.0`  
**文档许可证**：`GPL-3.0-or-later`

---

## 1. 设计目标

`OMP v1.0` 定义了 `OtohaRuntime` 加载、校验与分发中文神经网络拼音输入法模型包的唯一标准契约，核心原则如下：

1. **完全自包含**：单个模型包完整打包神经网络三大核心部件（编码器、单步增量解码器、外部共享词表头）、完整经典词库（`lexicon.olex`）以及可选的声明式经典词库规则（`lexicon_rules.json`）。`otoha-runtime` 不再独立携带外部词库，切换模型时神经权重与经典词库原子同步切换，彻底消除音节表与词库版本漂移。
2. **跨平台单文件归档**：分发态采用标准确定性 `tar` 归档叠加 `zstd` 压缩，统一扩展名为 **`.omp`**。`otoha-runtime` 内置纯 Rust 解包与校验引擎，在 Linux 与 Windows 上零外部命令依赖直接导入校验。
3. **显式版本门禁与能力协商**：`manifest.json` 必须声明 `min_runtime_version`（语义化版本号 `MAJOR.MINOR.PATCH`）、`min_ort_api` 与 `required_capabilities`。旧版运行时遇到不兼容模型包时原子拒绝并给出清晰升级提示。
4. **严格三级完整性信任链与安全解包**：所有组件受 `COMPLETE` → `manifest.json` → 各文件 SHA-256 逐级锚定；解包过程严格禁止路径穿越、符号链接与解压炸弹。

---

## 2. 分发归档与目录布局

### 2.1 单文件分发格式（`.omp`）

- **容器格式**：标准 POSIX ustar `tar` 流经 `zstd` 压缩（文件头 4 字节魔数为 `28 B5 2F FD`）。
- **推荐打包参数**：文件按路径字典序确定性排序，所有者归零（`uid=0, gid=0`），`zstd` 压缩级别推荐 `-19`。
- **归档根目录约定**：标准 `.omp` 采用**扁平根布局**（`COMPLETE` 与 `manifest.json` 直接位于归档根目录）；解包器同时兼容外包一层 `<model_id>/` 单顶层目录的归档，并自动剥离该顶层目录。

### 2.2 标准文件清单

```text
<model_id>/
├── COMPLETE               # [必需] 提交锚点：必须包含 spec=omp/1.0 与 manifest_sha256=<64-hex>
├── manifest.json          # [必需] OMP v1.0 核心清单（UTF-8 JSON，<= 8 MiB）
├── encoder.onnx           # [必需] 神经部件 1：音节编码器与跨注意力 KV 投影
├── decoder.onnx           # [必需] 神经部件 2：增量 KV-Cache 单步解码器与记忆表
├── lm_head.bin            # [必需] 神经部件 3：外部共享词表嵌入与输出投影矩阵
├── lexicon.olex           # [必需] 经典词库二进制文件（OLEX v1，与 manifest.syllables 对齐）
├── lexicon_rules.json     # [可选] 经典词库声明式规则（融合策略/提权/屏蔽/多音字补充，<= 4 MiB）
├── MODEL_CARD.md          # [推荐] 模型卡说明
├── LICENSE-NEURAL.txt     # [推荐] 神经权重许可证全文（官方模型为 Apache-2.0）
├── LICENSE-LEXICON.txt    # [推荐] 经典词库许可证全文
└── NOTICE                 # [推荐] 第三方组件与词库来源致谢
```

### 2.3 安全解包限制

`otoha-runtime` 在解压 `.omp` 归档时强制执行以下安全门禁，任一违规均立即中止并清理临时目录：

| 门禁项 | 硬性限制 |
| :--- | :--- |
| 允许的 tar 条目类型 | 仅允许普通文件（`Regular`）与目录（`Directory`）；严禁符号链接、硬链接、字符/块设备与 FIFO |
| 路径安全 | 严禁绝对路径、驱动器前缀（如 `C:`）、空路径组件与 `..` 父目录引用 |
| 最大条目总数 | `<= 64` |
| 单文件最大未压缩字节数 | `<= 256 MiB` |
| 单包总未压缩字节数 | `<= 512 MiB` |
| `manifest.json` 大小上限 | `<= 8 MiB` |
| `lexicon_rules.json` 大小上限 | `<= 4 MiB` |

---

## 3. `COMPLETE` 与 `manifest.json` 规范

### 3.1 `COMPLETE` 提交锚点

`COMPLETE` 为 UTF-8 换行分隔键值对文本文件，必须同时包含以下两行：

```text
spec=omp/1.0
manifest_sha256=<manifest.json 原文字节的 64 位小写十六进制 SHA-256>
```

### 3.2 `manifest.json` 顶层字段

对应机器可读 JSON Schema 位于 `schema/otoha-model-manifest.schema.json`。

| 字段 | 类型 | 必需 | 说明 |
| :--- | :---: | :---: | :--- |
| `spec_version` | `string` | 是 | 固定为 `"1.0"` |
| `min_runtime_version` | `string` | 是 | 最低所需 `otoha-runtime` 语义化版本（如 `"0.4.0"`），运行时低于此版本必须拒绝加载 |
| `max_runtime_version` | `string \| null` | 否 | 可选最高兼容运行时版本（默认 `null` 表示不设上限） |
| `min_ort_api` | `integer` | 是 | 最低 ONNX Runtime C API 版本号（当前为 `24`） |
| `required_capabilities` | `string[]` | 是 | 模型运行所需的全部运行时能力标识集合，运行时必须全部具备 |
| `metadata` | `object` | 是 | 模型身份与分发元信息（`model_id`, `display_name`, `version`, `license`, `architecture`, `created_at`, `homepage`） |
| `checkpoint_sha256` | `string` | 是 | 源训练检查点 SHA-256（无独立检查点时可为 64 位十六进制指纹） |
| `step` | `integer` | 否 | 训练步数（非负整数，默认 `0`） |
| `components` | `object` | 是 | 神经网络三大部件（`neural_license`, `encoder`, `decoder`, `lm_head`）的路径、SHA-256、字节大小与接口契约 |
| `lexicon` | `object` | 是 | 随包经典词库 `lexicon.olex` 校验信息、许可证、可选 `lexicon_rules.json` 及默认融合策略 `policy` |
| `recommended_decoding` | `object` | 否 | 模型推荐的默认解码参数（`beam_width`, `beam_prune_gap`, `second_sentence_margin`, `multipath_primary_score_threshold`, `extra_syllable_penalty`） |
| `config` | `object` | 是 | 模型结构超参（`syllables`, `tokens`, `hidden`, `heads`, `decoder_layers`, `max_length`, `engram_mode`, `engram_max_ngram`, `engram_heads`, `pinyin_constrained_loss`） |
| `tokens` | `string[]` | 是 | 汉字词表（长度等于 `config.tokens`，区间 `[16, 65536]`；前 4 项必须为特殊标记 `PAD/BOS/EOS/UNK`） |
| `syllables` | `string[]` | 是 | 音节词表（长度等于 `config.syllables`，前 2 项为 `PAD/UNK`，其余为遵循 `otoha_pinyin_v1` 的小写 ASCII 音节） |
| `legal` | `object` | 是 | 音节 ID（十进制字符串键）到合法汉字 token ID 列表（均满足 `4 <= tid < config.tokens`）的约束映射 |
| `engram` | `object` | 是 | 解码端记忆表哈希契约（`mode`, `bucket_sizes`, `offsets`, `coefficients`） |
| `encoder_engram` | `object \| null` | 否 | 可选编码端纯拼音窗口记忆表哈希契约（`windows`, `heads`, `syllables`, `bucket_sizes`, `offsets`, `coefficients`） |
| `quantization` | `object` | 否 | 人类可读量化摘要（权重、激活与嵌入精度说明） |

### 3.3 运行时版本门禁与能力表

1. **版本门禁比较规则**：
   - 运行时自身版本取 `otoha-runtime` 编译期版本号 `MAJOR.MINOR.PATCH`（忽略预发布后缀比较主次修订号时按 SemVer 规范处理：无预发布后缀高于同号预发布后缀）。
   - 加载前必须满足：`runtime_version >= min_runtime_version`，且若 `max_runtime_version` 非空还须满足 `runtime_version <= max_runtime_version`。
   - ONNX Runtime 动态库必须支持 `GetApi(min_ort_api)` 非空。
2. **标准能力标识（`required_capabilities`）**：

| 能力标识 | 含义 | `0.4.0` 支持 |
| :--- | :--- | :---: |
| `onnx_v2` | 精简 ONNX v2 编码器 + 增量 KV-Cache 单步解码器接口 | 是 |
| `lm_head_f32` | 外部 `lm_head.bin` 共享词表嵌入与稀疏点积输出头（`raw_f32_le`） | 是 |
| `decoder_engram_hanzi` | 解码端纯汉字多阶 n-gram 哈希记忆表 | 是 |
| `decoder_engram_dual_modal` | 解码端双分支记忆表（纯汉字 2-gram + 跨模态前汉字与当前拼音） | 是 |
| `encoder_engram` | 编码端多窗口纯拼音哈希记忆表（编码器附加 `encoder_hashes` 输入） | 是 |
| `olex_v1` | 随包 `OLEX v1` 零解析常驻二进制经典词库 | 是 |
| `lexicon_rules_v1` | 随包 `lexicon_rules.json` 声明式提权/屏蔽/多音字合法字规则 | 是 |

---

## 4. 神经网络三大部件契约

### 4.1 编码器（`encoder.onnx`）

- **张量输入**：
  - `source`: `int64[1, T]`（`1 <= T <= config.max_length`，元素为音节 ID）
  - 当 `encoder_engram` 非空（且 `required_capabilities` 含 `encoder_engram`）时，附加输入 `encoder_hashes`: `int64[1, T, C_enc]`（其中 `C_enc = len(encoder_engram.bucket_sizes) = len(windows) * heads`）
- **张量输出**：
  - `aligned_proj`: `float32[1, T, H]`（已融合门控投影的逐音节对齐向量，供解码器每步输入相加）
  - `cross_{j}_k`, `cross_{j}_v`: `float32[1, heads, T, H / heads]`（`j = 0 .. decoder_layers - 1`，已预先完成旋转位置编码的跨注意力 KV，解码时按 Beam 维度广播）

### 4.2 单步增量解码器（`decoder.onnx`）

- **张量输入**：
  - `x`: `float32[B, 1, H]`（由 Rust 侧构造：`lm_head.weights[prev_token] + aligned_proj[0, pointer]`）
  - `pointer`: `int64[1, 1]`（当前解码音节位置 `0 .. T - 1`）
  - `hashes`: `int64[B, 1, C_dec]`（由 Rust 侧按 `engram` 契约实时计算的哈希桶索引）
  - `cross_{j}_k`, `cross_{j}_v`: `float32[1 或 B, heads, T, H / heads]`
  - `past_{j}_k`, `past_{j}_v`: `float32[B, heads, P, H / heads]`（`P = pointer`，首步 `P = 0`）
- **张量输出**：
  - `hidden`: `float32[B, H]`（解码器末层隐状态，未做词表投影）
  - `present_{j}_k`, `present_{j}_v`: `float32[B, heads, P + 1, H / heads]`

### 4.3 外部共享词表头（`lm_head.bin`）

- **格式**：`raw_f32_le`，布局 `weights_row_major_then_bias`。
- **精确字节长度**：`(V * H + V) * 4` 字节（`V = config.tokens`，`H = config.hidden`）。
  - 前 `V * H * 4` 字节：行主序 `float32[V, H]` 权重矩阵（同时作为解码器输入 Token Embedding 表与输出投影矩阵）。
  - 后 `V * 4` 字节：`float32[V]` 输出偏置向量。
- **稀疏约束计算**：每步解码仅对当前音节合法汉字集合 `legal[syllable_id]`（启用模糊音时取模糊音节并集）执行点积与 Log-Softmax，保证输出 100% 落在合法读音空间内。

---

## 5. 经典词库与规则规范

### 5.1 随包二进制经典词库（`lexicon.olex`，`OLEX v1`）

`lexicon.olex` 必须满足以下二进制布局：

- **文件头（64 字节，小端序）**：
  - `0..4`：魔数 `b"OLEX"`
  - `4..8`：`version: u32 = 1`
  - `8..12`：`flags: u32`（`bit 0 = 含简繁段`, `bit 1 = 含 Emoji 段`, `bit 2 = 含全拼简码声母倒排段`）
  - `12..16`：`syllable_count: u32`（1-based 排序 ID，0 为哨兵，上限 `32700`）
  - `16..20`：`section_count: u32`
  - `20..32`：保留补零（12 字节）
  - `32..64`：`body_sha256: [u8; 32]`（对偏移 `64..EOF` 正文载荷计算的 SHA-256 摘要）
- **段目录（每项 24 字节，紧接文件头，小端 `<IQQI`）**：`kind: u32`、`offset: u64`（8 字节对齐，相对文件头偏移）、`byte_len: u64`、`item_count: u32`（详见 `runtime/src/engine/lexicon/mod.rs`）。
- **标准段编号**：
  - `1`：音节字符串表（`SEC_SYLLABLE_STRINGS`，必需）
  - `2`：单字索引表（`SEC_SINGLE_CHAR_INDEX`，必需）
  - `3`：单字频次表（`SEC_SINGLE_CHARS`，必需）
  - `4`：2–4 字词组表（`SEC_PHRASES_2_4`，必需）
  - `5`：简繁差异映射表（`SEC_S2T_MAP`，可选）
  - `6`：Emoji 触发映射表（`SEC_EMOJI_MAP`，可选）
  - `7`：去重 UTF-8 字符串池（`SEC_STRING_POOL`，必需）
  - `8`：全拼简码声母倒排索引（`SEC_PHRASE_ABBR_INDEX`，推荐必需）
- **音节归一化规则（`otoha_pinyin_v1`）**：全部音节为小写 ASCII 字母，`ü` 与 `u:` 统一写为 `v`，`nue`/`lue` 统一归一化为 `nve`/`lve`。

### 5.2 经典词库融合策略（`manifest.lexicon.policy`）

- `single_syllable_classic_first`（默认 `true`）：单音节输入直走经典词库排序，不触发神经推理。
- `enable_abbr_lattice`（默认 `true`）：启用全拼简码声母倒排词图还音。
- `enable_partial_tail`（默认 `true`）：启用未完尾音节的经典词库续写。
- `max_classic_prefix_words`（默认 `4`）：多音节整句下方允许注入的经典前缀词条上限（与用户 `max_word_candidates` 取较小值）。

### 5.3 声明式叠加规则文件（`lexicon_rules.json`，可选）

```json
{
  "rules_version": 1,
  "boost_phrases": [
    { "pinyin": "yin yu", "text": "音羽", "weight": 500000 }
  ],
  "blocked_phrases": [
    { "pinyin": "*", "text": "示例错词" }
  ],
  "extra_legal": {
    "gei": ["给"]
  }
}
```

- **候选优先级**：用户自定义短语（`user_phrases.json`） > 模型 `boost_phrases` > 神经网络整句/词组 > 随包 `lexicon.olex` 基础词库。
- **`blocked_phrases`**：`pinyin` 为 `"*"` 时按词条文本全局拦截，为具体空格分隔拼音时仅拦截对应读音；仅作用于基础词库与规则词，绝不拦截用户手动添加的自定义短语。
- **`extra_legal`**：按音节名增补已在 `manifest.tokens` 内的合法汉字，在加载模型时并入 `legal_by_id` 推理掩码。

---

## 6. 许可证披露要求

当模型包内同时包含不同开源许可证的组件（例如 `Apache-2.0` 神经网络权重 + 基于 `rime-ice` 构建的 `GPL-3.0-or-later` `lexicon.olex`）时：

- 必须在 `manifest.json` 的 `metadata.license` 使用标准 SPDX 组合表达式（如 `"Apache-2.0 AND GPL-3.0-or-later"`）；
- 必须在 `components.neural_license` 与 `lexicon.license` 分别标明各自许可证；
- 推荐在归档内一并附带各自完整许可证文本与 `NOTICE` 致谢文件。
