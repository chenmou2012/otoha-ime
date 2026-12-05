---
title: "ORP v1.0 可编程规则包规范"
description: "Otoha 规则包规范（ORP v1.0）：零副作用离线实用工具箱、日期货币换算、自定义符号与候选增强规则标准。"
---

<!-- 自动同步自仓库 docs/RULE_STANDARD_V1.md，请修改源文件后运行 pnpm sync -->
# Otoha Rule Package Standard v1.0（ORP v1.0）可编程规则包规范

> 本文与仓库 [`docs/RULE_STANDARD_V1.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/RULE_STANDARD_V1.md) 单源同步。配套 JSON Schema 见 [`schema/otoha-rule-manifest-v1.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-rule-manifest-v1.schema.json)。


- **文档编号**：`ORP-SPEC-1.0`
- **文档状态**：正式规范（Final）
- **规范标识**：`orp/1.0`（脚本运行时方言 `rhai_otoha_v1`）
- **适用对象**：规则包作者与打包工具（生产者，Producer）以及 `otoha-runtime`（OtohaRT）与任何兼容输入法运行时（消费者，Consumer）
- **设计目标**：为 Otoha 输入法建立一套**图灵完备、零 FFI 跨语言开销、强沙箱隔离且权限最小化**的可编程规则包标准，使开发者能够以纯 Rhai 脚本灵活参与拼音切分、神经网络句级偏置注入、候选重排改写与上屏后处理（如句尾语气词偏好、领域场景加权、日期/颜文字模板展开、中英自动加空格等），同时确保单包内部可模块化组织多个脚本而**严禁跨 ORP 包共享状态或代码**。

---

## 1. 术语与职责边界

### 1.1 RFC 2119 / RFC 8174 关键词
本文档中的 **必须（MUST）**、**严禁（MUST NOT）**、**必需（REQUIRED）**、**应当（SHOULD）**、**不应当（SHOULD NOT）**、**推荐（RECOMMENDED）**、**可以（MAY）** 与 **可选（OPTIONAL）** 均按 RFC 2119 与 RFC 8174 解释。

### 1.2 与 OMP v2.0、OLP v1.0 的职责划分
- **OMP v2.0**：神经网络模型权重与受限字表；
- **OLP v1.0**：静态大容量词库、长词、映射与词条静态标签；
- **ORP v1.0（本规范）**：动态可编程规则。ORP 脚本在**按键级/整句级生命周期节点**上执行，**严禁**嵌入神经网络自回归解码的「逐字 × 束宽 × 词表」内循环，从而在保持微秒级脚本开销的同时赋予规则包参与组词造句（通过 `on_decode_bias` 注入位置级 Logit 偏置）与候选精修的能力。

---

## 2. 分发归档格式（`.orp`）与包内目录结构

### 2.1 归档与解包约定
- 分发文件扩展名 **必须** 为 `.orp`，底层格式 **必须** 为标准 **POSIX `ustar` / PAX `tar` 归档外层叠加 Zstandard（`zstd`）单帧压缩**（魔数 `28 B5 2F FD`），与 OMP v2.0、OLP v1.0 保持统一归档栈。
- 安装时 **必须** 解压展开至本地只读目录；全部校验通过后最后写入 `COMPLETE` 并原子切换生效。

### 2.2 包内文件布局

```text
<orp_root>/
├── COMPLETE                 # 必需：安装完整性标记（spec=orp/1.0）
├── manifest.json            # 必需：元数据、权限、配置项、多脚本入口与文件哈希表
├── scripts/                 # 必需：本包全部 Rhai 脚本与内部可复用模块
│   ├── lib/                 # 可选：仅供本包内部 import 的辅助模块目录
│   │   └── helper.rhai
│   ├── entry_a.rhai         # 入口脚本 A（在 manifest.scripts 中声明）
│   └── entry_b.rhai         # 入口脚本 B（在 manifest.scripts 中声明）
├── data/                    # 可选：本包自带的只读静态数据文件（JSON / 纯文本）
│   └── triggers.json
├── LICENSE                  # 推荐：许可证原文
└── README.md                # 可选：使用说明
```

