---
title: "OMP v2.0 原生模型包规范"
description: "Otoha 模型包标准 v2.0（OMP v2.0）：面向纯 Rust Native SIMD 推理引擎的 W4/W8 量化权重布局、上下文编码器与归档契约。"
---

<!-- 自动同步自仓库 docs/MODEL_STANDARD_V2.md，请修改源文件后运行 pnpm sync -->
# Otoha Model Package Standard v2.0（OMP v2.0）技术规范

> 本文与仓库 [`docs/MODEL_STANDARD_V2.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/MODEL_STANDARD_V2.md) 单源同步。配套 JSON Schema 见 [`schema/otoha-model-manifest-v2.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-model-manifest-v2.schema.json)。


- **文档编号**：`OMP-SPEC-2.0`
- **规范版本**：`2.0`（`spec=omp/2.0`）
- **适用运行时**：`otoha-runtime >= 0.5.0-rc.1`（纯 Rust Native SIMD 引擎，自 `v0.5.0-rc.1` 起不再兼容 `OMP v1.0`）
- **规范范围**：神经拼音输入法自包含模型包的归档格式、完整性校验、清单结构、单文件 SafeTensors 权重容器、强制基础词库（`lexicon.olex`）、量化打包位布局、可选稀疏 `JumpReLU` 特征补丁（`sae_patch.safetensors`）及精确前向计算语义。
- **关联外部标准（叠加与覆盖边界）**：独立只读词库包（`OLP v1.0`）与独立规则包（`ORP v1.0`）由各自独立规范定义；OMP v2.0 强制内置基础回退词库 `lexicon.olex` 以确保开箱即用，外部 OLP 词库栈挂载后自动覆盖/叠加，卸载后无缝零开销回退。

---

## 1. 术语与规范性语言

