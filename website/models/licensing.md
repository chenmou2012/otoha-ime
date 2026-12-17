---
title: 分层开源许可证指南
description: 说明 Otoha 程序代码（GPL-3.0-or-later）、神经网络权重与官方 SAE 特征包（Apache-2.0），以及 OMP v2.0 / OLP v1.0 / ORP v1.0 资产的分层授权与商用集成方式。
---

# 分层开源许可证指南

Otoha 将**输入法程序代码**、**神经网络权重与 SAE 特征包**以及**词库 / 规则包**清晰分层授权：

- 输入法客户端、运行时、控制面板与工具链源代码采用 **`GPL-3.0-or-later`**，保障软件本身及衍生修改持续开源；
- 神经网络模型权重（`weights.safetensors` 与 BF16 源检查点）以及配套公开的 **BatchTopK SAE 特征包** 单独采用 **`Apache-2.0`**，方便其他开源输入法、学术研究或商业产品自由集成、微调、做机械可解释性定制和再分发，不受 GPL 传染条款约束。

## 资产授权矩阵

| 资产类型 | 包含文件示例 | 许可证 | 商用与再分发说明 |
| :--- | :--- | :---: | :--- |
| **神经网络权重（`weights.safetensors` / 源 BF16）** | `weights.safetensors`、词表与架构元数据、`m261216flash-soup-best-ptbf16.pt` 等 | `Apache-2.0` | 允许开源或闭源项目直接提取、集成、量化、微调与再分发 |
| **官方 SAE 开放特征包** | `otoha-v2-flash-1217-sae.tar.zst`（`sae_weights.safetensors`、`features.jsonl`、`sanity_100.jsonl`） | `Apache-2.0` | 允许自由分析、编译稀疏 `JumpReLU` 补丁与商用二次定制 |
| **官方自包含 OMP v2.0 `.omp` 归档** | 如 `otoha-v2-flash-1217-w4dec-i8.omp`（强制内嵌衍生自 `rime-ice` 的基础词库 `lexicon.olex`） | `Apache-2.0 AND GPL-3.0-or-later` | 神经权重为 `Apache-2.0`，内嵌基础词库受 `GPL-3.0-or-later` 约束，包内同时附带 `LICENSE-NEURAL.txt` 与 `LICENSE-LEXICON.txt` |
| **独立扩展词库包（`.olp`）** | `manifest.json` + OLEX 词库数据 | 依各包 `manifest.json` 声明 | 衍生自 `rime-ice` 的包为 `GPL-3.0-or-later`；自建或 CC 词库可独立声明 |
| **可编程规则包（`.orp`）** | `manifest.json` + Rhai 规则脚本 | 依各包 `manifest.json` 声明 | 各自独立授权，不与神经权重耦合 |
| **输入法产品源代码** | `crates/`、`frontends/`、`apps/studio/`、`services/`、`tools/`、`packaging/` | `GPL-3.0-or-later` | 分发修改后的二进制必须按 GPL-3.0 开源对应源码 |

## 商业或闭源项目如何纯按 `Apache-2.0` 集成？

虽然面向终端用户的完整 [`OMP v2.0`](/spec/omp-v2) 模型包强制内嵌 `lexicon.olex` 以确保开箱即用，但如果你的产品（例如移动端输入法、硬件固件或闭源商业软件）只需要使用 Otoha 的神经拼音整句模型，不打算引入 `GPL-3.0` 词库：

1. **直接消费 `Apache-2.0` 神经权重**：直接从官方源权重（BF16 `.pt`）导出，或从 `.omp` 归档中仅提取独立的 **`weights.safetensors`** 与架构/词表元数据，彻底移除衍生自 `rime-ice` 的 `lexicon.olex` 与 `LICENSE-LEXICON.txt`。
2. **接入自有非 GPL 词库或纯神经管线**：在应用层按 [`OMP v2.0` §4–§5](/spec/omp-v2) 实现单文件 SafeTensors 前向计算（及可选 `sae_patch.safetensors` 钩子），搭配你自己的非 GPL 词库或纯神经推理。
3. **履行基本合规义务**：在你的产品许可声明中保留 `Apache-2.0` 许可全文及 Otoha 归属说明即可，无需公开你自己的业务源码。

## 第三方开源致谢

完整的第三方版权与许可归属清单维护在仓库根目录 [`NOTICE`](https://github.com/sakura-madoromi/otoha-ime/blob/main/NOTICE)，涵盖 Fcitx 5、Rime / Weasel、`rime-ice`、OpenCC、Tauri、`rPGP` 与 Cloudflare Workers 工具链。
