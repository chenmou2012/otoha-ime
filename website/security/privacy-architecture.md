---
title: 物理断网、隐私模式（ZDR）与数据隔离
description: 说明 Otoha 的进程隔离、CI 零网络依赖审计、本机 IPC 权限控制、本地习惯学习隔离、严格无痕隐私模式（ZDR）以及零明文统计设计。
---

# 物理断网、隐私模式（ZDR）与数据隔离

输入法会接触电脑上绝大多数文字输入，Otoha 通过独立进程拆分、编译期依赖审计、操作系统级本机通信权限、本地学习库隔离以及一键可切换的严格无痕隐私模式（ZDR）来收紧隐私边界。

## 1. 进程拆分与 CI 双重零网络检查

打字推理链路、图形控制面板和按需联网控制面运行在完全分开的进程里：

- `otoha-runtime`（推理守护进程）、`otoha-studio`（图形控制面板）以及输入法前端（`fcitx5-otoha` / 独立版 Weasel / macOS）的源码与依赖树里没有直接 HTTP 客户端、TLS 库或 OpenPGP 依赖。每次提交都会在 GitHub Actions 里同时对 `otoha-runtime` 与 `otoha-studio` 运行 `cargo tree` 检查，一旦出现 `reqwest`、`hyper`、`rustls`、`pgp` 等网络或验签依赖，CI 直接报错：

```bash
# 可以在本地直接复现这两条零网络审计命令
cargo tree -p otoha-runtime | grep -iE '\b(reqwest|hyper|rustls|tokio|ureq|surf|isahc|pgp)\b'
cargo tree -p otoha-studio  | grep -iE '\b(reqwest|hyper|rustls|ureq|surf|isahc|pgp|otoha-ctl)\b'
```

- `otohactl`（独立控制面，Linux 拆分包 `otoha-ctl`）是仓库内唯一包含 HTTPS 客户端与内置 OpenPGP 公钥的二进制，仅负责拉取离线签名的更新目录、下载校验通过的 `.omp` 模型或安装包，以及在用户主动同意后发送 6 字段匿名活跃心跳。更新和心跳逻辑永远不读取用户输入流或本地学习库。

## 2. 本机进程通信隔离

前端、守护进程与控制面板之间的本机通信只对当前登录用户开放，避免同机其他账户窃听或注入：

- Linux：Unix Domain Socket 位于 `$XDG_RUNTIME_DIR/otoha/`（回退 `/tmp/otoha-<uid>/`），目录权限 `0700`，套接字权限 `0600`，并对端校验 `SO_PEERCRED` UID。
- macOS：Unix Domain Socket 位于 `~/Library/Caches/otoha/`（回退 `/tmp/otoha-<uid>/`），权限 `0600`，并对端校验 `getpeereid` UID。
- Windows：命名管道按当前用户安全标识符隔离（`\\.\pipe\otoha-worker-<当前用户SID>`），显式设置 SDDL DACL 仅允许 `SYSTEM` 与当前用户访问。

## 3. 本地习惯学习隔离、严格无痕隐私模式（ZDR）与一键清除

Otoha 将「本地用户输入习惯学习」与「零明文打字统计」在磁盘和运行期彻底分库隔离：

- **本地习惯学习与按应用初始中英文（默认开启，仅存于本机）**：采用纠错驱动机制，仅在模型输出与用户输入不一致时记录 2–6 字的词库外新词（2 次确认生效）与词库排第 11 位及以后的极冷门专名（3 次确认生效），不收录单字与常见词，也不保存原始整句日记、应用窗口标题或隐私直通应用内容；观察态 14 天未再用自动清理，已生效词条连续 2 次在首选位置被改选则自动遗忘。按应用初始中英文记忆（`app_mode_stats`）仅记录应用标识与中英文使用权重（手动切换状态窗口内保留 10 分钟，也可通过 `app_mode_overrides` 或 `otohactl learning app-modes` 固定偏好）。全部记录独立存于私有 SQLite 库 `user_learning.db`（`0600` 权限，绝不经任何网络通道外传），随时可在候选栏按 `Ctrl+Delete` / `Shift+Delete` 原地遗忘，或在 Studio「词库与短语 → 自动学习词条」与 `otohactl learning list` / `otohactl learning forget` 查看与单条遗忘（写入防复活墓碑）。
- **隐私模式（严格无痕 ZDR）**：在 Studio「手感与隐私」、系统托盘菜单或命令行执行 `otohactl privacy on` 即可一键开启。开启后中文神经网络输入完全正常，但前端与运行时双重拦截：既不写入也不读取 `user_learning.db`，暂停 `stats.sqlite3` 写入，并清零和绕过跨会话缓存、应用状态临时记忆与上下文，达成严格的零数据留存（Zero Data Retention）。退出隐私模式（`otohactl privacy off`）后自动恢复既有学习记录。
- **一键物理清除**：在 Studio「手感与隐私」点击「清除全部学习记录」或执行 `otohactl learning clear --yes`，会立即物理删除 `user_learning.db` 及全部 SQLite 附属文件（`-wal` / `-shm` / `-journal`，并拒绝符号链接）并清零内存索引与缓存，同时保留你手动维护的 `user_phrases.json` 与手动固定应用偏好；勾选弹窗选项或附加 `--include-stats` 可一并清空 `stats.sqlite3`。

## 4. 零明文本地统计与 `.omp` 安全解包

开启 Studio 的本地打字统计后，`stats.sqlite3`（SQLite WAL 模式）只保存按日汇总的击键数、上屏字数、句长分桶、候选位次分布与本地推理耗时分位数，永远不保存任何原始拼音串、汉字文本或窗口标题。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-dashboard.png" alt="Otoha Studio 统计概览页面，仅展示脱敏的字数、码长、命中率与趋势图" />
  <figcaption>「统计概览」页：本地统计仅聚合速度、码长、首选命中率与每日趋势，不记录任何输入正文</figcaption>
</figure>

导入本地或在线下载的 `.omp`（`tar + zstd`）模型包时，纯 Rust 解包器会拦截绝对路径、`..` 路径穿越、符号链接与硬链接，以及超过上限的条目数、单文件体积和总解压体积，所有检查通过后才替换目标目录。

如果你选择开启 Studio 的匿名活跃统计，开源服务端 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server) 只接收固定 6 个字段（多余字段返回 `400`），不读取也不记录客户端 IP 与 `User-Agent`，本地随机 `client_id` 随时可以在 Studio 里重置。
