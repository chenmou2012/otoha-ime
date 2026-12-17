# Otoha IME 工程开发规范

本仓库为 **Otoha 音羽输入法** 公开产品与运行时源码仓（`GPL-3.0-or-later`），与上游模型训练/科研仓（`Otoha-5M`）彻底物理分离，以 **OMP v2.0 模型包标准**（[docs/MODEL_STANDARD_V2.md](docs/MODEL_STANDARD_V2.md) 与 [schema/otoha-model-manifest-v2.schema.json](schema/otoha-model-manifest-v2.schema.json)）、**OLP v1.0** 与 **ORP v1.0** 为开放契约。

## 架构红线

1. **8-Crate 清晰分层与 6-Crate 编译期零网络审计**
   - **`crates/otoha-rt/`（纯推理核心库）**：**零网络、零异步（`tokio`）、零 IPC、零 SQLite、零 ONNX Runtime（`ort`/`libloading`）、零 OMP v1.0**。承载纯 Rust Native SIMD SafeTensors 推理（W4A8 / W8A8）、DualEngram、可选稀疏 `JumpReLU` 特征补丁钩子（`sae_patch.rs`）、`LexiconQueryEngine`、全拼 A*、`OLP` / `ORP` 与 `OMP v2.0` 清单校验。核心代码禁止出现任何平台条件编译（`#[cfg(target_os = ...)]` 等）。
   - **`crates/otoha-session/`（纯 `std` 前端会话核心）**：**零外部 crate 依赖**（`cargo tree -p otoha-session --locked` 严格仅 1 行），通过稳定 C99 ABI（`include/otoha_session.h`）向 Fcitx5 及社区前端暴露 `SessionFsm` 与 `SessionContextStore`。
   - **`crates/otoha-storage/`（零网络本地持久化库）**：管理主配置、`user_learning.db`（`0600`）、零明文 `stats.sqlite3`、`user_phrases.json`、纯本地 OpenPGP 加密 Trace（`pgp`）与每模型独立绑定的 SAE 补丁目录（`sae_patches/<model_id>/`）。
   - **`crates/otoha-protocol/`（零网络 IPC 协议与共享类型单一信源）**：定义 Unix Socket NDJSON 控制面与推理面消息，通过 `--features ts-export`（`ts-rs`）生成 `apps/studio/src/types/generated.ts`（CI 强制零漂移）。
   - **`crates/otoha-updater/`（全仓唯一含网络依赖的隔离模块）**：封装签名目录拉取、Ed25519 / OpenPGP 离线验签、SHA-256 镜像下载、Linux 便携原子槽位升级与 5 秒健康回滚，以及内置 6 小时 `If-None-Match` 周期轮询与每日至多 1 次的 opt-in 心跳（仅在用户显式同意后发起网络请求）。
   - **`crates/otoha-runtime/`（唯一常驻守护进程）**：装配 `otoha-rt` + `otoha-storage` + `otoha-updater`，通过单一 Unix Domain Socket 同时提供低延迟 IME 预测（专用隔离推理工作线程）与控制面 / 更新流服务，彻底取代旧版 `otoha-update.{service,timer}` 与 `otohactl serve-stdio`。
   - **`crates/otoha-ctl/`（零网络薄 CLI 壳）**：直连 `otoha-runtime` Unix Socket 与 Linux `systemctl --user` 服务控制，不含 HTTP/TLS/SQLite/OpenPGP 依赖。
   - **`apps/studio/`（零网络 Tauri + Vue 3 控制面板）**：通过 `otoha-protocol` 直连 `otoha-runtime` Unix Socket，不含直接网络/验签依赖，无 `serve-stdio` 转发层。
   - **硬约束**：`otoha-rt`、`otoha-session`、`otoha-storage`、`otoha-protocol`、`otoha-ctl`、`otoha-studio` 共 6 个 crate 必须通过 `./tools/check-release-consistency.sh --check-zero-net` 的 `cargo tree` 零网络依赖审计。