### 2.3 安全与体积上限约束
消费者解包与加载 `.orp` 时 **必须** 强制执行以下安全校验，任一失败即拒收：
1. **路径安全**：拒绝绝对路径、含 `..` 段、含 NUL 字节或盘符前缀的条目；仅允许普通文件与目录，**严禁** 符号链接、硬链接或特殊设备文件；**严禁** 重复路径；
2. **目录白名单**：除顶层 `COMPLETE`、`manifest.json`、`LICENSE`、`NOTICE`、`README.md` 外，全部 `.rhai` 文件 **必须** 位于 `scripts/` 下，全部静态数据文件 **必须** 位于 `data/` 下；
3. **体积与文件数上限**：
   - 单个文件 **严禁** 超过 `4 MiB`（`4,194,304` 字节）；
   - 解压总大小 **严禁** 超过 `16 MiB`（`16,777,216` 字节）；
   - `scripts/` 内 `.rhai` 文件总数 **严禁** 超过 `64` 个，`data/` 内数据文件总数 **严禁** 超过 `32` 个；
   - `manifest.json` **严禁** 超过 `1 MiB`；
4. **文件完整性**：`manifest.files` 中声明的每个脚本与数据文件均 **必须** 在安装期与加载期通过 SHA-256 校验，禁止加载未登记在 `manifest.files` 中的野生 `.rhai` 文件；
5. **标识符格式**：`manifest.rule_id` **必须** 匹配 `^[a-z0-9][a-z0-9._-]{1,63}$`；脚本 `id` 与配置项 `key` **必须** 匹配 `^[a-z][a-z0-9_]{0,31}$`。

---

## 3. `COMPLETE` 与 `manifest.json` 规范

### 3.1 `COMPLETE` 文件格式
```text
spec=orp/1.0
manifest_sha256=<64位小写十六进制SHA-256>
```

### 3.2 `manifest.json` 顶层结构

```json
{
  "spec_version": "orp/1.0",
  "rule_id": "otoha-acg-meow",
  "version": "1.0.0",
  "required_capabilities": [
    "rhai_otoha_v1",
    "hook_decode_bias",
    "hook_candidates"
  ],
  "compatibility": {
    "min_runtime_version": "0.5.0",
    "rhai_api_version": 1,
    "syllable_normalization": "otoha_pinyin_v1"
  },
  "default_priority": 200,
  "permissions": [
    "read_app_context"
  ],
  "settings": [
    {
      "key": "meow_boost",
      "type": "float",
      "default": 2.4,
      "min": 0.0,
      "max": 6.0,
      "label": "句尾「喵」偏置强度",
      "description": "输入以 miao 结尾时对「喵」增加的解码 Logit 偏置"
    },
    {
      "key": "chat_only",
      "type": "bool",
      "default": true,
      "label": "仅在聊天软件中生效"
    }
  ],
  "scripts": [
    {
      "id": "meow_tail",
      "path": "scripts/meow_tail.rhai",
      "enabled_by_default": true,
      "priority": 100,
      "hooks": ["on_init", "on_decode_bias", "on_candidates"],
      "app_categories": ["chat", "other"],
      "description": "在句尾音节为 miao 时提高「喵」与二次元相关词条优先级"
    }
  ],
  "files": {
    "scripts/meow_tail.rhai": "<64位小写SHA-256>",
    "scripts/lib/mood.rhai": "<64位小写SHA-256>",
    "data/acg_suffixes.json": "<64位小写SHA-256>"
  },
  "metadata": {
    "name": "二次元语气词增强规则包",
    "description": "句尾「喵」偏好与 ACG 标签候选加权示例",
    "author": "Community Maintainers",
    "homepage": "https://example.org/otoha-acg-meow",
    "license": "MIT",
    "created_at": "2026-12-12T00:00:00Z"
  }
}
```

### 3.3 能力声明（`required_capabilities`）
消费者遇到任意不认识的能力字符串时 **必须** 拒绝加载。ORP v1.0 标准能力集合：

