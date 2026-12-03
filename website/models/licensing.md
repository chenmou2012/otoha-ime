---
title: 分层开源许可证指南
description: 说明 Otoha 程序代码（GPL-3.0-or-later）与神经网络权重（Apache-2.0）分开授权的规则与商用集成方式。
---

# 分层开源许可证指南

Otoha 将输入法程序代码与神经网络模型权重分开授权：程序主体保持 `GPL-3.0-or-later` 开源，神经网络权重单独以 `Apache-2.0` 发布，方便其他开源项目、学术研究或商业软件直接复用模型。

## 资产授权清单

| 资产范围 | 许可证 | 说明 |
| :--- | :---: | :--- |
| 神经网络模型权重（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及训练检查点） | `Apache-2.0` | 允许开源或闭源商业项目独立集成、微调与再分发，不受 GPL 约束 |
| 输入法产品源代码（`runtime/`、`studio/`、`fcitx5/`、`common/`、打包脚本与更新服务） | `GPL-3.0-or-later` | 可自由使用、修改与分发；分发修改后的二进制须按 GPL-3.0 开源对应源码 |
| 历史 Rime 桥接补丁（`rime/bridge.{h,cpp}`、`rime/upstream.patch`） | `LGPL-2.1-or-later` | 延续上游 `fcitx5-rime` 许可证要求 |
| 官方一体化 `.omp` 模型包（如 `otoha-20261202y.omp`） | `Apache-2.0 AND GPL-3.0-or-later` | 同包包含 `Apache-2.0` 神经权重和衍生自 `rime-ice`（`GPL-3.0`）的经典词库 `lexicon.olex` |

## 仅按 `Apache-2.0` 集成神经权重

如果你的商业软件、移动端输入法或独立研究只需要使用神经拼音模型，不打算引入 `GPL-3.0` 经典词库：

1. 直接从包内提取三个神经部件（`encoder.onnx`、`decoder.onnx`、`lm_head.bin`）和对应词表与配置，或等待官方同步提供的无词库纯 `Apache-2.0` 权重归档；
2. 移除衍生自 `rime-ice` 的 `lexicon.olex`，改配自有非 GPL 词库或纯神经解码管线；
3. 保留 `Apache-2.0` 许可全文与归属声明即可合规分发。

## 第三方开源致谢

完整版权与许可归属清单见仓库根目录 [`NOTICE`](https://github.com/sakura-madoromi/otoha-ime/blob/main/NOTICE)，涵盖 Fcitx 5、Rime / Weasel、rime-ice、OpenCC、ONNX Runtime、Tauri、rPGP 及 Cloudflare Workers 工具链。
