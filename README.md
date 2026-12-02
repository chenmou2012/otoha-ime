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

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/assets/e01_ecosystem_pd_p1_zh.png" alt="OpenIME PD test2k 整句准确率与单核延迟" />
      <br /><sub><b>OpenIME PD test2k</b> · 常规语料整句准确率与单核延迟</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/assets/e01_ecosystem_ob_chal_p1_zh.png" alt="OtohaBench v1 Challenge 高难对抗句准确率与单核延迟" />
      <br /><sub><b>OtohaBench v1 Challenge</b> · 高难对抗句准确率与单核延迟</sub>
    </td>
  </tr>
</table>

<sub>测试条件：零上下文全拼整句冷启动、关闭个人学习、AMD Ryzen 7 H 255 单核单线程（Beam-5）。点击图表可查看大图。</sub>

## 核心特性

- **纯本地毫秒级整句生成**：无需 GPU 与云端服务，普通笔记本单核 CPU 即可流畅跟手。
- **完整拼音输入能力**：支持全拼、7 套主流双拼与自定义双拼、11 组模糊音、简全混拼、未完音节续写及 `Tab` 整句轮换。
- **单文件 `.omp` 模型包**：神经网络权重与经典词库打包为单个 `.omp` 文件，可在 **Otoha Studio** 图形面板一键导入与热切换，无需重启。
- **与既有输入法零冲突共存**：Linux 端为原生 Fcitx5 5.1+ 插件（不干扰 `fcitx5-rime`）；Windows 端与官方小狼毫完全隔离；关闭控制面板窗口不影响打字。
- **离线零明文隐私**：不联网、不落盘任何用户输入的汉字、拼音或按键明文，本地仅保存纯数值聚合统计。安全边界详见 [SECURITY.md](SECURITY.md)。

## 快速开始

- **Arch Linux（AUR）**：安装拆分包 `otoha`（含运行时、Otoha Studio 与 Fcitx5 插件）及可选预置模型包 `otoha-model-pro`，在 Fcitx5 中添加 **Otoha（音羽）** 即可使用。详见 [packaging/aur/README.md](packaging/aur/README.md)。
- **Windows 10 / 11**：从 GitHub Releases 下载并运行 `Otoha-Setup-<版本>-x64.exe`（可与官方小狼毫同时安装）。构建与打包说明见 [rime/README-windows.md](rime/README-windows.md)。
- **导入 / 切换模型包**：在 **Otoha Studio → 本地模型** 中选择 `.omp` 文件直接启用，或使用命令行：

```bash
otoha-runtime import path/to/otoha-20261202a-pro.omp
otoha-runtime switch-model <model_id>
```

## 开源许可证

本项目采用 **代码与神经网络权重分离授权**：

| 资产范围 | 许可证 | 说明 |
| :--- | :---: | :--- |
| **神经网络模型权重**（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及训练检查点） | **`Apache-2.0`** | 宽松商用许可，第三方开源或闭源项目均可独立集成，不受 GPL 传染（[全文](packaging/licenses/LICENSE-APACHE-2.0.txt)） |
| **输入法产品源代码**（前后端、运行时、控制面板、工具链与打包脚本） | **`GPL-3.0-or-later`** | 本仓库主体程序代码（[全文](LICENSE)） |
| **历史 Rime 桥接补丁**（`rime/bridge.{h,cpp}`、`rime/upstream.patch`） | **`LGPL-2.1-or-later`** | 延续上游 `fcitx5-rime` 许可证 |
| **官方一体化 `.omp` 模型包**（如 `otoha-20261202a-pro.omp`） | **`Apache-2.0 AND GPL-3.0-or-later`** | 同包内置了 `Apache-2.0` 神经权重与衍生自 `rime-ice`（`GPL-3.0`）的经典词库 `lexicon.olex` |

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