| 能力名 | 含义 |
| :--- | :--- |
| `rhai_otoha_v1` | 标准 Rhai 沙箱方言与宿主内置接口 v1（**必需**） |
| `hook_segment` | 脚本订阅 `on_segment` 切分期钩子 |
| `hook_decode_bias` | 脚本订阅 `on_decode_bias` 解码前偏置注入钩子 |
| `hook_candidates` | 脚本订阅 `on_candidates` 候选精修钩子 |
| `hook_commit` | 脚本订阅 `on_commit` 上屏前文本后处理钩子 |
| `lexicon_query` | 脚本调用只读 `lex_*` 词库栈查询接口 |
| `pack_data` | 脚本在 `on_init` 读取本包 `data/` 下的静态数据 |

### 3.4 最小权限声明（`permissions`）
任何敏感上下文或文本改写能力 **必须** 显式声明在 `manifest.permissions` 中，供前端界面在用户安装/启用规则包前清晰告知用户；未声明对应权限时，消费者 **必须** 按下表静默隐藏对应数据或拒绝对应变更：

| 权限标识 | 授权范围 | 未声明时的强制行为 |
| :--- | :--- | :--- |
| `read_app_context` | 读取当前焦点应用名（`ctx.env.focused_app`）与应用分类（`ctx.env.app_category`） | `focused_app` 恒为 `""`，`app_category` 恒为 `"unknown"` |
| `read_surrounding_text` | 读取光标前至多 32 个字符的只读前文（`ctx.env.surrounding_before`） | 恒为 `""`（即使声明，也需用户在全局设置中允许规则读取前文） |
| `read_clock` | 读取当前本地日期与时间（`timestamp_ms`、`local_date`、`local_time`） | `timestamp_ms = 0`，日期/时间字段恒为 `""` |
| `rewrite_commit` | 允许 `on_commit` 修改即将上屏的最终文本 | 忽略 `on_commit` 返回的文本改写 |

### 3.5 可声明配置项（`settings`）
`manifest.settings` 允许规则包声明强类型配置项（`type` 支持 `"bool"`、`"int"`、`"float"`、`"string"`、`"enum"`），由前端自动生成设置控件。消费者在构造 `ctx.config` 前 **必须** 对用户配置执行类型校验与 `[min, max]` / 枚举值裁剪，缺失项回填 `default`。

---

## 4. 多脚本组织与包内模块隔离规范

### 4.1 单包多入口脚本（`manifest.scripts[]`）
- 一个 ORP 包 **可以** 包含多个独立入口脚本，每个入口脚本 **必须** 在 `manifest.scripts` 中显式注册并声明：
  - `id`：包内唯一脚本标识；
  - `path`：指向 `scripts/` 下的 `.rhai` 文件（该路径 **必须** 登记在 `manifest.files` 中）；
  - `hooks`：该脚本实际导出的生命周期函数子集（运行时仅在对应阶段调用已订阅该 Hook 的脚本，避免无谓脚本调度开销）；
  - `priority`：包内执行优先级（数值越大越先执行）；
  - `app_categories`（可选）：仅当当前焦点应用分类命中该列表时才触发调用（未提供或为空表示全部场景触发；需配合 `read_app_context` 权限）。
- 用户在客户端设置中 **应当** 可以按单个脚本粒度独立启停某个 ORP 包内的子脚本。

### 4.2 包内 `import` 模块解析规则（严禁跨 ORP 共享）
为了便于复杂规则包复用公共函数与常量，本规范允许脚本通过标准 Rhai `import` 语法加载**同一 ORP 包内**的其他 `.rhai` 文件，同时施加严格的隔离边界：

