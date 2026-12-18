<div align="center">

<img src="apps/studio/src-tauri/icons/icon.png" alt="Otoha 音羽输入法图标" width="84" height="84" />

# Otoha 音羽输入法

面向 **Linux（Fcitx5）** 的本地上下文感知中文拼音整句输入法。纯 Rust Native SIMD 推理，核心推理与客户端 6 个 crate 编译期零网络依赖，程序代码采用 GPL-3.0-or-later，神经网络权重与 SAE 开放包采用 Apache-2.0。

[![CI](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml/badge.svg)](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml)
[![Docs: otoha.madoromi.dev](https://img.shields.io/badge/Docs-otoha.madoromi.dev-0d9488.svg)](https://otoha.madoromi.dev)
[![Code License: GPL-3.0-or-later](https://img.shields.io/badge/Code-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Model License: Apache-2.0](https://img.shields.io/badge/Models-Apache--2.0-green.svg)](packaging/licenses/LICENSE-APACHE-2.0.txt)
[![OMP Spec: v2.0](https://img.shields.io/badge/OMP%20Spec-v2.0-informational.svg)](docs/MODEL_STANDARD_V2.md)
[![Platform: Linux Fcitx5](https://img.shields.io/badge/Platform-Linux%20Fcitx5-lightgrey.svg)](#快速开始)

</div>

> [!NOTE]
> **macOS 社区维护发行版（`chenmou2012/otoha-mac`）**
>
> 本仓库基于上游 [sakura-madoromi/otoha-ime](https://github.com/sakura-madoromi/otoha-ime) 持续同步核心引擎与 OMP v2.0 神经网络模型，专注维护 **macOS（Apple Silicon `arm64`，macOS 13+）** 原生 `InputMethodKit` 输入法、`launchd` 后台服务、`Otoha Studio.app` 双应用归档与 Homebrew Tap 分发。

## 快速开始（macOS · Apple Silicon）

### 方式一：Homebrew Cask（推荐）

```bash
# 1. 添加并信任社区 Homebrew Tap（新版 Homebrew 首次需 trust）
brew tap chenmou2012/otoha
brew trust chenmou2012/otoha

# 2. 一键安装 Otoha.app（输入法）+ Otoha Studio.app（控制面板）
# 当前版本使用 ad-hoc 签名，首次安装建议附加 --no-quarantine
brew install --cask --no-quarantine chenmou2012/otoha/otoha
```

升级与卸载：

```bash
# 升级至最新版
brew upgrade --cask chenmou2012/otoha/otoha

# 卸载（保留用户模型与学习记录；彻底清理数据请附加 --zap）
brew uninstall --cask chenmou2012/otoha/otoha
```

### 方式二：手动下载发行归档

从 [Releases](https://github.com/chenmou2012/otoha-mac/releases) 下载 `Otoha-<version>-macos-arm64.tar.gz`，解压后在目录内运行：

```bash
bash install-macos.sh
```

### 安装后启用输入法

1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」
2. 点击左下角「+」，在「简体中文」下添加「**Otoha 音羽输入法**」
3. 若列表未立即刷新，注销并重新登录当前 macOS 用户即可生效

详细架构与源码构建说明见 [frontends/macos/README.md](frontends/macos/README.md)。

---

Otoha 在本机 CPU 上通过纯 Rust Native SIMD 引擎直接运行上下文感知神经拼音转汉字整句模型，**零 ONNX Runtime 等重型推理库依赖**。Linux 端提供原生 Fcitx5 5.1+ 插件、单一常驻守护进程 `otoha-runtime`、薄命令行工具 `otohactl`，以及直连控制套接字的图形控制面板 Otoha Studio。完整使用手册与交互式基准评测见 [otoha.madoromi.dev](https://otoha.madoromi.dev)。

<p align="center">
  <img src="docs/assets/screenshots/fcitx5-tab-light.png" alt="Fcitx5 下使用 Otoha 输入并按 Tab 原地切换同音整句的实拍截图" width="820" />
  <br />
  <sub>Linux Fcitx5（<code>otoha-light</code> 主题）实拍：输入小鹤双拼自动展开全拼音节，按 <code>Tab</code> 原地切换同音整句并显示差异注释</sub>
</p>

## 实测表现（OtohaBench v1.5.1 · AMD Ryzen 5 3500X 纯 AVX2）

在无 AVX-512 / VNNI 的 AMD Ryzen 5 3500X（6 核 6 线程 Zen 2）上完全离线实测（关闭云端联想、个人学习与模糊音），`Otoha V2` 两个帕累托官方定版模型表现如下（完整 4 视图交互式对比见 [官网评测页](https://otoha.madoromi.dev/models/benchmarks)）：

| 官方模型档位（OMP v2.0） | 综合 P@1 | 真实前文六域 P@1 | 反事实双翻 | 尾键延迟 P50（多核 / 单核 1T） | 磁盘体积 / 峰值内存 |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **`Otoha V2 Flash 1217 W4Dec+I8`**（默认主力） | **`88.64%`** | `93.46%` | `75.34%` | **`2.75 ms`** (3T) / **`4.59 ms`** (1T) | `55.0 MiB` / `110.6 MiB` |
| **`Otoha V2 Pro 1215 W4+I8`**（高速旗舰） | **`90.05%`** | **`95.39%`** | **`76.71%`** | **`8.90 ms`** (3T) / **`7.43 ms`** (4T) / `16.28 ms` (1T) | `94 MiB` / `191.1 MiB` |

## 功能概览

- **纯 Rust Native SIMD 上下文整句推理**：原生支持 x86_64（AVX-512 VNNI / AVX2）与 ARM64（NEON `dotprod`），结合 Fcitx5 环绕文本直连与多轮前文编码器实现实时语境消歧；支持全拼、7 套主流双拼与自定义双拼、简全混拼与未完音节续写。
- **低分差 `Tab` 原地整句轮换**：遇到同音整句歧义时，停手后在第 1 候选末尾显示 `⇥` 轻提示；按 `Tab` 在多路整句候选中原地切换并标出 `{k}/{n} · 旧→新` 差异注释。
- **模块化三包生态 + AI Agent / SAE 模型定制**：
  - 神经模型遵循 [`OMP v2.0`](docs/MODEL_STANDARD_V2.md)（单文件 `weights.safetensors` + 强制内嵌基础词库 `lexicon.olex`），支持按需叠加 [`OLP v1.0`](docs/LEXICON_STANDARD_V1.md) 独立领域词库与 [`ORP v1.0`](docs/RULE_STANDARD_V1.md) Rhai 沙箱规则包；
  - 随官方权重同步公开 **BatchTopK SAE 特征包** 与 [`skills/otoha-sae-customizer/SKILL.md`](skills/otoha-sae-customizer/SKILL.md)，让你的 Coding Agent 在纯 CPU 上几分钟内编译几十 KB 的 **稀疏 `JumpReLU` 特征补丁**（`< 0.02 ms` 端侧开销，按模型绑定热挂载，未命中语境零扰动）。详见 [用 AI Agent + SAE 定制你的模型](https://otoha.madoromi.dev/models/sae-customization)。
- **6-Crate 编译期零网络审计与严格无痕隐私模式（ZDR）**：推理核心 `otoha-rt`、会话核心 `otoha-session`、本地持久化 `otoha-storage`、IPC 协议 `otoha-protocol`、命令行壳 `otoha-ctl` 与图形面板 `otoha-studio` 均经 CI `cargo tree` 强制审计零网络依赖；全仓仅独立隔离库 `otoha-updater` 承载可选联网更新（默认须用户显式同意后启用，永不接触输入流与习惯库）。本地习惯学习独立隔离于 `user_learning.db`（`0600`），日志与 `stats.sqlite3` 零明文；开启隐私模式（ZDR）后完全不读不写学习库与统计并清零前文缓存。细节见 [SECURITY.md](SECURITY.md) 与 [docs/UPDATE_PROTOCOL.md](docs/UPDATE_PROTOCOL.md)。

<p align="center">
  <img src="docs/assets/screenshots/studio-models.png" alt="Otoha Studio 推理引擎界面实拍" width="820" />
</p>

## 快速开始（Linux Fcitx5）

运行统一安装脚本（零发行版包管理器依赖，自动校验下载精简便携包与内置基础模型，注册 `systemd --user` 守护进程，升级时自动清理旧版 `otoha-update.timer`）：

```bash
curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh
```

装完后在 Fcitx5 配置中添加「Otoha（音羽）」即可打字（无 root / 不可变发行版可加 `-s -- --no-sudo`，纯离线可加 `-s -- --offline`，卸载加 `-s -- --uninstall`）。详见 [Linux 安装指南](https://otoha.madoromi.dev/guide/install-linux)。

手动导入本地 `.omp` 模型包或热挂载稀疏 `JumpReLU` 特征补丁：

```bash
otohactl model import path/to/otoha-v2-flash-1217-w4dec-i8.omp --switch
otohactl model patch import ./my-fix.sae_patch.safetensors
```

> **平台维护范围说明**：自 `v0.5.0-rc.1` 起，官方仅维护并提供 **Linux（Fcitx5）** 预编译包与完整测试保障。[`frontends/windows-weasel/`](frontends/windows-weasel/README.md)、[`packaging/windows/`](packaging/windows/README.md) 与 [`frontends/macos/`](frontends/macos/README.md) 保留历史源码骨架供社区认领维护，详情见 [平台支持说明](https://otoha.madoromi.dev/guide/platform-support)。

## 开源许可证

程序代码与神经网络权重分开授权：

| 资产范围 | 许可证 | 说明 |
| :--- | :---: | :--- |
| 神经网络模型权重（`weights.safetensors`、BF16 源检查点）与官方 SAE 特征包 | `Apache-2.0` | 允许开源或闭源商业项目直接提取、集成、微调与再分发，不受 GPL 约束（[全文](packaging/licenses/LICENSE-APACHE-2.0.txt)） |
| 输入法产品源代码（前后端、运行时、控制面板、工具链与打包脚本） | `GPL-3.0-or-later` | 本仓库主体代码（[全文](LICENSE)） |
| 官方自包含 OMP v2.0 `.omp` 归档 | `Apache-2.0 AND GPL-3.0-or-later` | 同包包含 `Apache-2.0` 神经权重 `weights.safetensors` 和衍生自 `rime-ice`（`GPL-3.0`）的内置基础词库 `lexicon.olex` |

如果下游项目只想按 `Apache-2.0` 集成神经权重，可直接消费 `weights.safetensors`（或源 BF16 权重）并搭配自有非 GPL 词库。完整第三方归属见 [NOTICE](NOTICE)。

## 本地构建与测试

<details>
<summary>展开查看本地构建、测试与 6-Crate 零网络审计命令</summary>

```bash
# Rust 全工作区测试、严格 Clippy 与 6-Crate 零网络审计
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
./tools/check-release-consistency.sh --check-zero-net

# Linux 原生 Fcitx5 插件编译与集成测试
cmake -S frontends/fcitx5 -B frontends/fcitx5/build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build frontends/fcitx5/build && ctest --test-dir frontends/fcitx5/build --output-on-failure

# Otoha Studio 前端检查与构建
(cd apps/studio && pnpm install --frozen-lockfile && pnpm typecheck && pnpm build)
```

</details>

- 开发约定与提交流程：[CONTRIBUTING.md](CONTRIBUTING.md) · [AGENTS.md](AGENTS.md)
- 开放包标准：[OMP v2.0](docs/MODEL_STANDARD_V2.md) · [OLP v1.0](docs/LEXICON_STANDARD_V1.md) · [ORP v1.0](docs/RULE_STANDARD_V1.md)
- AI Agent 模型定制技能：[skills/otoha-sae-customizer/SKILL.md](skills/otoha-sae-customizer/SKILL.md)
- 行为准则与安全响应：[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) · [SECURITY.md](SECURITY.md)

感谢 [Fcitx 5](https://github.com/fcitx/fcitx5)、[Rime](https://github.com/rime/librime) / [Weasel](https://github.com/rime/weasel)、[rime-ice](https://github.com/iDvel/rime-ice)、[OpenCC](https://github.com/BYVoid/OpenCC) 与 [Tauri](https://github.com/tauri-apps/tauri) 等开源项目（详见 [NOTICE](NOTICE)）。
