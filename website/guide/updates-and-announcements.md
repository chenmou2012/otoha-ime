---
title: 更新、公告与匿名统计
description: 说明 Otoha 客户端的首次联网授权、离线签名更新目录校验、官方公告过滤以及 6 字段零 IP 匿名活跃统计边界。
---

# 更新、公告与匿名统计

Otoha 遵循**默认离线、先授权后联网**原则。全部 6 个核心与客户端 crate（`otoha-rt`、`otoha-session`、`otoha-storage`、`otoha-protocol`、`otoha-ctl`、`otoha-studio`）保持编译期零网络依赖；只有隔离在独立库 `otoha-updater` 中的更新模块在获得用户显式同意后，才会按需访问更新目录。

## 1. 首次显式授权

首次打开 Otoha Studio 时会弹出授权说明，由用户明确勾选两项互相独立的开关：

1. **联网检查更新与官方公告**：仅允许守护进程内置的 `otoha-updater` 定期拉取离线签名的 `catalog` 目录，用于发现新版本程序、`.omp` 模型、`.olp` 词库、`.orp` 规则包与官方公告。
2. **匿名活跃统计（默认关闭）**：仅当手动开启后，每 UTC 自然日至多上报 1 次固定 6 字段匿名心跳。

两项开关随时可在 **Otoha Studio → 更新与公告** 或通过 `otohactl update` 调整或彻底关闭。

## 2. 离线签名目录与资产校验

`otoha-updater` 从 `https://otoha-api.xyber-nova.space/v1/catalog` 获取的并非明文 JSON，而是附带分离数字签名（OpenPGP / Ed25519）的信封：

1. 用编译内置在二进制中的官方主公钥离线验证签名，确认内容未被中间节点篡改；
2. 校验单调递增的 `catalog_seq` 防止降级重放攻击；
3. 下载安装包或 `.omp` / `.olp` / `.orp` 归档后，按目录声明的 SHA-256 逐字节校验，任意一项不匹配立刻丢弃。

如果你想用本机 `gpg` 手动独立复核，见 [独立核验 SHA-256 与 GPG 签名](/security/verification)。

## 3. 官方公告与定时检测

- 守护进程内置后台轮询任务每 6 小时自动携带 `If-None-Match` 检查一次目录，也可随时在 Studio 内或终端执行 `otohactl update run` 立即刷新。
- 官方公告按操作系统、版本区间与生效时间过滤；关闭后的普通公告会记录在本地 `dismissed_announcement_ids` 中，不会反复弹出。
- 协议保留可选 `feature_flags` 字段用于兼容旧版客户端应急降级（例如早期版本针对短词的临时兼容开关已在 `otoha-20261205h` 起全面退役，目录置为 `false` 供旧版自动关闭）。

## 4. 匿名活跃统计边界

开启匿名活跃统计后，服务端只接受以下 6 个固定字段，请求中包含任何多余字段直接返回 `400`：

<details>
<summary>展开查看固定 6 项上报字段</summary>

| 字段 | 示例值 | 说明 |
| :--- | :--- | :--- |
| `client_id` | 随机 UUIDv4 | 开启时在本地随机生成，与硬件无关，可随时重置 |
| `os` | `linux` / `windows` / `macos` | 操作系统 |
| `arch` | `x86_64` | CPU 架构 |
| `app_version` | `0.5.0-rc.1` | 当前 Otoha 版本 |
| `model_id` | `otoha-v2-flash-1217-w4dec-i8` | 当前启用的 `.omp` 模型标识 |
| `channel` | `stable` | 更新通道 |

</details>

服务端源码完全开源于 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server)，不读取也不存储客户端 IP、User-Agent 或任何输入数据。完整接口定义见 [更新、双签名与遥测协议](/spec/update-protocol)。