1. **解析根目录固定为 `<orp_root>/scripts/`**：
   - 语句 `import "lib/mood" as mood;`（或带后缀 `import "lib/mood.rhai" as mood;`）**必须** 唯一解析至 `<orp_root>/scripts/lib/mood.rhai`；
   - 模块路径 **必须** 为规范化相对 POSIX 路径，仅允许字母、数字、`_`、`-`、`/` 与可选 `.rhai` 后缀；**严禁** 前导 `/`、`..`、`\`、驱动器盘符、URL scheme 或任何指向 `<orp_root>/scripts/` 外部的路径；
   - 被导入文件 **必须** 已登记在 `manifest.files` 且通过 SHA-256 校验。
2. **禁止跨 ORP 共享（硬约束）**：
   - 每个 ORP 包 **必须** 拥有完全独立的 `ModuleResolver`、独立的已编译 `AST` 缓存与独立的模块命名空间；
   - ORP 包 A 的脚本 **严禁** 导入 ORP 包 B 的任何 `.rhai` 文件或 `data/` 资源；
   - 运行时 **严禁** 向脚本暴露任何跨包共享的可变全局对象或进程级变量表，不同 ORP 包之间只能通过规范化的生命周期输入/输出数据结构（如 `request_tags`、候选列表）间接协作。
3. **禁止循环导入与动态路径**：
   - 运行时 **必须** 在加载预编译期检测并拒绝循环 `import`（最大导入深度 `<= 8`）；
   - 消费者 **应当** 使用静态模块解析（禁用将任意运行期拼接字符串当作外部磁盘路径动态载入）；所有包内被 `import` 的模块在包加载期即完成一次性编译与只读导出绑定。

---

## 5. Rhai 沙箱方言（`rhai_otoha_v1`）与安全配额

所有兼容消费者 **必须** 基于 Rhai `1.x` 引擎配置以下沙箱约束，确保任意第三方规则包都不会崩溃、死循环、泄露隐私或卡死打字体验：

### 5.1 禁用的危险特性
消费者构建 Rhai `Engine` 时 **必须** 禁用或拒绝以下能力：
- 任意文件系统 I/O、网络访问、子进程/Shell 执行、环境变量读取、系统剪贴板访问、原始 FFI；
- `eval()` 动态代码求值；
- 面向宿主未授权类型的反射或任意对象写入。

### 5.2 强制资源配额（单次 Hook 调用上限）

| 配额项 | Rhai 引擎配置 | 默认硬上限 | 说明 |
| :--- | :--- | :---: | :--- |
| 最大操作步数 | `set_max_operations` | `20_000` | 防止死循环（`on_init` 初始化期允许放宽至 `200_000`） |
| 最大调用栈深度 | `set_max_call_levels` | `32` | 防止无限递归 |
| 最大表达式嵌套深度 | `set_max_expr_depths` | `32 / 32` | 防止恶意深嵌套 AST 栈溢出 |
| 单字符串最大长度 | `set_max_string_size` | `16_384 B` | 防止内存放大攻击（`on_init` 读静态 JSON 可放宽至 `1 MiB`） |
| 单数组最大元素数 | `set_max_array_size` | `1_024` | 同上（`on_init` 可放宽至 `8_192`） |
| 单对象 Map 最大键数 | `set_max_map_size` | `256` | 同上（`on_init` 可放宽至 `4_096`） |
| 墙钟超时预算 | 进度回调 `on_progress` | 软 `2 ms` / 硬 `5 ms` | 超时即刻中断本次脚本求值 |

### 5.3 预编译与自动熔断
1. **加载期预编译**：所有注册的入口脚本及其静态 `import` 依赖 **必须** 在加载 ORP 包时一次性编译为 `AST`；语法错误或静态校验失败在加载期直接报错并拒绝启用，不拖延至按键期。
2. **热路径故障隔离与熔断**：单次 Hook 触发操作数超限、超时或脚本运行期错误时，运行时 **必须** 仅丢弃该脚本本次输出并保留正常打字流程；若同一脚本连续失败达 `5` 次（或 1 分钟内超时超过 `10` 次），运行时 **必须** 自动熔断禁用该脚本并在状态接口向用户报告原因。

---

## 6. 宿主提供给脚本的标准接口（Host API）

OtohaRT 及所有兼容实现 **必须** 向每个脚本提供完全一致的 `ctx` 上下文对象与标准宿主内置函数。

### 6.1 统一只读上下文对象 `ctx`（Map）

每次热路径 Hook（`on_segment`、`on_decode_bias`、`on_candidates`、`on_commit`）的第一个参数固定为只读 Map `ctx`：

```text
ctx: Map {
  api_version: i64,          // 本规范固定为 1
  pack_id: String,           // manifest.rule_id
  script_id: String,         // manifest.scripts[].id
  config: Map,               // 已校验并补全默认值的脚本配置（只读）
  state: Dynamic,            // on_init 返回的冻结只读状态对象（未定义 on_init 时为 ()）

  input: Map {
    raw: String,             // 用户当前原始按键串，如 "wo'xiang'chi'yu'miao"
    syllables: Array<String>,// 规范化 otoha_pinyin_v1 音节列表，如 ["wo","xiang","chi","yu","miao"]
    partial_tail: String,    // 末尾未完整切分的按键残片，无则 ""
    mode: String,            // "zh" | "zh_trad" | "en"
    scheme: String,          // 输入方案标识，如 "quanpin" | "xiaohe" | "ziranma"
    request_tags: Array<String> // 前序脚本在 on_segment 阶段附加的请求级标签
  },

  env: Map {
    focused_app: String,     // 归一化小写应用名（如 "wechat", "code"）；无 read_app_context 权限时为 ""
    app_category: String,    // "chat" | "code" | "browser" | "office" | "terminal" | "game" | "other" | "unknown"
    surrounding_before: String, // 光标前至多 32 字符；无 read_surrounding_text 权限或用户未授权时为 ""
    timestamp_ms: i64,       // 本地毫秒时间戳；无 read_clock 权限时为 0
    local_date: String,      // "YYYY-MM-DD"；无 read_clock 权限时为 ""
    local_time: String       // "HH:MM:SS"；无 read_clock 权限时为 ""
  }
}
```

### 6.2 宿主标准内置函数库

所有兼容运行时 **必须** 在 Rhai `Engine` 中注册以下精确签名与语义的全局函数（非标准扩展函数 **必须** 使用 `x_<vendor>_` 前缀以免冲突）：

#### A. 包内只读静态数据加载（需 `pack_data` 能力；仅限 `on_init` 阶段允许调用）
| 函数签名 | 语义与安全约束 |
| :--- | :--- |
| `pack_read_text(rel_path: String) -> String` | 读取本包 `<orp_root>/data/<rel_path>` 的 UTF-8 文本；拒绝 `..` 或未登记在 `manifest.files` 的路径；热路径调用直接抛错 |
| `pack_read_json(rel_path: String) -> Dynamic` | 读取并解析本包 `<orp_root>/data/<rel_path>` 为 Rhai Map/Array/基本类型（JSON 嵌套深度上限 `16`）；热路径调用直接抛错 |

#### B. UTF-8 字符级安全字符串辅助（解决中文多字节索引痛点）
| 函数签名 | 语义 |
| :--- | :--- |
| `char_len(s: String) -> i64` | 返回 Unicode 标量字符数（如 `char_len("你好喵") == 3`） |
| `char_at(s: String, idx: i64) -> String` | 取第 `idx` 个字符（支持负索引，`-1` 表示最后一个字符；越界返回 `""`） |
| `char_slice(s: String, start: i64, end: i64) -> String` | 按字符下标半开区间 `[start, end)` 切片（支持负索引，自动裁剪不越界） |
| `starts_with(s: String, prefix: String) -> bool` | 判断 UTF-8 前缀匹配 |
| `ends_with(s: String, suffix: String) -> bool` | 判断 UTF-8 后缀匹配 |

#### C. 只读 OLP 词库栈查询（需 `lexicon_query` 能力；单次 Hook 总调用上限 `64` 次）
| 函数签名 | 语义 |
| :--- | :--- |
| `lex_has_word(syllables: Array<String>, text: String) -> bool` | 查询当前活跃 OLP 词库栈（计入墓碑屏蔽）中是否存在精确匹配的词条 |
| `lex_tags(syllables: Array<String>, text: String) -> Array<String>` | 返回该词条在活跃 OLP 词库栈上的合并标签数组（如 `["acg", "proper_noun"]`） |
| `lex_s2t(text: String) -> String` | 使用活跃 OLP 栈的简繁映射执行简体转繁体 |
| `lex_emoji(word: String) -> Array<String>` | 查询该词对应的 Emoji 列表（最多 8 项） |

#### D. 线性时间正则与工具函数
| 函数签名 | 语义 |
| :--- | :--- |
| `re_is_match(pattern: String, text: String) -> bool` | 使用无回溯线性时间正则引擎（如 Rust `regex`）判断匹配；`pattern` 长度上限 `256 B`，语法非法返回 `false` |
| `clamp_f(val: f64, lo: f64, hi: f64) -> f64` | 浮点裁剪（遇到 `NaN` 时返回 `lo`） |
| `log_debug(msg: String)` | 开发者调试日志（截断至 `256 B`；生产模式下默认静默零开销） |

---

## 7. 脚本结构与五大生命周期 Hook 契约

### 7.1 脚本结构约束
每个入口脚本为一个合法的 `.rhai` 文件，遵循以下结构约定：
1. **顶层仅允许声明 `import`、`const` 与 `fn`**：入口脚本顶层 **不应当** 编写依赖外部副作用的顶层语句（加载期仅求值一次顶层 `const` 与 `import`）；
2. **仅需定义 `manifest.scripts[].hooks` 中声明的钩子函数**：未声明的函数不会被运行时调用；已声明但在脚本中缺失的函数在加载期报错；
3. **热路径无共享可变状态**：每次 Hook 调用均在干净的临时 `Scope` 中执行，脚本通过 `ctx.state` 读取 `on_init` 初始化好的只读数据结构，并通过**返回值**向运行时下发声明式修改指令（不直接原地修改不可变入参）。

---

### 7.2 Hook 1：`fn on_init(cfg)`（加载期初始化，可选）
- **调用时机**：ORP 包加载或用户修改该脚本配置后调用一次（不在按键热路径）。
- **入参**：`cfg: Map`（已按 `manifest.settings` 校验并填充默认值的用户配置）。
- **返回值**：任意 Rhai 值（通常为 `Map`），将被运行时深度冻结并在后续热路径中作为只读 `ctx.state` 传入；无静态状态时返回 `()`。

---

### 7.3 Hook 2：`fn on_segment(ctx, seg)`（切分期与直出候选，可选）
- **调用时机**：拼音切分完成、经典词库查询与神经推理启动之前。
- **入参 `seg: Map`**：
  ```text
  seg: Map {
    raw: String,
    syllables: Array<String>,
    partial_tail: String,
    is_shuangpin: bool
  }
  ```
- **返回值**：`()`（不做修改），或包含以下可选字段的指令 `Map`：
  - `request_tags: Array<String>`：为本次按键请求附加标签（会写入后续 Hook 的 `ctx.input.request_tags`，单脚本最多 16 个标签）；
  - `direct_candidates: Array<Map>`：直接注入高优候选（如输入 `rq` 直出日期 `2026-12-12`，或特定触发词直出颜文字），每项结构：
    `#{ text: String, comment: String (可选), score_boost: f64 (可选，裁剪至 [-10.0, 10.0]), pin_rank: i64 (可选，1-based，需非负), no_s2t: bool (可选) }`；
  - `skip_neural: bool`（可选，默认 `false`）：仅当同时提供了非空 `direct_candidates` 且确定无需神经整句时可置 `true` 以节省算力。

