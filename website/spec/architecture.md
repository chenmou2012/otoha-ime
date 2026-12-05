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
flowchart LR
    subgraph Frontends["输入法前端（按平台薄壳）"]
        FC["Linux: frontends/fcitx5"]
        WS["Windows: frontends/weasel"]
        MK["macOS: frontends/macos"]
    end

    subgraph Session["纯 std 共享核心"]
        FSM["otoha-session (SessionFsm + C99 ABI)"]
    end

    subgraph Runtime["本地离线推理守护进程（零网络）"]
        RT["otoha-runtime"]
        NAT["Native SIMD 后端\n(x86 AVX2/AVX-512 · ARM64 NEON dotprod)"]
        ORT["ONNX Runtime 兼容后端\n(仅 OMP v1.0)"]
        STORE["本地存储\n(配置 · 个人学习 SQLite · OpenPGP 加密采集)"]
    end

    subgraph Control["控制面与桌面端"]
        CTL["otohactl\n(CLI + serve-stdio 长驻管道 + 签名更新)"]
        STU["Otoha Studio\n(Tauri + Vue 3，零网络)"]
    end

    FC --> FSM
    WS --> FSM
    MK --> FSM
    Frontends <-->|"Unix Socket / Named Pipe\n(otoha-protocol NDJSON)"| RT
    RT --> NAT
    RT --> ORT
    RT --> STORE
    STU <-->|"长驻 stdin/stdout NDJSON\n(otohactl serve-stdio)"| CTL
    CTL <-->|"本地 IPC"| RT
