---
title: 6-Crate 编译期零网络审计、隐私模式（ZDR）与数据隔离
description: 诚实说明 Otoha v0.5.0 单守护进程重构后的 6-Crate 编译期零网络边界、独立隔离的 otoha-updater 更新模块、本机 IPC 权限隔离、严格无痕隐私模式（ZDR）以及可选本地 OpenPGP 加密诊断采集。
---

# 6-Crate 编译期零网络审计、隐私模式（ZDR）与数据隔离

输入法会接触一台电脑上几乎所有明文输入。Otoha 不靠口头隐私条款，而是把「打字推理与本地数据绝对离线」落实在**编译期 6-Crate 依赖树审计、独立联网模块边界、操作系统 IPC 权限与本地加密**四层可验证的工程约束上。

## 1. 模块边界与 CI 6-Crate 零网络依赖审计

自 `v0.5.0-rc.1` 起，Otoha 取消了多进程文件锁与独立的 `otoha-update.timer`，改为由单一常驻守护进程 `otoha-runtime` 装配三个边界清晰的内部库（`otoha-rt`、`otoha-storage`、`otoha-updater`）。为确保核心推理与用户输入存储永不接触网络栈，CI 在每次提交上对全部 **6 个核心与客户端 crate** 执行编译期 `cargo tree` 零网络审计：

| Crate / 组件 | 职责 | 编译期依赖审计红线（CI 强制执行） |
| :--- | :--- | :--- |
| **`otoha-rt`** | **纯推理核心库**（OMP v2.0 SafeTensors SIMD / SAE 补丁 / OLP / ORP） | **零网络、零异步、零 SQLite、零 ORT**：严禁 `reqwest`、`hyper`、`rustls`、`native-tls`、`tokio`、`rusqlite`、`ort`、`libloading`、`curl`、`ureq`、`surf`、`isahc` 与 `otoha-updater` |
| **`otoha-session`** | 共享会话状态机（C99 ABI → Fcitx5） | **零外部 crate 依赖**（纯 Rust `std`，`cargo tree` 输出严格仅 `1` 行） |
| **`otoha-storage`** | 本地持久化（配置 / `user_learning.db` / 零明文 `stats.sqlite3` / 本地 OpenPGP Trace / SAE 补丁目录） | **零网络与更新器依赖**：严禁任何 HTTP/TLS 库与 `otoha-updater`（仅允许纯本地离线的 OpenPGP 加密库 `pgp`） |
| **`otoha-protocol`** | Unix Socket IPC 协议、客户端与 `ts-rs` 类型定义 | **零网络与更新器依赖** |
| **`otoha-ctl`** | 薄命令行壳与 Linux `systemctl --user` 服务控制 | **零网络与更新器依赖**（所有操作经本机 Unix Socket 委托守护进程） |
| **`otoha-studio`** | 桌面图形控制面板（Tauri + Vue 3） | **零直接网络、零 OpenPGP、零更新器依赖**（直连本机 Unix Socket，无中间转发进程） |
| **`otoha-updater`** | **全仓唯一含网络依赖的隔离 crate**（装配入 `otoha-runtime` 守护进程） | **仅在用户显式勾选同意后发起 HTTPS 请求**：负责签名目录拉取、Ed25519 / OpenPGP 验签、SHA-256 下载、Linux 便携原子热更与可选 6 字段匿名活跃心跳；在代码依赖上不接触 `otoha-rt` 推理热路径，永不读取用户输入流或 `user_learning.db` |

> [!NOTE] 为什么如实区分「6-Crate 编译期零网络」与「单守护进程内装配 `otoha-updater`」？
> 早期版本将联网更新放在 `otohactl` + `otoha-update.timer` 进程中，虽然把网络库隔在另一个二进制里，但带来了跨进程文件锁、定时单元残留与 Studio 三跳 `serve-stdio` 复杂度。`v0.5.0-rc.1` 改为**库级物理隔离 + 显式 Opt-in 门控**：任何人都可以通过审核 `crates/otoha-rt/`、`crates/otoha-storage/` 与 `crates/otoha-updater/` 的公开接口，一眼确认推理引擎与个人学习库根本不依赖、也无法向网络模块传递任何输入正文。如果你需要彻底物理断网环境，使用 `install.sh --offline` 或执行 `otohactl update deny` 即可让 `otoha-updater` 永不发起任何外连。

你可以在克隆仓库后直接复现 CI 中的 6-Crate 零网络审计：

```bash
# 一键运行仓库内置的 6-Crate 零网络依赖审计（与 GitHub Actions 完全同源）
./tools/check-release-consistency.sh --check-zero-net
```

也可以手工展开命令逐项核验：

```bash
# 1. otoha-session 必须纯 std（输出应仅含自身 1 行）
cargo tree -p otoha-session --locked

# 2. 其余 5 个零网络 crate 严禁包含任何 HTTP/TLS/更新器依赖（命中即失败）
for pkg in otoha-rt otoha-session otoha-storage otoha-protocol otoha-ctl otoha-studio; do
  ! cargo tree -p "$pkg" --locked | grep -iE '\b(reqwest|hyper|rustls|native-tls|curl|ureq|surf|isahc|otoha-updater)\b'
done
```