---

### 7.4 Hook 3：`fn on_decode_bias(ctx, req)`（神经解码前偏置注入，可选）
- **调用时机**：神经网络解码启动前调用一次（**绝不在逐字自回归循环内调用**），使脚本能真正影响神经网络的联合造句概率与束搜索结果。
- **入参 `req: Map`**：
  ```text
  req: Map {
    syllables: Array<String>, // 本次将送入编码器的完整音节序列，长度 T >= 1
    beam_width: i64           // 当前束宽
  }
  ```
- **返回值**：`()`，或包含以下可选字段的指令 `Map`：
  - `token_biases: Array<Map>`（最多 `64` 条）：对解码第 `pos` 步的指定单字叠加受限输出 Logit 偏置：
    ```text
    #{
      pos: i64,    // 音节位置下标：0..T-1；支持负索引（-1 表示句尾最后一个音节）
      char: String,// 单个汉字（若不在模型词表或非该位置合法字则自动忽略）
      delta: f64   // Logit 加减量；运行时强制裁剪至 [-8.0, +8.0]，忽略 NaN/Inf
    }
    ```
  - `extra_legal: Array<Map>`（最多 `32` 条）：`#{ pos: i64, char: String }`，在本句指定位置临时放行模型词表中已存在的合法汉字；
  - `ban_chars: Array<Map>`（最多 `32` 条）：`#{ pos: i64, char: String }`（`pos = -999` 或省略表示全句禁止），在本句临时屏蔽某字（若会导致某位置合法字为空则自动忽略该屏蔽以防无解）。