```

---

## 2. 模块职责与核心入口

| 目录 / Crate | 职责 | 关键入口文件 |
| :--- | :--- | :--- |
| `crates/otoha-session/` | 零外部依赖的纯 `std` 前端逻辑核心：输入会话状态机（`SessionFsm`）、前文环形缓冲（`SessionContextStore`）、标点配对、英文回合与 C99 ABI | `src/session_fsm.rs`、`src/context_store.rs`、`src/ffi.rs`、`include/otoha_session.h` |
| `crates/otoha-protocol/` | 跨进程通信协议与共享数据结构单一信源；通过可选 `ts-export` 特性直接生成 Studio TypeScript 类型 | `src/messages.rs`、`src/types/{mod,config,updater,trace,learning,scheme}.rs` |
| `crates/otoha-runtime/` | 本地推理引擎、混合组句调度、OLP/OLEX 词库栈、ORP Rhai 沙箱规则宿主、个人学习与 OpenPGP 加密采集；**严禁引入任何网络依赖** | `src/daemon/`、`src/engine/{compose,lexicon,rules}/`、`src/engine/neural/backend/native/`、`src/package/{manifest,olp,orp}.rs` |
| `crates/otoha-ctl/` | 唯一承载网络更新验签、镜像下载、服务托管与机器控制接口的 CLI；支持 `serve-stdio` 长驻管道 | `src/cli/handlers/{mod,service,model,config,learning,trace,update}.rs`、`src/cli/stdio_server.rs`、`src/updater/` |
| `frontends/fcitx5/` | Linux Fcitx5 薄壳：仅处理键码翻译、Fcitx5 面板渲染、裸 Shift 切换与隐私能力监听，交互状态全权委托给 `SessionFsm` | `otoha_engine.cpp`、`otoha_key_handler.cpp`、`otoha_panel.cpp` |
| `frontends/weasel/`、`frontends/macos/` | Windows / macOS 前端（继续兼容 `otoha_session.h` 既有 C99 函数，可按 [FRONTEND_SESSION_FSM.md](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/FRONTEND_SESSION_FSM.md) 渐进接入 `otoha_fsm_*`） | `frontends/common/` |
| `apps/studio/` | Tauri + Vue 3 桌面控制面板；**零网络/验签/IPC 直连**，全部经 `otohactl serve-stdio` 透传 | `src-tauri/src/ctl.rs`、`src/types/generated.ts`、`src/views/PreferencesView.vue`、`src/components/preferences/` |

---

## 3. 核心契约

1. **三类开放包标准（解耦边界：模型 / 词库 / 规则）**
   - **OMP v1.0 & v2.0（模型包）**：[MODEL_STANDARD.md](/spec/omp-v1)、[MODEL_STANDARD_V2.md](/spec/omp-v2) 与 [otoha-model-manifest-v2.schema.json](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-model-manifest-v2.schema.json)。OMP v2.0 采用显式 `arch` 块与单文件 `weights.safetensors`（零 ONNX 依赖，因果前文编码器前缀 `ctx_cenc.*`），支持 `W8A8`、`W4G32`（x86 AVX2/AVX-512 与 ARM64 NEON `dotprod`）、可选 `F32` 线性层与 Engram `FP16/INT8/INT4`，且 `manifest.lexicon` 可选以与外部词库解耦。
   - **OLP v1.0 与 `OLEX v2`（词库包）**：[LEXICON_STANDARD_V1.md](/spec/olp-v1) 与 [otoha-lexicon-manifest-v1.schema.json](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-lexicon-manifest-v1.schema.json)。支持 `resident` 常驻与 `paged`（`pread`/`seek_read` + 定容 4 KiB 页缓存，零 `unsafe` 零 `mmap`）、5–32 字长词、词条标签、跨包墓碑、256 条稀疏页目录与 `LexiconStack` 多层融合。
   - **ORP v1.0（Rhai 可编程规则包）**：[RULE_STANDARD_V1.md](/spec/orp-v1) 与 [otoha-rule-manifest-v1.schema.json](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-rule-manifest-v1.schema.json)。基于 `rhai_otoha_v1` 强沙箱（包内静态 `import` 隔离、禁止跨 ORP 共享、最小权限门控、硬配额与连续失败自动熔断），提供 `on_init` / `on_segment` / `on_decode_bias` / `on_candidates` / `on_commit` 五大生命周期钩子，严格保护 `source == "user"` 用户主权。
2. **前端共享状态机 ABI**
   - `otoha-session` 暴露不透明句柄 `OtohaSessionFsm*` 与只读零拷贝视图 `OtohaStrView`（详细接入协议见 [FRONTEND_SESSION_FSM.md](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/FRONTEND_SESSION_FSM.md)）。
   - 既有 `otoha_*` 工具函数与 `otoha_ctx_store_*` 接口保持向后兼容，不破坏 Windows/macOS 现有前端构建。
3. **协议类型单一信源（`ts-rs`）**
   - `crates/otoha-protocol` 启用 `--features ts-export` 后导出 `apps/studio/src/types/generated.ts`，`apps/studio/src/types/runtime.ts` 仅做重导出；CI 强制检查生成文件零漂移。
4. **Studio 长驻控制面管道（`otohactl serve-stdio`）**
   - Studio 通过单条 `otohactl serve-stdio` 子进程管道收发 NDJSON 行请求（单行上限 4 MiB，超大或二进制载荷自动回退单次子进程），并在管道断开时对无副作用只读查询自动重建重试一次。

---

## 4. 原生推理后端分层（`crates/otoha-runtime/src/engine/neural/backend/native/`）

| 文件 / 目录 | 职责 |
| :--- | :--- |
| `mod.rs` | OMP v1.0（多 ONNX）与 OMP v2.0（单 SafeTensors）统一加载入口与全局线程池装配 |
| `safetensors.rs` | 零外部依赖 SafeTensors 解析器（严格校验头长、偏移边界与形状字节数）与解析 RoPE 生成 |
| `onnx_loader.rs` | OMP v1.0 ONNX 权重与量化算子提取器 |
| `w4a8.rs` | Group-32 `W4A8` 打包与 SIMD 微内核（x86_64 AVX-512 VNNI / AVX2、`aarch64` NEON `dotprod` 与通用标量回退） |
| `pool.rs` | 混合自旋-休眠用户态多核线程池（突发窗口微秒级唤醒，空闲自动挂起零 CPU 占用） |
| `ops/{quant,linear,sdpa,norm_act}.rs` | 动态量化、分片矩阵乘、因果/双向注意力与归一化激活原语 |
| `engine/{ctx_encoder,seq2seq}.rs` | 因果前文编码器、拼音编码器与自回归解码器前向执行 |

---

## 5. 必须守住的架构不变量

- **零网络边界**：`otoha-runtime` 与 `otoha-studio` 严禁引入任何 HTTP/TLS/更新下载依赖（由 `./tools/check-release-consistency.sh --check-zero-net` 强制校验）；所有联网逻辑严格收敛于 `otoha-ctl`。
- **零外部依赖前端核心**：`otoha-session` 仅依赖 Rust `std` 与平台基础系统调用，保证 Fcitx5 / Weasel / macOS 静态链接体积最小且无传递依赖冲突。
- **隐私与无痕零化（ZDR）**：密码框、隐私模式与排除应用触发即时透传与本地缓冲零化；`SessionFsm` 与 `SessionContextStore` 在清空或析构时对明文缓冲执行易失写零。
- **科研仓与产品仓边界**：`Otoha-5M` 专注语料清洗、训练、导出与离线评测；`otoha-ime` 专注运行时、前端、控制面与打包；两仓仅通过 OMP 标准与导出脚本交互。
