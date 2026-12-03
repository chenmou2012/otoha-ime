---
title: "更新目录、双签名与遥测协议（v1）"
description: "Otoha 客户端与更新服务之间的 HTTPS 通信契约、Ed25519 / OpenPGP 双体系离线验签流程、防回放单调序号与 6 字段零 IP 匿名活跃度边界。"
---

<!-- 自动同步自仓库 docs/UPDATE_PROTOCOL.md，请修改源文件后运行 pnpm sync -->
# Otoha 更新检测、多版本目录与匿名活跃度协议（v1）

> 本文与仓库 [`docs/UPDATE_PROTOCOL.md`](https://github.com/sakura-madoromi/otoha-ime/blob/main/docs/UPDATE_PROTOCOL.md) 单源同步。配套 JSON Schema 见 [`schema/otoha-update-catalog.schema.json`](https://github.com/sakura-madoromi/otoha-ime/blob/main/schema/otoha-update-catalog.schema.json)。


本规范定义 Otoha 控制面客户端（`otohactl`，包名 `crates/otoha-ctl`）与更新、公告、活跃度统计服务之间的 HTTPS 通信格式、离线验签顺序以及隐私隔离边界。协议不绑定特定云厂商，官方参考实现位于 [`services/update-server/`](https://github.com/sakura-madoromi/otoha-ime/tree/main/services/update-server)（Cloudflare Workers + D1），也可自行部署到其他 HTTPS 服务。

## 1. 隐私与进程隔离约束

1. 推理进程、输入法前端与图形面板均不直接联网。`otoha-runtime` 守护进程、`otoha-studio` 图形薄壳以及 `fcitx5-otoha` / Windows `OtohaWeasel` / macOS 前端不含 HTTP/TLS/OpenPGP 网络库，不发起直接网络连接。
2. 首次联网必须显式同意。所有网络请求只在永不接触用户键入内容的独立控制面 `otohactl` 中发起（由系统原生定时器调用 `otohactl update tick` 或用户经 Studio / CLI 主动触发）；首次征得用户明确同意之前不发出任何请求。用户可变更新偏好保存在主配置 `config.json` 的 `updater` 节，而目录缓存、ETag、`last_verified_seq` 与 `client_id` 等运行态保存在 `updater_state.json`。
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
5. 多版本、首选记录与可选特性开关校验：
   - `apps.releases` 中恰好存在一条 `version == apps.preferred_version && preferred == true && !yanked` 的首选记录；
   - `models.releases` 中恰好存在一条 `model_id == models.preferred_model_id && preferred == true && !deprecated` 的首选记录；
   - 所有镜像 URL 和公告外链均必须为 `https://`；
   - 若携带可选 `feature_flags`，仅接受已声明的开关字段并校验合法范围（如 `short_lexicon_only.max_chars` 必须为 `1..=4` 整数，缺省为 `2`）。
6. 下载资产二次校验：下载 `.omp` 或 Windows `.exe` 时只允许使用已验签目录中的镜像，边下载边计算 SHA-256 并比对精确 `size_bytes`；主镜像失败时按 `priority` 升序自动回退。

## 3. HTTP 接口定义

### 3.1 `GET /v1/catalog`（公开只读）

无需认证。响应带 `Cache-Control: public, max-age=300, stale-while-revalidate=600` 和 `ETag`，支持 `If-None-Match` 返回 `304 Not Modified`。响应体为已签名的 `SignedCatalogEnvelope` JSON。

客户端轮询策略：用户在首次授权同意「检查更新与官方公告」后，由操作系统原生用户级定时器（Linux `systemd` `otoha-update.timer`（用户会话启动 2 分钟后首次执行、`OnUnitActiveSec=6h`）、macOS `launchd` `StartInterval=21600`、Windows Task Scheduler `\OtohaUpdater`（`PT6H`，经无黑窗 `otoha-launch.exe` 触发））定期拉起一次性进程 `otohactl update tick` 携带 `If-None-Match` 轮询目录（未变更时直接命中 `304` 零重复下载）；无需在后台常驻图形界面，用户亦可随时通过 Studio 或 `otohactl update run` 手动立即检查。匿名活跃心跳不受轮询频率影响，仍严格每 UTC 自然日至多发送 1 次。

### 3.1.1 可选签名特性开关（`feature_flags`）

`CatalogPayload` 支持可选的 `feature_flags` 对象（省略时完全兼容旧目录，视为所有临时开关关闭），随目录原文一并受 Ed25519 / OpenPGP 离线签名保护：

```json
"feature_flags": {
  "short_lexicon_only": {
    "enabled": true,
    "max_chars": 2
  }
}
```

- `short_lexicon_only`：临时缓解模型短词缺陷的开关。
  - `enabled`（必填布尔）：开启后，`otohactl` 通过本地 IPC（或在守护进程离线时持有 `config.lock` 原子更新主配置）将开关同步给离线 `otoha-runtime`，对不超过 `max_chars` 字的短输入跳过神经网络推理并直出内置 OLEX 传统词库，超过该字数的句子仍使用神经网络整句推理；关闭或移除该字段后客户端在下次定时轮询（每 6 小时）或手动检查时自动恢复全长度神经网络推理。
  - `max_chars`（可选整数，范围 `1..=4`，默认 `2`）：服务端推荐的短词直出字数阈值。开启期间用户亦可在 Studio「手感与隐私」中按需微调为 `1–4` 字或手动选择「关闭」，稳态定时轮询不会覆盖用户本地微调值或关闭选择，仅当服务端关闭并重新开启开关时重新生效。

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

## 4. 平台差异约定

| 能力 | Windows | Linux |
| :--- | :---: | :---: |
| 定时 / 手动检测程序新版本与公告 | 支持（需 Opt-in） | 支持（需 Opt-in） |
| 程序本体自动下载与 UAC 一键升级 | 支持（提示确认后提权） | 禁用（展示包管理器更新命令） |
| 多版本 `.omp` 模型目录浏览与在线安装 | 支持（`%LOCALAPPDATA%\Otoha\models`） | 支持（`~/.local/share/otoha/models`） |
| `.omp` 模型后台下载、热切换与一键回滚 | 支持（尊重手动钉选） | 支持（尊重手动钉选） |