---

### 7.5 Hook 4：`fn on_candidates(ctx, candidates)`（候选融合后精修，可选）
- **调用时机**：神经网络候选与多层 OLP 词库候选完成融合去重之后、渲染候选栏之前。
- **入参 `candidates: Array<Map>`**：按当前基准得分降序排列的候选快照（最多传入前 `32` 条），每项字段：
  ```text
  Candidate: Map {
    id: i64,               // 本次请求内唯一稳定下标 0..N-1
    text: String,          // 候选文本
    source: String,        // "user" | "neural" | "lexicon" | "rule"
    consumed_syllables: i64, // 消耗的音节数（整句等于 T，前缀词 < T）
    score: f64,            // 当前统一归一化得分
    tags: Array<String>,   // 来自 OLP 词库栈合并后的标签集（如 ["acg", "proper_noun"]）
    flags: Map {           // 来自 OLP entry_flags
      proper_noun: bool,
      case_sensitive_latin: bool,
      no_s2t: bool,
      symbol_or_kaomoji: bool
    },
    comment: String        // 候选右侧提示注释（默认 ""）
  }
  ```
- **返回值**：`()`，或包含以下可选字段的指令 `Map`：
  - `adjustments: Array<Map>`：按 `id` 对已有候选执行精修：
    ```text
    #{
      id: i64,
      score_delta: f64,    // 可选；单脚本硬裁剪至 [-10.0, +10.0]
      drop: bool,          // 可选；true 表示移除该候选（对 source == "user" 无效）
      replace_text: String,// 可选；改写候选显示文本（对 source == "user" 无效）
      comment: String,     // 可选；设置右侧短提示（截断至 24 字符）
      pin_rank: i64        // 可选；建议置顶至第 1..9 位（仅调整相对排名，不得越过用户自定义短语）
    }
    ```
  - `insert: Array<Map>`（最多 `8` 条）：追加新候选（结构同 `direct_candidates`，插入后 `source` 自动标为 `"rule"`）。

