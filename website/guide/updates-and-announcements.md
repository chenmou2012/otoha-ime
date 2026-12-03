---
title: 更新检测、公告与匿名统计
description: 说明 Otoha Studio 的首次联网授权弹窗、离线签名目录验证、官方公告推送与可选 6 字段匿名统计。
---

# 更新检测、公告与匿名统计

Otoha 只在独立的控制面二进制 **`otohactl`**（Linux 拆分包 `otoha-ctl`）中包含联网功能，推理守护进程 `otoha-runtime`、输入法前端以及图形面板 `otoha-studio` 均不含直接网络依赖。用户可变更新偏好保存在主配置 `config.json` 的 `updater` 节，而离线签名目录缓存、ETag、防回放序号与随机 `client_id` 存放在 `updater_state.json`。

## 1. 首次显式授权

第一次打开 Otoha Studio 时，程序不会在后台偷偷发请求，而是先弹出授权窗口，把联网权限拆成互相独立的开关（纯终端用户也可运行 `otohactl update consent --allow-check` 配置）：

1. **检查更新与官方公告**：只拉取静态缓存的签名目录 `GET /v1/catalog`，不携带设备 ID，也不写入服务端数据库。
2. **自动更新推荐模型**：检测到兼容的官方新模型时自动下载校验并切换，旧版本保留在本地可随时回滚。
3. **匿名活跃统计（可选，默认关闭）**：用于统计 Windows / Linux 活跃规模和版本升级进度，可随时关闭或重置本地随机 ID。

点击「保持完全离线」后，所有本地输入、离线 `.omp` 导入、词库编辑和系统诊断功能照常可用。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-consent.png" alt="Otoha Studio 首次启动时的联网与更新偏好授权弹窗" />
  <figcaption>首次启动授权弹窗：更新检测、模型自动更新与匿名统计彼此独立，也可直接选择完全离线</figcaption>
</figure>

## 2. 离线签名目录与资产校验

`otohactl` 拉取到的更新目录 JSON 由离线私钥签名，验证通过后才会展示版本更新或公告。验证包含四步：

- 编译期内置两把官方 OpenPGP 公钥指纹（日常发版主钥 + 离线冷备应急钥），支持 OpenPGP（GPG）和 Ed25519 两种格式；未知密钥直接拒绝。
- 目录携带单调递增序号 `catalog_seq`，低于本机上次验证序号的旧目录会被拦截，防止回放降级。
- 目录里可以同时保留旗舰和轻量等多条模型轨道，但客户端会校验全目录恰好只有一个默认首选版本。
- 下载安装包或 `.omp` 模型时优先走 Cloudflare R2，失败时按优先级自动切到备用镜像，写盘前核对完整 SHA-256 与精确字节数。

<figure class="otoha-doc-figure">
  <img src="/assets/screenshots/studio-updates.png" alt="Otoha Studio 更新与公告页面，展示已验签状态与更新偏好" />
  <figcaption>「更新与公告」页：显示当前目录已验签状态、Linux 包管理器更新提示及联网开关</figcaption>
</figure>

## 3. 官方公告与签名特性开关

公告与可选的临时特性开关（`feature_flags`）直接写在同一个签名目录 JSON 里，随目录一起受离线 GPG / Ed25519 签名保护。已授权检查更新的设备由操作系统原生定时器（Linux `systemd` `otoha-update.timer`、macOS `launchd`、Windows Task Scheduler `\OtohaUpdater`）每隔 **6 小时**拉起一次 `otohactl update tick` 携带 `If-None-Match` ETag 轻量轮询（未变更直接返回 `304`），无需在后台常驻 Otoha Studio 窗口（也可随时在 Studio 内或终端运行 `otohactl update run` 立即刷新）：

- **官方公告**：支持按操作系统、受影响版本区间和生效时间过滤，关闭后的普通公告会记录在本地 `dismissed_announcement_ids` 中，不会反复弹出。
- **临时特性开关**：例如当线上发现当前模型存在短词缺陷时，可通过签名目录远程开启 `feature_flags.short_lexicon_only`（默认 `<= 2` 字，可在 Studio「手感与隐私」中调整为 `1–4` 字或手动关闭，且后续定时轮询不会覆盖本地关闭选择），让本地离线 `otoha-runtime` 对短输入临时直出内置词库、长句继续使用神经网络推理；新模型修复后关闭开关即可在下一轮定时轮询或手动检查时自动恢复。

## 4. 匿名活跃统计边界

只有用户在授权弹窗或「更新与公告」的高级选项里手动打开「匿名活跃统计」后，客户端才会每 UTC 自然日至多上报 1 次心跳。服务端只接受下面 6 个字段，包含多余字段会直接返回 `400`：

<details>
<summary>展开查看固定 6 项上报字段</summary>

| 字段 | 示例值 | 说明 |
| :--- | :--- | :--- |
| `client_id` | 随机 UUIDv4 | 开启时在本地随机生成，与硬件无关，可随时重置 |
| `os` | `windows` / `linux` / `macos` | 操作系统 |
| `arch` | `x86_64` | CPU 架构 |
| `app_version` | `0.4.1` | 当前 Otoha 版本 |
| `model_id` | `otoha-20261202y` | 当前启用的 `.omp` 模型标识 |
| `channel` | `stable` | 更新通道 |

</details>

服务端源码位于 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server)，不读取也不记录客户端 IP、User-Agent 或任何输入数据。完整接口定义见 [更新、双签名与遥测协议](/spec/update-protocol)。
