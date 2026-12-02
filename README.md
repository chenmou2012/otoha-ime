<div align="center">

<img src="studio/src-tauri/icons/icon.png" alt="Otoha 音羽输入法图标" width="84" height="84" />

# Otoha 音羽输入法

**本地神经网络中文拼音输入法：单核 CPU 毫秒级整句生成，代码与模型分层开源，离线零明文。**

[![CI](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml/badge.svg)](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml)
[![Code License: GPL-3.0-or-later](https://img.shields.io/badge/Code-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Model License: Apache-2.0](https://img.shields.io/badge/Models-Apache--2.0-green.svg)](packaging/licenses/LICENSE-APACHE-2.0.txt)
[![OMP Spec: v1.0](https://img.shields.io/badge/OMP%20Spec-v1.0-informational.svg)](docs/MODEL_STANDARD.md)
[![Platforms: Linux | Windows](https://img.shields.io/badge/Platforms-Linux%20%7C%20Windows-lightgrey.svg)](#快速开始)

</div>

Otoha 在本地单核 CPU 上运行整句拼音转汉字神经模型，提供 Linux 原生 Fcitx5 插件、Windows 零冲突定制 Rime + Weasel 前端，以及跨平台托盘控制面板 **Otoha Studio**。程序源代码采用 **`GPL-3.0-or-later`**，**神经网络模型权重采用 `Apache-2.0`**（详见 [开源许可证](#开源许可证)）。

## 实测表现

<p align="center">
  <a href="docs/assets/e01_ecosystem_overview_4bench_zh.png">
    <img src="docs/assets/e01_ecosystem_ob_chal_p1_zh.png" alt="OtohaBench v1 Challenge 高难对抗句准确率与单核延迟（点击查看完整四基准总览）" width="820" />
  </a>
  <br />
  <sub><b>OtohaBench v1 Challenge</b>（高难同音对抗集）· 点击图片查看 <a href="docs/assets/e01_ecosystem_overview_4bench_zh.png">完整四基准总览图</a>（含第三方 OpenIME PD / TP、自然句与对抗集）</sub>
</p>

<sub>评测口径：零上下文全拼整句冷启动、关闭个人学习与模糊音、AMD Ryzen 7 H 255 单核单线程（<code>taskset -c 0</code>）。外部开源引擎均采用各自现行桌面默认或推荐配置（如水杉 MSIME <code>rerank-v2</code> ONNX <code>6x256/8x448</code>、青简词图+含章·通变重排 / 知意 1.4V2-L12、Rime 白霜+万象 LTS、Lime <code>dict-llm-v1</code> <code>n=400</code> 抽样）。图中 Otoha-1202y 曲线按音节序列推理（Beam-5）；不带隔音符的裸连全拼端到端 <code>compose</code> 实测为第三方 OpenIME PD <b>81.1%</b>（6.2 ms）、OtohaBench Natural <b>83.5%</b>、Challenge <b>79.8%</b>。</sub>

## 核心特性

- **纯本地毫秒级整句生成**：无需 GPU 与云端服务，普通笔记本单核 CPU 即可流畅跟手。
- **完整拼音输入能力**：支持全拼、7 套主流双拼与自定义双拼、11 组模糊音、简全混拼、未完音节续写及 `Tab` 整句轮换。
- **单文件 `.omp` 模型包**：神经网络权重与经典词库打包为单个 `.omp` 文件，可在 **Otoha Studio** 图形面板一键导入与热切换，无需重启。
- **与既有输入法零冲突共存**：Linux 端为原生 Fcitx5 5.1+ 插件（不干扰 `fcitx5-rime`）；Windows 端与官方小狼毫完全隔离；关闭控制面板窗口不影响打字。
- **核心引擎物理断网与 Opt-in 验签更新**：推理进程 `otoha-runtime` 与输入法前端 100% 不含网络代码、不落盘任何键入明文；控制面板 **Otoha Studio** 经用户显式同意后支持多版本程序/模型更新检测（Ed25519 / OpenPGP 离线验签 + 多镜像回退）、Windows 一键升级与卸载、跨平台 `.omp` 模型热更新回滚，以及可选可重置匿名活跃统计（开源服务端位于 `services/update-server/`）。安全边界详见 [SECURITY.md](SECURITY.md) 与 [docs/UPDATE_PROTOCOL.md](docs/UPDATE_PROTOCOL.md)。

## 快速开始

- **Arch Linux（AUR）**：安装拆分包 `otoha`（含运行时、Otoha Studio 与 Fcitx5 插件）及可选预置模型包 `otoha-model`，在 Fcitx5 中添加 **Otoha（音羽）** 即可使用。详见 [packaging/aur/README.md](packaging/aur/README.md)。
- **Windows 10 / 11**：从 GitHub Releases 下载并运行 `Otoha-Setup-<版本>-x64.exe`（可与官方小狼毫同时安装）。构建与打包说明见 [rime/README-windows.md](rime/README-windows.md)。
- **导入 / 切换模型包**：在 **Otoha Studio → 本地模型** 中选择 `.omp` 文件直接启用，或使用命令行：

```bash
otoha-runtime import path/to/otoha-20261202a.omp
otoha-runtime switch-model <model_id>
```

## 开源许可证

本项目采用 **代码与神经网络权重分离授权**：

| 资产范围 | 许可证 | 说明 |
| :--- | :---: | :--- |
| **神经网络模型权重**（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及训练检查点） | **`Apache-2.0`** | 宽松商用许可，第三方开源或闭源项目均可独立集成，不受 GPL 传染（[全文](packaging/licenses/LICENSE-APACHE-2.0.txt)） |
| **输入法产品源代码**（前后端、运行时、控制面板、工具链与打包脚本） | **`GPL-3.0-or-later`** | 本仓库主体程序代码（[全文](LICENSE)） |
| **历史 Rime 桥接补丁**（`rime/bridge.{h,cpp}`、`rime/upstream.patch`） | **`LGPL-2.1-or-later`** | 延续上游 `fcitx5-rime` 许可证 |
| **官方一体化 `.omp` 模型包**（如 `otoha-20261202a.omp`） | **`Apache-2.0 AND GPL-3.0-or-later`** | 同包内置了 `Apache-2.0` 神经权重与衍生自 `rime-ice`（`GPL-3.0`）的经典词库 `lexicon.olex` |

> **仅按 `Apache-2.0` 使用神经模型**：官方 GitHub Releases 与 Hugging Face 将同步提供不含 `lexicon.olex` 的纯 `Apache-2.0` 神经权重包；下游亦可独立提取神经三部件并搭配自有非 GPL 词库。完整第三方归属见 [NOTICE](NOTICE)。

## 开发者与参与贡献

<details>
<summary>展开查看本地构建与测试命令</summary>

```bash
# Rust 协议库与运行时测试 + Clippy
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets

# Linux 原生 Fcitx5 插件编译与集成测试
cmake -S fcitx5 -B fcitx5/build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build fcitx5/build && ctest --test-dir fcitx5/build --output-on-failure

# Otoha Studio 前端构建
(cd studio && pnpm install --frozen-lockfile && pnpm build)
```

</details>

- 架构约定、开发规范与提交流程：[CONTRIBUTING.md](CONTRIBUTING.md)
- `.omp` 模型包标准与第三方适配：[docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md)
- 社区行为准则与安全响应：[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) · [SECURITY.md](SECURITY.md)

---

感谢 [Fcitx 5](https://github.com/fcitx/fcitx5)、[Rime](https://github.com/rime/librime) / [Weasel](https://github.com/rime/weasel)、[rime-ice](https://github.com/iDvel/rime-ice)、[OpenCC](https://github.com/BYVoid/OpenCC)、[ONNX Runtime](https://github.com/microsoft/onnxruntime) 与 [Tauri](https://github.com/tauri-apps/tauri) 等开源项目（详见 [NOTICE](NOTICE)）。
