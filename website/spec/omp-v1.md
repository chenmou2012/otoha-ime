---
title: "OMP v1.0 与 OLEX v1 模型包规范"
description: "Otoha 模型包标准（OMP v1.0）：tar+zstd 单文件归档布局、manifest.json 契约、ONNX v2 推理接口与 OLEX v1 经典词库规范。"
---

<!-- 自动同步自仓库 docs/MODEL_STANDARD.md，请修改源文件后运行 pnpm sync -->
# Otoha 模型包标准规范（OMP v1.0）

> 本文与仓库 [`docs/MODEL_STANDARD.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/MODEL_STANDARD.md) 单源同步。配套 JSON Schema 见 [`schema/otoha-model-manifest.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-model-manifest.schema.json)。


> 注：面向纯原生推理引擎的单文件 SafeTensors 规范 **OMP v2.0** 见 [`MODEL_STANDARD_V2.md`](/spec/omp-v2)；`otoha-runtime` 同时兼容 `OMP v1.0` 与 `OMP v2.0`。

- 规范名称：Otoha Model Package Standard（`OMP`）
- 规范版本：`1.0`
- 适用运行时：`otoha-runtime >= 0.4.0`
- 文档许可证：`GPL-3.0-or-later`

## 1. 设计目标

`OMP v1.0` 规定了 `otoha-runtime` 加载、校验和分发中文神经拼音输入法模型包的格式。规范围绕四个要求展开：

1. 自包含打包。单个模型包内同时存放神经网络三个部件（编码器、单步增量解码器、外部共享词表头）、配套经典词库（`lexicon.olex`）以及可选的声明式词库规则（`lexicon_rules.json`）。`otoha-runtime` 不额外携带独立词库，切换模型时神经权重与词库同步替换，避免音节表和词库版本不一致。
2. 跨平台单文件归档。分发格式为确定性 `tar` 归档叠加 `zstd` 压缩，扩展名为 `.omp`。`otoha-runtime` 内置纯 Rust 解包与校验逻辑，在 Linux 和 Windows 上都不依赖外部解压缩命令。
3. 显式版本门禁与能力协商。`manifest.json` 必须声明 `min_runtime_version`（语义化版本号 `MAJOR.MINOR.PATCH`）、`min_ort_api` 和 `required_capabilities`。旧版运行时遇到不兼容的模型包会拒绝加载，并提示升级。
4. 三级完整性校验与安全解包。组件受 `COMPLETE` -> `manifest.json` -> 各文件 SHA-256 逐级校核，解包器拒绝路径穿越、符号链接和超限解压。

## 2. 分发归档与目录布局

### 2.1 单文件分发格式（`.omp`）

`.omp` 采用标准 POSIX ustar `tar` 流经 `zstd` 压缩（文件头 4 字节魔数为 `28 B5 2F FD`）。打包时建议按路径字典序排序、将所有者归零（`uid=0, gid=0`），使用 `zstd -19` 压缩。

标准归档采用扁平根布局，`COMPLETE` 和 `manifest.json` 直接位于归档根目录。如果归档外层多包了一层 `<model_id>/` 单顶层目录，解包器也会识别并自动剥离。

### 2.2 标准文件清单

```text
<model_id>/
├── COMPLETE               # [必需] 提交锚点：包含 spec=omp/1.0 与 manifest_sha256=<64-hex>
├── manifest.json          # [必需] OMP v1.0 清单（UTF-8 JSON，<= 8 MiB）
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

`otoha-runtime` 解压 `.omp` 归档时强制执行以下限制，命中任意一项即中止并清理临时目录：

| 检查项 | 限制条件 |
| :--- | :--- |
| 允许的 tar 条目类型 | 仅允许普通文件（`Regular`）与目录（`Directory`），拒绝符号链接、硬链接、字符/块设备与 FIFO |
| 路径安全 | 拒绝绝对路径、驱动器前缀（如 `C:`）、空路径组件与 `..` 父目录引用 |
| 最大条目总数 | `<= 64` |
| 单文件最大未压缩字节数 | `<= 256 MiB` |
| 单包总未压缩字节数 | `<= 512 MiB` |
| `manifest.json` 大小上限 | `<= 8 MiB` |
| `lexicon_rules.json` 大小上限 | `<= 4 MiB` |

## 3. `COMPLETE` 与 `manifest.json` 规范

### 3.1 `COMPLETE` 提交锚点

`COMPLETE` 是 UTF-8 换行分隔的键值对文本文件，必须包含以下两行：

```text
spec=omp/1.0
manifest_sha256=<manifest.json 原文字节的 64 位小写十六进制 SHA-256>
```

### 3.2 `manifest.json` 顶层字段

配套 JSON Schema 位于 [`schema/otoha-model-manifest.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-model-manifest.schema.json)。

