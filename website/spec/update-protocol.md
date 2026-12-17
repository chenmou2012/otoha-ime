---
title: "更新目录、双签名与遥测协议（v1）"
description: "Otoha 客户端与更新服务之间的 HTTPS 通信契约、Ed25519 / OpenPGP 双体系离线验签流程、防回放单调序号与 6 字段零 IP 匿名活跃度边界。"
---

<!-- 自动同步自仓库 docs/UPDATE_PROTOCOL.md，请修改源文件后运行 pnpm sync -->
# Otoha 更新检测、多版本目录与匿名活跃度协议（v1）

> 本文与仓库 [`docs/UPDATE_PROTOCOL.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/UPDATE_PROTOCOL.md) 单源同步。配套 JSON Schema 见 [`schema/otoha-update-catalog.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-update-catalog.schema.json)。


本规范定义 Otoha 更新模块（`crates/otoha-updater`，装配于常驻守护进程 `otoha-runtime` 内的独立隔离 crate）与更新、公告、活跃度统计服务之间的 HTTPS 通信格式、离线验签顺序以及隐私隔离边界。协议不绑定特定云厂商，官方参考实现位于 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server)（Cloudflare Workers + D1），也可自行部署到其他 HTTPS 服务。

## 1. 隐私与模块隔离约束

1. **6 个核心与客户端 crate 编译期零网络**：推理核心 `otoha-rt`、会话状态机 `otoha-session`、本地持久化 `otoha-storage`、通信协议 `otoha-protocol`、命令行薄壳 `otoha-ctl` 与桌面控制面板 `otoha-studio` 均不含任何 HTTP/TLS 网络依赖（由 CI `cargo tree` 强制审计）。全仓所有联网逻辑严格收敛于独立隔离 crate `otoha-updater`。
2. **首次联网必须显式同意**：`otoha-updater` 仅在用户显式勾选授权后才发起网络请求（由守护进程内置后台周期轮询任务或用户经 Studio / `otohactl` 主动触发），且该模块在代码依赖上与推理核心 `otoha-rt`、用户习惯学习库 `user_learning.db` 完全解耦，永不读取用户输入流或习惯库。用户可变更新偏好保存在主配置 `config.json` 的 `updater` 节，而目录缓存、ETag、`last_verified_seq` 与 `client_id` 等运行态保存在 `updater_state.json`。
3. 只读目录与遥测接口分离。只开启「检查更新与官方公告」时，客户端只访问无设备标识的 `GET /v1/catalog`；只有用户额外开启「匿名活跃统计」后，才会每 UTC 自然日至多一次调用 `POST /v1/telemetry/heartbeat`。
4. 遥测字段白名单与零 IP 落盘。心跳载荷仅包含可随时重置的本地随机 UUIDv4、操作系统、CPU 架构、软件版本、当前模型 ID 和更新通道；服务端拒绝多余字段，也不读取或记录客户端 IP、主机名、User-Agent 或任何打字数据。

## 2. 离线签名与防回放校验（Ed25519 / OpenPGP）