2. **OMP v2.0 强制内置基础词库与纯原生推理**
   - 运行时仅支持 **OMP v2.0**（单文件 `weights.safetensors`，纯 Rust Native SIMD），不再加载 ONNX Runtime 或 OMP v1.0（加载旧 V1 包时返回清晰升级提示）。
   - OMP v2.0 规范、JSON Schema、`otoha-rt` 校验器与 `tools/pack_omp.py` 统一强制要求内嵌基础词库 `lexicon.olex`、`manifest.lexicon`（非空对象）、`"olex_v1"` 能力与 `LICENSE-LEXICON.txt`；外部 `OLP v1.0` 通过 `LexiconStack` 自动覆盖/叠加，卸载后无缝零开销回退。
   - SAE 稀疏 `JumpReLU` 特征补丁严格按 `model_id` + `checkpoint_sha256` 单模型绑定，禁止跨模型复用。

3. **平台维护边界（Linux Fcitx5 唯一官方维护平台）**
   - 官方仅维护与发布 **Linux（Fcitx5 5.1+）便携归档 + `install.sh`**。
   - `frontends/windows-weasel/`、`frontends/macos/` 与 `packaging/windows/` 保留历史源码骨架供社区认领，标注 `Unmaintained`，不纳入官方 CI、`release.yml` 与发版一致性检查。

4. **禁止依赖研究仓目录**
   - 本仓库脚本、测试与打包流程不得硬编码研究仓 `Otoha-5M` 私有路径；模型与路径一律通过命令行参数或环境变量注入。

5. **最小化隐私存储与严格 ZDR 隐私模式原则**
   - 日志、诊断输出、配置文件与本地统计库 `stats.sqlite3` 绝不落盘任何用户输入的汉字、拼音或原始按键字符（`stats.sqlite3` 仅保存纯数值聚合计数）。
   - 本地用户输入习惯学习严格隔离在独立私有库 `user_learning.db`（`0600`）中；开启隐私模式（`privacy_mode = true`）后须由前端与运行时双重拦截，不读不写学习库、禁写统计库并清零绕过跨会话缓存（实现严格 ZDR）；清除学习记录时须物理删除主库与 `-wal`/`-shm`/`-journal` 并清零内存状态。

6. **版本号变更审批红线**
   - **除非获得用户明确授权，否则严禁擅自增加或修改任何软件/规范版本号**（包括 `Cargo.toml`、`tauri.conf.json`、`package.json`、`CMakeLists.txt`、`otoha-addon.conf`、`install.sh` 及规范版本等）。开发与修复默认沿用当前版本号，待用户明确指示发版或升版时再统一调整。

## 代码注释与文档语言规范

- **硬约束**：所有新增、修改与重构的源码注释一律使用清晰、直白、专业的**简体中文**，仅保留通用标准技术术语、协议名、指标名与代码标识符（如 `SafeTensors`、`Beam-3`、`KV Cache`、`SQLite WAL`、`GPL-3.0-or-later` 等）。
- **禁止在注释中宣称性能数据**：注释只说明设计意图、数据结构与边界条件，不在代码注释中写“亚微秒级”“`< 50 μs`”“`0 ms`”“零堆分配”等性能宣称。
- 面向终端用户的日志提示、错误文案与界面说明优先使用简体中文。

## 版本控制与提交树维护规范（`jj` / `git`）

本仓库为 `jj` + `git` 共置公开产品仓（远端 `origin`：`https://github.com/sakura-madoromi/otoha-ime.git`）。为保证运行时、控制面、前端与文档的每次迭代均可随时精确回退到稳定检查点，统一遵守以下约束：

- **硬约束（及时形成可回退节点）**：每完成一个相对独立的功能、修复、重构或文档/官网阶段性更新，并在对应构建或测试（如 `cargo test`、`pnpm build`）通过后，**必须及时收口为独立提交**（`jj commit -m "<type>(<scope>): <中文摘要>"` 或按模块 `jj split`），避免将跨越多个子系统（`crates/`、`frontends/`、`apps/studio/`、`website/`、`packaging/`）的改动长期混积在未提交工作区中。
- **高风险改动前先封存基线**：在涉及协议变更、IPC 重构或大规模 UI 改版前，先将当前可用状态提交为带清晰描述的基线节点，确保随时可回退。
- **公开仓推送红线**：保持 `main` 书签与提交描述清晰、不含未说明的草稿提交；推送至公开远端前，确认工作区未夹带本地构建产物、私钥/证书、大体积模型包或真实 `services/update-server/wrangler.toml`，并待用户确认同步/发版时机后再推送或打 Tag。