## 2. 本机进程通信（IPC）权限隔离

Fcitx5 前端、守护进程、`otohactl` 与 Otoha Studio 之间的本地通信严格限定为当前登录用户，防止同机其他账户监听或伪造输入请求：

- **Linux**：Unix Domain Socket 位于 `$XDG_RUNTIME_DIR/otoha/`（回退 `/tmp/otoha-<uid>/`），目录权限 `0700`，套接字权限 `0600`，通信前校验对端 `SO_PEERCRED` UID。

## 3. 本地习惯学习隔离与严格无痕隐私模式（ZDR）

Otoha 在磁盘和运行期将「本地习惯学习」与「零明文打字统计」彻底分库存放（均由零网络的 `otoha-storage` 管理）：

- **纠错驱动习惯学习（`user_learning.db`，权限 `0600`）**：仅在模型首选与你的最终选择不一致时记录 2–6 字词库外新词（确认 2 次生效）与极冷门专名（确认 3 次生效），不记录单字、常见词、完整句子日记或密码框内容。观察态 14 天未再用自动过期，已生效词条连续 2 次在首选位被改选则自动遗忘。支持在候选栏按 `Ctrl+Delete` / `Shift+Delete` 原地遗忘，或在 Studio 与 `otohactl learning` 中检索、单条遗忘（写入防复活墓碑）或一键清除。
- **按应用初始中英文记忆**：仅保存应用标识与中英文使用权重（手动切换状态保留 10 分钟），可通过 `otohactl learning app-modes` 固定或重置。
- **严格无痕隐私模式（ZDR）**：在 Studio、系统托盘菜单或执行 `otohactl privacy on` 即可开启。开启后中文神经输入完全正常，但前端与守护进程双重拦截：**既不读取也不写入 `user_learning.db`，暂停 `stats.sqlite3` 写入，并立即清零跨会话缓存、应用状态记忆与前文上下文**。执行 `otohactl privacy off` 后恢复既有学习记录。
- **一键物理清除**：在 Studio 点击「清除全部学习记录」或执行 `otohactl learning clear --yes`，直接物理删除 `user_learning.db` 及其 `-wal` / `-shm` / `-journal` 文件（拒绝跟随符号链接）并清空内存索引，同时保留你手动编写的 `user_phrases.json`；附加 `--include-stats` 可一并清空统计库。

## 4. 零明文打字统计与安全解包

开启本地打字统计后，`stats.sqlite3`（SQLite WAL 模式）只写入按日聚合的击键数、上屏字数、句长分桶、候选位次分布与本地推理延迟分位数，**永不保存原始拼音串、汉字正文或窗口标题**。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-dashboard.png" alt="Otoha Studio 统计概览页面，仅展示脱敏的字数、码长、命中率与趋势图" />
  <figcaption>「统计概览」页：本地统计仅聚合速度、码长、首选命中率与每日趋势，不记录任何输入正文</figcaption>
</figure>

导入本地或在线下载的 `.omp` / `.olp` / `.orp`（`tar + zstd`）包时，纯 Rust 解包器会拦截绝对路径、`..` 路径穿越、符号链接与硬链接，以及超过上限的条目数、单文件体积和总解压体积，所有校验通过后才原子替换目标目录。

如果你选择开启匿名活跃统计（默认关闭），开源更新服务端 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server) 仅接收固定 6 个字段（多余字段直接返回 `400`），不记录客户端 IP 与 `User-Agent`。执行 `otohactl update telemetry preview` 可在发包前检查完整负载。

## 5. 可选高危功能：本地 OpenPGP 加密诊断语料采集 {#local-encrypted-trace}

为方便愿意参与模型误差分析的高级用户自愿收集真实难例，Otoha 提供**默认彻底关闭**的本地加密诊断采集机制，由零网络的 `otoha-storage` 内的纯本地 OpenPGP 公钥加密保护：

- **全栈零私钥接触**：`otohactl trace validate-key` 与 `otoha-storage` 严格校验输入文件仅为 OpenPGP **公钥**，拒绝包含私钥块的密钥文件。加密在本地内存内直接完成，本地磁盘只落盘密文分片，未持有对应私钥的任何进程（包括 Otoha 自身）都无法解密已落盘数据。
- **高危显式确认**：无论是通过 Studio 还是 `otohactl trace enable --pubkey-file <公钥>` 启用，都必须阅读完整采集字段清单与私钥保管提示，并完成真实的 **10 秒倒计时确认**。
- **敏感内容与隐私态拦截**：开启严格无痕隐私模式（ZDR）或命中密码框与敏感词拦截清单（`blocked_keywords`）时自动跳过缓冲。
- **随时刷盘或彻底销毁**：可通过 `otohactl trace status` 查看当前公钥指纹、拦截计数与磁盘占用，通过 `otohactl trace disable --discard-buffer` 丢弃内存缓冲，或执行 `otohactl trace clear --yes` 不可逆物理清除全部密文分片。
