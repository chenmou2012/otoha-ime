---
title: "系统架构与跨平台共享核心"
description: "Otoha V2 的零网络物理隔离边界、跨平台 otoha-session C99 ABI 状态机、纯 Rust SIMD 运行时与 OMP/OLP/ORP 模块化资产体系。"
---

<!-- 自动同步自仓库 docs/ARCHITECTURE.md，请修改源文件后运行 pnpm sync -->
# Otoha IME 架构总览

> 本文与仓库 [`docs/ARCHITECTURE.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/ARCHITECTURE.md) 单源同步。


本文件是 Otoha IME 仓库的**单页活文档**，用于在 5 分钟内理清模块边界、数据流向、核心契约与架构不变量。每次调整模块边界或跨进程协议时同步更新本页。

---

## 1. 组件拓扑与数据流

```mermaid
flowchart TB
    subgraph ZeroNet["编译期零网络依赖层（6 个 Crate 经 cargo tree 强制审计）"]
        PROTO["otoha-protocol\nUnix Socket 协议 + 客户端 + ts-rs"]
        SESS["otoha-session\n纯 std 共享会话状态机 (C99 ABI)"]
        RT["otoha-rt\n纯核心推理库：OMP v2.0 SafeTensors SIMD\nDualEngram / SAE JumpReLU 补丁 / OLP / ORP"]
        STOR["otoha-storage\nSQLite 习惯学习 / 统计 / 配置 / 本地 PGP Trace / SAE 补丁存储"]
        CTL["otoha-ctl\n薄 CLI 壳 + Linux systemd 控制"]
        STU["Otoha Studio\nTauri + Vue 3（直连控制套接字，零 serve-stdio）"]
    end

    subgraph NetIsolated["唯一联网隔离模块（用户 Opt-in）"]
        UPD["otoha-updater\n签名目录拉取 / OpenPGP 验签 / 安全下载\nLinux 便携原子热更 / 内置 6h 后台轮询"]
    end

    DAEMON["otoha-runtime（唯一常驻守护进程）\n装配 otoha-rt + otoha-storage + otoha-updater\nUnix Socket 统一服务：专用低延迟 IME 线程 + 控制面 + 更新流"]
    FC["frontends/fcitx5 (Linux 官方主力)"]

    RT --> DAEMON
    STOR --> DAEMON
    UPD --> DAEMON
    PROTO --> DAEMON
    PROTO --> CTL
    PROTO --> STU
    SESS --> FC
    FC <-->|"Unix Socket (SO_PEERCRED)"| DAEMON
    CTL <-->|"Unix Socket"| DAEMON
    STU <-->|"Unix Socket"| DAEMON
```

---

## 2. 模块职责与核心入口

| 目录 / Crate | 职责 | 关键入口文件 |
| :--- | :--- | :--- |
| `crates/otoha-rt/` | **纯推理核心库**（零网络、零异步、零 IPC、零 SQLite、零 ORT、零 OMP v1.0）：OMP v2.0 SafeTensors Native SIMD 推理、DualEngram、可选稀疏 `JumpReLU` 特征补丁、OLP/OLEX 词库栈与 ORP Rhai 沙箱 | `src/engine/{compose,lexicon,rules}/`、`src/engine/neural/backend/native/{mod,safetensors,w4a8,sae_patch,pool}.rs`、`src/package/{manifest,olp,orp}.rs` |
| `crates/otoha-session/` | **零外部 crate 依赖**的纯 `std` 前端逻辑核心：输入会话状态机（`SessionFsm`）、前文环形缓冲（`SessionContextStore`）、标点配对、英文回合与 C99 ABI | `src/session_fsm.rs`、`src/context_store.rs`、`src/ffi.rs`、`include/otoha_session.h` |
| `crates/otoha-storage/` | **零网络**本地持久化层：主配置、`user_learning.db`（`0600`）、零明文 `stats.sqlite3`、`user_phrases.json`、纯本地 OpenPGP Trace 与按模型隔离的 SAE 补丁管理目录 | `src/{config,paths,user_phrases}.rs`、`src/{learning,stats,trace}/` |
| `crates/otoha-protocol/` | **零网络**跨进程通信协议与共享数据结构单一信源；通过可选 `ts-export` 特性直接生成 Studio TypeScript 类型 | `src/messages.rs`、`src/types/`、`src/client.rs` |
| `crates/otoha-updater/` | **全仓唯一含网络依赖的隔离库**：Ed25519 / OpenPGP 签名目录验签、安全下载、Linux 便携原子槽位升级与 5 秒健康回滚、内置 6 小时 `If-None-Match` 周期轮询 | `src/` |
| `crates/otoha-runtime/` | **唯一常驻守护进程**：装配 `otoha-rt` + `otoha-storage` + `otoha-updater`，以专用低延迟工作线程承载 IME 推理，以异步运行时托管控制面与后台轮询，并提供 `infer / check / import / unpack-omp / benchmark` 离线子命令 | `src/daemon/`、`src/main.rs` |
| `crates/otoha-ctl/` | **零网络**薄 CLI 壳：直连 `otoha-runtime` Unix Socket 与 Linux `systemctl --user` 服务控制 | `src/cli/`、`src/service/` |
| `frontends/fcitx5/` | **Linux 官方主力前端**：Fcitx5 5.1+ 薄壳，仅处理键码翻译、极光悬浮面板渲染、裸 Shift 切换与环绕文本/隐私能力监听，交互状态全权委托 `SessionFsm` | `otoha_engine.cpp`、`otoha_key_handler.cpp`、`otoha_panel.cpp` |
| `apps/studio/` | **零网络** Tauri + Vue 3 桌面控制面板：经 `otoha-protocol` 直连 `otoha-runtime` 控制套接字，提供统一「推理引擎」页（OMP / SAE 补丁 / OLP / ORP）、统计与隐私管理 | `src-tauri/src/{ctl,commands}.rs`、`src/types/generated.ts`、`src/views/` |
| `frontends/windows-weasel/`、`frontends/macos/` | **社区认领归档（Unmaintained）**：保留历史前端骨架，不纳入官方 CI 与发版流水线 | 见各自 `README.md` |

---

## 3. 核心契约

1. **三类开放包标准（自包含底包 + 跨模型叠加扩展）**
   - **OMP v2.0（原生模型包）**：[MODEL_STANDARD_V2.md](/spec/omp-v2) 与 [otoha-model-manifest-v2.schema.json](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-model-manifest-v2.schema.json)。采用显式 `arch` 块、单文件 `weights.safetensors`（纯 Rust Native SIMD，零 ONNX 依赖）与**强制内置基础词库 `lexicon.olex`**，支持 `W8A8`、`W4G32`（x86 AVX-512 VNNI / AVX2 与 ARM64 NEON `dotprod`）、Engram `FP16/INT8/INT4` 以及可选 **稀疏 `JumpReLU` 特征定制补丁（`sae_patch.safetensors`）**。
   - **OLP v1.0 与 `OLEX v2`（独立词库包）**：[LEXICON_STANDARD_V1.md](/spec/olp-v1) 与 [otoha-lexicon-manifest-v1.schema.json](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-lexicon-manifest-v1.schema.json)。跨模型通用，挂载后通过 `LexiconStack` 自动覆盖/叠加在 OMP v2.0 内置基础词库之上，卸载后无缝零开销回退。
   - **ORP v1.0（Rhai 可编程规则包）**：[RULE_STANDARD_V1.md](/spec/orp-v1) 与 [otoha-rule-manifest-v1.schema.json](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-rule-manifest-v1.schema.json)。基于 `rhai_otoha_v1` 强沙箱，跨模型通用，提供五大生命周期钩子并严格保护 `source == "user"` 用户主权。
2. **每模型独立绑定的 SAE 特征补丁**
   - 稀疏 `JumpReLU` 特征补丁按 `model_id` 与 `checkpoint_sha256` 严格绑定，持久化于 `<data_dir>/sae_patches/<model_id>/`，支持在 Otoha Studio 或 `otohactl model patch` 中热挂载、切换与停用，绝不跨模型复用。
3. **前端共享状态机 ABI**
   - `otoha-session` 暴露不透明句柄 `OtohaSessionFsm*` 与只读零拷贝视图 `OtohaStrView`（详细接入协议见 [FRONTEND_SESSION_FSM.md](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/FRONTEND_SESSION_FSM.md)）。
4. **协议类型单一信源（`ts-rs`）与 Studio 直连套接字**
   - `crates/otoha-protocol` 启用 `--features ts-export` 后导出 `apps/studio/src/types/generated.ts`，CI 强制校验零漂移；Studio 通过 `otoha-protocol` 直连 `otoha-runtime` Unix Socket，彻底取消 `otohactl serve-stdio` 中转层。

---

## 4. 原生推理后端分层（`crates/otoha-rt/src/engine/neural/backend/native/`）

| 文件 / 目录 | 职责 |
| :--- | :--- |
| `mod.rs` | OMP v2.0 单文件 SafeTensors 加载入口与全局线程池装配 |
| `safetensors.rs` | 零外部依赖 SafeTensors 解析器（严格校验头长、偏移边界与形状字节数）与解析 RoPE 生成 |
| `sae_patch.rs` | 可选稀疏 `JumpReLU` 特征补丁加载、SHA-256 绑定校验与 6 因果位点前向干预钩子 |
| `w4a8.rs` | Group-32 `W4A8` 打包与 SIMD 微内核（x86_64 AVX-512 VNNI / AVX2、`aarch64` NEON `dotprod` 与通用标量回退） |
| `pool.rs` | 混合自旋-休眠用户态多核线程池 |
| `ops/{quant,linear,sdpa,norm_act}.rs` | 动态量化、分片矩阵乘、因果/双向注意力与归一化激活原语 |
| `engine/{ctx_encoder,seq2seq}.rs` | 因果前文编码器、拼音编码器与自回归解码器前向执行 |

---

## 5. 必须守住的架构不变量

- **6-Crate 编译期零网络边界**：`otoha-rt`、`otoha-session`、`otoha-storage`、`otoha-protocol`、`otoha-ctl`、`otoha-studio` 严禁引入任何 HTTP/TLS 或 `otoha-updater` 依赖（由 `./tools/check-release-consistency.sh --check-zero-net` 强制校验）；全仓唯一联网逻辑严格隔离在 `crates/otoha-updater/`，且仅在用户显式同意后启用。
- **零外部依赖前端核心**：`otoha-session` 仅依赖 Rust `std`，保证静态链接体积最小且无传递依赖冲突。
- **隐私与无痕零化（ZDR）**：密码框、隐私模式与排除应用触发即时透传与本地缓冲零化；`SessionFsm` 与 `SessionContextStore` 在清空或析构时对明文缓冲执行易失写零。
- **科研仓与产品仓边界**：`Otoha-5M` 专注语料清洗、训练、SAE 特征提取、导出与离线评测；`otoha-ime` 专注运行时、前端、控制面与打包；两仓仅通过 OMP v2.0 / OLP / ORP 与开放 SAE 补丁规范交互。
