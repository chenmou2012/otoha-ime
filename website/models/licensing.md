---
title: 分层开源许可证指南
description: 说明 Otoha 程序代码（GPL-3.0-or-later）、神经网络权重（Apache-2.0）与 OMP v2 / OLP v1 / ORP v1 三包分开授权的规则与商用集成方式。
---

# 分层开源许可证指南

Otoha 将**输入法程序代码**、**神经网络权重**与**可选扩展词库**分开授权：

- 输入法客户端与运行时代码采用 **`GPL-3.0-or-later`**，保障软件本身及衍生修改持续开源；
- 神经网络权重单独采用 **`Apache-2.0`**，方便其他开源输入法、学术研究或商业产品自由集成、微调和再分发，不受 GPL 传染条款约束。

## 资产授权矩阵

| 资产类型 | 包含文件示例 | 许可证 | 商用与再分发说明 |
| :--- | :--- | :---: | :--- |
| **神经网络权重（OMP v2 纯神经）** | `weights.safetensors`、`vocab`、`manifest.json`（不含 `lexicon` 字段） | `Apache-2.0` | 允许开源或闭源项目独立集成、量化、微调与再分发 |
| **神经网络权重（OMP v1 历史格式）** | `encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及训练检查点 | `Apache-2.0` | 同上，仅需保留 `Apache-2.0` 许可与归属声明 |
| **官方一体化 `.omp` 归档（含词库）** | 如 `otoha-20261205h.omp`（内置衍生自 `rime-ice` 的 `lexicon.olex`） | `Apache-2.0 AND GPL-3.0-or-later` | 神经权重为 `Apache-2.0`，附带的经典词库受 `GPL-3.0-or-later` 约束 |
| **独立扩展词库包（`.olp`）** | `manifest.json` + 词库数据 | 依各包 `manifest.json` 声明 | 衍生自 `rime-ice` 的包为 `GPL-3.0-or-later`；自建或 CC 词库可独立声明 |
| **可编程规则包（`.orp`）** | `manifest.json` + 规则脚本 | 依各包 `manifest.json` 声明 | 各自独立授权，不与神经权重耦合 |
| **输入法产品源代码** | `crates/`、`frontends/`、`apps/studio/`、`services/`、`tools/`、`packaging/` | `GPL-3.0-or-later` | 分发修改后的二进制必须按 GPL-3.0 开源对应源码 |

## 商业或闭源项目如何纯按 `Apache-2.0` 集成？

如果你的产品（例如移动端输入法、硬件固件或商业软件）只需要使用 Otoha 的神经拼音整句模型，不打算引入 `GPL-3.0` 词库：

1. **优先选用 `OMP v2.0` 纯神经包**：[`OMP v2.0`](/spec/omp-v2) 已将内置 `lexicon` 字段设为可选，可直接加载仅含 `weights.safetensors`、词表与元数据的纯 `Apache-2.0` 模型归档，并在应用层挂载你自己的非 GPL 词库或使用纯神经管线。
2. **若基于 `OMP v1.0` 一体化归档提取**：只需提取神经权重部件（`encoder.onnx`、`decoder.onnx`、`lm_head.bin`）与词表/配置，彻底移除衍生自 `rime-ice` 的 `lexicon.olex`。
3. **履行基本合规义务**：在你的产品许可声明中保留 `Apache-2.0` 许可全文及 Otoha 归属说明即可，无需公开你自己的业务源码。

## 第三方开源致谢

完整的第三方版权与许可归属清单维护在仓库根目录 [`NOTICE`](https://github.com/sakura-madoromi/otoha-ime/blob/main/NOTICE)，涵盖 Fcitx 5、Rime / Weasel、`rime-ice`、OpenCC、ONNX Runtime、Tauri、`rPGP` 与 Cloudflare Workers 工具链。