| 字段 | 类型 | 必需 | 说明 |
| :--- | :---: | :---: | :--- |
| `spec_version` | `string` | 是 | 固定为 `"1.0"` |
| `min_runtime_version` | `string` | 是 | 最低所需 `otoha-runtime` 语义化版本（如 `"0.4.0"`），运行时低于此版本必须拒绝加载 |
| `max_runtime_version` | `string \| null` | 否 | 可选最高兼容运行时版本（默认 `null` 表示不设上限） |
| `min_ort_api` | `integer` | 是 | 最低 ONNX Runtime C API 版本号（当前为 `24`） |
| `required_capabilities` | `string[]` | 是 | 模型运行所需的运行时能力标识列表，运行时必须全部支持 |
| `metadata` | `object` | 是 | 模型身份与分发元信息（`model_id`, `display_name`, `version`, `license`, `architecture`, `created_at`, `homepage`） |
| `checkpoint_sha256` | `string` | 是 | 源训练检查点 SHA-256（无独立检查点时可为 64 位十六进制指纹） |
| `step` | `integer` | 否 | 训练步数（非负整数，默认 `0`） |
| `components` | `object` | 是 | 神经网络三个部件（`neural_license`, `encoder`, `decoder`, `lm_head`）的路径、SHA-256、字节大小与接口契约 |
| `lexicon` | `object` | 是 | 随包经典词库 `lexicon.olex` 校验信息、许可证、可选 `lexicon_rules.json` 及默认融合策略 `policy` |
| `recommended_decoding` | `object` | 否 | 模型推荐的默认解码参数（`beam_width`, `beam_prune_gap`, `second_sentence_margin`, `multipath_primary_score_threshold`, `extra_syllable_penalty`） |
| `config` | `object` | 是 | 模型结构超参（`syllables`, `tokens`, `hidden`, `heads`, `decoder_layers`, `max_length`, `engram_mode`, `engram_max_ngram`, `engram_heads`, `pinyin_constrained_loss`） |
| `tokens` | `string[]` | 是 | 汉字词表（长度等于 `config.tokens`，区间 `[16, 65536]`；前 4 项必须为特殊标记 `PAD/BOS/EOS/UNK`） |
| `syllables` | `string[]` | 是 | 音节词表（长度等于 `config.syllables`，前 2 项为 `PAD/UNK`，其余为遵循 `otoha_pinyin_v1` 的小写 ASCII 音节） |
| `legal` | `object` | 是 | 音节 ID（十进制字符串键）到合法汉字 token ID 列表（均满足 `4 <= tid < config.tokens`）的约束映射 |
| `engram` | `object` | 是 | 解码端记忆表哈希契约（`mode`, `bucket_sizes`, `offsets`, `coefficients`） |
| `encoder_engram` | `object \| null` | 否 | 可选编码端纯拼音窗口记忆表哈希契约（`windows`, `heads`, `syllables`, `bucket_sizes`, `offsets`, `coefficients`） |
| `quantization` | `object` | 否 | 量化摘要（权重、激活与嵌入精度说明） |

### 3.3 运行时版本门禁与能力表

运行时自身版本取 `otoha-runtime` 编译期版本号 `MAJOR.MINOR.PATCH`（按 SemVer 比较，无预发布后缀高于同号预发布后缀）。加载前须同时满足：

- `runtime_version >= min_runtime_version`
- 若 `max_runtime_version` 非空，满足 `runtime_version <= max_runtime_version`
- ONNX Runtime 动态库调用 `GetApi(min_ort_api)` 返回非空

标准能力标识（`required_capabilities`）：

