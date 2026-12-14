<div align="center">

<img src="apps/studio/src-tauri/icons/icon.png" alt="Otoha 音羽输入法图标" width="84" height="84" />

# Otoha 音羽输入法

运行在本地单核 CPU 上的中文拼音整句输入法。推理进程不联网，程序代码采用 GPL-3.0-or-later，神经网络权重采用 Apache-2.0。

[![CI](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml/badge.svg)](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml)
[![Docs: otoha.xyber-nova.space](https://img.shields.io/badge/Docs-otoha.xyber--nova.space-0d9488.svg)](https://otoha.xyber-nova.space)
[![Code License: GPL-3.0-or-later](https://img.shields.io/badge/Code-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Model License: Apache-2.0](https://img.shields.io/badge/Models-Apache--2.0-green.svg)](packaging/licenses/LICENSE-APACHE-2.0.txt)
[![OMP Spec: v1.0](https://img.shields.io/badge/OMP%20Spec-v1.0-informational.svg)](docs/MODEL_STANDARD.md)
[![Platforms: Linux | macOS | Windows](https://img.shields.io/badge/Platforms-Linux%20%7C%20macOS%20%7C%20Windows-lightgrey.svg)](#快速开始)

</div>

Otoha 在本机 CPU 上直接运行神经拼音转汉字整句模型。Linux 端提供原生 Fcitx5 5.1+ 插件，macOS 端提供原生 Swift InputMethodKit 输入法，Windows 端提供独立命名空间的 Rime + Weasel 前端；由统一控制面 `otohactl` 负责进程生命周期、模型管理与可选定时更新，并配合按需启动的图形控制面板 Otoha Studio 管理设置。完整使用手册见 [otoha.xyber-nova.space](https://otoha.xyber-nova.space)。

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

<sub>评测口径：零上下文全拼整句冷启动、关闭个人学习与模糊音、AMD Ryzen 7 H 255 单核单线程（<code>taskset -c 0</code>）。外部开源引擎均采用各自现行桌面默认或推荐配置（水杉 MSIME <code>rerank-v2</code> ONNX <code>6x256/8x448</code>、青简词图+含章·通变重排 / 知意 1.4V2-L12、Rime 白霜+万象 LTS、Lime <code>dict-llm-v1</code> <code>n=400</code> 抽样）。图中 Otoha-1205h 曲线按音节序列推理（默认推荐 Beam-3，PD 84.0% / TP 63.9% / Natural 87.0% / Challenge 84.5%）；不带隔音符的裸连全拼端到端 <code>compose</code> 实测为第三方 OpenIME PD <b>80.3%</b>（8.4 ms）、OtohaBench Natural <b>84.7%</b>、Challenge <b>81.5%</b>（5,054 次真实逐键总 P50 <b>4.83 ms</b>）。</sub>

## 功能概览

- 本地单核 CPU 整句推理，支持全拼、7 套主流双拼（小鹤、自然码、微软、搜狗、紫光、智能 ABC、拼音加加）与自定义双拼，支持 11 组模糊音、简全混拼与未完音节续写。
- 遇到同音整句歧义时，停手后会在第 1 候选末尾显示 `⇥` 轻提示；按 `Tab` 可在 5 路（多路径切分时更多）整句候选中原地切换，并在末尾标出 `{k}/{n} · 旧→新` 差异注释。
- 神经权重与经典词库打包为单个 `.omp` 模型文件，在 Otoha Studio 的「模型管理」中可直接下载、导入、热切换与回滚。
- 三端零冲突共存：Linux 端是独立的 Fcitx5 原生插件，不修改 `fcitx5-rime`；macOS 端为独立的 `~/Library/Input Methods/Otoha.app` 原生输入法包，不干扰系统输入法或鼠须管；Windows 端使用独立的 COM GUID、服务名、注册表键与用户目录，可与官方小狼毫同时安装。Studio 默认按需启动，关闭窗口即退出释放内存（亦可在偏好设置中开启托盘驻留），不会中断打字或后台定时更新。
- 物理零网络隔离：推理守护进程 `otoha-runtime`、三端输入法前端以及图形面板 `otoha-studio` 均不含直接网络依赖，绝不上传任何键入内容；联网更新检测、公告拉取、模型下载与可选匿名统计仅在独立的控制面二进制 `otohactl` 中按需运行，且首次使用前必须经用户明确同意（细节见 [SECURITY.md](SECURITY.md) 与 [docs/UPDATE_PROTOCOL.md](docs/UPDATE_PROTOCOL.md)）。
- 本地习惯学习与严格无痕（ZDR）：日常本地习惯学习（含纠错驱动造词、候选栏 `Ctrl+Delete` / `Shift+Delete` 原地遗忘与按应用初始中英文记忆）独立隔离于本机私有库 `user_learning.db`（`0600`），日志与 `stats.sqlite3` 保持零明文；开启**隐私模式（严格无痕 ZDR）**后中文输入正常但完全不读不写习惯库与统计并绕过缓存，且随时可通过 Studio 或 `otohactl learning clear` 物理清除全部个人学习记录。

<p align="center">
  <img src="docs/assets/screenshots/studio-models.png" alt="Otoha Studio 模型管理界面实拍" width="820" />
</p>

## 快速开始

- **Linux / macOS（零包管理器依赖，装完即用）**：运行统一安装脚本（自动拉取预编译二进制、内置 ONNX Runtime 与基础模型包、注册后台服务并启动后自动追新最新模型）：

```bash
curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh
```

  Linux 端装完后在 Fcitx5 配置中添加「Otoha（音羽）」即可打字（无 root / 不可变发行版可加 `-s -- --no-sudo`，纯离线可加 `-s -- --offline`，卸载加 `-s -- --uninstall`），详见 [Linux 安装指南](https://otoha.xyber-nova.space/guide/install-linux)；macOS 端装完后在「系统设置 → 键盘 → 输入法」中添加「Otoha（音羽）」即可使用，本地源码构建说明见 [frontends/macos/README.md](frontends/macos/README.md)。
- **Windows 10 / 11**：从 [GitHub Releases](https://github.com/sakura-madoromi/otoha-ime/releases) 或 [下载中心](https://otoha.xyber-nova.space/download) 下载自包含安装包 `Otoha-Setup-0.4.2-rc.1-x64.exe`（已内置基础模型与 ONNX Runtime），安装后按 `Win + Space` 切换即可直接打字，后台会自动检查并热更新最新签名模型。构建说明见 [frontends/windows-weasel/README-windows.md](frontends/windows-weasel/README-windows.md)。
- 如需手动导入本地 `.omp` 模型包或切换版本，可在 Otoha Studio「模型管理」操作，或通过命令行：

```bash
otohactl model import path/to/otoha-20261205h.omp
otohactl model switch otoha-20261205h
```

## 开源许可证

程序代码与神经网络权重分开授权：

| 资产范围 | 许可证 | 说明 |
| :--- | :---: | :--- |
| 神经网络模型权重（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及训练检查点） | `Apache-2.0` | 允许开源或闭源商业项目独立集成与再分发，不受 GPL 约束（[全文](packaging/licenses/LICENSE-APACHE-2.0.txt)） |
| 输入法产品源代码（前后端、运行时、控制面板、工具链与打包脚本） | `GPL-3.0-or-later` | 本仓库主体代码（[全文](LICENSE)） |
| 官方一体化 `.omp` 模型包（如 `otoha-20261205h.omp`） | `Apache-2.0 AND GPL-3.0-or-later` | 同包包含 `Apache-2.0` 神经权重和衍生自 `rime-ice`（`GPL-3.0`）的经典词库 `lexicon.olex` |

如果下游项目只想按 `Apache-2.0` 集成神经权重，可直接提取 `encoder.onnx`、`decoder.onnx`、`lm_head.bin` 并搭配自有非 GPL 词库，或等待后续同步发布的不含词库纯 `Apache-2.0` 权重归档。完整第三方归属见 [NOTICE](NOTICE)。

## 本地构建与贡献

<details>
<summary>展开查看本地构建与测试命令</summary>

```bash
# Rust 协议库与运行时测试 + Clippy
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets

# Linux 原生 Fcitx5 插件编译与集成测试
cmake -S frontends/fcitx5 -B frontends/fcitx5/build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build frontends/fcitx5/build && ctest --test-dir frontends/fcitx5/build --output-on-failure

# Otoha Studio 前端构建
(cd apps/studio && pnpm install --frozen-lockfile && pnpm build)
```

</details>

- 开发约定与提交流程：[CONTRIBUTING.md](CONTRIBUTING.md)
- `.omp` 模型包标准：[docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md)
- 行为准则与安全响应：[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) · [SECURITY.md](SECURITY.md)

感谢 [Fcitx 5](https://github.com/fcitx/fcitx5)、[Rime](https://github.com/rime/librime) / [Weasel](https://github.com/rime/weasel)、[rime-ice](https://github.com/iDvel/rime-ice)、[OpenCC](https://github.com/BYVoid/OpenCC)、[ONNX Runtime](https://github.com/microsoft/onnxruntime) 与 [Tauri](https://github.com/tauri-apps/tauri) 等开源项目（详见 [NOTICE](NOTICE)）。
