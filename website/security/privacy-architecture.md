---
title: 物理断网与零明文架构
description: 说明 Otoha 的进程隔离、CI 零网络依赖审计、本机 IPC 权限控制以及不落盘明文的本地统计设计。
---

# 物理断网与零明文架构

输入法会接触电脑上绝大多数文字输入，Otoha 通过独立进程拆分、编译期依赖审计和操作系统级本机通信权限来收紧隐私边界。

## 1. 进程拆分与 CI 双重零网络检查

打字推理链路、图形控制面板和按需联网控制面运行在完全分开的进程里：

- `otoha-runtime`（推理守护进程）、`otoha-studio`（图形控制面板）以及输入法前端（`fcitx5-otoha` / 独立版 Weasel / macOS）的源码与依赖树里没有直接 HTTP 客户端、TLS 库或 OpenPGP 依赖。每次提交都会在 GitHub Actions 里同时对 `otoha-runtime` 与 `otoha-studio` 运行 `cargo tree` 检查，一旦出现 `reqwest`、`hyper`、`rustls`、`pgp` 等网络或验签依赖，CI 直接报错：

```bash
# 可以在本地直接复现这两条零网络审计命令
cargo tree -p otoha-runtime | grep -iE '\b(reqwest|hyper|rustls|tokio|ureq|surf|isahc|pgp)\b'
cargo tree -p otoha-studio  | grep -iE '\b(reqwest|hyper|rustls|ureq|surf|isahc|pgp|otoha-ctl)\b'
```

- `otohactl`（独立控制面，Linux 拆分包 `otoha-ctl`）是仓库内唯一包含 HTTPS 客户端与内置 OpenPGP 公钥的二进制，仅负责拉取离线签名的更新目录、下载校验通过的 `.omp` 模型或安装包，以及在用户主动同意后发送 6 字段匿名活跃心跳。`otohactl` 与 `otoha-studio` 均无法读取前端正在输入的拼音和候选内容。

## 2. 本机进程通信隔离

前端、守护进程与控制面板之间的本机通信只对当前登录用户开放，避免同机其他账户窃听或注入：

- Linux：Unix Domain Socket 位于 `$XDG_RUNTIME_DIR/otoha/`，目录权限 `0700`，套接字权限 `0600`，并对端校验 `SO_PEERCRED` UID。
- Windows：命名管道按当前用户安全标识符隔离（`\\.\pipe\otoha-worker-<当前用户SID>`），显式设置 SDDL DACL 仅允许 `SYSTEM` 与当前用户访问。

## 3. 不落盘明文的本地统计与 `.omp` 安全解包

开启 Studio 的本地打字统计后，SQLite（WAL 模式）只保存按日汇总的击键数、上屏字数、句长分桶、候选位次分布与本地推理耗时分位数，不保存任何原始拼音串、汉字文本或窗口标题。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-dashboard.png" alt="Otoha Studio 统计概览页面，仅展示脱敏的字数、码长、命中率与趋势图" />
  <figcaption>「统计概览」页：本地统计仅聚合速度、码长、首选命中率与每日趋势，不记录任何输入正文</figcaption>
</figure>

导入本地或在线下载的 `.omp`（`tar + zstd`）模型包时，纯 Rust 解包器会拦截绝对路径、`..` 路径穿越、符号链接与硬链接，以及超过上限的条目数、单文件体积和总解压体积，所有检查通过后才替换目标目录。

如果你选择开启 Studio 的匿名活跃统计，开源服务端 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server) 只接收固定 6 个字段（多余字段返回 `400`），不读取也不记录客户端 IP 与 `User-Agent`，本地随机 `client_id` 随时可以在 Studio 里重置。