| 能力标识 | 含义 | `0.4.0` 支持 |
| :--- | :--- | :---: |
| `onnx_v2` | ONNX v2 编码器与增量 KV-Cache 单步解码器接口 | 是 |
| `lm_head_f32` | 外部 `lm_head.bin` 共享词表嵌入与稀疏点积输出头（`raw_f32_le`） | 是 |
| `decoder_engram_hanzi` | 解码端纯汉字多阶 n-gram 哈希记忆表 | 是 |
| `decoder_engram_dual_modal` | 解码端双分支记忆表（纯汉字 2-gram + 跨模态前汉字与当前拼音） | 是 |
| `encoder_engram` | 编码端多窗口纯拼音哈希记忆表（编码器附加 `encoder_hashes` 输入） | 是 |
| `context_v2` | 上下文消歧扩展：融合增量前文编码器（`context_encoder.onnx`）、0 号 `Null-KV` 常量（`context_null_k.bin`）与编解码器前文跨注意力注入 | 是 |
| `olex_v1` | 随包 `OLEX v1` 常驻二进制经典词库 | 是 |
| `lexicon_rules_v1` | 随包 `lexicon_rules.json` 声明式提权、屏蔽与多音字合法字规则 | 是 |

## 4. 神经网络三大部件契约

### 4.1 编码器（`encoder.onnx`）

输入张量：
- `source`：`int64[1, T]`（`1 <= T <= config.max_length`，元素为音节 ID）
- 当 `encoder_engram` 非空且 `required_capabilities` 包含 `encoder_engram` 时，附加 `encoder_hashes`：`int64[1, T, C_enc]`（`C_enc = len(encoder_engram.bucket_sizes) = len(windows) * heads`）

输出张量：
- `aligned_proj`：`float32[1, T, H]`（已融合门控投影的逐音节对齐向量，供解码器每步输入相加）
- `cross_{j}_k`, `cross_{j}_v`：`float32[1, heads, T, H / heads]`（`j = 0 .. decoder_layers - 1`，已预先施加旋转位置编码的跨注意力 KV，解码时按 Beam 维度广播）

### 4.2 单步增量解码器（`decoder.onnx`）

输入张量：
- `x`：`float32[B, 1, H]`（由 Rust 侧构造：`lm_head.weights[prev_token] + aligned_proj[0, pointer]`）
- `pointer`：`int64[1, 1]`（当前解码音节位置 `0 .. T - 1`）
- `hashes`：`int64[B, 1, C_dec]`（由 Rust 侧按 `engram` 契约计算的哈希桶索引）
- `cross_{j}_k`, `cross_{j}_v`：`float32[1 或 B, heads, T, H / heads]`
- `past_{j}_k`, `past_{j}_v`：`float32[B, heads, P, H / heads]`（`P = pointer`，首步 `P = 0`）

输出张量：
- `hidden`：`float32[B, H]`（解码器末层隐状态，未做词表投影）
- `present_{j}_k`, `present_{j}_v`：`float32[B, heads, P + 1, H / heads]`

### 4.3 外部共享词表头（`lm_head.bin`）

文件格式为 `raw_f32_le`，按 `weights_row_major_then_bias` 顺序存储，总长度为 `(V * H + V) * 4` 字节（`V = config.tokens`，`H = config.hidden`）：

- 前 `V * H * 4` 字节是行主序 `float32[V, H]` 权重矩阵，同时作为解码器输入 Token Embedding 表与输出投影矩阵。
- 后 `V * 4` 字节是 `float32[V]` 输出偏置向量。

每步解码只对当前音节合法汉字集合 `legal[syllable_id]`（开启模糊音时取模糊音节并集）计算点积与 Log-Softmax，使输出落在合法读音范围内。

### 4.4 上下文消歧扩展（`context_v2`，可选）

当 `required_capabilities` 包含 `context_v2` 且顶层提供 `context` 对象时，模型包额外携带：

- `context_encoder.onnx`（`components.context_encoder`）：融合增量因果前文编码器与全注入层 KV 投影。
  - 输入：`new_ctx_base_emb`（`float32[1, ΔC, H]`，由运行时从 `lm_head.bin` 查表填充，扩展控制符位填零）、`new_ctx_ids`（`int64[1, ΔC]`）、`past_ctx_{i}_{k,v}`（`float32[1, ctx_heads, P, ctx_hd]`）。
  - 输出：`present_ctx_{i}_{k,v}`（`float32[1, ctx_heads, P + ΔC, ctx_hd]`）、`new_enc_ctx_{l}_{k,v}` 与 `new_dec_ctx_{l}_{k,v}`（`float32[1, heads, ΔC, hd]`）。
