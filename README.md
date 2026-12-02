<div align="center">

<img src="studio/src-tauri/icons/icon.png" alt="Otoha 音羽输入法图标" width="88" height="88" />

# Otoha 音羽输入法

**本地神经网络中文拼音输入法：单核 CPU 毫秒级整句生成，代码与模型权重分层开源，零明文隐私架构。**

[![CI](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml/badge.svg)](https://github.com/sakura-madoromi/otoha-ime/actions/workflows/ci.yml)
[![Code License: GPL-3.0-or-later](https://img.shields.io/badge/Code-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Model License: Apache-2.0](https://img.shields.io/badge/Models-Apache--2.0-green.svg)](packaging/licenses/LICENSE-APACHE-2.0.txt)
[![OMP Spec: v1.0](https://img.shields.io/badge/OMP%20Spec-v1.0-informational.svg)](docs/MODEL_STANDARD.md)
[![Platforms: Linux | Windows](https://img.shields.io/badge/Platforms-Linux%20%7C%20Windows-lightgrey.svg)](#快速安装与模型导入)

</div>

---

Otoha 将整句拼音转汉字模型、经典词库、简繁转换、双拼/模糊音切分与短语候选统一收敛至本地 `otoha-runtime` 守护进程，在 Linux 上提供原生 Fcitx5 插件，在 Windows 上提供与官方小狼毫零冲突共存的定制 Rime + Weasel 前端，并配套基于 Vue 3 + Tauri 2 的 **Otoha Studio** 托盘控制面板。

> **许可证速览**：输入法程序源代码采用 **`GPL-3.0-or-later`**，而 **神经网络模型权重（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及对应检查点）采用宽松的 `Apache-2.0`**，第三方开源或闭源项目均可独立集成神经权重而不受 GPL 约束。完整分层说明见 [开源许可证分层](#开源许可证分层)。

---

## 实测表现与官方模型

以下结果均在 **零上下文（wo context）全拼整句冷启动、关闭个人学习、AMD Ryzen 7 H 255 单核单线程（`taskset -c 0`）** 条件下测得：

![OpenIME PD test2k 整句准确率与单核延迟](docs/assets/e01_ecosystem_pd_p1_zh.png)

![OtohaBench v1 Challenge 高难对抗句准确率与单核延迟](docs/assets/e01_ecosystem_ob_chal_p1_zh.png)

### 两档官方模型对照（OMP v1.0 · Beam-5）

| 模型版本 | 定位 | 总参数 / 单步激活 | 神经体积（INT8） | `.omp` 体积 | 峰值内存 | 单核 P50 延迟 | OpenIME PD<br>（P@1 / P@5） | OpenIME TP<br>（P@1 / P@5） | OtohaBench<br>（自然 / 挑战） |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **`Otoha-1202a Pro`** | 推荐主力 | `34.30M` / `2.62M` | `60.61 MiB` | `58.67 MiB` | `136.8 MiB` | `6.62 ms` | **`83.30%` / `95.05%`**<br>（13+ 字长句 `80.44%`） | **`63.65%` / `83.10%`** | **`82.67%` / `76.75%`** |
| **`Otoha-1129a Lite`** | 轻量节能 | `18.02M` / `2.62M` | `29.71 MiB` | `30.18 MiB` | `~78 MiB` | `4.67 ms` | `80.75%` / `93.40%` | `61.35%` / `81.85%` | `78.17%` / `73.00%` |

> `Otoha-1202a Pro` 在全部 5,000 句基准上从 FP32 量化至动态 INT8 后，Top-1 预测一致率为 **`99.14%`**（净准确率损失 `0.00 pp`，CPU 推理加速 `1.89×`）。

---

## 核心特性

- **纯本地单核毫秒级整句生成**：无需 GPU 与云端网络，在普通笔记本单核 CPU 上即可在个位数毫秒内完成长句束搜索解码。
- **OMP v1.0 自包含模型包**：单文件 `.omp`（`tar + zstd`）打包神经网络三部件（`encoder.onnx`、`decoder.onnx`、`lm_head.bin`）、内嵌 OLEX v1 经典词库、提权/屏蔽/异读叠加规则及 `min_runtime_version` 版本门禁，运行期零外部 YAML/Lua 依赖，支持无模型待机启动与原子热切换。
- **全双工异步抢占与完整拼音能力**：Linux 与 Windows 服务端均以非阻塞 / Overlapped 全双工模式运行，连续快打时自动取消滞后推理；支持全拼、7 套标准双拼 + 自定义双拼、11 组模糊音、简全混拼词图还音、未完音节零推理续写与 `Tab` 整句轮换。
- **与系统既有输入法零冲突共存**：Linux 端提供零 `librime` 依赖的原生 Fcitx5 5.1+ 插件（`libotoha.so`），不影响 `fcitx5-rime`；Windows 端基于独立隔离的 Rime + Weasel 前端（独立 CLSID/GUID、命名管道、注册表与用户目录），可与官方小狼毫同时安装；Windows 端管道离线时自动无窗口限流拉起 `otoha-runtime.exe`，关闭 **Otoha Studio** 托盘或窗口不会中断打字。
- **Otoha Studio 图形控制面板**：提供本地 `.omp` 模型导入与热切换、9 套拼音/双拼方案速查、解码与候选参数调节、纯数值脱敏统计及运行诊断，无需手改配置文件。

---

## 快速安装与模型导入

### Arch Linux（AUR）

本仓库在 [`packaging/aur/`](packaging/aur/) 提供拆分的 AUR 构建脚手架，代码与模型解耦升级：

- **`otoha`**（拆分元包，`GPL-3.0-or-later`）：包含 `otoha-runtime`、`otoha-studio` 与 `fcitx5-otoha` 三个子包。
- **`otoha-model-pro`**（可选，`arch=('any')`）：预置官方 `.omp` 模型包至 `/usr/share/otoha/models/`。

安装完成后，在 Fcitx5 配置中添加 **Otoha（音羽）** 输入法并启用用户服务即可。详细构建与容器验证流程见 [packaging/aur/README.md](packaging/aur/README.md)。

### Windows 10 / 11

从 GitHub Releases 获取一键安装包 `Otoha-Setup-<版本>-x64.exe`（基于独立隔离的 Rime + Weasel，不覆盖已有官方小狼毫配置）。安装向导支持在线下载默认 `.omp` 模型包；若处于离线环境或跳过下载，可在安装后通过 Otoha Studio 或命令行导入本地 `.omp` 文件即时启用。本地构建与打包步骤见 [rime/README-windows.md](rime/README-windows.md)。

### 导入与切换 `.omp` 模型包

- **图形界面**：打开 **Otoha Studio → 本地模型**，选择 `.omp` 文件导入并点击启用（无需重启输入法）。
- **命令行**：

```bash
# 校验 .omp 模型包完整性、清单 Schema 与运行时兼容性
otoha-runtime check path/to/otoha-20261202a-pro.omp

# 导入至本地模型库（纯 Rust 安全解包与 SHA-256 逐级校验）
otoha-runtime import path/to/otoha-20261202a-pro.omp

# 查看已安装模型并热切换
otoha-runtime models
otoha-runtime switch-model <model_id>
```

---

## 隐私与安全

Otoha 从协议层和进程层限制输入内容的暴露面，本地完全离线运行，不内置任何遥测或网络上报逻辑：

- **同用户进程隔离**：Linux 使用 `0600` 权限 Unix Domain Socket（`$XDG_RUNTIME_DIR/otoha/worker.sock`）并校验 `SO_PEERCRED` 同 UID，进程启动时设 `umask 077` 且禁止核心转储（`RLIMIT_CORE = 0`）；Windows 使用当前用户 SID 派生命名管道（`\\.\pipe\otoha-worker-<SID>`）并配置显式 SDDL DACL，仅允许 `SYSTEM` 与当前登录用户访问。
- **零明文落盘**：绝不向磁盘写入任何用户输入的汉字、拼音串或原始按键字符；本地统计数据库（SQLite WAL）仅保存纯数值聚合计数（如上屏次数、候选位次分布、耗时分桶）。
- **模型包安全解包**：纯 Rust 流式解包器仅允许普通文件与目录，拒绝符号链接、硬链接与路径穿越，并对归档条目数（`<= 64`）、单文件体积（`<= 256 MiB`）与总解压体积（`<= 512 MiB`）执行硬性上限（详见 [docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md)）。

安全漏洞私密披露流程与受支持版本见 [SECURITY.md](SECURITY.md)。

---

## 开源许可证分层

为了在保护输入法整套客户端生态的同时，让神经网络拼音模型能被更多开源与商业项目无障碍采用，本项目明确采用 **程序代码与神经网络模型权重分离授权**：

| 资产范围 | 许可证 | 说明与复用边界 |
| :--- | :---: | :--- |
| **神经网络模型权重**<br>（`encoder.onnx`、`decoder.onnx`、`lm_head.bin` 及上游训练检查点） | **`Apache-2.0`** | **宽松商用许可**：第三方开源或闭源输入法、移动端或研究项目均可独立集成与再分发神经权重，不受 GPL 传染；全文见 [`LICENSE-APACHE-2.0.txt`](packaging/licenses/LICENSE-APACHE-2.0.txt) |
| **输入法产品源代码**<br>（`runtime/`、`crates/otoha-protocol/`、`common/`、`fcitx5/`、`rime/module.cpp`、`studio/`、`tools/`、`packaging/` 等） | **`GPL-3.0-or-later`** | 完整输入法前后端、Rust 推理守护进程、控制面板、词库/模型工具链及打包脚手架源码；全文见 [`LICENSE`](LICENSE) |
| **历史 Rime 桥接补丁**<br>（`rime/bridge.{h,cpp}`、`rime/upstream.patch`） | **`LGPL-2.1-or-later`** | 基于上游 `fcitx5-rime` 的可选历史桥接补丁，延续上游许可证 |
| **官方一体化 `.omp` 模型包**<br>（如 `otoha-20261202a-pro.omp`） | **`Apache-2.0 AND GPL-3.0-or-later`** | 因同包封装了 `Apache-2.0` 神经权重与衍生自 `rime-ice`（`GPL-3.0`）的经典词库 `lexicon.olex` 而标记组合许可；包内分别附带 `LICENSE-NEURAL.txt` 与 `LICENSE-LEXICON.txt` |

> **如何仅按 `Apache-2.0` 集成神经网络模型？**  
> 官方 GitHub Releases 与 Hugging Face 将同步提供不含 `lexicon.olex` 的纯 `Apache-2.0` 神经权重包；下游开发者亦可按 `Apache-2.0` 独立提取 `.omp` 中的神经三部件（`encoder.onnx`、`decoder.onnx`、`lm_head.bin`）及词表/合法字约束元数据，搭配自有非 GPL 词库与推理引擎使用，无需引入任何 GPL 组件。完整第三方组件与词库来源归属见 [NOTICE](NOTICE)。

---

## 系统架构与从源码构建

```text
  Linux 原生插件 (fcitx5/)              Windows 前端 (rime/ over Rime + Weasel)
               \                                       /
                └──────► common/ (C++ 公共核心) ◄─────┘
                         · 统一 UDS / Windows Overlapped Named Pipe 客户端
                         · LiveConfig 同步（500 ms 补查）、UTF-8 与候选来源归类
                         · Windows 管道离线时限流静默自拉起 otoha-runtime.exe
                                      │
          Unix: $XDG_RUNTIME_DIR/otoha/worker.sock (0600 + SO_PEERCRED)
          Windows: \\.\pipe\otoha-worker-<当前用户SID> (DACL + Overlapped 全双工抢占)
                                      │
                                      ▼
  ┌─────────────────────────────────────────────────────────────────────────┐
  │                 Cargo.toml (统一 Rust Cargo Workspace)                  │
  │                                                                         │
  │  crates/otoha-protocol/       共享 IPC 消息、配置/方案 DTO 与超时客户端 │
  │                                                                         │
  │  runtime/ (otoha-runtime，严格 4 层单向依赖)                            │
  │    ├─ L3 入口与编排：cli/ · daemon/ (ActivePack 单一原子快照 + 抢占队列) │
  │    ├─ L2 边界适配：  ipc/ (Unix/Windows 监听 + 64 连接上限) · storage/   │
  │    ├─ L1 推理引擎：  engine/ (lexicon · pinyin · neural · compose · tools)│
  │    └─ L0 资产标准：  package/ (OMP v1.0 清单门禁 · tar+zstd 解包 · 规则) │
  │                                                                         │
  │  studio/src-tauri/ (otoha-studio，Vue 3 + Tauri 2 系统托盘与面板)       │
  └─────────────────────────────────────────────────────────────────────────┘
```

<details>
<summary>展开查看仓库目录导览</summary>

| 目录 / 文件 | 职责说明 |
| :--- | :--- |
| `Cargo.toml` & `Cargo.lock` | 统一 Rust 工作区与单一锁文件，统一管理 `otoha-protocol`、`otoha-runtime`、`otoha-studio` |
| `crates/otoha-protocol/` | 跨进程协议消息、共享配置/双拼/短语数据结构与跨平台超时 IPC 客户端（唯一事实来源） |
| `runtime/` | 平台无关推理核心（`engine/`、`package/`）、本地存储与 SQLite WAL 零明文统计（`storage/`）、跨平台 IPC 监听（`ipc/`）、守护进程编排（`daemon/`）与命令行入口（`cli/`） |
| `common/` | C++17 公共静态库 `otoha_common`，收敛 `IpcClient`（含 Windows SID 命名管道与静默自拉起）、`LiveConfig` 与 UTF-8 工具 |
| `fcitx5/` | 零 `librime` 依赖的 Linux 原生直连 Fcitx5 5.1+ 输入法插件（`libotoha.so`） |
| `rime/` | 极薄跨平台 `librime` 插件（`module.cpp`，供 Windows 定制版 Weasel 与 Linux Rime 适配） |
| `studio/` | Vue 3 + Tauri 2 桌面托盘与控制面板（模型导入与热切、9 套方案速查、参数调节、脱敏统计与诊断） |
| `docs/MODEL_STANDARD.md` | **OMP v1.0** 自包含模型包（`.omp`，`tar + zstd`）规范，定义清单元数据、安全解包门禁与兼容性契约 |
| `schema/` | OMP v1.0 权威清单 JSON Schema（`otoha-model-manifest.schema.json`） |
| `tools/` | OMP v1.0 模型打包器（`pack_omp.py`）与 OLEX v1 词库编译器（`build_lexicon.py`） |
| `packaging/` | Arch Linux AUR 拆分包脚手架（`aur/`）、Windows 10/11 安装包脚本（`windows/`）、`systemd/` 单元、许可证（`licenses/`）与模型打包脚本（`pack-model.sh`） |

</details>

### 本地构建与快速验证

```bash
# 1. Rust 工作区测试与 Clippy 检查
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets

# 2. 原生 Fcitx5 插件构建与无头集成测试（Linux）
cmake -S fcitx5 -B fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build fcitx5/build
ctest --test-dir fcitx5/build --output-on-failure

# 3. Otoha Studio 前端构建
cd studio && pnpm install --frozen-lockfile && pnpm build

# 4. 打包 OMP v1.0 模型包
bash packaging/pack-model.sh <模型目录> [词库.olex] [输出目录]
```

完整开发环境说明、架构约束与提交门禁请阅读 [CONTRIBUTING.md](CONTRIBUTING.md)；模型包格式与 Schema 规范见 [docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md)。

---

## 参与贡献与致谢

- 提交 Issue、PR 或构建第三方模型包前，请先阅读 [贡献指南（CONTRIBUTING.md）](CONTRIBUTING.md) 与 [行为准则（CODE_OF_CONDUCT.md）](CODE_OF_CONDUCT.md)。
- 发现安全隐患或隐私边界问题，请按 [安全策略（SECURITY.md）](SECURITY.md) 私密上报。
- 感谢以下开源项目为 Otoha 提供坚实基础：[Fcitx 5](https://github.com/fcitx/fcitx5)、[Rime / librime](https://github.com/rime/librime) 与 [Weasel（小狼毫）](https://github.com/rime/weasel)、[rime-ice（雾凇拼音）](https://github.com/iDvel/rime-ice)、[OpenCC](https://github.com/BYVoid/OpenCC)、[ONNX Runtime](https://github.com/microsoft/onnxruntime) 与 [Tauri](https://github.com/tauri-apps/tauri)。详细许可归属请见 [NOTICE](NOTICE)。
