<div align="center">

<img src="studio/src-tauri/icons/icon.png" alt="Otoha 音羽输入法图标" width="84" height="84" />

# Otoha 音羽输入法

运行在本地单核 CPU 上的中文拼音整句输入法。推理进程不联网，程序代码采用 GPL-3.0-or-later，神经网络权重采用 Apache-2.0。

[![CI](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml/badge.svg)](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml)
[![Docs: otoha.xyber-nova.space](https://img.shields.io/badge/Docs-otoha.xyber--nova.space-0d9488.svg)](https://otoha.xyber-nova.space)
[![Code License: GPL-3.0-or-later](https://img.shields.io/badge/Code-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Model License: Apache-2.0](https://img.shields.io/badge/Models-Apache--2.0-green.svg)](packaging/licenses/LICENSE-APACHE-2.0.txt)
[![OMP Spec: v1.0](https://img.shields.io/badge/OMP%20Spec-v1.0-informational.svg)](docs/MODEL_STANDARD.md)
[![Platforms: Linux | Windows | macOS](https://img.shields.io/badge/Platforms-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey.svg)](#快速开始)

</div>

Otoha 在本机 CPU 上直接运行神经拼音转汉字整句模型。Linux 端提供原生 Fcitx5 5.1+ 插件，Windows 端提供独立命名空间的 Rime + Weasel 前端，macOS 端提供原生 InputMethodKit 输入法，配合跨平台托盘控制面板 Otoha Studio 管理模型与输入设置。完整使用手册见 [otoha.xyber-nova.space](https://otoha.xyber-nova.space)。

<p align="center">
  <img src="docs/assets/screenshots/fcitx5-tab-light.png" alt="Fcitx5 下使用 Otoha 输入并按 Tab 原地切换同音整句的实拍截图" width="820" />
  <br />
  <sub>Linux Fcitx5（<code>otoha-light</code> 主题）实拍：输入小鹤双拼自动展开全拼音节，按 <code>Tab</code> 原地切换同音整句并显示差异注释</sub>
</p>

## 实测表现

<p align="center">
  <a href="docs/assets/e01_ecosystem_overview_4bench_zh.png">
    <img src="docs/assets/e01_ecosystem_ob_chal_p1_zh.png" alt="OtohaBench v1 Challenge 高难对抗句准确率与单核延迟（点击查看完整四基准总览）" width="820" />
  </a>
  <br />
  <sub><b>OtohaBench v1 Challenge</b>（高难同音对抗集）· 点击查看 <a href="docs/assets/e01_ecosystem_overview_4bench_zh.png">完整四基准总览图</a>（含第三方 OpenIME PD / TP、自然句与对抗集）</sub>
</p>

<sub>评测口径：零上下文全拼整句冷启动、关闭个人学习与模糊音、AMD Ryzen 7 H 255 单核单线程（<code>taskset -c 0</code>）。外部开源引擎均采用各自现行桌面默认或推荐配置（水杉 MSIME <code>rerank-v2</code> ONNX <code>6x256/8x448</code>、青简词图+含章·通变重排 / 知意 1.4V2-L12、Rime 白霜+万象 LTS、Lime <code>dict-llm-v1</code> <code>n=400</code> 抽样）。图中 Otoha-1202y 曲线按音节序列推理（Beam-5）；不带隔音符的裸连全拼端到端 <code>compose</code> 实测为第三方 OpenIME PD <b>81.1%</b>（6.2 ms）、OtohaBench Natural <b>83.5%</b>、Challenge <b>79.8%</b>。</sub>

## 功能概览

- 本地单核 CPU 整句推理，支持全拼、7 套主流双拼（小鹤、自然码、微软、搜狗、紫光、智能 ABC、拼音加加）与自定义双拼，支持 11 组模糊音、简全混拼与未完音节续写。
- 遇到同音整句歧义时，停手后会在第 1 候选末尾显示 `⇥` 轻提示；按 `Tab` 可在 5 路（多路径切分时更多）整句候选中原地切换，并在末尾标出 `{k}/{n} · 旧→新` 差异注释。
- 神经权重与经典词库打包为单个 `.omp` 模型文件，在 Otoha Studio 的「模型管理」中可直接下载、导入、热切换与回滚。
- Linux 端是独立的 Fcitx5 原生插件，不修改 `fcitx5-rime`；Windows 端使用独立的 COM GUID、服务名、注册表键与用户目录，可与官方小狼毫同时安装。关闭 Studio 窗口不会中断打字。
- 推理守护进程 `otoha-runtime` 与输入法前端不含网络库，也不落盘键入明文。联网更新检测、公告拉取与可选匿名统计只在 `otoha-studio` 中运行，且首次启动必须经用户明确同意。细节见 [SECURITY.md](SECURITY.md) 与 [docs/UPDATE_PROTOCOL.md](docs/UPDATE_PROTOCOL.md)。

<p align="center">
  <img src="docs/assets/screenshots/studio-models.png" alt="Otoha Studio 模型管理界面实拍" width="820" />
</p>

## 快速开始

- Linux（Arch Linux / Ubuntu 24.04 & 26.04 / Debian 13 / Fedora 43–45）：通过官方 OpenPGP 签名软件源（`pacman` / `apt` / `dnf`）安装 `otoha`（包含 `otoha-runtime`、`otoha-studio` 和 `fcitx5-otoha`），启用 `systemctl --user enable --now otoha-worker.service`，然后在 Fcitx5 设置中添加「Otoha（音羽）」。安装命令见 [Linux 安装指南](https://otoha.xyber-nova.space/guide/install-linux)，源构建脚本见 [packaging/repos/README.md](packaging/repos/README.md)。
- Windows 10 / 11：从 [GitHub Releases](https://github.com/sakura-madoromi/otoha-ime/releases) 或 [下载中心](https://otoha.xyber-nova.space/download) 下载 `Otoha-Setup-0.4.1-x64.exe` 安装，按 `Win + Space` 切换即可。构建说明见 [rime/README-windows.md](rime/README-windows.md)。
- macOS 14+（Apple Silicon；Intel 支持源码构建）：支持终端一键安装（`curl -fsSL https://raw.githubusercontent.com/sakura-madoromi/otoha-ime/main/packaging/macos/install-release.sh | bash`）、Homebrew Cask 或从 [GitHub Releases](https://github.com/sakura-madoromi/otoha-ime/releases) 下载 `.pkg` / `.tar.gz`（与系统输入法及鼠须管零冲突共存）。安装、Gatekeeper 说明与源码构建详见 [macos/README.md](macos/README.md)。
- 安装完成后打开 Otoha Studio，进入「模型管理」下载并启用首选 `.omp` 模型，或通过命令行导入：

```bash
otoha-runtime import path/to/otoha-20261202y.omp
otoha-runtime switch-model otoha-20261202y
```

## 开源许可证

程序代码与神经网络权重分开授权：

| 资产范围 | 许可证 | 说明 |
| :--- | :---: | :--- |
| 神经网络模型权重（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及训练检查点） | `Apache-2.0` | 允许开源或闭源商业项目独立集成与再分发，不受 GPL 约束（[全文](packaging/licenses/LICENSE-APACHE-2.0.txt)） |
| 输入法产品源代码（前后端、运行时、控制面板、工具链与打包脚本） | `GPL-3.0-or-later` | 本仓库主体代码（[全文](LICENSE)） |
| 历史 Rime 桥接补丁（`rime/bridge.{h,cpp}`、`rime/upstream.patch`） | `LGPL-2.1-or-later` | 延续上游 `fcitx5-rime` 许可证 |
| 官方一体化 `.omp` 模型包（如 `otoha-20261202y.omp`） | `Apache-2.0 AND GPL-3.0-or-later` | 同包包含 `Apache-2.0` 神经权重和衍生自 `rime-ice`（`GPL-3.0`）的经典词库 `lexicon.olex` |

如果下游项目只想按 `Apache-2.0` 集成神经权重，可直接提取 `encoder.onnx`、`decoder.onnx`、`lm_head.bin` 并搭配自有非 GPL 词库，或等待后续同步发布的不含词库纯 `Apache-2.0` 权重归档。完整第三方归属见 [NOTICE](NOTICE)。

## 本地构建与贡献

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

- 开发约定与提交流程：[CONTRIBUTING.md](CONTRIBUTING.md)
- `.omp` 模型包标准：[docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md)
- 行为准则与安全响应：[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) · [SECURITY.md](SECURITY.md)

感谢 [Fcitx 5](https://github.com/fcitx/fcitx5)、[Rime](https://github.com/rime/librime) / [Weasel](https://github.com/rime/weasel)、[rime-ice](https://github.com/iDvel/rime-ice)、[OpenCC](https://github.com/BYVoid/OpenCC)、[ONNX Runtime](https://github.com/microsoft/onnxruntime) 与 [Tauri](https://github.com/tauri-apps/tauri) 等开源项目（详见 [NOTICE](NOTICE)）。