---

### 7.6 Hook 5：`fn on_commit(ctx, commit)`（上屏前文本后处理，可选）
- **调用时机**：用户确认选中某候选、文本即将发送给宿主应用前。
- **入参 `commit: Map`**：
  ```text
  commit: Map {
    text: String,          // 即将上屏的文本
    source: String,        // "user" | "neural" | "lexicon" | "rule"
    raw_input: String      // 对应原始拼音输入
  }
  ```
- **返回值**：
  - `()`：保持原文本不变；
  - `String`（或 `#{ text: String }`）：替换为新的待上屏文本（**必须** 同时声明了 `rewrite_commit` 权限；新文本长度超过 `1024` UTF-8 字节时被拒收并回退原文本）。

---

## 8. 多 ORP 包与包内多脚本的组合顺序与冲突解决

1. **确定性执行顺序**：
   - 跨包按用户排序（默认按 `manifest.default_priority` 降序，同值按 `rule_id` 字典序升序）；
   - 同包内多脚本按 `manifest.scripts[].priority` 降序（同值按数组声明顺序）。
2. **多脚本结果聚合语义**：
   - `on_segment`：链式顺序执行，后序脚本可见前序脚本追加的 `request_tags`；`direct_candidates` 按优先级合并并按 `text` 去重；
   - `on_decode_bias`：多个脚本对同一 `(pos, char)` 的 `delta` **先累加，最终统一裁剪至 `[-8.0, +8.0]`**；`ban_chars` 优先于 `extra_legal`；
   - `on_candidates`：按顺序管道式执行，每个脚本看到前序已生效的 `score` 与 `insert` 候选；最终按更新后的 `score` 与合法 `pin_rank` 重排；
   - `on_commit`：按顺序链式流转待上屏字符串，仅拥有 `rewrite_commit` 权限的脚本可修改文本。
