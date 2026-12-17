---
title: 用 AI Agent + SAE 定制你的模型
description: 利用官方随权重公布的 BatchTopK SAE 特征包与稀疏 JumpReLU 特征补丁，让你的 Coding Agent 在纯 CPU 上几分钟内按个人打字习惯精准定制 Otoha V2 模型（端侧开销 < 0.02 ms）。
---

# 用 AI Agent + SAE 定制你的模型

Otoha V2 随官方模型权重同步公开精确对齐的 **BatchTopK SAE（稀疏自编码器）特征包**。但我们并不建议你亲自打开几万行特征表逐条研究——那对人类来说太耗精力了。

更自然的方式，是把 **你的打字偏好 + 官方 SAE 数据包 + 标准技能指令** 直接交给你的 Coding Agent（Antigravity、Claude Code、Codex、Cursor 等）：

- **不需要显卡**：`Otoha V2 Flash 1217` 仅 `40.3M` 参数、`Pro 1215` 仅 `98.7M` 参数，普通笔记本纯 CPU 跑 50 句前向因果验证只要几秒，编译补丁不到 1 秒。
- **精准外科手术 + 体感零延迟**：Agent 默认只把被编辑的那几条特征编译成一份 **几十 KB 的稀疏 `JumpReLU` 特征补丁**（`sae_patch.safetensors`）。它保留了 SAE 原本的单侧阈值门控——**不相关的句子严格零扰动，整句端侧开销不到 `0.02 ms`（< 0.7%）**，无需重打包 `55 MiB` 模型即可热挂载或分享给他人。
- **单模型严格绑定，随时一键回退**：每个 SAE 补丁严格绑定到具体 OMP 模型的 `model_id` 与 `checkpoint_sha256`（绝不跨模型误挂），可在 **Otoha Studio → 推理引擎** 对应模型卡片的 **SAE 特征补丁管理器** 或 `otohactl model patch` 中随时切换、停用或删除。

::: info 什么是 SAE（稀疏自编码器）？
神经网络每层只有几百个维度，却要塞下成千上万种语义与领域知识，单个神经元往往身兼数职，直接修改容易牵一发而动全身。**SAE（Sparse Autoencoder）** 是一个外挂在模型内部位点上的「概念翻译器」：它把几百维激活映射到更宽（如 8 倍宽）、但每次只允许极少数特征亮起的稀疏空间里，从而把缠在一起的语义拆成一个个相对独立的「概念旋钮」（例如「编程术语语境」「日常口语倾向」）。你的 Agent 找到对应旋钮后，只提取这几个旋钮编译成极小补丁（或离线折叠进权重），端侧完全不需要运行完整的 2,048 维 SAE。
:::

---

## 先判断：你的需求该用词库还是用 SAE？

修改神经网络回路不是万能锤。动手前先对照下表，能用词库 10 秒解决的问题就不要动神经特征：

| 你遇到的痛点 | 推荐工具 | 原因 |
| :--- | :--- | :--- |
| 缺生僻人名、自造缩写、公司内部代号、固定长短语 | **用户词典 / [`OLP v1`](/spec/olp-v1) 词库** | 神经词表外或低频词组由词库直出最稳，零副作用 |
| 字都在词表里，但**特定上下文下老选错同音词** | **AI Agent + 稀疏 `JumpReLU` 特征补丁** | 精准定位 `dec_ctx` / `ctx_enc_last` 回路，仅在对应语境激活时生效，不伤无关句 |
| 模型死背的**高频固定搭配老压过你的常用表达** | **AI Agent + 稀疏 `JumpReLU` 特征补丁** | 定位 `dec_engram` / `dec_ffn_last` 对应静态先验特征做条件抑制 |
| 想温和微调整体输入倾向（更偏口语 / 更书面 / 强化技术、医学、金融语境敏感度） | **AI Agent + SAE（补丁或离线线性折叠）** | 既可用稀疏补丁精准增强，也可用线性折叠零钩子注入 |

---

## 5 分钟上手：你只需要做 3 件事

### 第一步：下载源权重与配套 SAE 数据包

