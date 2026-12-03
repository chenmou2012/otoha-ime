# Otoha 更新目录、官方公告与匿名活跃度服务

本目录包含 Otoha 音羽输入法的开源更新与统计后端参考实现，基于 **Cloudflare Workers + D1（SQLite）** 构建，无任何第三方运行时依赖，可直接部署于 Cloudflare 免费计划。

完整接口规范与安全模型见 [`docs/UPDATE_PROTOCOL.md`](../../docs/UPDATE_PROTOCOL.md)。

---

## 隐私与审计承诺

1. **`GET /v1/catalog` 纯只读且零标识**：仅从 Cloudflare 边缘缓存与 `catalog_snapshots` 返回离线签名的版本目录与公告，不接收用户 ID、不写入 D1。
2. **`POST /v1/telemetry/heartbeat` 严格 6 字段白名单**：仅在用户通过 Otoha Studio 或 `otohactl` 显式同意开启匿名统计后每 UTC 日至多上报 1 次，仅接收可随时重置的 `client_id`（UUIDv4）、`os`、`arch`、`app_version`、`model_id`、`channel`。**服务端不读取也不落盘客户端 IP、User-Agent 或任何键入统计数据。**
3. **写配额优雅降级**：若触发 D1 免费版当日写入上限，心跳接口返回 `202 {"ok": true, "recorded": false, "degraded": true}`，绝不影响更新检测与公告拉取。

---

## 首次部署步骤

```bash
cd services/update-server
pnpm install

# 1. 选择签名体系（二选一或同时配置「常用主钥 + 冷备应急钥」）
# 方式 A：直接复用个人 GPG 密钥（推荐：社区用户可用本机 gpg --verify 独立核验）
node tools/sign-catalog.mjs export-gpg-pub --local-user <你的40位主指纹>
# 方式 B：独立 Ed25519 密钥对（私钥严禁提交至 Git 或上传云端）
node tools/sign-catalog.mjs keygen --out-private ~/.config/otoha-release/ed25519-private.pem --key-id otoha-ed25519-2026v1

# 2. 创建 D1 数据库并将输出的 database_id 填入 wrangler.toml
npx wrangler d1 create otoha-updates
pnpm db:migrate:remote

# 3. 设置管理员发布密钥与公钥/指纹表（填入 wrangler.toml 的 TRUSTED_PGP_FINGERPRINTS_JSON / TRUSTED_PUBLIC_KEYS_JSON）
npx wrangler secret put ADMIN_API_TOKEN

# 4. 部署 Worker（强烈建议在 Cloudflare 控制台绑定自有自定义域名，避开 workers.dev 在部分地区受阻）
pnpm deploy
```

---

## 日常发版、切换首选版本与发布公告

```bash
# 1. 编辑多版本目录文件（支持同时维护多个程序与模型版本，递增 catalog_seq，仅标记 1 个 preferred=true）
cp catalog.example.json catalog.prod.json

# 2. 使用离线私钥签名（任选 GPG 或 Ed25519）
# 方式 A：调用本机 GPG（支持独立签名子密钥 `SUBKEY!` 与 YubiKey 硬件卡，并自动执行 gpg --verify 自检）
node tools/sign-catalog.mjs sign-gpg \
  --in catalog.prod.json \
  --local-user <你的主指纹或签名子密钥!> \
  --out signed-catalog.json

# 方式 B：使用离线 Ed25519 PEM 私钥签名
node tools/sign-catalog.mjs sign \
  --in catalog.prod.json \
  --key ~/.config/otoha-release/ed25519-private.pem \
  --key-id otoha-ed25519-2026v1 \
  --out signed-catalog.json

# 3. 推送至线上服务（服务端按 sig_format 验证 Ed25519 签名或 OpenPGP 指纹白名单、单调递增 seq 与唯一首选不变式，并刷新边缘缓存）
node tools/sign-catalog.mjs publish \
  --in signed-catalog.json \
  --endpoint https://update.your-domain.example \
  --token "$OTOHA_ADMIN_TOKEN"

# 4. 查看活跃用户量与留存率汇总
curl -H "Authorization: Bearer $OTOHA_ADMIN_TOKEN" \
  "https://update.your-domain.example/v1/admin/stats?days=30"
```

---

## 本地测试

```bash
pnpm typecheck
pnpm test
```