3. **用户主权保护红线（硬约束）**：
   - `source == "user"`（用户手动添加的自定义短语）**严禁** 被任何 ORP 脚本 `drop` 或 `replace_text`，也不得被脚本 `pin_rank` 压低至非用户短语之后（除非用户显式关闭保护开关）。

---

## 9. 完整多文件 ORP 参考示例

下例展示一个包含包内模块导入（`lib/mood.rhai`）与 `on_init` / `on_decode_bias` / `on_candidates` 协作的合规 ORP 包片段：

#### `scripts/lib/mood.rhai`（包内共享模块，外部 ORP 不可见）
```rhai
// 判断当前是否处于允许触发语气词偏置的场景
fn is_target_scene(ctx) {
    if !ctx.config.chat_only {
        return true;
    }
    let cat = ctx.env.app_category;
    cat == "chat" || cat == "other"
}

// 计算句尾「喵」偏置值
fn calc_meow_delta(ctx, syl_count) {
    if syl_count < 2 {
        return ctx.config.meow_boost * 0.5;
    }
    ctx.config.meow_boost
}
```

#### `scripts/meow_tail.rhai`（入口脚本）
```rhai
import "lib/mood" as mood;

fn on_init(cfg) {
    // 加载期一次性解析静态表，冻结供热路径零拷贝只读查询
    let suffixes = pack_read_json("acg_suffixes.json");
    #{
        acg_tag: "acg",
        suffixes: suffixes
    }
}

fn on_decode_bias(ctx, req) {
    if !mood::is_target_scene(ctx) {
        return ();
    }
    let n = req.syllables.len();
    if n == 0 || req.syllables[n - 1] != "miao" {
        return ();
    }
    let delta = mood::calc_meow_delta(ctx, n);
    #{
        token_biases: [
            #{ pos: -1, char: "喵", delta: delta }
        ]
    }
}

fn on_candidates(ctx, candidates) {
    if !mood::is_target_scene(ctx) {
        return ();
    }
    let adjustments = [];
    for cand in candidates {
        // 对 OLP 词库打上 "acg" 标签的候选在聊天场景小幅加权
        if cand.tags.contains(ctx.state.acg_tag) {
            adjustments.push(#{
                id: cand.id,
                score_delta: 0.6
            });
        }
    }
    if adjustments.is_empty() { () } else { #{ adjustments: adjustments } }
}
```

---

## 10. 生产者与消费者一致性验收清单（Conformance Checklist）

1. **归档与清单安全检验**：验证 `.orp` 无路径穿越/符号链接/超限文件，`COMPLETE` 与 `manifest.files` 全部 SHA-256 精确匹配，未登记的 `.rhai` 文件被拒绝加载；
2. **包内导入与跨包隔离检验**：同一 ORP 内 `import "lib/foo"` 正常解析并执行；试图 `import "../other_pack/a"` 或在包 B 访问包 A 定义的变量/函数时 **必须** 明确报错拦截；
3. **沙箱与配额熔断检验**：构造死循环脚本、深递归脚本、超大字符串分配脚本与 `eval` 调用，运行时 **必须** 在配额与硬超时（`<= 5 ms`）内中止脚本并触发连续失败自动熔断，主输入流程零阻塞；
4. **权限隔离检验**：未声明 `read_app_context` / `read_surrounding_text` / `read_clock` / `rewrite_commit` 时，对应上下文为空/零值或改写被忽略；
5. **数值安全检验**：脚本在 `on_decode_bias` 返回 `delta = 9999.0` 或 `NaN`、在 `on_candidates` 返回极端 `score_delta` 时，运行时 **必须** 裁剪至安全区间且神经 softmax 输出无 `NaN`/`Inf`；
6. **用户主权保护检验**：脚本试图 `drop` 或 `replace_text` 一条 `source == "user"` 候选时，运行时 **必须** 拒绝该修改；
7. **确定性排序检验**：多 ORP 包 + 单包多脚本叠加时，执行顺序与最终候选排序跨多次运行 100% 确定一致；
8. **性能预算检验**：常规规则包在 3 个热路径 Hook 全启用下，单次按键脚本总开销 **应当** `< 0.2 ms`（P99 `< 1 ms`）。