`GET /v1/catalog` 返回 JSON 签名信封（Schema 见 [`schema/otoha-update-catalog.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-update-catalog.schema.json)），支持 Ed25519 和 OpenPGP（GPG）两种签名格式，并支持「常用主钥 + 离线冷备应急钥」多公钥配置：

```json
{
  "sig_format": "openpgp",
  "key_id": "0123456789ABCDEF0123456789ABCDEF01234567",
  "signature": "-----BEGIN PGP SIGNATURE-----\n...\n-----END PGP SIGNATURE-----",
  "payload": "<Canonical JSON string of CatalogPayload>"
}
```

- `sig_format = "ed25519"`（默认兼容）：`key_id` 为公钥短标识，`signature` 为对 `payload` 原文 UTF-8 字节签名的 64 字节标准 Base64。
- `sig_format = "openpgp"`（GPG 标准）：`key_id` 为 40 位大写十六进制主指纹，`signature` 为 `gpg --armor --detach-sign` 对 `payload` 原文 UTF-8 字节生成的 ASCII Armored 分离签名。用户可直接导出 `payload` 字段用本机 `gpg --verify` 独立验证。

客户端按以下顺序校验：

1. 根据 `sig_format` 和 `key_id` 在编译期内置公钥表中查找对应公钥，未知 `key_id` 直接拒绝。
2. 执行离线密码学验签（`ed25519-dalek` 或纯 Rust `pgp` / rPGP；OpenPGP 模式同时校核主指纹与签名子密钥绑定关系，不依赖系统安装 `gpg` 命令）。
3. 解析 `payload` 为 `CatalogPayload`，核验 `schema_version == 1`。
4. 防回放降级检查：若 `catalog_seq < last_verified_seq` 则拒绝接受。
5. 多版本、首选记录、官方扩展包与可选特性开关校验：
   - `apps.releases` 中恰好存在一条 `version == apps.preferred_version && preferred == true && !yanked` 的首选记录；
   - `models.releases` 中恰好存在一条 `model_id == models.preferred_model_id && preferred == true && !deprecated` 的首选记录；
   - 若携带可选 `lexicons.releases`（`.olp`）或 `rules.releases`（`.orp`），按 `lexicon_id` / `rule_id` 唯一校验安全标识（`^[a-z0-9][a-z0-9._-]{1,63}$`）、合法 SemVer 版本、文件后缀（`.olp` / `.orp`）、体积上限（OLP `<= 2560 MiB`，ORP `<= 16 MiB`）、64 位小写 SHA-256 及 ORP 权限枚举白名单（`read_app_context`、`read_surrounding_text`、`read_clock`、`rewrite_commit`）；
   - 所有镜像 URL 和公告外链均必须为 `https://`；
   - 若携带可选 `feature_flags`，仅接受已声明的开关字段并校验合法范围（如 `short_lexicon_only.max_chars` 必须为 `1..=4` 整数，缺省为 `2`）。
6. 下载资产二次校验：下载 `.omp`、`.olp`、`.orp` 或 Windows `.exe` 时只允许使用已验签目录中的镜像，边下载边计算 SHA-256 并比对精确 `size_bytes`；主镜像失败时按 `priority` 升序自动回退。

## 3. HTTP 接口定义

### 3.1 `GET /v1/catalog`（公开只读）

无需认证。响应带 `Cache-Control: public, max-age=300, stale-while-revalidate=600` 和 `ETag`，支持 `If-None-Match` 返回 `304 Not Modified`。响应体为已签名的 `SignedCatalogEnvelope` JSON。

客户端轮询策略：用户在首次授权同意「检查更新与官方公告」后，由常驻守护进程 `otoha-runtime` 内置的 `otoha-updater` 后台周期轮询任务（每 6 小时携带 `If-None-Match` 轮询目录，未变更时直接命中 `304` 零重复下载）自动检查，无需额外的操作系统定时任务（如旧版 `otoha-update.timer`）或常驻图形界面；用户亦可随时通过 Studio 或 `otohactl update run` 手动立即检查。匿名活跃心跳不受轮询频率影响，仍严格每 UTC 自然日至多发送 1 次。

### 3.1.1 可选签名特性开关（`feature_flags`）

`CatalogPayload` 支持可选的 `feature_flags` 对象（省略时完全兼容旧目录，视为所有临时开关关闭），随目录原文一并受 Ed25519 / OpenPGP 离线签名保护：

```json
"feature_flags": {
  "short_lexicon_only": {
    "enabled": false
  }
}
```

- `short_lexicon_only`（已退役，仅保留兼容）：早期模型世代用于临时绕过短词神经预测的降级开关。自 `otoha-20261205h` 修复短字词预测起，服务端发布目录统一置为 `false`（让尚未升级的老客户端在下次检查更新时自动关闭短词绕过），新版本客户端已彻底移除该绕过路径与界面，2 字及以上全面走神经网络预测（1 字单音节固定按词库字频排序，不可配置）。

### 3.1.2 官方扩展词库（`lexicons`）与官方规则包（`rules`）

`CatalogPayload` 在保持 `schema_version = 1` 不变的前提下，支持两个可选顶层节 `lexicons`（OLP v1.0，`.olp`）与 `rules`（ORP v1.0，`.orp`），随目录原文一并受离线 Ed25519 / OpenPGP 签名保护；旧版客户端自动忽略这两个字段。

- **按逻辑 ID 唯一**：`lexicons.releases` 按 `lexicon_id` 唯一，`rules.releases` 按 `rule_id` 唯一，每个条目指向该逻辑包的当前官方发布版（带 SemVer `version`）。
- **安装与自动更新策略**：用户主动安装官方 `.olp` / `.orp` 后自动启用并热挂载到 `otoha-runtime`；在用户开启 `auto_update_packs`（默认 `true`）且已同意检查更新时，守护进程内置后台轮询仅对**本地已安装**且兼容、未 `deprecated` 的官方 OLP / ORP 在发现更高 `version` 时自动下载校验并原子覆盖升级（保留原有启用状态与 ORP 参数覆盖）。

### 3.2 `POST /v1/telemetry/heartbeat`（仅 Opt-in 用户每日至多 1 次）

请求体采用严格白名单，包含多余字段时返回 `400`：

```json
{
  "client_id": "550e8400-e29b-41d4-a716-446655440000",
  "os": "windows",
  "arch": "x86_64",
  "app_version": "0.4.0",
  "model_id": "otoha-20261202y",
  "channel": "stable"
}
```

字段约束：
- `client_id`：标准 UUIDv4 字符串（用户可在 Studio 内随时重置）
- `os`：`"windows"`、`"linux"` 或 `"macos"`
- `arch`：`"x86_64"` 或 `"aarch64"`
- `app_version`：SemVer 字符串（最长 32 字符）
- `model_id`：合法模型 ID 或 `"none"`（最长 128 字符）
- `channel`：`"stable"` 或 `"beta"`

响应：
- 正常写入：`200 OK`，`{"ok": true, "recorded": true, "utc_day": "2026-12-02"}`
- D1 配额受限或临时异常：`202 Accepted`，`{"ok": true, "recorded": false, "degraded": true}`

### 3.3 `PUT /v1/admin/catalog`（管理员发布签名目录）

使用 `Authorization: Bearer <ADMIN_API_TOKEN>` 恒定时间比对鉴权。服务端按 `sig_format` 执行校验（`ed25519` 模式用 `TRUSTED_PUBLIC_KEYS_JSON` 验签；`openpgp` 模式核验主指纹位于 `TRUSTED_PGP_FINGERPRINTS_JSON` 且 ASCII Armored 分离签名块格式合法，客户端再以内置公钥执行完整 OpenPGP 验签），再检查严格递增的 `catalog_seq` 与唯一 `preferred` 约束，通过后写入 `catalog_snapshots` 并清理边缘缓存。

### 3.4 `GET /v1/admin/stats?days=30`（管理员查询活跃与留存汇总）

使用 `Authorization: Bearer <ADMIN_API_TOKEN>` 鉴权。返回近 `N` 天（默认 30，上限 90）的 DAU / WAU / MAU、次日（D1）/ 7 日（D7）/ 30 日（D30）留存率，以及按操作系统、软件版本与活跃模型的分布统计。

## 4. Linux 官方支持能力约定

自 `v0.5.0-rc.1` 起，Otoha 官方仅维护 Linux（Fcitx5）平台：

| 能力 | Linux（Fcitx5 便携安装） |
| :--- | :---: |
| 守护进程内置 6 小时周期 / 手动检测新版本与公告 | 支持（需用户 Opt-in） |
| 程序本体原子槽位热升级与 5 秒健康自动回滚 | 支持（`~/.otoha/current` 槽位切换） |
| 多版本 `.omp` / `.olp` / `.orp` 目录浏览与在线安装 | 支持（`~/.local/share/otoha/`） |
| `.omp` 模型后台下载、热切换与一键回滚 | 支持（尊重手动钉选） |
