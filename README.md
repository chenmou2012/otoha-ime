# Otoha 音羽输入法（跨平台本地神经网络中文输入法）

Otoha 采用 **「薄前端 + 统一共享协议与公共 C++ 核心 + 分层 Rust 推理守护进程 + OMP v1.0 自包含模型包 + Tauri 2 控制面板」** 架构。所有切分、词库查询、神经束搜索、多路径合并、简繁转换、短语与工具候选全部下沉至本地 `otoha-runtime`，两端前端与控制面板仅通过本地 IPC 通信，与系统既有输入法（`fcitx5-rime`、官方小狼毫等）零冲突共存。

## 系统架构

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

## 目录导览

| 目录 / 文件 | 职责说明 |
| :--- | :--- |
| `Cargo.toml` & `Cargo.lock` | 统一 Rust 工作区与单一锁文件，统一管理 `otoha-protocol`、`otoha-runtime`、`otoha-studio` |
| `crates/otoha-protocol/` | 跨进程协议消息、共享配置/双拼/短语数据结构与跨平台超时 IPC 客户端（唯一事实来源） |
| `runtime/` | 平台无关推理核心（`engine/`、`package/`）、本地存储与 SQLite WAL 零明文统计（`storage/`）、跨平台 IPC 监听（`ipc/`）、守护进程编排（`daemon/`）与命令行入口（`cli/`） |
| `common/` | C++17 公共静态库 `otoha_common`，收敛 `IpcClient`（含 Windows SID 命名管道与静默自拉起）、`LiveConfig` 与 UTF-8 工具 |
| `fcitx5/` | 零 `librime` 依赖的 Linux 原生直连 Fcitx5 5.1+ 输入法插件（`libotoha.so`） |
| `rime/` | 极薄跨平台 `librime` 插件（`module.cpp`，供 Windows 定制版 Weasel 与 Linux Rime 适配） |
| `studio/` | Vue 3 + Tauri 2 桌面托盘与精密控制面板（模型导入与热切、9 套方案速查、参数调节、脱敏统计与诊断） |
| `docs/MODEL_STANDARD.md` | **OMP v1.0** 自包含模型包（`.omp`，`tar + zstd`）规范，内置神经权重、OLEX v1 经典词库、叠加规则与最低运行时版本门禁 |
| `schema/` | OMP v1.0 权威清单 JSON Schema（`otoha-model-manifest.schema.json`） |
| `tools/` | OMP v1.0 模型打包器（`pack_omp.py`）与 OLEX v1 词库编译器（`build_lexicon.py`） |
| `packaging/` | Arch Linux AUR 拆分包构建脚手架（`aur/`）、Windows 10/11 安装包脚本（`windows/`）、`systemd/` 单元、许可证与打包脚本（`pack-model.sh`） |

## 核心特性

- **OMP v1.0 自包含模型包**：单文件 `.omp`（`tar + zstd`）一体携带神经模型三部件（`encoder.onnx`、`decoder.onnx`、`lm_head.bin`）、内置 OLEX v1 经典词库、提权/屏蔽/异读叠加规则与 `min_runtime_version` 门禁。`otoha-runtime` 支持纯 Rust 流式安全解包与无模型待机热激活。
- **全双工异步抢占与跟手体验**：Linux 与 Windows 服务端均以非阻塞/Overlapped 全双工模式运行，连续快速击键时自动取消滞后推理；支持全拼、7 套标准双拼 + 自定义双拼、11 组模糊音、简全混拼词图还音、未完音节零推理续写与 Tab 整句轮换。
- **进程隔离与零明文隐私**：Linux 使用 `0600` UDS + `SO_PEERCRED` 同 UID 校验，Windows 使用当前用户 SID 派生管道 + SDDL DACL 限制仅 SYSTEM 与当前用户访问；绝不落盘任何汉字、拼音或按键明文，本地统计库（SQLite WAL）仅存纯数字聚合计数。
- **Windows 后台与面板解耦**：`OtohaWeaselServer` 初始化及后续连接缺失时自动以无窗口模式限流拉起 `otoha-runtime.exe serve --auto`，关闭 Otoha Studio 托盘或窗口不会中断打字。

## 本地构建与验证

### 1. Rust 工作区测试与静态检查

```bash
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets
```

### 2. 原生 Fcitx5 插件构建与无头集成测试（Linux）

```bash
cmake -S fcitx5 -B fcitx5/build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=ON
cmake --build fcitx5/build
ctest --test-dir fcitx5/build --output-on-failure
```

### 3. Otoha Studio 前端构建

```bash
cd studio && pnpm install --frozen-lockfile && pnpm build
```

### 4. 打包发行产物

- **OMP v1.0 模型包**：`bash packaging/pack-model.sh <模型目录> [词库.olex] [输出目录]`
- **Arch Linux AUR 验证**：参见 [packaging/aur/README.md](packaging/aur/README.md)
- **Windows 10/11 安装包**：参见 [rime/README-windows.md](rime/README-windows.md)
