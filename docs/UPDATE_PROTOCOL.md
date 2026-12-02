# Otoha 更新检测、多版本目录与匿名活跃度协议（v1）

本规范定义 Otoha 音羽输入法客户端（`otoha-studio`）与更新/公告/活跃度统计服务之间的标准 HTTPS 通信契约、离线签名校验流程与隐私隔离边界。协议与具体云厂商解耦，官方参考实现位于 [`services/update-server/`](../services/update-server/)（Cloudflare Workers + D1），亦可无缝迁移至任意自建 HTTPS 后端。

---

## 1. 隐私与物理隔离红线

1. **核心推理与前端物理断网**：`otoha-runtime` 守护进程、`fcitx5-otoha` 插件与 Windows `OtohaWeasel` / `librime-otoha` 前端**不包含任何 HTTP/TLS 网络库，绝不发起网络连接**。
2. **显式同意（Opt-in）前置门禁**：所有网络请求均收敛于不接触用户键入内容的 `otoha-studio`。首次启动未征得用户明确同意前，`otoha-studio` 不发出任何网络请求。
3. **只读目录与遥测接口物理分离**：
   - 仅开启「更新检测」的用户仅访问纯只读、零标识的 `GET /v1/catalog`；
   - 仅当用户额外明确开启「匿名活跃统计」开关时，才在同一轮检周期内、**每 UTC 自然日至多一次**调用 `POST /v1/telemetry/heartbeat`。
4. **最小化字段与零 IP 落盘**：遥测载荷仅含可随时重置的本地随机 UUIDv4、操作系统类型、CPU 架构、软件版本、当前模型 ID 与更新通道；服务端严格拒绝多余字段，且不读取或落盘客户端 IP、主机名、User-Agent 或任何键入统计数据。

---

## 2. 离线签名与防回放信任链（支持 Ed25519 与 OpenPGP / GPG 双体系）

`GET /v1/catalog` 返回 JSON 签名信封（详见 [`schema/otoha-update-catalog.schema.json`](../schema/otoha-update-catalog.schema.json)），同时支持两种签名格式并支持「常用主钥 + 离线冷备应急钥」多公钥平滑轮换：

```json
{
  "sig_format": "openpgp",
  "key_id": "0123456789ABCDEF0123456789ABCDEF01234567",
  "signature": "-----BEGIN PGP SIGNATURE-----\n...\n-----END PGP SIGNATURE-----",
  "payload": "<Canonical JSON string of CatalogPayload>"
}
```

- `sig_format = "ed25519"`（缺省兼容）：`key_id` 为公钥短标识，`signature` 为对 `payload` 原文 UTF-8 字节签名的 64 字节标准 Base64；
- `sig_format = "openpgp"`（GPG 标准）：`key_id` 为 40 位大写十六进制主指纹，`signature` 为 `gpg --armor --detach-sign` 对 `payload` 原文 UTF-8 字节生成的 ASCII Armored 分离签名。任何社区用户均可直接导出 `payload` 字段用本机 `gpg --verify` 独立核验。

客户端校验顺序：

1. 根据 `sig_format` 与 `key_id` 在编译期内置受信任公钥表中定位对应公钥（未知 `key_id` 直接拒绝）。
2. 执行离线密码学验签（`ed25519-dalek` 或纯 Rust `pgp` / rPGP，OpenPGP 模式同时校检主指纹匹配与签名子密钥绑定关系，绝不依赖本机安装 `gpg` 命令）。
3. 解析 `payload` 为 `CatalogPayload`，核验 `schema_version == 1`。
4. **防回放降级检查**：若 `catalog_seq < last_verified_seq` 则拒绝接受。
5. **多版本与首选版本不变式校验**：
   - `apps.releases` 中恰好存在一条 `version == apps.preferred_version && preferred == true && !yanked` 的首选记录；
   - `models.releases` 中恰好存在一条 `model_id == models.preferred_model_id && preferred == true && !deprecated` 的首选记录；
   - 所有镜像 URL 与公告外链均限制为 `https://`。
6. **二进制与模型包二次校验**：下载 `.omp` 或 Windows `.exe` 时仅允许命中已验签目录中的资产，边下载边计算 SHA-256 并比对精确 `size_bytes`；多镜像按 `priority` 升序自动回退。

---

## 3. HTTP 接口定义

### 3.1 `GET /v1/catalog`（公开只读）

- **认证**：无。
- **缓存**：返回 `Cache-Control: public, max-age=300, stale-while-revalidate=600` 与 `ETag`，支持 `If-None-Match` 返回 `304 Not Modified`。
- **响应体**：已签名的 `SignedCatalogEnvelope` JSON。

### 3.2 `POST /v1/telemetry/heartbeat`（仅 Opt-in 用户每日最多 1 次）

- **请求体**（严格白名单，多余字段返回 `400`）：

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

- **字段约束**：
  - `client_id`：标准 UUIDv4 字符串（用户可随时在 Studio 重置）；
  - `os`：`"windows"` 或 `"linux"`；
  - `arch`：`"x86_64"` 或 `"aarch64"`；
  - `app_version`：SemVer 字符串（最长 32 字符）；
  - `model_id`：合法模型 ID 或 `"none"`（最长 128 字符）；
  - `channel`：`"stable"` 或 `"beta"`。
- **响应**：
  - 正常写入：`200 OK` `{"ok": true, "recorded": true, "utc_day": "2026-12-02"}`；
  - D1 配额受限或临时异常优雅降级：`202 Accepted` `{"ok": true, "recorded": false, "degraded": true}`。

### 3.3 `PUT /v1/admin/catalog`（管理员发布签名目录）

- **认证**：`Authorization: Bearer <ADMIN_API_TOKEN>`（恒定时间比对）。
- **行为**：服务端按 `sig_format` 执行对应校验（`ed25519` 模式使用 `TRUSTED_PUBLIC_KEYS_JSON` 执行密码学验签；`openpgp` 模式核验主指纹位于 `TRUSTED_PGP_FINGERPRINTS_JSON` 且 ASCII Armored 分离签名块格式合法，客户端再以内置公钥执行完整 OpenPGP 密码学验签），随后校验严格递增的 `catalog_seq` 及唯一 `preferred` 约束，全部通过后写入 `catalog_snapshots` 并清理 Edge 缓存。

### 3.4 `GET /v1/admin/stats?days=30`（管理员查询活跃与留存汇总）

- **认证**：`Authorization: Bearer <ADMIN_API_TOKEN>`。
- **返回**：近 `N` 天（默认 30，上限 90）的 DAU / WAU / MAU、次日（D1）/ 7 日（D7）/ 30 日（D30）留存率，以及按操作系统、软件版本与活跃模型的分布统计。

---

## 4. 平台差异约定

| 能力 | Windows | Linux |
| :--- | :---: | :---: |
| 定时 / 手动检测程序新版本与公告 | 支持（需 Opt-in） | 支持（需 Opt-in） |
| 程序本体自动下载与 UAC 一键升级 | 支持（提示确认后提权） | **禁用**（展示包管理器更新指引） |
| 多版本 `.omp` 模型目录浏览与一键安装 | 支持（`%LOCALAPPDATA%\Otoha\models`） | 支持（`~/.local/share/otoha/models`） |
| `.omp` 模型后台静默下载、热切换与一键回滚 | 支持（尊重手动钉选） | 支持（尊重手动钉选） |