- `context_null_k.bin`（`components.context_null_k`）：按 `enc_ctx_layers` 接 `dec_ctx_layers` 顺序存放的小端 FP32 常量（`[n_layers, heads, 1, hd]`），固化为各注入层前文缓存的 0 号槽（对应 `V` 的 0 号槽恒为零）。
- 对应 `encoder.onnx` 额外接收 `enc_ctx_{l}_{k,v}: float32[1, heads, 1 + C, hd]`，`decoder.onnx` 额外接收 `dec_ctx_{l}_{k,v}: float32[1, heads, 1 + C, hd]`（固定 `batch = 1`，跨全部候选束共享）；无前文（`C = 0`）时仅传入 0 号槽（长度 `1`）即可零误差退化为无前文模式。

## 5. 经典词库与规则规范

### 5.1 随包二进制经典词库（`lexicon.olex`，`OLEX v1`）

文件头固定 64 字节（小端序）：
- `0..4`：魔数 `b"OLEX"`
- `4..8`：`version: u32 = 1`
- `8..12`：`flags: u32`（`bit 0 = 含简繁段`, `bit 1 = 含 Emoji 段`, `bit 2 = 含全拼简码声母倒排段`）
- `12..16`：`syllable_count: u32`（1-based 排序 ID，0 为哨兵，上限 `32700`）
- `16..20`：`section_count: u32`
- `20..32`：保留补零（12 字节）
- `32..64`：`body_sha256: [u8; 32]`（对偏移 `64..EOF` 正文计算的 SHA-256 摘要）

紧接文件头的是段目录，每项 24 字节（小端 `<IQQI`），依次为 `kind: u32`、`offset: u64`（8 字节对齐，相对文件头偏移）、`byte_len: u64`、`item_count: u32`（实现见 `crates/otoha-runtime/src/engine/lexicon/mod.rs`）。标准段编号如下：

- `1`：音节字符串表（`SEC_SYLLABLE_STRINGS`，必需）
- `2`：单字索引表（`SEC_SINGLE_CHAR_INDEX`，必需）
- `3`：单字频次表（`SEC_SINGLE_CHARS`，必需）
- `4`：2–4 字词组表（`SEC_PHRASES_2_4`，必需）
- `5`：简繁差异映射表（`SEC_S2T_MAP`，可选）
- `6`：Emoji 触发映射表（`SEC_EMOJI_MAP`，可选）
- `7`：去重 UTF-8 字符串池（`SEC_STRING_POOL`，必需）
- `8`：全拼简码声母倒排索引（`SEC_PHRASE_ABBR_INDEX`，推荐）

音节遵循 `otoha_pinyin_v1` 归一化规则：全部使用小写 ASCII 字母，`ü` 与 `u:` 统一写为 `v`，`nue` / `lue` 统一归一化为 `nve` / `lve`。

### 5.2 经典词库融合策略（`manifest.lexicon.policy`）

- `single_syllable_classic_first`（默认 `true`）：单音节输入直走经典词库排序，不触发神经推理。
- `enable_abbr_lattice`（默认 `true`）：启用全拼简码声母倒排词图还音。
- `enable_partial_tail`（默认 `true`）：启用未完尾音节的经典词库续写。
- `max_classic_prefix_words`（默认 `4`）：多音节整句下方允许注入的经典前缀词条上限（与用户配置 `max_word_candidates` 取较小值）。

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

候选优先级从高到低为：用户自定义短语（`user_phrases.json`） > 模型 `boost_phrases` > 神经网络整句与前缀词 > 随包 `lexicon.olex` 基础词库。`blocked_phrases` 中 `pinyin` 为 `"*"` 时按文本全局拦截，为具体空格分隔拼音时仅拦截该读音；该规则只作用于基础词库和规则词，不拦截用户手动添加的自定义短语。`extra_legal` 按音节名增补已在 `manifest.tokens` 内的合法汉字，在加载模型时并入 `legal_by_id` 推理掩码。

## 6. 许可证披露要求

当模型包同时包含不同开源许可证的组件（例如 `Apache-2.0` 神经网络权重与基于 `rime-ice` 构建的 `GPL-3.0-or-later` `lexicon.olex`）时：

- `manifest.json` 的 `metadata.license` 必须使用标准 SPDX 组合表达式（如 `"Apache-2.0 AND GPL-3.0-or-later"`）；
- `components.neural_license` 与 `lexicon.license` 必须分别标明各自许可证；
- 归档内建议附带各自完整许可证文本与 `NOTICE` 致谢文件。