从页面底部的 [官方 SAE 数据包与源权重](#官方-sae-数据包与源权重) 下载你打算定制的型号（建议从 `Otoha V2 Flash 1217` 开始，CPU 验证极快），解压到同一工作目录并核对 SHA-256。

### 第二步：写下 5–20 条你的真实用例

用最直白的格式列一份清单即可（前文可留空表示零上下文单句）：

```text
1. 前文："这段内核代码出现了" | 拼音：si suo | 期望："死锁"（不要出"思索"）
2. 前文："明天去医院复查" | 拼音：xin dian tu | 期望："心电图"
3. 前文："" | 拼音：ni kan xia | 期望："你看下"（不要总出书面化改写）
```

### 第三步：把下面的指令贴给你的 AI Agent

我们在仓库中维护了一份持续更新的 Agent 技能规范 [`SKILL.md`](https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/skills/otoha-sae-customizer/SKILL.md)。把下面这段模板复制给你的 Agent（也可以直接把该 `SKILL.md` 装进 Agent 的 skills 目录，以后一句话就能唤起）：

```markdown
请先阅读 Otoha 官方 SAE 模型定制技能文档，并严格按其中的流程与回归红线执行：
https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/skills/otoha-sae-customizer/SKILL.md

当前工作目录包含官方源权重与解压后的 SAE 数据包：
- 源权重：`./m261216flash-soup-best-ptbf16.pt`
- SAE 目录：`./otoha-v2-flash-1217-sae/`

我想定制的打字偏好与目标用例如下：
1. <填入你的偏好描述，例如：偏日常口语 / 偏编程技术语境 / 修正特定同音词>
2. <粘贴你的 5–20 条真实前文+拼音+期望输出>

请完成特征检索、CPU 前向因果验证、生成 `edits.json`（优先编译稀疏 JumpReLU 特征补丁）、在我的目标集、反义负对照集与包内 `sanity_100.jsonl` 通用保底集上跑修改前后 Beam-3 回归对比；只有确认通用保底集回退 <= 1% 且负对照不崩坏时，再输出最终补丁（或定制 `.omp`）并告诉我前后对比结果和生效命令。
```

等 Agent 汇报完前后对照表、你确认满意后，直接在 **Otoha Studio → 推理引擎 → 对应 OMP 模型卡片的 SAE 特征补丁管理器** 点击「导入 `.safetensors` 补丁」，或用命令行热挂载生效（几 KB 补丁，无需重导原模型）：

```bash
# 方式 A（推荐）：直接导入并热挂载稀疏 JumpReLU 特征补丁（自动按 checkpoint_sha256 绑定对应 OMP 模型）
otohactl model patch import ./my-otoha-flash-patch.sae_patch.safetensors

# 查看当前模型已安装的补丁、切换、临时停用或删除
otohactl model patch list
otohactl model patch use <patch_id>
otohactl model patch disable
otohactl model patch remove <patch_id>

# 方式 B：如果 Agent 导出的是独立封装的定制 .omp 模型包
otohactl model import ./my-otoha-flash-custom.omp --switch
```

---

## 实测改造案例（`Otoha V2 Flash 1217`）

以下为基于 `Otoha V2 Flash 1217`（`m261216flash-soup`）与官方 SAE 数据包在纯 CPU 上端到端实测的真实案例（整套 Beam-3 前后对照评测仅耗时 `4.08 s`）：

- **定制痛点**：在编程与并发上下文中，拼音 `yi bu` 期望输出「**异步**」，而在日常语境下仍须保持输出「**一步** / **一部**」不被误伤。
- **Agent 检索出的真实单义特征**：在 `dec_ctx_1` 位点命中 `feature_id = 1851`（标定基线阈值 `threshold = 0.9244`，包内 `features.jsonl` 最高激活例句均为底层代码、非公平锁线程与原型链继承等编程语境）。CPU 探针实测显示，该特征在 6 条技术正例上强激活（`z = 11.72..23.53`），而在 6 条日常反义负对照上仅处于低位（`z = 0.18..8.85`）。
- **最终 `edits.json`（仅 1 条特征，通过 `threshold_offset = 11.5` 精确卡断日常语境）**：

```json
{
  "mode": "jumprelu_patch",
  "base_model_id": "otoha-v2-flash-1217-w4dec-i8",
  "patch_name": "flash-1217-yibu-tech",
  "edits": [
    {
      "site": "dec_ctx_1",
      "feature_id": 1851,
      "scale": 1.1,
      "shift": 0.0,
      "threshold_offset": 11.5,
      "reason": "仅在软件/并发上下文强激活（z >= 11.7）时放大技术语境信号；日常语境（z <= 8.9）严格零扰动"
    }
  ]
}
```

| 指标（Beam-3 CPU 实测） | 官方原版 `Flash 1217` | 挂载 `flash-1217-yibu-tech` 补丁后 | 变化 |
| :--- | :---: | :---: | :---: |
| 技术语境正例（`yi bu` → `异步`，6 句） | `33.33%` (2/6) | **`83.33%` (5/6)** | **`+50.0 pp`**（字准 `58.33%` → `91.67%`） |
| 反义负对照（日常 `一步`/`一部`，6 句） | `100.00%` (6/6) | **`100.00%` (6/6)** | **`0.0 pp`**（严格零误伤） |
| `sanity_100.jsonl` 四赛道通用保底集（1,042 字） | `98.27%` (1024/1042) | **`98.18%` (1023/1042)** | **`-0.09 pp`**（远优于 `<= 1.0 pp` 红线） |
| 补丁体积 / 端侧额外耗时 | `—` / `0.00 ms` | **`3.19 KiB`** (`3,264 B`) | **`< 0.02 ms`**（体感为零） |

具体翻转例句：`消息队列的消费全是 yi bu`（一步 → **异步**）、`日志写入磁盘建议改成 yi bu`（一部 → **异步**）、`网络请求最好做成并发 yi bu`（一步 → **异步**），同时全部 6 条日常对照句输出逐字不变。

---

## 电路地图与两种定制机制（供 Agent 与进阶玩家参考）

基于 Otoha V2 的机械可解释性因果解剖，我们在 6 个关键信息枢纽位点训练了 BatchTopK SAE。`sae_patch.safetensors` 统一采用 6 个规范位点键名（`build-patch` 会自动把 Flash/Pro 数据包中的位点名映射到对应规范键名）：

| 规范位点键名（`sae_patch`） | 数据包位点名（Flash / Pro） | 在模型中的位置与分工 | 适合调节的定制诉求 |
| :--- | :--- | :--- | :--- |
| `ctx_enc_last` | `ctx_enc_2` / `ctx_enc_3` | 因果前文编码器 `final_norm` 后隐状态（检测前文话题、领域标签与 `<TURN>` 边界） | 调节模型对某类领域/上下文的触发灵敏度 |
| `enc_ctx_inj` | `enc_ctx_3` / `enc_ctx_4` | 拼音编码器前文注入子层增量（结合上文预判当前拼音串词界与音节歧义） | 改善特定语境下的长词切分与音节归属 |
| `dec_ctx_1` | `dec_ctx_1` | 解码器第 1 层前文注入子层增量（写入初步上下文语义方向） | 温和调整前文对词义的引导强度 |
| `dec_ctx_3` | `dec_ctx_3` | 解码器第 3 层前文注入子层增量（承担最强的上下文语义定向写入） | 精准修正「某前文 → 某同音词」的消歧指向 |
| `dec_ffn_last` | `dec_ffn_4` | 解码器末层宽 SwiGLU FFN 子层增量（将上游语境信号放大约 3× 并定型字分布） | 强力同音消歧微调、整体文风（口语/书面）倾向调节 |
| `dec_engram` | `dec_engram` | 解码器双模态 Engram 门控残差增量（承载静态高频 2-gram 固定词块先验） | 压制顽固高频固定搭配盖过你常用词的现象 |

### 机制对比：稀疏 `JumpReLU` 补丁（默认首选）vs 离线线性折叠（Fallback）

为什么既不直接在线跑完整 2,048 维 SAE（延迟暴涨 +40%–60%），也不只靠纯线性折叠？下表对比了两类方案的本质差异：

| 机制 | 数学形式 | 端侧开销 | 精准度与适用场景 |
| :--- | :--- | :---: | :--- |
| **1. 稀疏 `JumpReLU` 特征补丁（默认推荐）** | 仅提取被编辑的 $r \le 32$ 条特征，基于未修改原始向量 $y$ 顺序无关地计算 $z_i = w_{\text{enc},i}^\top y + \text{eff\_bias}_i$，仅当 $z_i > \tau_i$ 时累加 $(\beta_i z_i + \gamma_i) w_{\text{dec},i}$ | **`< 0.02 ms`** / **`10–64 KiB`**（无补丁 `0.00 ms`） | **首选方案**：保留完整单侧阈值门控，未命中目标语境的句子严格加 `0`，几乎等价于完整在线 SAE 干预；可按模型独立热插拔、也可内嵌进定制 `.omp` |
| **2. 离线线性权重折叠（Fallback：`proj_scale` / `bias_steer`）** | 将秩-1 投影 $(I + \beta d_f d_f^\top)$ 左乘进 $W_{\text{out}}$，或将 $\alpha d_f$ 加进 $b_{\text{out}}$ | **`0.00 ms`** / **`0 B`** | **兼容兜底**：适用于不启用补丁钩子的第三方推理器，或仅需极温和的全局文风调节。因缺少 `JumpReLU` 阈值截断，对细粒度单点同音手术更容易伤及邻近特征，步长务必保守（$\|\alpha\| \le 0.35$、$\|\beta\| \le 0.50$） |

::: warning 关于小范围梯度微调的风险提示
如果你的需求涉及大规模新语料风格迁移（而非几十条局部电路调节）且拥有 GPU，也可以基于源 BF16 权重配合 SAE 特征梯度掩码做极小步数稀疏微调，或参考 `Pro 1215` 的分层融合策略仅替换高层与前文模块。但请注意：**直接微调极易在数百步内引发灾难性遗忘、破坏抗干扰鲁棒性（`Ctx Robustness`）或导致短词先验崩坏**，务必全程在全量 `OtohaBench` 上严格验收。绝大多数个人定制场景应坚持使用 **稀疏 `JumpReLU` 特征补丁**。
:::

---

## 官方 SAE 数据包与源权重

所有 SAE 数据包均采用 **`Apache-2.0`** 协议开源，权重统一使用 `SafeTensors`（零 pickle 风险），特征索引采用单行 JSONL 方便 Agent 用 `rg`、`jq` 或 Python 流式检索：

```text
otoha-v2-flash-1217-sae/
├── manifest.json             # 绑定的源 checkpoint SHA-256、6 个位点规格与重构 R²
├── sae_weights.safetensors   # 全部位点 W_enc / b_enc / W_dec / b_dec 与标定阈值 thresholds (FP16/FP32)
├── features.jsonl            # 每条活特征一行：位点、激活密度、标定阈值、Top 推升/压制汉字与真实前文例句
├── sanity_100.jsonl          # 100 句四赛道通用回归锚点集（防改崩必测）
└── tools/
    └── sae_customize_model.py # 纯 CPU 探针、JumpReLU 补丁编译、线性折叠与回归验证工具
```

### 下载与校验

| 资产 | 适用模型与规格 | 体积 | 许可证 | 下载地址与 SHA-256 |
| :--- | :--- | :---: | :---: | :--- |
| **`otoha-v2-flash-1217-sae.tar.zst`** | `Otoha V2 Flash 1217`（`40.3M` · 6 位点 `12,022` 活特征 · $R^2$ `0.817–0.935`） | `12.61 MiB` | `Apache-2.0` | `https://otoha-updates.xyber-nova.space/sae/otoha-v2-flash-1217-sae.tar.zst`<br>`91e6d588a718201e4018b520f899a3045430e5fe6da34f8ad8a4f24e1d7ee797` |
| **`m261216flash-soup-best-ptbf16.pt`** | `Otoha V2 Flash 1217` BF16 源权重 | `77.4 MiB` | `Apache-2.0` | `https://otoha-updates.xyber-nova.space/sae/m261216flash-soup-best-ptbf16.pt`<br>`d6b10f3b11652728580f3775a5cd31c355e3f149b71004206bf7de31da28d02f` |
| **`otoha-v2-pro-1215-sae.tar.zst`** | `Otoha V2 Pro 1215`（`98.7M` · 6 位点 `21,519` 活特征 · $R^2$ `0.847–0.990`） | `43.50 MiB` | `Apache-2.0` | `https://otoha-updates.xyber-nova.space/sae/otoha-v2-pro-1215-sae.tar.zst`<br>`e35ae716352479ccc92045b3044ef606cacadb0dbc5d2365b451c932a081a86b` |
| **`m261212pro-soup-best-ptbf16.pt`** | `Otoha V2 Pro 1215` BF16 源权重 | `189.9 MiB` | `Apache-2.0` | `https://otoha-updates.xyber-nova.space/sae/m261212pro-soup-best-ptbf16.pt`<br>`45a612aab04e741f3b4f788d98c3c004ac6f942e20c4207bf34832093c11286d` |

### `features.jsonl` 单行 Schema

```json
{
  "site": "dec_ctx_3",
  "feature_id": 412,
  "firing_rate": 0.0184,
  "mean_act": 2.31,
  "threshold": 1.18,
  "top_promoted_hanzi": [["锁", 1.84], ["程", 1.42], ["核", 1.19]],
  "top_suppressed_hanzi": [["索", -1.27], ["思", -0.94]],
  "top_activating_examples": [
    {
      "context": "多线程编程里如果加锁顺序不一致很容易出现",
      "pinyin": "si suo",
      "target_char": "锁",
      "act": 4.92
    }
  ]
}
```
