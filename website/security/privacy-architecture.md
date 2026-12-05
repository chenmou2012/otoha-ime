---
title: 物理断网、隐私模式（ZDR）与数据隔离
description: 说明 Otoha 的进程拆分、CI 零网络依赖审计、本机 IPC 权限隔离、本地习惯学习与严格无痕隐私模式（ZDR），以及可选的本地 OpenPGP 加密诊断采集。
---

# 物理断网、隐私模式（ZDR）与数据隔离

输入法会接触一台电脑上几乎所有明文输入。Otoha 不靠隐私条款里的口头承诺，而是把「输入推理绝对离线」落实在**进程边界、编译期依赖树检查、操作系统权限与本地加密**四层工程约束上。

## 1. 进程拆分与 CI 零网络依赖审计

打字推理、会话状态机、图形设置面板与按需联网控制面运行在完全隔离的组件里：

| 组件 | 职责 | 依赖审计红线（每次提交由 CI 强制执行） |
| :--- | :--- | :--- |
| **`otoha-session`** | 跨平台共享会话状态机（C99 ABI） | **零外部 crate 依赖**（纯 Rust `std`，`cargo tree` 行数严格等于 `1`） |
| **`otoha-runtime`** | 本地神经推理守护进程 | **零网络与异步运行时依赖**：禁止出现 `reqwest`、`hyper`、`rustls`、`tokio`、`curl`、`ureq`、`surf`、`isahc` 与 `otoha-ctl`（仅允许零网络的纯本地 OpenPGP 加密库 `pgp`，用于可选离线诊断分片加密） |
| **`otoha-studio`** | 图形控制面板（Tauri） | **零直接网络与验签依赖**：同时封禁上述全部网络库、`pgp` 与 `otoha-ctl` crate，所有联网操作只能经由独立进程 `otohactl` 完成 |
| **`otohactl`** | 唯一联网与更新验签控制面 | 仅负责拉取离线签名的更新目录、校验下载 `.omp` / `.olp` / `.orp` 或安装包，以及在用户显式同意后发送 6 字段匿名活跃心跳；**永不读取用户输入流或本地习惯库** |

你可以在克隆仓库后直接复现 CI 中的零网络依赖检查：

```bash
# 一键运行仓库内置的零网络依赖审计（与 GitHub Actions 完全同源）
./tools/check-release-consistency.sh --check-zero-net
```

也可以手工展开三条 `cargo tree` 命令逐项核验：

```bash
# 1. otoha-session 必须纯 std（输出应仅含自身 1 行）
cargo tree -p otoha-session --locked

# 2. otoha-runtime 禁止包含任何网络、TLS、异步运行时或控制面依赖（命中即失败）
cargo tree -p otoha-runtime --locked | grep -iE '\b(reqwest|hyper|rustls|tokio|tokio-rustls|curl|ureq|surf|isahc|otoha-ctl)\b'

# 3. otoha-studio 禁止包含直接网络或 OpenPGP 依赖（命中即失败）
cargo tree -p otoha-studio --locked | grep -iE '\b(reqwest|hyper|rustls|tokio|tokio-rustls|curl|ureq|surf|isahc|pgp|otoha-ctl)\b'
```

## 2. 本机进程通信（IPC）权限隔离

前端、守护进程与控制面板之间的本地通信严格限定为当前登录用户，防止同机其他账户监听或伪造输入请求：

- **Linux**：Unix Domain Socket 位于 `$XDG_RUNTIME_DIR/otoha/`（回退 `/tmp/otoha-<uid>/`），目录权限 `0700`，套接字权限 `0600`，通信前校验对端 `SO_PEERCRED` UID。
- **macOS**：Unix Domain Socket 位于 `~/Library/Caches/otoha/`（回退 `/tmp/otoha-<uid>/`），权限 `0600`，校验对端 `getpeereid` UID。
- **Windows**：命名管道按当前用户安全标识符隔离（`\\.\pipe\otoha-worker-<当前用户SID>`），通过 SDDL DACL 仅允许 `SYSTEM` 与当前用户访问。

## 3. 本地习惯学习隔离与严格无痕隐私模式（ZDR）

Otoha 在磁盘和运行期将「本地习惯学习」与「零明文打字统计」彻底分库存放：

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

为方便愿意参与模型误差分析的高级用户自愿收集真实难例，Otoha 提供**默认彻底关闭**的本地加密诊断采集机制，由纯本地、零网络的 OpenPGP 公钥加密保护：

- **全栈零私钥接触**：`otohactl trace validate-key` 与 `otoha-runtime` 严格校验输入文件仅为 OpenPGP **公钥**，拒绝包含私钥块的密钥文件。加密在 `otoha-runtime` 内存内直接完成，本地磁盘只落盘密文分片，未持有对应私钥的任何进程（包括 Otoha 自身）都无法解密已落盘数据。
- **高危显式确认**：无论是通过 Studio 还是 `otohactl trace enable --pubkey-file <公钥>` 启用，都必须阅读完整采集字段清单与私钥保管提示，并完成真实的 **10 秒倒计时确认**。
- **敏感内容与隐私态拦截**：开启严格无痕隐私模式（ZDR）或命中密码框与敏感词拦截清单（`blocked_keywords`）时自动跳过缓冲。
- **随时刷盘或彻底销毁**：可通过 `otohactl trace status` 查看当前公钥指纹、拦截计数与磁盘占用，通过 `otohactl trace disable --discard-buffer` 丢弃内存缓冲，或执行 `otohactl trace clear --yes` 不可逆物理清除全部密文分片。
