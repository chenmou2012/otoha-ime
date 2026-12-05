# Otoha IME 工程开发规范

本仓库为 **Otoha 音羽输入法** 公开产品与运行时源码仓（`GPL-3.0-or-later`），与上游模型训练/科研仓（`Otoha-5M`）彻底物理分离，仅通过 **OMP v1.0 模型包标准**（[docs/MODEL_STANDARD.md](docs/MODEL_STANDARD.md) 与 [schema/otoha-model-manifest.schema.json](schema/otoha-model-manifest.schema.json)）进行模型交付与契约校验。

## 架构红线

1. **严格分层与平台边界收口**
   - `crates/otoha-runtime/src/engine/` 与 `crates/otoha-runtime/src/package/` 内核层**禁止出现任何** `#[cfg(unix)]`、`#[cfg(windows)]` 或 `#[cfg(target_os = ...)]` 条件编译。
   - 跨平台系统调用仅允许收敛于 5 个显式边界文件：
     - `crates/otoha-protocol/src/client.rs`
     - `crates/otoha-runtime/src/ipc/{mod,unix,windows}.rs`
     - `crates/otoha-runtime/src/storage/mod.rs`
     - `crates/otoha-runtime/src/daemon/diagnostics.rs`
     - `crates/otoha-runtime/src/main.rs`
2. **协议、控制面与前端公共代码单一事实来源**
   - Rust 侧 IPC 消息、配置/方案/短语数据结构、文件锁原语与超时客户端统一维护于 `crates/otoha-protocol/`；统一控制面逻辑（服务托管、离线验签更新、模型下载、诊断）收敛于 `crates/otoha-ctl/`（二进制 `otohactl`），`apps/studio/` 仅作为零直接网络依赖的薄壳通过子进程透传调用 `otohactl`，不在各组件间复制业务定义。
   - `otoha-runtime` 与 `otoha-studio` 均保持零直接 HTTP/TLS/OpenPGP 依赖，仅 `otoha-ctl` 承载联网与离线验签逻辑。
   - C++ 前端公共 IPC 客户端、经 `otohactl service ensure` 的冷启拉起、`LiveConfig`、标点映射与预编辑光标工具统一维护于 `frontends/common/`（`otoha_common`），供 `frontends/fcitx5/` 与 `frontends/windows-weasel/` 共用。
3. **禁止依赖研究仓目录**
   - 本仓库脚本、测试与打包流程不得硬编码 `outputs/`、`.venv/` 或其他研究仓私有路径；模型与动态库路径一律通过命令行参数或环境变量（如 `OTOHA_TEST_OMP_MODEL`、`ORT_DYLIB_PATH`）注入。
4. **Windows 打包脚本编码约束**
   - `packaging/windows/{build-installer.ps1,build-weasel-otoha.ps1,otoha-setup.iss,uninstall.ps1}` 必须保留文件头 UTF-8 BOM（`\xef\xbb\xbf`），避免 en-US Windows 上 PowerShell 5.1 与 Inno Setup 6 解析中文出错。
5. **最小化隐私存储与严格 ZDR 隐私模式原则**
   - 日志、诊断输出、配置文件与本地统计库 `stats.sqlite3` 绝不落盘任何用户输入的汉字、拼音或原始按键字符（`stats.sqlite3` 仅保存纯数值聚合计数）。
   - 本地用户输入习惯学习严格隔离在独立私有库 `user_learning.db`（`0600`）中，且仅作用于本机零网络进程；开启隐私模式（`privacy_mode = true`）后须由前端与运行时双重拦截，不读不写学习库、禁写统计库并清零绕过跨会话缓存（实现严格 ZDR）；清除学习记录时须物理删除主库与 `-wal`/`-shm`/`-journal` 并清零内存状态。
6. **版本号变更审批红线**
   - **除非获得用户明确授权，否则严禁擅自增加或修改任何软件/规范版本号**（尤其是小版本号与次版本号，包括 `Cargo.toml`、`tauri.conf.json`、`package.json`、`CMakeLists.txt`、`PKGBUILD`、`otoha-setup.iss`、`otoha-addon.conf` 及 OMP 规范版本等）。开发与修复默认沿用当前版本号，待用户明确指示发版或升版时再统一调整。

## 代码注释与文档语言规范

- **硬约束**：所有新增、修改与重构的源码注释一律使用清晰、直白、专业的**简体中文**，仅保留通用标准技术术语、协议名、指标名与代码标识符（如 `ONNX`、`Beam-5`、`KV Cache`、`SQLite WAL`、`GPL-3.0-or-later` 等）。
- **禁止在注释中宣称性能数据**：注释只说明设计意图、数据结构与边界条件，不在代码注释中写“亚微秒级”“`< 50 μs`”“`0 ms`”“零堆分配”等性能宣称。
- 面向终端用户的日志提示、错误文案与界面说明优先使用简体中文。

## 版本控制与提交树维护规范（`jj` / `git`）

本仓库为 `jj` + `git` 共置公开产品仓（远端 `origin`：`https://github.com/sakura-madoromi/otoha-ime.git`）。为保证运行时、控制面、前端与文档的每次迭代均可随时精确回退到稳定检查点，统一遵守以下约束：

- **硬约束（及时形成可回退节点）**：每完成一个相对独立的功能、修复、重构或文档/官网阶段性更新，并在对应构建或测试（如 `cargo test`、`pnpm build`）通过后，**必须及时收口为独立提交**（`jj commit -m "<type>(<scope>): <中文摘要>"` 或按模块 `jj split`），避免将跨越多个子系统（`crates/`、`frontends/`、`apps/studio/`、`website/`、`packaging/`）的改动长期混积在未提交工作区中。
- **高风险改动前先封存基线**：在涉及协议变更、IPC 重构、跨平台打包或大规模 UI 改版前，先将当前可用状态提交为带清晰描述的基线节点，确保随时可回退。
- **公开仓推送红线**：保持 `main` 书签与提交描述清晰、不含未说明的草稿提交；推送至公开远端前，确认工作区未夹带本地构建产物、私钥/证书、大体积模型包或研究仓路径依赖，并待用户确认同步/发版时机后再推送或打 Tag。