本文档中的关键词 **必须（MUST）**、**严禁（MUST NOT）**、**必需（REQUIRED）**、**应当（SHOULD）**、**不应当（SHOULD NOT）**、**推荐（RECOMMENDED）**、**可以（MAY）** 和 **可选（OPTIONAL）** 均按 [RFC 2119](https://datatracker.ietf.org/doc/html/rfc2119) 与 [RFC 8174](https://datatracker.ietf.org/doc/html/rfc8174) 解释。

### 1.1 核心术语

- **生产者（Producer）**：从训练检查点生成符合本规范的目录或 `.omp` 归档的导出/打包工具。
- **消费者（Consumer / Runtime）**：加载、校验并执行 OMP v2.0 模型包推理的运行时实现（如 `otoha-runtime` 或任意第三方兼容引擎）。
- **规范音节表（`otoha_pinyin_v1`）**：由小写 ASCII 字母组成的无声调汉语拼音音节命名约定（详述于 §3.5.2）。
- **逻辑张量维度**：除非特别说明，本文档中所有多维张量均采用 **C 顺序行主序（Row-Major）** 连续存储，最后一个维度步长为 `1`。

---

## 2. 分发归档、目录结构与安全边界

### 2.1 单文件分发归档（`.omp`）

1. 分发归档文件扩展名 **应当** 为 `.omp`。
2. 归档格式 **必须** 为标准 POSIX `ustar` `tar` 流经 **Zstandard（RFC 8878）** 压缩；文件起始 4 字节魔数 **必须** 为十六进制 `28 B5 2F FD`。
3. 为保证内容可复现性，生产者 **应当** 按 POSIX 路径字节字典序排序全部归档条目、将 `uid`/`gid` 归零、将 `mtime` 固定为确定性时间戳，并 **推荐** 使用高压缩级别（如 `zstd -19`）。
4. 归档目录布局 **必须** 为以下二者之一：
   - **扁平根布局（推荐）**：`COMPLETE` 与 `manifest.json` 直接位于归档根目录；
   - **单顶层包裹布局（兼容允许）**：全部文件位于唯一顶层目录 `<dir>/` 下，且 `<dir>/COMPLETE` 与 `<dir>/manifest.json` 同时存在。消费者在解包时 **必须** 识别并剥离该唯一顶层目录。

### 2.2 标准目录文件清单

解包后的模型包目录 **必须** 满足如下结构：

```text
<model_id>/
├── COMPLETE                 # [必需] 提交锚点（UTF-8 文本，<= 64 KiB）
├── manifest.json            # [必需] OMP v2.0 清单（UTF-8 JSON，<= 8 MiB）
├── weights.safetensors      # [必需] 单文件标准 SafeTensors 神经权重与常量
├── lexicon.olex             # [必需] 随包内置基础回退词库（OLEX v1/v2）
├── lexicon_rules.json       # [可选] 随包默认声明式叠加规则（<= 4 MiB）
├── sae_patch.safetensors    # [可选] 稀疏 JumpReLU 特征定制补丁（SafeTensors，<= 16 MiB）
├── MODEL_CARD.md            # [推荐] 模型说明文档（UTF-8 Markdown）
├── LICENSE-NEURAL.txt       # [必需] 神经权重许可证全文（如 Apache-2.0）
├── LICENSE-LEXICON.txt      # [必需] 内嵌基础词库许可证全文（如 GPL-3.0-or-later）
└── NOTICE                   # [推荐] 第三方组件与语料致谢
```

- 除上述标准文件外，包目录中 **可以** 包含附加说明文档或校验摘要文件，但 **严禁** 包含可执行二进制、动态链接库或符号链接。
- OMP v2.0 模型包 **严禁** 将 `.onnx` 作为神经部件声明在 `components` 中。

### 2.3 安全解包与资源上限

消费者解包 `.omp` 归档时 **必须** 强制执行以下全部安全限制；违反任意一条时 **必须** 立即中止解包并清理临时目录：

| 校验项 | 强制规则 |
| :--- | :--- |
| 允许的 tar 条目类型 | **必须** 仅允许普通文件（`Regular`）与目录（`Directory`）；**严禁** 符号链接、硬链接、FIFO、字符/块设备及 PAX 路径覆写逃逸 |
| 路径安全 | **必须** 为规范 POSIX 相对路径；**严禁** 绝对路径（`/` 开头）、反斜杠 `\`、驱动器盘符 `:`、空路径段及 `..` 父目录段 |
| 最大条目总数 | **必须** `<= 64` |
| 单文件最大未压缩字节数 | **必须** `<= 1,073,741,824` 字节（`1024 MiB`） |
| 归档总未压缩字节数 | **必须** `<= 1,610,612,736` 字节（`1536 MiB`） |
| `COMPLETE` 体积上限 | **必须** `<= 65,536` 字节（`64 KiB`） |
| `manifest.json` 体积上限 | **必须** `<= 8,388,608` 字节（`8 MiB`） |
| `lexicon_rules.json` 体积上限 | **必须** `<= 4,194,304` 字节（`4 MiB`） |
| `weights.safetensors` 头体积上限 | **必须** `<= 16,777,216` 字节（`16 MiB`） |
| `sae_patch.safetensors` 体积上限 | **必须** `<= 16,777,216` 字节（`16 MiB`） |

### 2.4 `model_id` 合法性约束

`metadata.model_id` **必须** 同时满足以下全部条件：
1. 长度在 `1..=128` 字节之间；
2. **严禁** 以 `.` 或空格开头或结尾；
3. **严禁** 包含控制字符（`< 0x20` 或 `0x7F`）及以下任一字符：`/`、`\`、`:`、`*`、`?`、`"`、`<`、`>`、`|`；
4. 必须是单个普通路径段；
5. 取首 `.` 前的词干并转大写后，**严禁** 等于 Windows 保留设备名：`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`。

---

## 3. 提交锚点（`COMPLETE`）与清单规范（`manifest.json`）

### 3.1 `COMPLETE` 提交锚点

`COMPLETE` **必须** 为 UTF-8 编码的换行（`\n` 或 `\r\n`）分隔键值对文本文件，且 **必须** 包含以下两行（去除首尾空白后精确匹配）：

```text
spec=omp/2.0
manifest_sha256=<manifest.json 原文字节的 64 位小写十六进制 SHA-256>
```

- 消费者在解析 `manifest.json` 之前 **必须** 先计算磁盘上 `manifest.json` 原始字节的 SHA-256，并与 `COMPLETE` 中的 `manifest_sha256` 逐字节比对；不匹配时 **必须** 拒绝加载。
- 消费者在解析后 **必须** 校验 `COMPLETE` 中的版本号（`omp/2.0`）与 `manifest.json` 中的 `spec_version`（`"2.0"`）严格一致。

### 3.2 `manifest.json` 顶层字段定义

`manifest.json` **必须** 为 UTF-8 编码的 JSON 对象（不含 BOM）。

| 顶层字段 | JSON 类型 | 必需性 | 规范说明 |
| :--- | :--- | :---: | :--- |
| `spec_version` | `string` | **必需** | **必须** 固定为 `"2.0"` |
| `package_kind` | `string` | **可选** | 推荐显式写为 `"model"`（统一包信封兼容字段，省略时默认 `"model"`） |
| `min_runtime_version` | `string` | **必需** | 最低所需运行时 SemVer 2.0.0 版本号（如 `"0.5.0-rc.1"`） |
| `max_runtime_version` | `string \| null` | **可选** | 最高兼容运行时 SemVer 版本号；`null` 或省略表示不设上限 |
| `required_capabilities` | `string[]` | **必需** | 非空字符串数组，**必须** 包含 `"omp_v2_safetensors"` 与 `"olex_v1"`；消费者 **必须** 支持其中列出的每一项能力 |
| `syllable_scheme` | `string` | **可选** | 推荐写为 `"otoha_pinyin_v1"`（省略时默认 `"otoha_pinyin_v1"`），用于与外部 OLP/ORP 跨包对齐 |
| `metadata` | `object` | **必需** | 包身份与许可证元信息（见 §3.2.1） |
| `checkpoint_sha256` | `string` | **必需** | 64 位小写十六进制 SHA-256，标识源训练检查点（无独立检查点时可为 64 位零或确定性摘要） |
| `step` | `integer` | **可选** | 非负训练步数（默认 `0`） |
| `components` | `object` | **必需** | 神经权重部件声明（见 §3.2.2） |
| `arch` | `object` | **必需** | 显式模型架构与拓扑声明（见 §3.3） |
| `tokens` | `string[]` | **必需** | 汉字词表（长度 `V ∈ [16, 65536]`，见 §3.5.1） |
| `syllables` | `string[]` | **必需** | 音节词表（长度 `S >= 3`，见 §3.5.2） |
| `legal` | `object` | **必需** | 音节 ID 到合法汉字 ID 列表的映射（见 §3.5.3） |
| `engram` | `object \| null` | **可选** | 当 `arch.decoder.engram` 启用时 **必需**；定义解码端 Engram 哈希参数（见 §5.3） |
| `encoder_engram` | `object \| null` | **可选** | 当 `arch.encoder.engram` 启用时 **必需**；定义编码端 Engram 哈希参数（见 §5.3） |
| `context` | `object \| null` | **可选** | 当 `required_capabilities` 包含 `"context_v2"` 时 **必需**；定义前文编码器与分词表（见 §5.6） |
| `lexicon` | `object` | **必需** | 内置基础回退词库声明（非空对象，与外部 OLP v1.0 叠加/覆盖契约见 §3.6） |
| `recommended_decoding` | `object \| null` | **可选** | 模型推荐默认解码超参（`beam_width`, `beam_prune_gap`, `second_sentence_margin`, `multipath_primary_score_threshold`, `extra_syllable_penalty`） |
| `quantization` | `object \| null` | **可选** | 供人类与管理工具展示的量化摘要（非执行依据；运行时 **必须** 以 `weights.safetensors` 内实际张量名与 dtype 为准） |
| `extensions` | `object \| null` | **可选** | 供未来扩展使用的命名空间保留字段；未声明在 `required_capabilities` 中的未知扩展字段，消费者 **应当** 安全忽略 |

#### 3.2.1 `metadata` 对象

- `model_id`（`string`，**必需**）：符合 §2.4 规则的唯一标识。
- `display_name`（`string`，**必需**）：面向用户的可读名称（非空）。
- `version`（`string`，**应当**）：模型发布版本（如 `"2026.12.12-v2"`）。
- `license`（`string`，**必需**）：标准 SPDX 许可证表达式（神经权重与内嵌基础词库许可证相同时直接填写对应 SPDX，不同时使用组合表达式，如 `"Apache-2.0 AND GPL-3.0-or-later"`）。
- `architecture`（`string`，**可选**）：人类可读架构简称（如 `"7E4D-d256-ctx64"`）。
- `created_at`（`string`，**可选**）：RFC 3339 UTC 时间戳。
- `homepage`（`string`，**可选**）：项目或模型卡主页 URL。

#### 3.2.2 `components` 对象

```json
{
  "neural_license": "Apache-2.0",
  "weights": {
    "path": "weights.safetensors",
    "sha256": "<64-hex>",
    "size_bytes": 41943040,
    "format": "safetensors"
  }
}
```

- `components.neural_license`（`string`，**必需**）：神经权重的 SPDX 许可证标识。
- `components.weights`（`object`，**必需**）：
  - `path`：**必须** 通过 §2.3 路径安全校验，推荐固定为 `"weights.safetensors"`；
  - `format`：**必须** 为 `"safetensors"`；
  - `size_bytes`：**必须** 与磁盘文件实际字节长度精确相等；
  - `sha256`：**必须** 为 64 位小写十六进制字符串，且与文件原始字节的 SHA-256 精确匹配。

### 3.3 显式架构描述（`arch`）

OMP v2.0 使用显式分块的 `arch` 描述模型拓扑，消费者 **严禁** 通过猜测权重文件名推断结构。

```json
{
  "family": "otoha_seq2seq_v2",
  "hidden": 256,
  "vocab_size": 8004,
  "syllable_vocab_size": 419,
  "max_length": 64,
  "rope_base": 10000.0,
  "norm_eps": 1e-5,
  "rms_eps": 1e-6,
  "encoder": {
    "layers": 7,
    "heads": 4,
    "kv_heads": 4,
    "ffn_dim": 768,
    "norm": "layernorm",
    "activation": "swiglu",
    "qk_norm": false,
    "gated_attention": true,
    "value_residual": true,
    "conv_kernel": 5,
    "layer_mix": true,
    "engram_layer": 2
  },
  "decoder": {
    "layers": 4,
    "heads": 4,
    "kv_heads": 4,
    "ffn_dim": 768,
    "norm": "layernorm",
    "activation": "swiglu",
    "qk_norm": false,
    "gated_attention": true,
    "value_residual": true,
    "cross_alignment_radius": 0,
    "engram_layer": 1,
    "engram_mode": "dual_modal",
    "engram_max_ngram": 2,
    "engram_heads": 2
  }
}
```

#### 合法值与不变式约束
1. `arch.family`：当前标准值 **必须** 为 `"otoha_seq2seq_v2"`（未来独立双向重排器等新家族将使用新 `family` 标识并配套能力标签）。
2. 维度约束：
   - `arch.vocab_size == tokens.len()`，且 `16 <= vocab_size <= 65536`；
   - `arch.syllable_vocab_size == syllables.len()`，且 `syllable_vocab_size >= 3`；
   - `8 <= arch.max_length <= 256`；
   - `arch.hidden > 0`，`encoder.heads > 0`，`decoder.heads > 0`；
   - `arch.hidden % encoder.heads == 0`，`arch.hidden % decoder.heads == 0`；
   - 单头维度 `head_dim = hidden / heads` **必须** 为正偶数（RoPE 要求 `head_dim % 2 == 0`），且在当前规范下 **必须** `<= 128`；
   - `kv_heads` 若省略则默认等于 `heads`；若提供则 **必须** 满足 `kv_heads > 0` 且 `heads % kv_heads == 0`（当 `kv_heads < heads` 时 `required_capabilities` **必须** 包含 `"gqa"`）。
3. 归一化与激活：
   - `norm`：**必须** 为 `"layernorm"` 或 `"rmsnorm"`（使用 `"rmsnorm"` 时 `required_capabilities` **必须** 包含 `"rmsnorm"`）；
   - `activation`：**必须** 为 `"swiglu"`（未来扩展 `"geglu"` 等时需声明对应能力）；
   - `norm_eps` 默认 `1e-5`，`rms_eps` 默认 `1e-6`，`rope_base` 默认 `10000.0`（均 **必须** 为有限正数）。
4. 卷积与层混合：
   - `encoder.conv_kernel` 为 `0` 表示关闭深度卷积模块；大于 `0` 时 **必须** 为奇数（如 `3`、`5`），零填充宽度为 `floor(conv_kernel / 2)`；
   - `encoder.layers` **必须** 在 `1..=32` 内；`decoder.layers` **必须** 在 `1..=32` 内；
   - `engram_layer` 为 `-1` 表示关闭对应端 Engram；非负时 **必须** 满足 `0 <= engram_layer < layers`。

### 3.4 版本门禁与标准能力协商表

消费者在读取任何权重之前 **必须** 执行门禁检查：
1. **SemVer 2.0.0 比较**：仅比较 `MAJOR.MINOR.PATCH` 与预发布标识符（忽略 `+build`）；无预发布后缀高于同版本号的预发布版本（例如 `0.5.0 > 0.5.0-rc.1`）。
2. **版本边界**：**必须** 满足 `runtime_version >= min_runtime_version`；若 `max_runtime_version` 非空，**必须** 满足 `runtime_version <= max_runtime_version`。
3. **能力全集检查**：消费者 **必须** 支持 `required_capabilities` 中列出的全部能力；只要存在任意未知或不支持的能力标识，消费者 **必须** 拒绝加载并返回缺失能力列表。

| 能力标识 | 规范含义 | `OMP v2.0` 要求 |
| :--- | :--- | :--- |
| `omp_v2_safetensors` | 单文件 SafeTensors 原生权重容器与本规范张量命名 | **必需** |
| `decoder_engram_hanzi` | 解码端纯汉字多阶 n-gram Engram | 当 `decoder.engram_layer >= 0` 且 `engram_mode == "hanzi"` 时 **必需** |
| `decoder_engram_dual_modal` | 解码端双模态 Engram（汉字 2-gram + 汉字/当前拼音跨模态） | 当 `decoder.engram_layer >= 0` 且 `engram_mode == "dual_modal"` 时 **必需** |
| `encoder_engram` | 编码端多窗口纯拼音 Engram | 当 `encoder.engram_layer >= 0` 时 **必需** |
| `context_v2` | 增量因果前文编码器、`Null-KV` 0 号槽与前文跨注意力注入 | 当 `manifest.context != null` 时 **必需** |
| `gqa` | 分组查询注意力（`kv_heads < heads`） | 当任一模块 `kv_heads < heads` 时 **必需** |
| `rmsnorm` | 主干残差使用 RMSNorm 替代 LayerNorm | 当任一模块 `norm == "rmsnorm"` 时 **必需** |
| `olex_v1` | 模型包内置 `OLEX v1` 基础回退词库 | **必需**（OMP v2.0 强制要求提供 `manifest.lexicon` 与 `lexicon.olex`） |
| `lexicon_rules_v1` | 模型包内置 `lexicon_rules.json` 默认回退规则 | 仅当 `manifest.lexicon.rules_path != null` 时 **必需** |

### 3.5 词表、音节规范与合法读音约束

#### 3.5.1 `tokens[]` 词表
- `tokens[0..4]` **必须** 按顺序保留为四个特殊词元：`["[PAD]", "[BOS]", "[EOS]", "[UNK]"]` 或 `["<pad>", "<bos>", "<eos>", "<unk>"]`（即 `PAD=0, BOS=1, EOS=2, UNK=3`）。
- 索引 `4..V-1` 为普通候选输出词元（单汉字或单字符 UTF-8 字符串）。

#### 3.5.2 `syllables[]` 与 `otoha_pinyin_v1` 音节规范
- `syllables[0]` **必须** 为 `PAD` 占位，`syllables[1]` **必须** 为 `UNK` 占位。
- `syllables[2..S-1]` 为普通拼音音节，**必须** 遵循 `otoha_pinyin_v1` 归一化规则：
  1. 全部由小写 ASCII 字母 `a`–`z` 组成，不含声调符号或数字；
  2. `ü`、`u:` 统一写作 `v`（如 `nv`、`lv`、`nve`、`lve`）；
  3. `nue` 与 `lue` **必须** 归一化为 `nve` 与 `lve`；
  4. `j`/`q`/`x`/`y` 后的 `ü` 按标准汉语拼音写作 `u`（如 `ju`、`qu`、`xu`、`yu`、`jue`、`yuan`）。

#### 3.5.3 `legal` 约束映射
- `legal` 为 JSON 对象，键为十进制字符串形式的音节 ID（`2 <= sid < S`），值为该音节允许解码输出的合法汉字 `token_id` 整数数组。
- 每个数组 **必须** 非空，且全部元素 **必须** 满足 `4 <= tid < V`（严禁包含 `PAD/BOS/EOS/UNK`）。
- 为避免古音异读越狱，生产者 **应当** 在导出前对 `legal` 执行现代汉语读音清洗，同时 **必须** 保证词表内每个可输入汉字至少保留 1 个合法读音映射。

### 3.6 强制基础词库与独立词库包（OLP v1.0）/ 规则包（ORP v1.0）叠加契约

- OMP v2.0 定位于**自包含、开箱即用**的输入法模型交付包：`manifest.lexicon`（非空对象）、`lexicon.olex`、能力标签 `"olex_v1"` 以及 `LICENSE-LEXICON.txt` 均为 **必需（REQUIRED）**；消费者在加载 OMP v2.0 模型包时，若缺失 `manifest.lexicon`、`olex_v1` 能力或 `lexicon.olex` 校验失败，**必须** 拒绝加载。
- `manifest.lexicon` 的字段结构与完整性校验规则延续 OLEX 规范（`path`、`sha256`、`size_bytes`、`olex_version`、`required_sections`、`syllable_normalization: "otoha_pinyin_v1"`、`license`、可选 `rules_path`/`rules_sha256` 与 `policy`）。
- **与外部 `OLP v1.0` / `ORP v1.0` 的叠加与回退**：
  - 用户挂载独立 `OLP v1.0` 词库栈或 `ORP v1.0` 规则栈时，运行时通过 `LexiconStack` 自动以更高优先级覆盖或叠加在内置基础词库之上；
  - 当用户停用或卸载所有外部 `OLP v1.0` 词库包时，运行时无缝零开销回退到模型包内置的基础 `lexicon.olex`，保证单字、全拼切分与离线输入始终可用。
- **第三方纯 `Apache-2.0` 神经权重直取**：需要纯 `Apache-2.0` 集成（不引入 `GPL-3.0-or-later` 词库）的第三方商业项目、移动端或科研引擎，可以直接提取并消费包内独立的 `weights.safetensors`（连同 `arch`、`tokens`、`syllables`、`legal` 元数据）或上游发布的 BF16 源权重，在应用层接入自有非 GPL 词库或纯神经管线，无需受 GPL 词库条款约束。
- 无论内置还是外部词库，音节匹配 **必须** 按 `otoha_pinyin_v1` 字符串完成，严禁假设外部词库与模型包使用相同的音节整数 ID。

---

## 4. 单文件权重容器规范（`weights.safetensors`）

### 4.1 SafeTensors 二进制帧结构

`weights.safetensors` **必须** 严格遵循标准 SafeTensors 格式（全部多字节整数与浮点数均为 **小端序 Little-Endian**）：

```text
偏移 [0, 8)                    : u64_le header_len（必须 > 0 且 <= 16 MiB）
偏移 [8, 8 + header_len)       : UTF-8 JSON 对象（张量元数据目录 + 可选 "__metadata__"）
偏移 [8 + header_len, file_len): 原始张量字节数据区 data_section
```

头部 JSON 中除保留键 `"__metadata__"`（可选 `map<string, string>`）外，每个键为张量名称，其值 **必须** 为：
```json
{
  "dtype": "F32",
  "shape": [8004, 256],
  "data_offsets": [0, 8196096]
}
```
其中 `data_offsets = [begin, end]` 是相对于 `data_section` 起始处（即文件偏移 `8 + header_len`）的半开字节区间。

#### 支持的 `dtype` 定义

| `dtype` 字符串 | 位宽 / 字节数 | 编码语义 |
| :--- | :---: | :--- |
| `"F32"` | 32-bit / `4 B` | IEEE-754 binary32 小端浮点 |
| `"F16"` | 16-bit / `2 B` | IEEE-754 binary16 小端半精度浮点 |
| `"I8"` | 8-bit / `1 B` | 二进制补码有符号 8 位整数 `[-128, 127]` |
| `"U8"` | 8-bit / `1 B` | 无符号 8 位整数 `[0, 255]` |

#### 解析器强制校验规则
消费者在解析 `weights.safetensors` 时 **必须** 验证以下条件，任一失败即拒绝加载：
1. `file_len >= 8` 且 `8 + header_len <= file_len`（使用防溢出加法）；
2. `header_len <= 16,777,216`（`16 MiB`）；
3. 每个张量的 `begin <= end` 且 `end <= file_len - 8 - header_len`；
4. 用防溢出整数乘法计算 `elem_count = prod(shape)`，**必须** 满足 `elem_count * dtype_bytes == end - begin`；
5. 生产者 **应当** 将每个张量的 `begin` 偏移按至少 8 字节（推荐 64 字节）对齐，并用空格 `0x20` 补齐 JSON 尾部，同时 **严禁** 使任意两个张量的 `[begin, end)` 区间发生重叠。

### 4.2 线性层自描述量化约定

任意逻辑维度为 `K -> N`（输入特征数 `K`，输出通道数 `N`）、前缀为 `{p}` 的线性层 $y = x W + b$，在 `weights.safetensors` 中 **必须** 恰好采用以下三种表示之一（消费者按后缀存在性自动识别，禁止同一前缀同时存在多种权重张量）：

#### 4.2.1 方式 A：W8 逐通道对称量化（`INT8`）
- `{p}.qweight`：`dtype = "I8"`，`shape = [K, N]`（行主序，第 `k` 行第 `n` 列对应 `qweight[k * N + n]`）
- `{p}.scales`：`dtype = "F32"`，`shape = [N]`（逐输出通道正/非零缩放因子，有限浮点）
- `{p}.bias`（**可选**）：`dtype = "F32"`，`shape = [N]`（若不存在，视为全零偏置）

**精确反量化语义**：
$$W_{\text{eff}}[k, n] = \text{f32}(\text{qweight}[k, n]) \times \text{scales}[n], \quad k \in [0, K), \; n \in [0, N)$$
$$y[m, n] = \left(\sum_{k=0}^{K-1} x[m, k] \cdot W_{\text{eff}}[k, n]\right) + b[n]$$

*(生产者量化推荐公式：`scales[n] = max(|W[:, n]|) / 127.0`，全零列置 `scales[n] = 0.0`；`qweight[k, n] = clamp(round(W[k, n] / scales[n]), -127, 127)`。)*

#### 4.2.2 方式 B：W4G32 分组 32 对称 4-bit 量化（`Group-32 INT4`）
仅当 **`K >= 64` 且 `K % 32 == 0`** 时允许使用；不满足该条件的线性层（如小型 Engram 投影）**必须** 使用方式 A（W8）或方式 C（F32）。令分组数 $G = K / 32$：
- `{p}.qweight_w4g32`：`dtype = "U8"`，`shape = [N, G, 16]`
- `{p}.scales_g32`：`dtype = "F32"`，`shape = [N, G]`
- `{p}.bias`（**可选**）：`dtype = "F32"`，`shape = [N]`

**精确位打包与反量化语义**（字节内低/高 4 位顺序 **必须** 严格遵守）：
对于输出通道 $n \in [0, N)$、分组 $g \in [0, G)$、字节索引 $i \in [0, 16)$：
- 令字节 $B = \text{qweight\_w4g32}[n, g, i] \in [0, 255]$：
  - **低 4 位（低半字节）**对应组内偶数索引 $2i$（全局 $k = 32g + 2i$）：
    $$u_{\text{lo}} = B \ \& \ \text{0x0F} \in [0, 15], \quad q_{\text{lo}} = u_{\text{lo}} - 8 \in [-8, +7]$$
  - **高 4 位（高半字节）**对应组内奇数索引 $2i + 1$（全局 $k = 32g + 2i + 1$）：
    $$u_{\text{hi}} = (B \gg 4) \ \& \ \text{0x0F} \in [0, 15], \quad q_{\text{hi}} = u_{\text{hi}} - 8 \in [-8, +7]$$
- 对应等效浮点权重：
  $$W_{\text{eff}}[32g + 2i, n] = q_{\text{lo}} \times \text{scales\_g32}[n, g], \qquad W_{\text{eff}}[32g + 2i + 1, n] = q_{\text{hi}} \times \text{scales\_g32}[n, g]$$

*(生产者量化推荐公式：对称裁剪至 `[-7, +7]`，即 `scales_g32[n, g] = max(|W[32g:32(g+1), n]|) / 7.0`，`q = clamp(round(w / scale), -7, 7)`，存储 `u4 = q + 8 ∈ [1, 15]`，打包为 `B = u_lo | (u_hi << 4)`。)*

#### 4.2.3 方式 C：未量化 FP32 线性层（可选）
- `{p}.weight`：`dtype = "F32"`，`shape = [K, N]`（与 W8 一致，行主序 `[in_dim, out_dim]`，避免转置歧义）
- `{p}.bias`（**可选**）：`dtype = "F32"`，`shape = [N]`

### 4.3 Engram 查表自描述量化约定

任意逻辑形状为 `[R, D]`（`R` 行桶数、`D` 每头维度的偶数 `head_dim`）、前缀为 `{t}` 的 Engram 查表，**必须** 恰好采用以下三种表示之一：

1. **FP16 查表**：
   - `{t}.weight_f16`：`dtype = "F16"`，`shape = [R, D]`
   - 反量化：$E[r, d] = \text{f32}(\text{weight\_f16}[r, d])$。
2. **INT8-row 逐行对称量化**：
   - `{t}.weight_i8`：`dtype = "I8"`，`shape = [R, D]`
   - `{t}.scales_f16`：`dtype = "F16"`，`shape = [R]`
   - 反量化：$E[r, d] = \text{f32}(\text{weight\_i8}[r, d]) \times \text{f32}(\text{scales\_f16}[r])$。
3. **INT4-row 逐行对称量化**（要求 `D % 2 == 0`）：
   - `{t}.weight_i4`：`dtype = "U8"`，`shape = [R, D / 2]`
   - `{t}.scales_f16`：`dtype = "F16"`，`shape = [R]`
   - 位打包与反量化（与 W4G32 低/高半字节顺序完全一致）：对 $j \in [0, D/2)$，令 $B = \text{weight\_i4}[r, j]$：
     $$E[r, 2j] = ((B \ \& \ \text{0x0F}) - 8) \times \text{f32}(\text{scales\_f16}[r])$$
     $$E[r, 2j + 1] = (((B \gg 4) \ \& \ \text{0x0F}) - 8) \times \text{f32}(\text{scales\_f16}[r])$$

### 4.4 归一化张量约定

前缀为 `{n}`、维度为 `D` 的归一化层：
- 若 `norm == "layernorm"`：**必须** 同时提供 `{n}.weight`（`F32 [D]`）与 `{n}.bias`（`F32 [D]`）；
- 若 `norm == "rmsnorm"`：**必须** 提供 `{n}.weight`（`F32 [D]`），**严禁** 依赖 `{n}.bias`。

### 4.5 全模型规范张量命名总表（`family = "otoha_seq2seq_v2"`）

记号：`V = vocab_size`，`S = syllable_vocab_size`，`D = hidden`，`H_e = encoder.heads`，`KV_e = encoder.kv_heads`，`D_e = D / H_e`，`H_d = decoder.heads`，`KV_d = decoder.kv_heads`，`D_d = D / H_d`，`N_e = encoder.layers`，`N_d = decoder.layers`，`F_e = encoder.ffn_dim`，`F_d = decoder.ffn_dim`。表中标 `LINEAR(in -> out)` 表示遵守 §4.2，标 `NORM(dim)` 表示遵守 §4.4，标 `ENGRAM(R, d)` 表示遵守 §4.3。

#### A. 共享词表头
| 张量名 | 类型 / 维度 | 必需条件 |
| :--- | :--- | :--- |
| `lm_head.weight` | `F32 [V, D]` | **必需**（同时作为解码器输入 Token Embedding 与输出投影矩阵） |
| `lm_head.bias` | `F32 [V]` | **必需** |

#### B. 拼音编码器（`enc.*`）
| 张量名 | 类型 / 维度 | 必需条件 |
| :--- | :--- | :--- |
| `enc.embed.weight` | `F32 [S, D]` | **必需**（音节嵌入表） |
| `enc.layers.{i}.norm1.*` | `NORM(D)` | `i = 0..N_e-1` 必需 |
| `enc.layers.{i}.attn.qkv.*` | `LINEAR(D -> D + 2*KV_e*D_e)` | 必需（输出按 `[Q, K, V]` 顺序拼接） |
| `enc.layers.{i}.attn.gate.*` | `LINEAR(D -> D)` | 当 `encoder.gated_attention == true` 时必需（无偏置） |
| `enc.layers.{i}.attn.out.*` | `LINEAR(D -> D)` | 必需 |
| `enc.layers.{i}.attn.v_res_alpha` | `F32 [KV_e]` | 当 `encoder.value_residual == true` 且 `i >= 1` 时必需（**必须** 为已施加 `sigmoid` 后的混合系数 $\alpha \in [0, 1]$） |
| `enc.layers.{i}.conv.norm.*` | `NORM(D)` | 当 `encoder.conv_kernel > 0` 时必需 |
| `enc.layers.{i}.conv.up.*` | `LINEAR(D -> 2*D)` | 当 `encoder.conv_kernel > 0` 时必需 |
| `enc.layers.{i}.conv.dw.weight` | `F32 [conv_kernel, D]` | 当 `encoder.conv_kernel > 0` 时必需（**注意已预转置为 `[kernel, hidden]`**） |
| `enc.layers.{i}.conv.dw.bias` | `F32 [D]` | 当 `encoder.conv_kernel > 0` 时必需 |
| `enc.layers.{i}.conv.down.*` | `LINEAR(D -> D)` | 当 `encoder.conv_kernel > 0` 时必需 |
| `enc.layers.{i}.norm2.*` | `NORM(D)` | 必需 |
| `enc.layers.{i}.ffn.gate_up.*` | `LINEAR(D -> 2*F_e)` | 必需（前 `F_e` 为 gate，后 `F_e` 为 up） |
| `enc.layers.{i}.ffn.down.*` | `LINEAR(F_e -> D)` | 必需 |
| `enc.engram.table.*` | `ENGRAM(R_enc, d_ee)` | 当 `encoder.engram_layer >= 0` 时必需 |
| `enc.engram.keys.{w}.*` | `LINEAR(heads_ee*d_ee -> D)` | `w = 0..len(windows)-1` 必需 |
| `enc.engram.values.{w}.*` | `LINEAR(heads_ee*d_ee -> D)` | `w = 0..len(windows)-1` 必需 |
| `enc.engram.query_norms.{w}.weight` | `F32 [D]` | 必需（无偏置 RMSNorm 权重） |
| `enc.engram.key_norms.{w}.weight` | `F32 [D]` | 必需（无偏置 RMSNorm 权重） |
| `enc.ctx_inj.{l}.norm_q.*` | `NORM(D)` | 当 `l ∈ context.enc_ctx_layers` 时必需 |
| `enc.ctx_inj.{l}.q_proj.*` | `LINEAR(D -> D)` | 当 `l ∈ context.enc_ctx_layers` 时必需 |
| `enc.ctx_inj.{l}.out_proj.*` | `LINEAR(D -> D)` | 当 `l ∈ context.enc_ctx_layers` 时必需 |
| `enc.ctx_inj.{l}.ctx_gate` | `F32 [D]` | **可选**；若提供为已施加 `tanh` 的逐通道门控向量，运行时加载期折叠至 `out_proj`；若导出期已折叠则省略 |
| `enc.final_norm.*` | `NORM(D)` | 必需 |
| `enc.layer_mix.aligned` | `F32 [N_e]` | 当 `encoder.layer_mix == true` 时必需（已 `softmax` 的归一化权重） |
| `enc.layer_mix.dec.{j}` | `F32 [N_e]` | 当 `encoder.layer_mix == true` 时对 `j = 0..N_d-1` 必需 |
| `enc.source_in.*` | `LINEAR(D -> D)` | 必需 |
| `enc.source_gate` | `F32 [D]` | **可选**；若提供为原始 logit，运行时加载期施加 `sigmoid` 并折叠至 `source_in`；若导出期已折叠则省略 |
| `enc.cross_kv.{j}.*` | `LINEAR(D -> 2*KV_d*D_d)` | `j = 0..N_d-1` 必需（输出按 `[K, V]` 拼接） |

#### C. 自回归解码器（`dec.*`）
| 张量名 | 类型 / 维度 | 必需条件 |
| :--- | :--- | :--- |
| `dec.layers.{j}.norm1.*` | `NORM(D)` | `j = 0..N_d-1` 必需 |
| `dec.layers.{j}.self_attn.qkv.*` | `LINEAR(D -> D + 2*KV_d*D_d)` | 必需 |
| `dec.layers.{j}.self_attn.gate.*` | `LINEAR(D -> D)` | 当 `decoder.gated_attention == true` 时必需 |
| `dec.layers.{j}.self_attn.out.*` | `LINEAR(D -> D)` | 必需 |
| `dec.layers.{j}.self_attn.v_res_alpha` | `F32 [KV_d]` | 当 `decoder.value_residual == true` 且 `j >= 1` 时必需（已 `sigmoid`） |
| `dec.layers.{j}.norm_ca.*` | `NORM(D)` | 必需 |
| `dec.layers.{j}.cross_attn.q.*` | `LINEAR(D -> D)` | 必需 |
| `dec.layers.{j}.cross_attn.gate.*` | `LINEAR(D -> D)` | 当 `decoder.gated_attention == true` 时必需 |
| `dec.layers.{j}.cross_attn.out.*` | `LINEAR(D -> D)` | 必需 |
| `dec.layers.{j}.cross_attn.align_bias` | `F32 [H_d, 2*R+1]` | 当 `decoder.cross_alignment_radius = R > 0` 时必需 |
| `dec.layers.{j}.norm2.*` | `NORM(D)` | 必需 |
| `dec.layers.{j}.ffn.gate_up.*` | `LINEAR(D -> 2*F_d)` | 必需 |
| `dec.layers.{j}.ffn.down.*` | `LINEAR(F_d -> D)` | 必需 |
| `dec.engram.table.*` | `ENGRAM(R_dec, d_de)` | 当 `decoder.engram_layer >= 0` 时必需 |
| `dec.engram.hanzi_{key,value}.*` | `LINEAR(heads_de*d_de -> D)` | 当 `engram_mode == "dual_modal"` 时必需 |
| `dec.engram.hanzi_{query_norm,key_norm}.weight` | `F32 [D]` | 当 `engram_mode == "dual_modal"` 时必需 |
| `dec.engram.cross_{key,value}.*` | `LINEAR(heads_de*d_de -> D)` | 当 `engram_mode == "dual_modal"` 时必需 |
| `dec.engram.cross_{query_norm,key_norm}.weight` | `F32 [D]` | 当 `engram_mode == "dual_modal"` 时必需 |
| `dec.engram.{key,value}.*` + `{query_norm,key_norm}.weight` | 同上 | 当 `engram_mode == "hanzi"` 时必需（输入维 `(max_ngram-1)*heads_de*d_de`） |
| `dec.ctx_inj.{l}.{norm_q,q_proj,out_proj,ctx_gate?}` | 同编码器前文注入 | 当 `l ∈ context.dec_ctx_layers` 时必需 |
| `dec.final_norm.*` | `NORM(D)` | 必需 |

#### D. 因果前文编码器（`ctx_cenc.*`，仅当 `manifest.context != null` 时必需）
记 `D_c = context.ctx_hidden`，`H_c = context.ctx_heads`，`F_c = context.ctx_ffn`，`L_c = context.ctx_layers`，`E_v = context.extra_tokens.len()`：

| 张量名 | 类型 / 维度 | 必需条件 |
| :--- | :--- | :--- |
| `ctx_cenc.extra_embed` | `F32 [E_v, D_c]` | 必需（扩展标点与控制符嵌入，维度为 `ctx_hidden`） |
| `ctx_cenc.in_proj.*` | `LINEAR(D -> D_c)` | 当 `D_c != D` 时必需；当 `D_c == D` 时可选 |
| `ctx_cenc.null_k` | `F32 [N_inj, KV_ctx, D_d]` | 当 `context.cross_attn_null_kv == true` 时必需；第 0 维按 `enc_ctx_layers` 接 `dec_ctx_layers` 顺序排列 |
| `ctx_cenc.layers.{k}.norm1.*` | `NORM(D_c)` | `k = 0..L_c-1` 必需 |
| `ctx_cenc.layers.{k}.attn.{qkv,gate,out}.*` | `LINEAR`（`qkv: D_c->3*D_c`, `gate/out: D_c->D_c`） | 必需 |
| `ctx_cenc.layers.{k}.norm2.*` | `NORM(D_c)` | 必需 |
| `ctx_cenc.layers.{k}.ffn.{gate_up,down}.*` | `LINEAR(D_c->2*F_c)` / `LINEAR(F_c->D_c)` | 必需 |
| `ctx_cenc.final_norm.*` | `NORM(D_c)` | 必需 |
| `ctx_cenc.enc_kv_projs.{l}.*` | `LINEAR(D_c -> 2*KV_e*D_e)` | 对每个 `l ∈ context.enc_ctx_layers` 必需 |
| `ctx_cenc.dec_kv_projs.{l}.*` | `LINEAR(D_c -> 2*KV_d*D_d)` | 对每个 `l ∈ context.dec_ctx_layers` 必需（若启用共享解码前文 KV，可用 `ctx_cenc.shared_dec_kv_proj.*` 替代） |

*(说明：RoPE 的 `cos`/`sin` 表由 §5.2 公式在加载期确定性计算，**严禁** 作为必需张量写入 `weights.safetensors`。)*

---

## 5. 规范前向计算语义

任何合规消费者对于同一模型包与输入，其浮点输出 **应当** 与以下参考算子及执行顺序等价（允许因量化与浮点融合乘加产生合理数值容差）。标准算子直接引用 **PyTorch 2.x（`torch.nn.functional`）** 与 **ONNX** 的规范语义；仅对框架间存在歧义或 Otoha 专有的机制给出显式定义。

### 5.1 标准基础算子参考表

| 算子名称 | 参考规范与等价实现 | 本规范额外约束 / 布局说明 |
| :--- | :--- | :--- |
| **Linear** | `torch.nn.functional.linear` / ONNX `Gemm` | `weights.safetensors` 中线性权重逻辑形状为 `[K, N]`（即 `x @ W_eff + b`，无需再转置） |
| **LayerNorm** | `torch.nn.functional.layer_norm` / ONNX `LayerNormalization` | `eps = norm_eps`（默认 `1e-5`），`elementwise_affine = True` |
| **RMSNorm** | `torch.nn.functional.rms_norm` / ONNX `RMSNormalization` | `eps = rms_eps`（默认 `1e-6`）；用于 `qk_norm` 的 `UnitRMSNorm` 取 `weight = None`（等价 `w ≡ 1`） |
| **Sigmoid / SiLU** | `torch.sigmoid`、`torch.nn.functional.silu` | — |
| **GLU** | `torch.nn.functional.glu(x, dim=-1)` | 将 `2D` 末维平分为前 `D`（值）与后 `D`（门控），输出 `a * sigmoid(b)` |
| **SwiGLU** | 与 HuggingFace `transformers` 的 `LlamaMLP` 一致 | `gate_up` 输出 `2F` 末维平分为前 `F`（`gate`）与后 `F`（`up`），输出 `silu(gate) * up` |
| **SDPA / GQA** | `torch.nn.functional.scaled_dot_product_attention(..., enable_gqa=True)` | 默认缩放 `1 / sqrt(head_dim)`；增量解码自注意力为因果掩码，编码器自注意力无掩码 |
| **Depthwise Conv1D** | `torch.nn.functional.conv1d(..., groups=D, stride=1, padding=K_c // 2)` | 沿序列时间维执行；SafeTensors 中 `conv.dw.weight` 预存为 `[K_c, D]`，对应 PyTorch 权重的 `transpose(0, 1).unsqueeze(1)`（即 `[D, 1, K_c]`） |
| **LogSoftmax** | `torch.nn.functional.log_softmax(..., dim=-1)` | 仅在当前位置音节的合法汉字子集 `legal[sid]` 上执行受限归一化 |

### 5.2 旋转位置编码（RoPE：必须采用交错配对布局）

> **跨框架防歧义提示**：HuggingFace `transformers` 中 LLaMA/Qwen 默认使用前后半拆分（split-half / `rotate_half`），而 **Otoha 采用 GPT-J / 复数乘法（`torch.polar`）风格的偶奇相邻交错配对（interleaved）**。二者数学上不等价，实现者 **严禁** 混用。

- 频率定义与标准 RoPE（Su et al., 2021）一致：`inv_freq[i] = rope_base ** (-2 * i / head_dim)`（`i = 0 .. head_dim/2 - 1`），位置 `p` 的角度为 `p * inv_freq`。
- 旋转配对方式等价于 PyTorch 复数旋转：将每个注意力头向量重塑为 `[..., head_dim / 2, 2]`（即相邻偶奇对 `(2i, 2i+1)`），按标准复数乘法 `(re + j·im) * (cos + j·sin)` 旋转后展平回 `head_dim`。

### 5.3 Engram 哈希与门控残差（Otoha 专有算子）

标准深度学习框架中无等价内置算子，消费者 **必须** 严格按以下确定性整数与浮点语义实现：

- **通用整数哈希约定**：所有乘法 **必须** 为 64 位有符号整数二进制补码环绕乘法（Rust `i64::wrapping_mul`），各阶结果按位异或（`^`）组合后，取 **非负欧几里得余数**（Rust `i64::rem_euclid(bucket)`，保证结果落在 `[0, bucket - 1]`，注意不要直接用 C/Rust 的截断 `%`），最后加上列偏移 `offsets[c]` 得到查表行号。
- **编码端多窗口拼音哈希（`encoder_engram`）**：
  - 边界哨兵固定为 `BOS_enc = S`（`syllables.len()`）、`EOS_enc = S + 1`；
  - 对位置 `t ∈ [0, T)`、窗口 `w`（相对偏移 `windows[w]`）、哈希头 `h ∈ [0, H_ee)`，越界左侧取 `BOS_enc`、右侧取 `EOS_enc`，以 `coefficients[h][r]` 乘加异或，按列号 `c = w * H_ee + h` 取模加偏移。
- **解码端双模态哈希（`engram.mode == "dual_modal"`）**：
  - 第 `t` 步输入词元 `lag0 = tok`（`t=0` 时为 `1 (BOS)`），`lag1` 在 `t=0` 时为 `0`、`t=1` 时为 `1 (BOS)`、`t>=2` 时为已生成历史 `hist[t-2]`，当前位置音节为 `curr_syl = source[t]`；
  - **汉字分支**（前 `H_de` 列，`c = h`）：哈希 `(lag0, lag1)`；**在 `t == 0` 时必须置零跳过**；
  - **跨模态分支**（后 `H_de` 列，`c = H_de + h`）：哈希 `(lag0, curr_syl)`。
- **解码端纯汉字多阶哈希（`engram.mode == "hanzi"`）**：
  - 对阶数 `o ∈ [2, max_ngram]`、头 `h ∈ [0, H_de)`，按列 `c = (o - 2) * H_de + h` 对 `[lag(0), ..., lag(o-1)]`（历史不足处首字前补 `1 (BOS)`、步 0 左侧补 `0`）执行上述哈希。
- **签名平方根门控残差注入**：
  - 对每个分支，将各头查表向量拼接为 `m`（长度 `H_e * d_e`），经线性投影得 `k = K(m)` 与 `v = V(m)`；
  - 基于进入本层前的原始隐状态 `x_orig` 计算标量门控：
    ```python
    d = (rms_norm(x_orig, w_q) * rms_norm(k, w_k)).sum(dim=-1, keepdim=True) / math.sqrt(D)
    g = torch.sigmoid(torch.sign(d) * torch.sqrt(d.abs().clamp_min(1e-6)))
    ```
  - 同一层的全部并行分支 **必须** 基于同一份未修改的 `x_orig` 分别计算 `g_b * v_b`，再一并累加：`x = x_orig + sum(g_b * v_b)`。

### 5.4 拼音编码器（Encoder）执行顺序

给定音节序列 `source[0..T-1]`（`1 <= T <= max_length`）：
1. **词元嵌入**：`x = F.embedding(source, enc.embed.weight)`。
2. 对每一层 `i = 0 .. N_e - 1`：
   - **可选编码器 Engram**：若 `i == encoder.engram_layer`，按 §5.3 累加全部窗口残差；
   - **双向自注意力**：
     - `Norm1(x)` → `attn.qkv`（按 `[Q, K, V]` 切分）与可选 `attn.gate`；
     - 可选 `UnitRMSNorm(Q, K)` → 对位置 `0..T-1` 的 `Q, K` 施加交错 RoPE（§5.2）；
     - **Value Residual**：`i == 0` 缓存 `V0 = V`；`i >= 1` 且启用时按头线性插值 `V = (1 - alpha) * V + alpha * V0`；
     - 执行非因果 SDPA（支持 GQA）→ 若 `gated_attention` 则乘以 `sigmoid(gate)` → `attn.out` 残差更新；
   - **可选深度可分离卷积**（`conv_kernel > 0`）：`x += conv.down(silu(dw_conv1d(glu(conv.up(conv.norm(x))))))`；
   - **前馈网络**：`x += ffn.down(swiglu(ffn.gate_up(Norm2(x))))`；
   - **可选前文注入**（`i ∈ context.enc_ctx_layers`）：
     - `q_ctx = q_proj(norm_q(x))`（**不施加 RoPE**），与前文 KV 槽（长度 `1 + C`，0 号槽为 `Null-KV`）执行 SDPA，输出经 `out_proj(y) * ctx_gate` 叠加到 `x`；当 `C == 0` 且 `out_proj` 无偏置时输出恒为零，可跳过。
   - 若启用 `layer_mix`，缓存本层输出 `x_out[i] = x`。
3. **编码输出投影**：
   - 若 `layer_mix == true`：用 `enc.layer_mix.aligned` 与 `enc.layer_mix.dec.{j}` 对 `x_out[0..N_e-1]` 加权求和分别得 `m_align` 与各解码层输入 `m_j`；否则均取末层输出 `x_out[N_e - 1]`；
   - 对齐投影：`aligned_proj = source_in(enc.final_norm(m_align)) * sigmoid(source_gate)`；
   - 跨注意力 KV：对 `enc.final_norm(m_j)` 经 `enc.cross_kv.{j}` 投影并拆分为 `K_j, V_j`；对 `K_j` 施加可选 `UnitRMSNorm` 与位置 `0..T-1` 的交错 RoPE（`V_j` 不施加 RoPE）。

### 5.5 自回归解码器（Decoder）单步执行顺序

在解码步 `p ∈ [0, T)`、束宽 `B`、各束上一步词元 `prev_tok[b]`（步 `0` 为 `1 (BOS)`）：
1. **步输入构造**：`x[b] = lm_head.weight[prev_tok[b]] + aligned_proj[p]`。
2. 对每一层 `j = 0 .. N_d - 1`：
   - **可选解码器 Engram**：若 `j == decoder.engram_layer`，按 §5.3 注入残差；
   - **增量因果自注意力**：`Norm1` → `self_attn.qkv`（+ 可选 `gate`）→ 可选 `value_residual` 混合 `V_p` → 可选 `UnitRMSNorm(Q_p, K_p)` → 位置 `p` 的交错 RoPE → 追加 `K_p, V_p` 至本束 KV 缓存并对 `[0..=p]` 执行 SDPA → 可选 `sigmoid(gate)` → `self_attn.out` 残差；
   - **拼音跨注意力**：`norm_ca` → `cross_attn.q`（+ 可选 `gate`）→ 可选 `UnitRMSNorm(Q_ca)` → 位置 `p` 的交错 RoPE → 与编码器 `cross_k[j], cross_v[j]` 执行 SDPA（若 `cross_alignment_radius = R > 0`，向注意力 logits 叠加 `align_bias[h, clamp(s - p, -R, R) + R]`）→ 可选 `sigmoid(gate)` → `cross_attn.out` 残差；
   - **前馈网络**：`x += ffn.down(swiglu(ffn.gate_up(Norm2(x))))`；
   - **可选前文注入**：`j ∈ context.dec_ctx_layers` 时执行与编码器相同的前文跨注意力注入（不施加 RoPE）。
3. **受限输出投影**：
   - `h_final = dec.final_norm(x)`；
   - 仅取当前音节合法集合 `C_p = legal[source[p]]`（开启模糊音时取模糊音节并集并叠加先验惩罚），计算受限行切片线性投影 `logits = h_final @ lm_head.weight[C_p].T + lm_head.bias[C_p]`，再经 `F.log_softmax(logits, dim=-1)` 得合法候选对数概率。

### 5.6 因果前文编码器（`context_v2`）与分词规范

当 `manifest.context` 非空且 `required_capabilities` 包含 `"context_v2"` 时生效。

#### 5.6.1 前文扩展词表与分词规则
扩展前文 ID 空间为 `0 .. base_vocab_size + extra_tokens.len() - 1`（`base_vocab_size == tokens.len()`）：
- 扫描 UTF-8 前文字符串（从左到右）：
  1. 遇字面标记 `<HARD_BREAK>`：**必须** 清空此前全部已编码 ID 并继续扫描后续文本；
  2. 遇 `<TURN>` / `<NUM>` / `<EN>` / `<OTHER>`：映射至 `extra_tokens` 中对应索引（`<NUM>` / `<EN>` / `<OTHER>` 连续重复时合并为单个标记）；
  3. 字符命中 `tokens[4..V]`：输出对应基础 ID；否则若经繁转简映射命中 `tokens[4..V]`，输出简体对应基础 ID；
  4. 空白字符：`\n` 若在 `extra_tokens` 中则输出（连续换行去重），其余空白忽略；
  5. 连续 ASCII 数字序列（含 `.`, `%`, `,`, `-`）：整体折叠为单个 `<NUM>`；
  6. 连续 ASCII 字母数字序列（含 `_`, `+`, `#`）：整体折叠为单个 `<EN>`；
  7. 标点字符：先查 `extra_tokens` 前 28 项，并按以下标准别名表归一：
     `(`→`（`、`)`→`）`、`「`→`“`、`」`→`”`、`『`→`‘`、`』`→`’`、`–`/`－`→`-`、`．`→`.`、`｡`→`。`、`､`→`、`、`"`→`“`、`'`→`‘`（连续相同标点合并为 1 个）；
  8. 其余未知字符：折叠为单个 `<OTHER>`（连续合并）。
- 截断至末尾至多 `max_ctx_len` 个 token（增量缓存实现 **推荐** 采用 `[48, 64]` 迟滞滑窗以降低长文档重编码频率）。

#### 5.6.2 增量因果前文编码前向与 `Null-KV` 0 号槽
给定新增片段 IDs `new_ids[0..ΔC-1]` 与已有前缀长度 `past_len`（要求 `past_len + ΔC <= max_ctx_len`）：
1. **输入嵌入**：对 `tid < base_vocab_size` 取 `lm_head.weight[tid]` 并经可选 `ctx_cenc.in_proj` 映射至 `ctx_hidden`；对 `tid >= base_vocab_size` 直接以 `ctx_cenc.extra_embed[tid - base_vocab_size]` 覆盖该位置向量。
2. **因果 Transformer 层**（`k = 0..ctx_layers-1`）：Pre-LN → `qkv` + `gate` → 对位置 `past_len + t` 的 $Q, K$ 施加 RoPE → 将 $K, V$ 追加至本层因果缓存并执行严格因果注意力（仅看 `[0..=past_len+t]`）→ `sigmoid(gate)` → `out` 残差 → Pre-LN + SwiGLU FFN 残差。
3. **跨层 KV 投影**：经 `ctx_cenc.final_norm` 后，分别通过 `ctx_cenc.enc_kv_projs.{l}` 与 `ctx_cenc.dec_kv_projs.{l}` 投影并按头拆分为新增的 `K/V`（**不施加 RoPE**）。
4. **`Null-KV` 0 号槽**：若 `cross_attn_null_kv == true`，各注入层前文 KV 缓冲的 **0 号槽** 固化为 `K[0] = ctx_cenc.null_k[inj_idx]`、`V[0] = 0`；实际有效前文 KV 从 1 号槽起连续存放（总槽数 `1 + C`）。

### 5.7 可选稀疏 `JumpReLU` 特征定制补丁（`sae_patch.safetensors`）

为支持面向 AI Agent 与高级用户的机械可解释性（BatchTopK SAE）精准个性化定制，OMP v2.0 定义了可选的 **稀疏 `JumpReLU` 特征补丁** 格式 `sae_patch.safetensors`。该补丁按 `model_id` 与 `checkpoint_sha256` 严格单模型绑定（绝不跨模型复用），既可随定制模型包内嵌于目录根目录，也可在 Otoha Studio「推理引擎」页或通过 `otohactl model patch import <path>` 独立热挂载与切换；未加载补丁时运行时零额外开销。

#### 5.7.1 元数据绑定与安全约束
- 文件采用标准 SafeTensors 容器（与 §4.1 相同），总体积 **必须** `<= 16 MiB`。
- 头部 `__metadata__` **必须** 包含以下字段：
  - `"format"`：**必须** 固定为 `"otoha_sae_patch/1.0"`；
  - `"checkpoint_sha256"`：64 位小写十六进制，加载时 **必须** 与当前模型 `manifest.checkpoint_sha256` 逐字节一致；不匹配时消费者 **必须** 拒绝挂载该补丁，防止将不同权重的 SAE 方向误用到当前模型；
  - `"patch_name"`：补丁可读名称；
  - `"edits_json"`：紧凑 JSON 字符串格式的编辑审计记录。

#### 5.7.2 六大因果位点与张量约定
补丁支持在 6 个固定规范位点挂载稀疏干预，每个启用位点允许 $1 \le r \le 32$ 条编辑特征（记对应位点维度为 $d$）：

| 位点键名（`<site>`） | 模型挂接位置与语义 | 维度 $d$ |
| :--- | :--- | :--- |
| `ctx_enc_last` | 因果前文编码器 `final_norm` 后、`enc_kv_projs`/`dec_kv_projs` 前的逐有效前文 token 隐状态 `h_buf`（`h_buf += dy`） | `context.ctx_hidden` |
| `enc_ctx_inj` | 拼音编码器末个前文注入层（`enc_ctx_layers[-1]`）的子层增量 `delta = out_proj(attn_out)`（仅当 `ctx_slots > 1` 或 `out_proj` 含偏置时触发，`x_buf += delta + dy`） | `arch.hidden` |
| `dec_ctx_1` | 解码器第 1 层前文注入子层增量 `delta`（条件同上，`x_buf += delta + dy`） | `arch.hidden` |
| `dec_ctx_3` | 解码器第 3 层前文注入子层增量 `delta`（条件同上，`x_buf += delta + dy`） | `arch.hidden` |
| `dec_ffn_last` | 解码器末层（`decoder.layers - 1`）FFN 子层增量 `delta = ffn.down(ffn_act)`（`x_buf += delta + dy`） | `arch.hidden` |
| `dec_engram` | 解码器 Engram 注入层的门控残差增量 `delta = x_after_engram - x_before_engram`（`x_buf += dy`） | `arch.hidden` |

对每个启用的位点 `<site>`，补丁中 **必须** 同时提供以下 6 个 C 连续 `F32` 张量（未启用的位点直接省略）：
- `<site>.w_enc`：`F32 [r, d]`（原始残差量纲下的所选特征编码器行向量）
- `<site>.eff_bias`：`F32 [r]`（离线预折叠偏置 `b_enc - W_enc @ b_dec`）
- `<site>.threshold`：`F32 [r]`（非负标定 JumpReLU 触发阈值 $\tau_i \ge 0$，含可选 `threshold_offset`）
- `<site>.w_dec`：`F32 [r, d]`（原始残差量纲下的所选特征解码器方向向量）
- `<site>.scale`：`F32 [r]`（乘性缩放系数 $\beta_i$，设 `-1.0` 且 `shift = 0.0` 即在触发时精确消融该特征）
- `<site>.shift`：`F32 [r]`（加性偏置系数 $\gamma_i$）

#### 5.7.3 精确前向干预语义
在对应位点的原始输入向量 $y \in \mathbb{R}^d$ 上（只读读取未修改的 $y$，保证同位点多条特征严格顺序无关），对每条特征 $i \in [0, r)$：
$$z_i = w_{\text{enc}, i}^\top y + \text{eff\_bias}_i$$
$$\text{if } z_i > \text{threshold}_i: \quad \Delta y \mathrel{+}= (\text{scale}_i \cdot z_i + \text{shift}_i) \cdot w_{\text{dec}, i}$$
计算完该位点全部特征后统一施加残差 $\Delta y$（`ctx_enc_last` 施加到 `h_buf`，其余 5 个子层增量位点叠加为 `x_buf += delta + dy`）。当所有特征均满足 $z_i \le \text{threshold}_i$ 时，输出严格零扰动（$\Delta y \equiv 0$）。

---

## 6. 许可证披露与合规验证清单

### 6.1 许可证披露要求
- OMP v2.0 完整模型包强制内嵌 `lexicon.olex`：当神经权重与词库许可证相同时，`metadata.license` **必须** 等于 `components.neural_license`；当内嵌不同许可证的 `lexicon.olex` 时（如官方包的 `Apache-2.0` 神经权重 + `GPL-3.0-or-later` 词库），`metadata.license` **必须** 使用标准 SPDX 组合表达式（`"Apache-2.0 AND GPL-3.0-or-later"`），且归档内 **必须** 附带 `LICENSE-NEURAL.txt`、`LICENSE-LEXICON.txt` 与 `NOTICE`。
- 第三方若仅按 `Apache-2.0` 消费神经权重，可直接提取 `weights.safetensors` 与词表/架构元数据，不携带 `lexicon.olex`。

### 6.2 生产者发布前一致性验收测试（Conformance Checklist）

任意第三方或官方生产者发布 OMP v2.0 模型包前，**必须** 验证通过以下 8 项检查：

1. **归档安全检验**：验证 `.omp` 可被流式解包且无路径穿越、符号链接或体积超限；
2. **三级哈希检验**：`COMPLETE` → `manifest.json` → `weights.safetensors` 与必需 `lexicon.olex` 全部 SHA-256 精确匹配（若内嵌 `sae_patch.safetensors`，须验证其 `checkpoint_sha256` 绑定一致）；
3. **SafeTensors 结构校验**：全部声明的必需张量存在、dtype 与 shape 精确符合 §4.5、无偏移越界或重叠；
4. **0-ctx 数值等价检验**：FP32 参考导出包与 PyTorch 原模型在 `ctx = None` 下整句 logits 最大绝对误差 `< 1e-4`；
5. **前文增量与退格等价检验**：冷预填 `7` token 与分块 `4 + 3` 追加及退格截断回 `4` token 的注入 KV 误差 `< 1e-5`；
6. **多束批处理等价检验**：`beam = 3` 与 `beam = 5` 批处理解码与逐束 `beam = 1` 误差 `< 1e-4`；
7. **量化包质量检验**：W8 / W4G32 / INT8-row / INT4-row 量化包在标准评测集上无 NaN、无覆盖率下降且 Top-1 精度在预期容差内；
8. **非法包拒收检验**：篡改 `manifest.json` 任意 1 字节、缺失 `manifest.lexicon` / `olex_v1`、修改 `required_capabilities` 塞入未知能力或截断 `weights.safetensors` 时，消费者 **必须** 明确报错拒绝加载。
