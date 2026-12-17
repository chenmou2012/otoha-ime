---
title: 模型选型与官方 .omp 卡
description: 对比 Otoha V2 两大帕累托官方定版模型（Flash 1217 W4Dec+I8 默认轻快主力与 Pro 1215 W4+I8 高速旗舰），了解 OMP v2.0 + OLP v1 + ORP v1 三包生态与 AI Agent / SAE 模型定制。
---

# 模型选型与官方 `.omp` 卡

自 `v0.5.0-rc.1` 起，Otoha 仅保留纯 Rust Native SIMD 的 [`OMP v2.0`](/spec/omp-v2) 模型生态：每个官方 `.omp` 模型包都**强制内嵌基础回退词库（`lexicon.olex`）**确保开箱即用，同时可按需跨模型叠加 [`OLP v1.0`](/spec/olp-v1) 独立领域词库与 [`ORP v1.0`](/spec/orp-v1) 可编程规则包。

## 帕累托最优双模型选型决策表

我们收敛出两个覆盖绝大多数桌面硬件的官方定版档位（均在 AMD Ryzen 5 3500X 纯 AVX2 上完全离线实测，`min_runtime_version = 0.5.0-rc.1`）：

| 官方模型档位（`model_id`） | 轨道定位 | 完整包体积 / 峰值内存 | 综合 P@1 / 真实前文 | 尾键 P50（多核 / 单核 1T） | 适用人群与建议 |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **`otoha-v2-flash-1217-w4dec-i8`**（`Otoha V2 Flash 1217`） | **默认主力（`lite`）** | `55.0 MiB` / `110.6 MiB` | `88.64%` / `93.46%` | **`2.75 ms`** (3T) / **`4.59 ms`** (1T) | 随包内置的默认首选：单核远低于 `144Hz` 单帧线（`6.94 ms`），反事实双翻 `75.34%` |
| **`otoha-v2-pro-1215-w4i8`**（`Otoha V2 Pro 1215`） | **高速旗舰（`flagship`）** | `94 MiB` / `191.1 MiB` | **`90.05%`** / **`95.39%`** | **`8.90 ms`** (3T) / **`7.43 ms`** (4T) / `16.28 ms` (1T) | 98.7M 高速旗舰：内存充裕的开发机与重度长文写作首选，单核稳压在 `60Hz` 单帧线内 |

> [!TIP] 用 AI Agent + SAE 按个人打字习惯精准定制模型
> 以上两款官方定版模型均同步公开精确对齐的 **BatchTopK SAE 特征包（`Apache-2.0`）**。无需显卡，将你的 5–20 条真实同音痛点交给 Coding Agent，几分钟即可在纯 CPU 上编译出一份几十 KB 的 **稀疏 `JumpReLU` 特征补丁**（端侧开销 `< 0.02 ms`，未命中语境严格零扰动），在 Otoha Studio 或终端一键热挂载。前往 **[用 AI Agent + SAE 定制你的模型 →](/models/sae-customization)**。

::: tip 日常安装与切换方式
推荐在 **Otoha Studio → 推理引擎** 中直接点击安装、热切换或管理每模型绑定的 SAE 特征补丁。终端用户也可以用 `otohactl` 一条命令完成：

```bash
# 查看已验签的官方在线目录并安装首选模型
otohactl model remote
otohactl model install

# 离线导入本地下载好的 OMP v2.0 .omp 文件并立即切换
otohactl model import ./otoha-v2-flash-1217-w4dec-i8.omp --switch
```
:::

## 官方模型档案与离线下载

以下卡片展示线上目录的现役轨道与 SHA-256 摘要，历史已退役模型（如早期 `OMP v1.0` 模型）默认折叠收纳；离线环境下载后可按 [校验指南](/security/verification) 独立核验。

<ModelCatalogCards />

## 只需要 `Apache-2.0` 纯神经权重？

面向终端用户的完整 OMP v2.0 `.omp` 包强制内嵌衍生自 `rime-ice`（`GPL-3.0-or-later`）的基础词库，因此整包采用 `Apache-2.0 AND GPL-3.0-or-later` 双许可分发。如果你的商业软件、移动端输入法或独立研究项目只想按 `Apache-2.0` 单独集成神经网络权重，可直接消费包内独立的 `weights.safetensors`（或源 BF16 权重）并移除 `lexicon.olex`，详见 [分层开源许可证指南](/models/licensing)。
